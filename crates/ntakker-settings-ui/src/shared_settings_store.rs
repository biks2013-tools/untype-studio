//! Port of `Sources/NtakkerSettingsUI/SharedSettingsStore.swift` — plan-025.
//!
//! The apps' live view of the shared settings file
//! (`~/.tool-agents/untype-studio/.env`, see `SharedSettings`). One instance per
//! app ([`SharedSettingsStore::shared`]). It watches the file's folder, so a
//! change written by the other app, by the CLI's migration or by hand shows
//! up at once; and every write goes to the file (atomic, mode 0600) and into
//! the process environment, which the recording and Ask code read.
//!
//! [`SharedSetting`] is the replacement for `@SharedSetting` (itself the
//! drop-in replacement for `@AppStorage`) for the settings that moved into
//! the file.
//!
//! Swift's `@Observable` class becomes a plain struct with the same methods
//! (testable without a window) kept in a GPUI `Entity`; the methods that
//! change what observers see return `true`, and the entity-level helpers
//! ([`SharedSettingsStore::set_in`], the watcher task) call `cx.notify()`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

use gpui::{App, AppContext, Entity, Global};
use ntakker_core::foundation;

use crate::extras::dispatch_source::{DispatchQueue, FileSystemEvent, FileSystemObjectSource, open_event_only};
use crate::settings_file::SettingsFile;

/// Which of the store's two watchers fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchSource {
    /// The folder watcher (`source`): the apps write atomically, which
    /// replaces the file.
    Folder,
    /// The file watcher (`fileSource`): an editor or `>>` changes it in place.
    File,
}

/// One firing of a watcher, with the flags Swift reads from `source.data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchEvent {
    pub source: WatchSource,
    pub flags: FileSystemEvent,
}

#[derive(Default)]
struct EventState {
    pending: VecDeque<WatchEvent>,
    waker: Option<Waker>,
    closed: bool,
}

/// The events the dispatch sources post for the thread that owns the store
/// (Swift delivers them to the main queue).
#[derive(Default)]
pub struct WatchEvents {
    state: Mutex<EventState>,
    arrived: Condvar,
}

