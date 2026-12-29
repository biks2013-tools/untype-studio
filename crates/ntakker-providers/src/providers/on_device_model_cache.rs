//! Port of `Sources/NtakkerCore/Transcription/Providers/OnDeviceModelCache.swift`.
//!
//! EVAL-2026-10-16 TR-11: process-wide cache for loaded on-device inference
//! engines. It keeps one loaded engine per key, shared by every provider
//! that asks for it, together with the [`InferenceGate`] that serialises
//! calls into it. Concurrent first callers share one load. An entry nobody
//! has used for the idle eviction time is dropped; a provider still holding
//! the engine keeps it alive until it is released itself.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use crate::providers::inference_gate::InferenceGate;

/// A loaded engine plus the gate every caller must hold while using it.
pub struct CachedInferenceEngine<E> {
    pub engine: E,
    pub gate: InferenceGate,
}

/// `E` is the engine, `F` the error of a failed load.
pub struct OnDeviceModelCache<E, F> {
    inner: Arc<Inner<E, F>>,
}

struct Inner<E, F> {
    idle_eviction: Duration,
    state: Mutex<State<E, F>>,
}

struct State<E, F> {
    entries: HashMap<String, Entry<E, F>>,
    janitor: bool,
}

enum Entry<E, F> {
    Loading(Arc<Load<E, F>>),
    Loaded { value: Arc<CachedInferenceEngine<E>>, last_used: Duration },
}

/// A load in progress and, at its end, its outcome.
struct Load<E, F> {
    outcome: Mutex<Option<Outcome<E, F>>>,
    ended: Condvar,
}

enum Outcome<E, F> {
    Loaded(Arc<CachedInferenceEngine<E>>),
    Failed(F),
    /// The loading thread panicked: whoever waited loads again.
    Abandoned,
}

impl<E: Send + Sync + 'static, F: Clone + Send + 'static> OnDeviceModelCache<E, F> {
    /// How long an unused engine stays loaded.
    pub const DEFAULT_IDLE_EVICTION: Duration = Duration::from_secs(600);

    pub fn new(idle_eviction: Duration) -> Self {
        let state = Mutex::new(State { entries: HashMap::new(), janitor: false });
        OnDeviceModelCache { inner: Arc::new(Inner { idle_eviction, state }) }
    }

    /// The cached engine for `key`, loading it with `load` if needed.
    /// Concurrent callers for the same key share one load. A failed load is
    /// not cached; the next caller retries.
    pub fn engine(&self, key: &str, load: impl FnOnce() -> Result<E, F>) -> Result<Arc<CachedInferenceEngine<E>>, F> {
        let mine = loop {
            let mut state = self.inner.lock();
            let running = match state.entries.get_mut(key) {
                Some(Entry::Loaded { value, last_used }) => {
                    *last_used = now();
                    return Ok(value.clone());
                }
                Some(Entry::Loading(running)) => running.clone(),
                None => {
                    let mine = Arc::new(Load { outcome: Mutex::new(None), ended: Condvar::new() });
                    state.entries.insert(key.to_string(), Entry::Loading(mine.clone()));
                    break mine;
                }
            };
            drop(state);
            let mut outcome = running.outcome.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                match &*outcome {
                    None => outcome = running.ended.wait(outcome).unwrap_or_else(PoisonError::into_inner),
                    Some(Outcome::Loaded(value)) => return Ok(value.clone()),
                    Some(Outcome::Failed(error)) => return Err(error.clone()),
                    Some(Outcome::Abandoned) => break,
                }
            }
        };

        let mut ending = Ending { inner: &self.inner, key, load: &mine, outcome: Some(Outcome::Abandoned) };
        let result = load().map(|engine| Arc::new(CachedInferenceEngine { engine, gate: InferenceGate::default() }));
        ending.outcome = Some(match &result {
            Ok(value) => Outcome::Loaded(value.clone()),
            Err(error) => Outcome::Failed(error.clone()),
        });
        drop(ending);
        result
    }

    /// Mark `key` as used now, postponing its eviction. Providers call this
    /// per transcription so a long recording never loses its model.
    pub fn touch(&self, key: &str) {
        if let Some(Entry::Loaded { last_used, .. }) = self.inner.lock().entries.get_mut(key) {
            *last_used = now();
        }
    }

    /// Drop every loaded engine now. Not in Swift: the engines of
    /// transcribe.cpp must be gone before the process ends.
    pub fn clear(&self) {
        let loaded: Vec<_> = {
            let mut state = self.inner.lock();
            let keys: Vec<String> =
                state.entries.iter().filter(|(_, e)| matches!(e, Entry::Loaded { .. })).map(|(k, _)| k.clone()).collect();
            keys.iter().filter_map(|key| state.entries.remove(key)).collect()
        };
        drop(loaded);
    }

    /// Keys currently holding a loaded engine (for tests and logging).
    pub fn loaded_keys(&self) -> Vec<String> {
        let state = self.inner.lock();
        let loaded = state.entries.iter().filter(|(_, entry)| matches!(entry, Entry::Loaded { .. }));
        let mut keys: Vec<String> = loaded.map(|(key, _)| key.clone()).collect();
        keys.sort();
        keys
    }
}

