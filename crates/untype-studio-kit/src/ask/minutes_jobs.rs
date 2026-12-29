//! Port of `Sources/UntypeStudioKit/Ask/MinutesJobs.swift` — 2026-11-26.
//!
//! Minutes being written, one job per recording (user request): a job
//! keeps running when the user opens another recording, and several
//! recordings can have their minutes written at the same time.
//!
//! A job owns everything it needs from the moment it starts — the token
//! stream of its own request and the file it writes — and never looks at
//! the open recording again, so jobs cannot mix. The text so far is kept
//! here, keyed by the recording's id, and the Minutes panel of whichever
//! recording is open shows its own job's text.
//!
//! Outcome:
//!   • finished — the minutes are written to the file, the job is removed;
//!   • stopped  — nothing is written, the job is removed;
//!   • failed   — nothing is written, the job stays with its error until
//!                it is dismissed or the minutes are started again.
//! The file is written only on success, so minutes that existed before
//! survive a stop or a failure.
//!
//! # How the Swift class is carried over
//!
//! In Swift, `MinutesJobs` and `MinutesJob` are `@MainActor @Observable`
//! classes, and each job is a `Task` on the main actor that reads its
//! `AsyncThrowingStream`. Here (project conventions: no runtime in the
//! kit, a token stream is a blocking iterator):
//!
//! * [`MinutesJobs`] is a plain struct owned by one thread, the "main"
//!   one (the app keeps it in a GPUI `Entity`). All of its state changes
//!   on that thread only.
//! * Each started job reads its iterator on its own worker thread and
//!   queues what it gets — a token, the end, a failure — in one channel
//!   shared by all jobs. After queueing each event the worker calls the
//!   registry's `notify` callback (from the worker thread), so the owner
//!   can arrange for [`MinutesJobs::pump`] to be called on the main
//!   thread.
//! * [`MinutesJobs::pump`] applies the queued events in the order they
//!   were queued. Applying an event is exactly one step of the Swift
//!   task's body, on the main thread, as in Swift:
//!     - a token: `job.text += token`;
//!     - the end: unless the job was stopped, the minutes file is written
//!       (`StudioNotes::write_minutes`, with `now()`); a failure of that
//!       write is the job's error; then `is_running = false`, the job
//!       leaves the registry when it has no error, and `on_finished` is
//!       called;
//!     - a failure: the job's error (`"Minutes failed: …"`) unless it was
//!       stopped; then as for the end.
//!
//! Order. The events of one job are applied in the order its stream gave
//! them, always. Events of different jobs are applied in the order they
//! reached the queue; in Swift that order is the order in which the main
//! actor resumed the jobs' tasks. A job's state therefore goes through
//! the same sequence as in Swift (text growing token by token, then
//! `is_running` false, then removal, then `on_finished`), and nothing
//! changes between two calls of `pump`.
//!
//! Stopping. `stop` raises the job's [`CancelFlag`] — the same flag the
//! stream was made with (`StudioAsk::minutes(…, &cancel)`), one flag per
//! job. A stream of `ntakker-asking` then ends without an error after
//! what it had already received, as an `AsyncThrowingStream` does for a
//! cancelled task; those last tokens still reach `text`, as in Swift. The
//! flag is read again when the end is applied (`Task.checkCancellation()`,
//! `Task.isCancelled`), so a job stopped after its stream ended but before
//! `pump` applied the end writes nothing, as in Swift.
//!
//! `jobs` is a dictionary in Swift, whose order is unspecified; here the
//! jobs are kept in the order they were started.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use apple_av::files;
use jiff::Timestamp;
use ntakker_asking::AskTokenStream;
use ntakker_core::CancelFlag;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};

use crate::ask::studio_ask::StudioNotes;
use crate::audio::echo_cleaner::CancellationError;

/// What a worker queues for [`MinutesJobs::pump`].
enum Event {
    /// The stream gave a token.
    Token(String),
    /// The stream ended.
    Finished,
    /// The stream ended with an error.
    Failed(AnyError),
}