impl WatchEvents {
    fn post(&self, event: WatchEvent) {
        let mut state = self.state.lock().expect("watch events");
        state.pending.push_back(event);
        let waker = state.waker.take();
        drop(state);
        self.arrived.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().expect("watch events");
        state.closed = true;
        let waker = state.waker.take();
        drop(state);
        self.arrived.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// The next event; `None` once the store is gone.
    pub async fn next(&self) -> Option<WatchEvent> {
        std::future::poll_fn(|cx| {
            let mut state = self.state.lock().expect("watch events");
            if let Some(event) = state.pending.pop_front() {
                return Poll::Ready(Some(event));
            }
            if state.closed {
                return Poll::Ready(None);
            }
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }

    /// Blocking flavour for code without an executor (tests): the next
    /// event, or `None` after `timeout`.
    pub fn wait(&self, timeout: Duration) -> Option<WatchEvent> {
        let deadline = std::time::Instant::now() + timeout;
        let mut state = self.state.lock().expect("watch events");
        loop {
            if let Some(event) = state.pending.pop_front() {
                return Some(event);
            }
            let now = std::time::Instant::now();
            if state.closed || now >= deadline {
                return None;
            }
            state = self.arrived.wait_timeout(state, deadline - now).expect("watch events").0;
        }
    }
}

struct Watch {
    queue: DispatchQueue,
    events: Arc<WatchEvents>,
    /// `source` in Swift.
    _folder: FileSystemObjectSource,
    /// `fileSource` in Swift.
    file: Option<FileSystemObjectSource>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.events.close();
    }
}

pub struct SharedSettingsStore {
    file: SettingsFile,
    values: HashMap<String, String>,
    /// Set when the file exists but cannot be parsed; values then stay as
    /// last read, and writes still go through `EnvFileStore.upsert`.
    load_error: Option<String>,
    watch: Option<Watch>,
}

impl SharedSettingsStore {
    /// `init()`: makes sure the folder and file exist, reads the file and
    /// starts watching it. Swift's store is always on `SharedSettings.fileURL`
    /// ([`SettingsFile::shared`]); another [`SettingsFile`] is for tests.
    pub fn new(file: SettingsFile) -> Self {
        let _ = file.ensure();
        let mut store = SharedSettingsStore { file, values: HashMap::new(), load_error: None, watch: None };
        store.reload();
        store.watch();
        store
    }

    pub fn file(&self) -> &SettingsFile {
        &self.file
    }

    pub fn values(&self) -> &HashMap<String, String> {
        &self.values
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Reads the file again. Returns whether `values` or `load_error` changed.
    pub fn reload(&mut self) -> bool {
        match self.file.read_all() {
            Ok(fresh) => {
                let had_error = self.load_error.take().is_some();
                if fresh == self.values {
                    return had_error;
                }
                for (k, v) in &fresh {
                    foundation::set_environment_variable(k, v);
                }
                // One removed from the file is removed here too (Swift
                // keeps it in the process until the next start).
                for k in self.values.keys().filter(|k| !fresh.contains_key(*k)) {
                    foundation::unset_environment_variable(k);
                }
                self.values = fresh;
                true
            }
            Err(error) => {
                let message =
                    format!("{}: {}", foundation::path_string(&self.file.path()), error.localized_description());
                let changed = self.load_error.as_deref() != Some(message.as_str());
                self.load_error = Some(message);
                changed
            }
        }
    }

    pub fn string(&self, key: &str) -> Option<String> {
        self.values.get(key).filter(|v| !v.is_empty()).cloned()
    }

    /// Write `value` (empty or `None` removes the key). Returns whether
    /// `values` or `load_error` changed.
    pub fn set(&mut self, key: &str, value: Option<&str>) -> bool {
        let v = foundation::trimming_whitespaces_and_newlines(value.unwrap_or(""));
        if self.values.get(key).map(String::as_str).unwrap_or("") == v {
            return false;
        }
        match self.file.upsert(key, v) {
            Ok(()) => {
                if v.is_empty() {
                    foundation::unset_environment_variable(key);
                    self.values.remove(key);
                } else {
                    self.values.insert(key.to_string(), v.to_string());
                }
            }
            Err(error) => {
                self.load_error = Some(format!("Could not save {key}: {}", error.localized_description()));
            }
        }
        true
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.string(key)?.to_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        }
    }

    pub fn set_bool(&mut self, key: &str, value: bool) -> bool {
        self.set(key, Some(if value { "true" } else { "false" }))
    }

    // MARK: - Watching

    /// Two watchers: the folder (the apps write atomically, which replaces
    /// the file) and the file itself (an editor or `>>` changes it in
    /// place). After every folder event the file watcher is re-attached,
    /// since the file it watched may have been replaced.
    fn watch(&mut self) {
        let Some(folder_fd) = open_event_only(&self.file.folder()) else { return };
        let queue = DispatchQueue::new("ntakker-settings-ui.shared-settings-store");
        let events = Arc::new(WatchEvents::default());
        let post = events.clone();
        let folder = FileSystemObjectSource::make(
            folder_fd,
            FileSystemEvent::WRITE.union(FileSystemEvent::RENAME).union(FileSystemEvent::DELETE),
            &queue,
            move |flags| post.post(WatchEvent { source: WatchSource::Folder, flags }),
        );
        self.watch = Some(Watch { queue, events, _folder: folder, file: None });
        self.watch_file();
    }

    fn watch_file(&mut self) {
        let path = self.file.path();
        let Some(watch) = self.watch.as_mut() else { return };
        // `fileSource?.cancel(); fileSource = nil`
        watch.file = None;
        let Some(fd) = open_event_only(&path) else { return };
        let post = watch.events.clone();
        watch.file = Some(FileSystemObjectSource::make(
            fd,
            FileSystemEvent::WRITE
                .union(FileSystemEvent::EXTEND)
                .union(FileSystemEvent::DELETE)
                .union(FileSystemEvent::RENAME),
            &watch.queue,
            move |flags| post.post(WatchEvent { source: WatchSource::File, flags }),
        ));
    }

    /// The events of this store's watchers, to be handed one by one to
    /// [`handle_watch_event`](Self::handle_watch_event). `None` when the
    /// folder could not be opened.
    pub fn watch_events(&self) -> Option<Arc<WatchEvents>> {
        self.watch.as_ref().map(|w| w.events.clone())
    }

    /// The two event handlers of the Swift store. Returns whether `values`
    /// or `load_error` changed.
    pub fn handle_watch_event(&mut self, event: WatchEvent) -> bool {
        let changed = self.reload();
        match event.source {
            WatchSource::Folder => self.watch_file(),
            WatchSource::File => {
                if self.watch.as_ref().is_some_and(|w| w.file.is_some())
                    && (event.flags.contains(FileSystemEvent::DELETE) || event.flags.contains(FileSystemEvent::RENAME))
                {
                    self.watch_file();
                }
            }
        }
        changed
    }
}

// MARK: - GPUI

struct SharedStore(Entity<SharedSettingsStore>);

impl Global for SharedStore {}

impl SharedSettingsStore {
    /// `SharedSettingsStore.shared`: the app's one store, created on first
    /// use over the user's settings file (or the one given to
    /// [`install`](Self::install) before).
    pub fn shared(cx: &mut App) -> Entity<SharedSettingsStore> {
        if let Some(shared) = cx.try_global::<SharedStore>() {
            return shared.0.clone();
        }
        Self::install(SettingsFile::shared(), cx)
    }

    /// Makes the app's store one over `file` (tests and examples: a file
    /// under a temporary home). Replaces a store installed before.
    pub fn install(file: SettingsFile, cx: &mut App) -> Entity<SharedSettingsStore> {
        let store = Self::entity(file, cx);
        cx.set_global(SharedStore(store.clone()));
        store
    }

    /// A store entity that follows the file: outside changes reach its
    /// observers through `cx.notify()`.
    pub fn entity(file: SettingsFile, cx: &mut App) -> Entity<SharedSettingsStore> {
        let store = cx.new(|_| SharedSettingsStore::new(file));
        if let Some(events) = store.read(cx).watch_events() {
            let weak = store.downgrade();
            cx.spawn(async move |cx| {
                while let Some(event) = events.next().await {
                    let alive = weak.update(cx, |store, cx| {
                        if store.handle_watch_event(event) {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        store
    }

    /// `store.set(key, value)` on the entity, notifying observers.
    pub fn set_in(store: &Entity<SharedSettingsStore>, key: &str, value: Option<&str>, cx: &mut App) {
        store.update(cx, |store, cx| {
            if store.set(key, value) {
                cx.notify();
            }
        });
    }

    /// `store.reload()` on the entity, notifying observers.
    pub fn reload_in(store: &Entity<SharedSettingsStore>, cx: &mut App) {
        store.update(cx, |store, cx| {
            if store.reload() {
                cx.notify();
            }
        });
    }
}

/// `@SharedSetting`: `@AppStorage`-style access to a string setting in the
/// shared file. The default is what the tools use when the key is unset
/// (documented per key); it is never written to the file on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedSetting {
    pub key: &'static str,
    pub default_value: &'static str,
}

impl SharedSetting {
    pub const fn new(key: &'static str, default_value: &'static str) -> Self {
        SharedSetting { key, default_value }
    }

    /// `wrappedValue` (get).
    pub fn get(&self, store: &SharedSettingsStore) -> String {
        store.string(self.key).unwrap_or_else(|| self.default_value.to_string())
    }

    /// `wrappedValue` (set). Returns whether the store changed.
    pub fn set(&self, store: &mut SharedSettingsStore, value: &str) -> bool {
        store.set(self.key, Some(value))
    }

    /// The setter on the entity, notifying observers.
    pub fn set_in(&self, store: &Entity<SharedSettingsStore>, value: &str, cx: &mut App) {
        SharedSettingsStore::set_in(store, self.key, Some(value), cx);
    }
}

/// `@SharedBoolSetting`: boolean flavour (`true`/`false` in the file).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedBoolSetting {
    pub key: &'static str,
    pub default_value: bool,
}

impl SharedBoolSetting {
    pub const fn new(key: &'static str, default_value: bool) -> Self {
        SharedBoolSetting { key, default_value }
    }

    pub fn get(&self, store: &SharedSettingsStore) -> bool {
        store.bool(self.key).unwrap_or(self.default_value)
    }

    pub fn set(&self, store: &mut SharedSettingsStore, value: bool) -> bool {
        store.set_bool(self.key, value)
    }

    pub fn set_in(&self, store: &Entity<SharedSettingsStore>, value: bool, cx: &mut App) {
        store.update(cx, |store, cx| {
            if store.set_bool(self.key, value) {
                cx.notify();
            }
        });
    }
}