impl<E, F> Inner<E, F> {
    fn lock(&self) -> MutexGuard<'_, State<E, F>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drop every entry idle for at least `idle_eviction`; true (and the
    /// janitor retired) when nothing is left.
    fn sweep(&self) -> bool {
        let now = now();
        let mut state = self.lock();
        let idle: Vec<String> = state
            .entries
            .iter()
            .filter(|(_, entry)| {
                matches!(entry, Entry::Loaded { last_used, .. } if now.saturating_sub(*last_used) >= self.idle_eviction)
            })
            .map(|(key, _)| key.clone())
            .collect();
        let evicted: Vec<_> = idle.iter().filter_map(|key| state.entries.remove(key)).collect();
        let empty = state.entries.is_empty();
        if empty {
            state.janitor = false;
        }
        // Unloading a model takes time: not under the lock.
        drop(state);
        drop(evicted);
        empty
    }
}

/// Records how a load ended, also when it panicked.
struct Ending<'a, E: Send + Sync + 'static, F: Clone + Send + 'static> {
    inner: &'a Arc<Inner<E, F>>,
    key: &'a str,
    load: &'a Load<E, F>,
    outcome: Option<Outcome<E, F>>,
}

impl<E: Send + Sync + 'static, F: Clone + Send + 'static> Drop for Ending<'_, E, F> {
    fn drop(&mut self) {
        let mut state = self.inner.lock();
        match &self.outcome {
            Some(Outcome::Loaded(value)) => {
                state.entries.insert(self.key.to_string(), Entry::Loaded { value: value.clone(), last_used: now() });
                if !state.janitor {
                    state.janitor = true;
                    start_janitor(self.inner);
                }
            }
            _ => {
                state.entries.remove(self.key);
            }
        }
        drop(state);
        *self.load.outcome.lock().unwrap_or_else(PoisonError::into_inner) = self.outcome.take();
        self.load.ended.notify_all();
    }
}

/// Sweeps every quarter of the eviction time, until nothing is loaded or
/// the cache is gone.
fn start_janitor<E: Send + Sync + 'static, F: Send + 'static>(inner: &Arc<Inner<E, F>>) {
    let interval = (inner.idle_eviction / 4).max(Duration::from_millis(10));
    let inner: Weak<Inner<E, F>> = Arc::downgrade(inner);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(interval);
            match inner.upgrade() {
                Some(inner) if !inner.sweep() => {}
                _ => return,
            }
        }
    });
}

/// Swift's `ContinuousClock`: it goes on while the Mac sleeps, which
/// `std::time::Instant` does not.
fn now() -> Duration {
    const CLOCK_MONOTONIC: i32 = 6;
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: i32) -> u64;
    }
    // SAFETY: a libSystem function without preconditions.
    Duration::from_nanos(unsafe { clock_gettime_nsec_np(CLOCK_MONOTONIC) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Cache = OnDeviceModelCache<u32, String>;

    #[test]
    fn concurrent_first_callers_share_one_load() {
        let cache = Cache::new(Cache::DEFAULT_IDLE_EVICTION);
        let loads = AtomicUsize::new(0);
        let load = || {
            std::thread::sleep(Duration::from_millis(50));
            loads.fetch_add(1, Ordering::SeqCst);
            Ok(7)
        };
        let engines: Vec<_> = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..8).map(|_| scope.spawn(|| cache.engine("a", load).unwrap())).collect();
            calls.into_iter().map(|call| call.join().unwrap()).collect()
        });
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert!(engines.iter().all(|engine| Arc::ptr_eq(engine, &engines[0])));
        cache.engine("b", || Ok(8)).unwrap();
        assert_eq!(cache.loaded_keys(), ["a", "b"]);
        cache.clear();
        assert!(cache.loaded_keys().is_empty());
    }

    #[test]
    fn a_failed_load_is_given_to_all_and_not_cached() {
        let cache = Cache::new(Cache::DEFAULT_IDLE_EVICTION);
        let (started, wait_started) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                cache.engine("a", || {
                    started.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(50));
                    Err("no network".to_string())
                })
            });
            wait_started.recv().unwrap();
            let second = cache.engine("a", || panic!("a second load while the first runs"));
            assert_eq!(second.err().unwrap(), "no network");
            assert_eq!(first.join().unwrap().err().unwrap(), "no network");
        });
        assert!(cache.loaded_keys().is_empty());
        assert_eq!(cache.engine("a", || Ok(1)).unwrap().engine, 1);
    }

    #[test]
    fn a_panicking_load_does_not_block_the_key() {
        let cache = Cache::new(Cache::DEFAULT_IDLE_EVICTION);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cache.engine("a", || panic!("on purpose"))));
        assert!(panicked.is_err());
        assert_eq!(cache.engine("a", || Ok(1)).unwrap().engine, 1);
    }

    #[test]
    fn idle_engines_are_dropped_and_used_ones_kept() {
        let cache = Cache::new(Duration::from_millis(400));
        let held = cache.engine("idle", || Ok(1)).unwrap();
        cache.engine("used", || Ok(2)).unwrap();
        for _ in 0..16 {
            std::thread::sleep(Duration::from_millis(50));
            cache.touch("used");
        }
        assert_eq!(cache.loaded_keys(), ["used"]);
        // Whoever holds an evicted engine keeps it.
        assert_eq!(held.engine, 1);
        std::thread::sleep(Duration::from_millis(1000));
        assert!(cache.loaded_keys().is_empty());
        // The janitor retired; it starts again with the next load.
        cache.engine("again", || Ok(3)).unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        assert!(cache.loaded_keys().is_empty());
    }
}