pub struct MinutesJob {
    id: String,
    recording_id: String,
    recording_name: String,
    folder: PathBuf,
    minutes_url: PathBuf,
    text: String,
    is_running: bool,
    error: Option<String>,
    // What the Swift task's closure captures.
    serial: u64,
    cancel: CancelFlag,
    provider: String,
    model: String,
    describe: Box<dyn Fn(&AnyError) -> String>,
    now: Box<dyn Fn() -> Timestamp>,
}

impl MinutesJob {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The recording the minutes are of (several jobs can share it: one
    /// per `MinutesScope`).
    pub fn recording_id(&self) -> &str {
        &self.recording_id
    }

    pub fn recording_name(&self) -> &str {
        &self.recording_name
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn minutes_url(&self) -> &Path {
        &self.minutes_url
    }

    /// The minutes received so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_running(&self) -> bool {
        self.is_running
    }

    /// Why the job failed (the job is then no longer running).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl std::fmt::Debug for MinutesJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MinutesJob")
            .field("id", &self.id)
            .field("recording_id", &self.recording_id)
            .field("recording_name", &self.recording_name)
            .field("minutes_url", &self.minutes_url)
            .field("text", &self.text)
            .field("is_running", &self.is_running)
            .field("error", &self.error)
            .finish()
    }
}

/// The arguments of [`MinutesJobs::start`].
pub struct MinutesJobStart {
    pub id: String,
    /// Swift's default: the job's `id`.
    pub recording_id: Option<String>,
    pub recording_name: String,
    pub minutes_url: PathBuf,
    /// The token stream of the job's own request.
    pub tokens: AskTokenStream,
    /// The flag `tokens` was made with; `stop` raises it. One per job.
    pub cancel: CancelFlag,
    pub provider: String,
    pub model: String,
    /// Swift's default: `{ $0.localizedDescription }`.
    pub describe: Box<dyn Fn(&AnyError) -> String>,
    /// Swift's default: `{ Date() }`.
    pub now: Box<dyn Fn() -> Timestamp>,
}

impl MinutesJobStart {
    /// The Swift call with its defaults: `recordingID` the id, `describe`
    /// the error's `localizedDescription`, `now` the current time.
    pub fn new(
        id: impl Into<String>,
        recording_name: impl Into<String>,
        minutes_url: impl Into<PathBuf>,
        tokens: AskTokenStream,
        cancel: CancelFlag,
        provider: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        MinutesJobStart {
            id: id.into(),
            recording_id: None,
            recording_name: recording_name.into(),
            minutes_url: minutes_url.into(),
            tokens,
            cancel,
            provider: provider.into(),
            model: model.into(),
            describe: Box::new(|error| error.to_string()),
            now: Box::new(nfdate::now),
        }
    }

    pub fn recording_id(mut self, recording_id: impl Into<String>) -> Self {
        self.recording_id = Some(recording_id.into());
        self
    }

    pub fn describe(mut self, describe: impl Fn(&AnyError) -> String + 'static) -> Self {
        self.describe = Box::new(describe);
        self
    }

    pub fn now(mut self, now: impl Fn() -> Timestamp + 'static) -> Self {
        self.now = Box::new(now);
        self
    }
}

/// A job that ended in a call of [`MinutesJobs::pump`] (what `on_finished`
/// was called with).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedMinutesJob {
    pub id: String,
    pub recording_id: String,
    pub recording_name: String,
    pub minutes_url: PathBuf,
    /// True when it wrote the minutes file.
    pub saved: bool,
    /// The job's error, when it failed (the job is then still registered).
    pub error: Option<String>,
}

