//! Swift's `AsyncThrowingStream<String, Error>` fed by a `Task`, as the
//! three clients build it:
//!
//! ```swift
//! AsyncThrowingStream { continuation in
//!     let task = Task { do { … continuation.yield(delta) … continuation.finish() }
//!                       catch { continuation.finish(throwing: error) } }
//!     continuation.onTermination = { _ in task.cancel() }
//! }
//! ```
//!
//! Here the task is a thread that starts at once (as the Swift `Task`
//! does), and the stream is a blocking iterator. The rules kept from Swift
//! (checked with `swiftref ask-stream --cancel-after`):
//!
//! * elements are buffered without limit and come out in order;
//! * after the stream has terminated, a `yield` or a second `finish` is
//!   ignored;
//! * when the consumer is cancelled (here: its [`CancelFlag`] is raised)
//!   the stream terminates WITHOUT an error: what was already buffered
//!   still comes out, then the stream ends. The producing task is
//!   cancelled, which closes its connection;
//! * dropping the stream cancels the producing task too.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use ntakker_core::{AnyError, CancelFlag};

/// How often a waiting consumer looks at its cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(10);

type Canceller = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    queue: VecDeque<String>,
    terminated: bool,
    failure: Option<AnyError>,
    task_cancelled: bool,
    cancellers: Vec<Canceller>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    /// The consumer went away or was cancelled: terminate the stream (if
    /// it has not terminated yet) and cancel the producing task.
    fn cancel(&self) {
        let cancellers = {
            let mut state = self.state.lock().unwrap();
            state.terminated = true;
            state.task_cancelled = true;
            std::mem::take(&mut state.cancellers)
        };
        for canceller in cancellers {
            canceller();
        }
        self.changed.notify_all();
    }
}

/// The producing side: the continuation and the task's cancellation state.
pub struct StreamTask {
    shared: Arc<Shared>,
}

impl StreamTask {
    /// `continuation.yield(value)`.
    pub fn yield_value(&self, value: String) {
        let mut state = self.shared.state.lock().unwrap();
        if !state.terminated {
            state.queue.push_back(value);
            self.shared.changed.notify_all();
        }
    }

    /// `continuation.finish()` / `continuation.finish(throwing:)`.
    fn finish(&self, failure: Option<AnyError>) {
        let mut state = self.shared.state.lock().unwrap();
        if !state.terminated {
            state.terminated = true;
            state.failure = failure;
            self.shared.changed.notify_all();
        }
    }

    /// `Task.isCancelled` of the producing task.
    pub fn is_cancelled(&self) -> bool {
        self.shared.state.lock().unwrap().task_cancelled
    }

    /// What `task.cancel()` must interrupt (the connection in use). Runs
    /// at once when the task is already cancelled.
    pub fn on_cancel(&self, canceller: impl FnOnce() + Send + 'static) {
        let mut state = self.shared.state.lock().unwrap();
        if state.task_cancelled {
            drop(state);
            canceller();
        } else {
            state.cancellers.push(Box::new(canceller));
        }
    }
}

/// The consuming side.
struct TokenStream {
    shared: Arc<Shared>,
    cancel: CancelFlag,
    cancel_seen: bool,
    ended: bool,
}

impl Iterator for TokenStream {
    type Item = Result<String, AnyError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        loop {
            if !self.cancel_seen && self.cancel.is_cancelled() {
                self.cancel_seen = true;
                self.shared.cancel();
            }
            let mut state = self.shared.state.lock().unwrap();
            if let Some(value) = state.queue.pop_front() {
                return Some(Ok(value));
            }
            if state.terminated {
                self.ended = true;
                return state.failure.take().map(Err);
            }
            let _unused = self.shared.changed.wait_timeout(state, CANCEL_POLL).unwrap();
        }
    }
}

impl Drop for TokenStream {
    fn drop(&mut self) {
        self.shared.cancel();
    }
}

/// Start `body` as the producing task and return the stream it feeds.
/// `body` returning `Ok` is `continuation.finish()`; `Err` is
/// `continuation.finish(throwing:)`.
pub fn stream_from_task<F>(cancel: &CancelFlag, body: F) -> Box<dyn Iterator<Item = Result<String, AnyError>> + Send>
where
    F: FnOnce(&StreamTask) -> Result<(), AnyError> + Send + 'static,
{
    let shared = Arc::new(Shared::default());
    let task = StreamTask { shared: Arc::clone(&shared) };
    let spawned = std::thread::Builder::new().name("ask-stream".to_string()).spawn(move || {
        let result = body(&task);
        task.finish(result.err());
    });
    if let Err(error) = spawned {
        let mut state = shared.state.lock().unwrap();
        state.terminated = true;
        state.failure = Some(Box::new(error));
    }
    Box::new(TokenStream { shared, cancel: cancel.clone(), cancel_seen: false, ended: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn yields_in_order_then_ends() {
        let stream = stream_from_task(&CancelFlag::new(), |task| {
            task.yield_value("a".into());
            task.yield_value("".into());
            task.yield_value("b".into());
            Ok(())
        });
        let got: Vec<String> = stream.map(|r| r.unwrap()).collect();
        assert_eq!(got, ["a", "", "b"]);
    }

    #[test]
    fn error_comes_after_buffered_values_and_then_the_stream_is_over() {
        let mut stream = stream_from_task(&CancelFlag::new(), |task| {
            task.yield_value("a".into());
            Err("boom".into())
        });
        assert_eq!(stream.next().unwrap().unwrap(), "a");
        assert_eq!(stream.next().unwrap().unwrap_err().to_string(), "boom");
        assert!(stream.next().is_none());
        assert!(stream.next().is_none());
    }

    #[test]
    fn cancel_delivers_what_is_buffered_then_ends_without_error() {
        let cancel = CancelFlag::new();
        let (buffered_tx, buffered_rx) = mpsc::channel();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let mut stream = stream_from_task(&cancel, move |task| {
            task.on_cancel(move || cancelled_tx.send(()).unwrap());
            task.yield_value("a".into());
            task.yield_value("b".into());
            buffered_tx.send(()).unwrap();
            while !task.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            task.yield_value("late".into());
            Err("ignored".into())
        });
        assert_eq!(stream.next().unwrap().unwrap(), "a");
        buffered_rx.recv().unwrap();
        cancel.cancel();
        assert_eq!(stream.next().unwrap().unwrap(), "b");
        assert!(stream.next().is_none());
        cancelled_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn dropping_the_stream_cancels_the_task() {
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let stream = stream_from_task(&CancelFlag::new(), move |task| {
            task.on_cancel(move || cancelled_tx.send(()).unwrap());
            while !task.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        });
        drop(stream);
        cancelled_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn a_canceller_registered_after_cancellation_runs_at_once() {
        let (tx, rx) = mpsc::channel();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let stream = stream_from_task(&CancelFlag::new(), move |task| {
            started_rx.recv().unwrap();
            task.on_cancel(move || tx.send(()).unwrap());
            Ok(())
        });
        drop(stream);
        started_tx.send(()).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
