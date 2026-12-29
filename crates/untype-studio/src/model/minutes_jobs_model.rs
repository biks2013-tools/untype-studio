//! The library's `MinutesJobs` (LibraryStore.swift:104–106) as a GPUI
//! entity: the kit's registry (`untype_studio_kit::ask::minutes_jobs`),
//! with its `notify` turned into a main-thread `pump()`.
//!
//! Swift's `minutesJobs.onFinished = { job, saved in … }` is the event
//! [`MinutesJobEnded`], emitted for each job that ended in a `pump`, in
//! the order they ended; observers are told of every change (Swift's
//! `@Observable`).

use std::sync::Arc;

use gpui::{Context, EventEmitter, Task};
use untype_studio_kit::ask::minutes_jobs::{EndedMinutesJob, MinutesJob, MinutesJobStart, MinutesJobs};

use crate::model::main_signal::MainSignal;

/// A job ended (`onFinished`); `0.saved` is true when it wrote the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinutesJobEnded(pub EndedMinutesJob);

pub struct MinutesJobsModel {
    jobs: MinutesJobs,
    signal: Arc<MainSignal>,
    _listener: Option<Task<()>>,
}

impl EventEmitter<MinutesJobEnded> for MinutesJobsModel {}

impl MinutesJobsModel {
    /// `MinutesJobs()`. With `listens`, a job's worker wakes the main
    /// thread to `pump`; without (tests), the owner calls `pump`.
    pub fn new(listens: bool, cx: &mut Context<Self>) -> Self {
        let signal = MainSignal::new();
        let jobs = {
            let signal = signal.clone();
            MinutesJobs::with_notify(Arc::new(move || signal.raise()))
        };
        let listener = listens.then(|| {
            let signal = signal.clone();
            cx.spawn(async move |this, cx| {
                while signal.raised().await {
                    if this.update(cx, |this, cx| this.pump(cx)).is_err() {
                        break;
                    }
                }
            })
        });
        MinutesJobsModel { jobs, signal, _listener: listener }
    }

    /// The registry (read it: `job(id)`, `running()`, `jobs_of_recording(id)`, …).
    pub fn jobs(&self) -> &MinutesJobs {
        &self.jobs
    }

    /// `minutesJobs.running`.
    pub fn running(&self) -> Vec<&MinutesJob> {
        self.jobs.running()
    }

    /// `start(id:recordingID:recordingName:minutesURL:tokens:provider:model:describe:)`.
    pub fn start(&mut self, start: MinutesJobStart, cx: &mut Context<Self>) -> bool {
        let started = self.jobs.start(start);
        cx.notify();
        started
    }

    pub fn stop(&mut self, id: &str, cx: &mut Context<Self>) {
        self.jobs.stop(id);
        cx.notify();
    }

    pub fn dismiss_error(&mut self, id: &str, cx: &mut Context<Self>) {
        self.jobs.dismiss_error(id);
        cx.notify();
    }

    /// Apply what the jobs' workers queued (tokens, ends, failures), in
    /// order. Returns the jobs that ended.
    pub fn pump(&mut self, cx: &mut Context<Self>) -> Vec<EndedMinutesJob> {
        let ended = self.jobs.pump();
        for job in &ended {
            cx.emit(MinutesJobEnded(job.clone()));
        }
        cx.notify();
        ended
    }

    /// Block until job `id` has ended, applying what the workers send
    /// meanwhile (tests without a listener; the app is woken instead).
    #[doc(hidden)]
    pub fn wait(&mut self, id: &str, cx: &mut Context<Self>) -> Vec<EndedMinutesJob> {
        let ended = self.jobs.wait(id);
        for job in &ended {
            cx.emit(MinutesJobEnded(job.clone()));
        }
        cx.notify();
        ended
    }
}

impl Drop for MinutesJobsModel {
    fn drop(&mut self) {
        self.signal.close();
    }
}