pub struct MinutesJobs {
    /// The running jobs and the failed ones, in the order they started.
    jobs: Vec<MinutesJob>,
    /// A job ended. `saved` is true when it wrote the minutes file.
    /// Called from `pump` / `wait`, on the thread that owns the registry.
    pub on_finished: Option<Box<dyn FnMut(&MinutesJob, bool)>>,
    sender: Sender<(u64, Event)>,
    receiver: Receiver<(u64, Event)>,
    notify: Arc<dyn Fn() + Send + Sync>,
    next_serial: u64,
}

impl Default for MinutesJobs {
    fn default() -> Self {
        Self::new()
    }
}

impl MinutesJobs {
    /// A registry nobody is told about: its owner calls `pump` on its own
    /// schedule, or `wait`.
    pub fn new() -> Self {
        Self::with_notify(Arc::new(|| {}))
    }

    /// `notify` is called from a job's worker thread each time an event
    /// has been queued; the owner answers by calling [`pump`](Self::pump)
    /// on the thread that owns the registry (soon, not from `notify`).
    pub fn with_notify(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (sender, receiver) = channel();
        MinutesJobs { jobs: Vec::new(), on_finished: None, sender, receiver, notify, next_serial: 0 }
    }

    /// Jobs: the running ones and the failed ones.
    pub fn jobs(&self) -> &[MinutesJob] {
        &self.jobs
    }

