//! How work done off the main thread reaches the models (no Swift file:
//! Swift hops with `Task { @MainActor in … }` / `await MainActor.run`).
//!
//! * [`Mailbox`]: values queued by a worker (progress fractions, tokens of
//!   an answer), read in order by one task on the main thread.
//! * [`MainSignal`]: "something is waiting for `pump`", raised from any
//!   thread (`untype_studio_player::PlayerController`'s and
//!   `MinutesJobs`' `notify`), answered on the main thread.
//!
//! A signal nobody listens to does nothing: tests on GPUI's deterministic
//! scheduler (which refuses to be woken from another thread) do not listen
//! and call the models' `pump` themselves.

use std::collections::VecDeque;

use gpui::AppContext as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

struct MailboxState<T> {
    pending: VecDeque<T>,
    closed: bool,
    waker: Option<Waker>,
}

/// A queue from one worker to one reader on the main thread.
pub struct Mailbox<T> {
    state: Mutex<MailboxState<T>>,
}

impl<T> Mailbox<T> {
    pub fn new() -> Arc<Mailbox<T>> {
        Arc::new(Mailbox { state: Mutex::new(MailboxState { pending: VecDeque::new(), closed: false, waker: None }) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MailboxState<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queue `value` (from the worker).
    pub fn post(&self, value: T) {
        let mut state = self.lock();
        state.pending.push_back(value);
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Nothing more will be posted.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// The next value, in the order posted; `None` once closed and empty.
    pub async fn next(&self) -> Option<T> {
        std::future::poll_fn(|cx| {
            let mut state = self.lock();
            if let Some(value) = state.pending.pop_front() {
                return Poll::Ready(Some(value));
            }
            if state.closed {
                return Poll::Ready(None);
            }
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

/// Closes the mailbox when the worker's closure ends, also by a panic.
pub struct CloseOnDrop<T>(pub Arc<Mailbox<T>>);

impl<T> Drop for CloseOnDrop<T> {
    fn drop(&mut self) {
        self.0.close();
    }
}

#[derive(Default)]
struct SignalState {
    waker: Option<Waker>,
    closed: bool,
}

/// "Call `pump` on the main thread": raised from any thread.
#[derive(Default)]
pub struct MainSignal {
    raised: AtomicBool,
    state: Mutex<SignalState>,
}

impl MainSignal {
    pub fn new() -> Arc<MainSignal> {
        Arc::new(MainSignal::default())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SignalState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// From any thread. Wakes the listener, when there is one.
    pub fn raise(&self) {
        self.raised.store(true, Ordering::SeqCst);
        let waker = self.lock().waker.take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// The owner is gone: the listener ends.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits until the signal was raised (once for any number of raises);
    /// `false` once closed.
    pub async fn raised(&self) -> bool {
        std::future::poll_fn(|cx| {
            if self.raised.swap(false, Ordering::SeqCst) {
                return Poll::Ready(true);
            }
            let mut state = self.lock();
            if state.closed {
                return Poll::Ready(false);
            }
            state.waker = Some(cx.waker().clone());
            drop(state);
            // Raised between the check and the registration.
            if self.raised.swap(false, Ordering::SeqCst) {
                return Poll::Ready(true);
            }
            Poll::Pending
        })
        .await
    }
}

/// Run `work` on the background executor (Swift: `Task.detached { … }.value`)
/// and hand what it reports to `on_progress` on the main thread, in order.
/// Everything reported has been handed over when this returns `work`'s
/// result.
pub async fn background_with_progress<P, R>(
    cx: &mut gpui::AsyncApp,
    work: impl FnOnce(&mut dyn FnMut(P)) -> R + Send + 'static,
    mut on_progress: impl FnMut(P, &mut gpui::AsyncApp),
) -> R
where
    P: Send + 'static,
    R: Send + 'static,
{
    let mailbox = Mailbox::<P>::new();
    let job = {
        let mailbox = mailbox.clone();
        cx.background_spawn(async move {
            let _close = CloseOnDrop(mailbox.clone());
            work(&mut |p| mailbox.post(p))
        })
    };
    while let Some(p) = mailbox.next().await {
        on_progress(p, cx);
    }
    job.await
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread;
    use std::time::Duration;

    use super::{CloseOnDrop, Mailbox, MainSignal};

    struct Unpark(thread::Thread);

    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    /// Runs `future` on this thread, parked between polls.
    fn block_on<T>(future: impl Future<Output = T>) -> T {
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
            thread::park_timeout(Duration::from_secs(5));
        }
    }

    #[test]
    fn a_mailbox_hands_over_in_order_and_ends_when_closed() {
        let mailbox = Mailbox::<u32>::new();
        let worker = {
            let mailbox = mailbox.clone();
            thread::spawn(move || {
                let _close = CloseOnDrop(mailbox.clone());
                for i in 0..200 {
                    mailbox.post(i);
                    if i % 50 == 0 {
                        thread::sleep(Duration::from_millis(2));
                    }
                }
            })
        };
        let mut seen = Vec::new();
        while let Some(value) = block_on(mailbox.next()) {
            seen.push(value);
        }
        worker.join().expect("the worker");
        assert_eq!(seen, (0..200).collect::<Vec<_>>());
        assert_eq!(block_on(mailbox.next()), None, "closed and empty stays ended");
    }

    #[test]
    fn a_signal_is_one_wake_for_many_raises_and_ends_when_closed() {
        let signal = MainSignal::new();
        signal.raise();
        signal.raise();
        assert!(block_on(signal.raised()), "raised before anyone waited");
        let raiser = {
            let signal = signal.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(20));
                signal.raise();
            })
        };
        assert!(block_on(signal.raised()), "raised while waiting");
        raiser.join().expect("the raiser");
        let closer = {
            let signal = signal.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(20));
                signal.close();
            })
        };
        assert!(!block_on(signal.raised()), "closed");
        closer.join().expect("the closer");
        // A raise nobody listens to does nothing.
        signal.raise();
    }
}
