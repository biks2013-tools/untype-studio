//! Port of `Sources/NtakkerCore/Transcription/Providers/InferenceGate.swift`.
//!
//! FIFO mutex for on-device inference engines that are not re-entrant
//! (EVAL-2026-10-16 TR-1): FluidAudio's `AsrManager` and `WhisperKit` are
//! not safe when two `transcribe` calls run in them at once. Swift suspends
//! the task; here the calling thread waits.

use std::sync::{Condvar, Mutex, PoisonError};

#[derive(Default)]
pub struct InferenceGate {
    turns: Mutex<Turns>,
    changed: Condvar,
}

#[derive(Default)]
struct Turns {
    /// The turn the next caller gets.
    next: u64,
    /// The turn that holds the gate.
    serving: u64,
}

/// Holds the gate; dropping it hands the gate to the next waiter.
pub struct GatePass<'a>(&'a InferenceGate);

impl InferenceGate {
    /// Waits until the caller holds the gate. Callers are admitted in
    /// arrival order.
    pub fn acquire(&self) -> GatePass<'_> {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = turns.next;
        turns.next += 1;
        while turns.serving != mine {
            turns = self.changed.wait(turns).unwrap_or_else(PoisonError::into_inner);
        }
        GatePass(self)
    }

    #[cfg(test)]
    pub(crate) fn waiting(&self) -> u64 {
        let turns = self.turns.lock().unwrap();
        (turns.next - turns.serving).saturating_sub(1)
    }
}

impl Drop for GatePass<'_> {
    fn drop(&mut self) {
        self.0.turns.lock().unwrap_or_else(PoisonError::into_inner).serving += 1;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn callers_are_admitted_one_at_a_time_in_arrival_order() {
        let gate = InferenceGate::default();
        let order = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            let first = gate.acquire();
            for n in 0..5 {
                let (gate, order) = (&gate, &order);
                scope.spawn(move || {
                    let _pass = gate.acquire();
                    order.lock().unwrap().push(n);
                });
                while gate.waiting() != n + 1 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            assert!(order.lock().unwrap().is_empty());
            drop(first);
        });
        assert_eq!(*order.lock().unwrap(), [0, 1, 2, 3, 4]);
    }
}