    /// `job(for:)`.
    pub fn job(&self, id: &str) -> Option<&MinutesJob> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.job(id).is_some_and(|j| j.is_running)
    }

    pub fn running(&self) -> Vec<&MinutesJob> {
        self.jobs.iter().filter(|j| j.is_running).collect()
    }

    /// Every job (running or failed) of one recording.
    pub fn jobs_of_recording(&self, recording_id: &str) -> Vec<&MinutesJob> {
        self.jobs.iter().filter(|j| j.recording_id == recording_id).collect()
    }

    /// `isRunning(recording:)`.
    pub fn is_recording_running(&self, recording_id: &str) -> bool {
        self.jobs_of_recording(recording_id).iter().any(|j| j.is_running)
    }

    /// The running job that writes into `folder`, when there is one
    /// (its recording must not be renamed or trashed meanwhile).
    ///
    /// Swift compares the two `standardizedFileURL`s as URLs; here the two
    /// standardized paths are compared (as in `RecordingFileOps`).
    pub fn running_job_in_folder(&self, folder: &Path) -> Option<&MinutesJob> {
        let f = files::standardized_file_url(folder);
        self.jobs.iter().find(|j| j.is_running && files::standardized_file_url(&j.folder) == f)
    }

    /// Start writing the minutes of recording `id` from `tokens`.
    /// Returns false, and starts nothing, when its minutes are already
    /// being written (the stream given is dropped, which ends its request).
    pub fn start(&mut self, start: MinutesJobStart) -> bool {
        if self.is_running(&start.id) {
            return false;
        }
        let serial = self.next_serial;
        self.next_serial += 1;
        let job = MinutesJob {
            recording_id: start.recording_id.unwrap_or_else(|| start.id.clone()),
            id: start.id,
            recording_name: start.recording_name,
            folder: nf::deleting_last_path_component(&start.minutes_url),
            minutes_url: start.minutes_url,
            text: String::new(),
            is_running: true,
            error: None,
            serial,
            cancel: start.cancel,
            provider: start.provider,
            model: start.model,
            describe: start.describe,
            now: start.now,
        };
        // `jobs[id] = job`: a failed job of this id is replaced.
        self.jobs.retain(|j| j.id != job.id);
        self.jobs.push(job);

        let sender = self.sender.clone();
        let notify = Arc::clone(&self.notify);
        let tokens = start.tokens;
        let spawned = std::thread::Builder::new().name("minutes-job".to_string()).spawn(move || {
            // `for try await token in tokens`.
            let mut tokens = tokens;
            loop {
                let (event, last) = match tokens.next() {
                    Some(Ok(token)) => (Event::Token(token), false),
                    Some(Err(error)) => (Event::Failed(error), true),
                    None => (Event::Finished, true),
                };
                // The registry is gone: nobody is left to tell.
                if sender.send((serial, event)).is_err() {
                    break;
                }
                notify();
                if last {
                    break;
                }
            }
        });
        if let Err(error) = spawned {
            // No thread could be started: the job fails as its stream would.
            let _ = self.sender.send((serial, Event::Failed(Box::new(error))));
            (self.notify)();
        }
        true
    }

    /// Stop the running job of `id`; nothing is written.
    pub fn stop(&mut self, id: &str) {
        if let Some(job) = self.job(id) {
            job.cancel.cancel();
        }
    }

    /// Forget the failed job of `id`.
    pub fn dismiss_error(&mut self, id: &str) {
        if self.job(id).is_some_and(|j| !j.is_running) {
            self.jobs.retain(|j| j.id != id);
        }
    }

    /// Apply the events queued so far, in order (see the module's note).
    /// Returns the jobs that ended, in the order they ended; `on_finished`
    /// has been called for each. Empty when nothing ended — state may
    /// still have changed (texts grew) if any event was waiting.
    pub fn pump(&mut self) -> Vec<EndedMinutesJob> {
        let mut ended = Vec::new();
        while let Ok((serial, event)) = self.receiver.try_recv() {
            ended.extend(self.apply(serial, event));
        }
        ended
    }

    /// Wait for the job of `id` to end (tests): blocks, applying events as
    /// they arrive, until that job is no longer running. Returns the jobs
    /// that ended meanwhile.
    pub fn wait(&mut self, id: &str) -> Vec<EndedMinutesJob> {
        let mut ended = Vec::new();
        let Some(serial) = self.job(id).filter(|j| j.is_running).map(|j| j.serial) else {
            return ended;
        };
        while self.jobs.iter().any(|j| j.serial == serial && j.is_running) {
            // The registry holds a sender, so this only fails if the
            // channel is broken; a running job always sends its end.
            let Ok((serial, event)) = self.receiver.recv() else { break };
            ended.extend(self.apply(serial, event));
        }
        ended
    }

    /// One step of a job's Swift task (lines 100–115).
    fn apply(&mut self, serial: u64, event: Event) -> Option<EndedMinutesJob> {
        let index = self.jobs.iter().position(|j| j.serial == serial && j.is_running)?;
        let outcome: Result<(), AnyError> = match event {
            Event::Token(token) => {
                self.jobs[index].text.push_str(&token);
                return None;
            }
            Event::Finished => Ok(()),
            Event::Failed(error) => Err(error),
        };
        let job = &mut self.jobs[index];
        let mut saved = false;
        let outcome = outcome.and_then(|()| {
            // `try Task.checkCancellation()`
            if job.cancel.is_cancelled() {
                return Err(CancellationError.into());
            }
            StudioNotes::write_minutes(&job.text, &job.provider, &job.model, (job.now)(), &job.minutes_url)?;
            saved = true;
            Ok(())
        });
        if let Err(error) = outcome {
            // A stopped request ends with its own error; either way
            // the user asked for it.
            if !job.cancel.is_cancelled() {
                job.error = Some(format!("Minutes failed: {}", (job.describe)(&error)));
            }
        }
        job.is_running = false;
        let summary = EndedMinutesJob {
            id: job.id.clone(),
            recording_id: job.recording_id.clone(),
            recording_name: job.recording_name.clone(),
            minutes_url: job.minutes_url.clone(),
            saved,
            error: job.error.clone(),
        };
        // Only this job's own entry: a newer job may have replaced it.
        let removed = if self.jobs[index].error.is_none() { Some(self.jobs.remove(index)) } else { None };
        if let Some(mut on_finished) = self.on_finished.take() {
            match &removed {
                Some(job) => on_finished(job, saved),
                None => on_finished(&self.jobs[index], saved),
            }
            self.on_finished = Some(on_finished);
        }
        Some(summary)
    }
}
