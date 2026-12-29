//! Port of `Tests/UntypeStudioTests/MinutesJobsTests.swift`, and of the
//! tests `promptNote` and `jobsPerScope` of `MinutesScopeTests.swift` (the
//! rest of that file is in `minutes_scope_tests.rs`).
//!
//! Minutes written by per-recording jobs that outlive the open recording
//! and run side by side (2026-11-26).
//!
//! How the Swift tests are carried over: a Swift test feeds a job through
//! the continuation of its `AsyncThrowingStream`; here the feed is a
//! channel read by the producing task of a stream of `ntakker-asking`
//! (`stream_from_task`), so the job reads the same kind of stream the app
//! gives it. `await settle()` (20 yields of the main actor, which lets the
//! jobs' tasks take what was fed) is `settle`: `pump` until the registry
//! shows what the test expects next, or five seconds have passed.
//! `await done.value` is `MinutesJobs::wait`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use ntakker_asking::AskTokenStream;
use ntakker_asking::async_throwing_stream::stream_from_task;
use ntakker_core::foundation::{self as nf};
use ntakker_core::{AnyError, CancelFlag};

use super::t0;
use crate::ask::minutes_jobs::{MinutesJobStart, MinutesJobs};
use crate::ask::minutes_scope::MinutesScope;
use crate::ask::studio_ask::StudioAsk;
use crate::test_support::StudioFixtures;

/// What a test does with a continuation.
enum Fed {
    Token(String),
    Finish,
    Fail(AnyError),
}

/// `AsyncThrowingStream<String, Error>.Continuation`.
struct Feed(Sender<Fed>);

impl Feed {
    fn yield_token(&self, token: &str) {
        self.0.send(Fed::Token(token.to_string())).expect("the stream's task is there");
    }

    fn finish(&self) {
        self.0.send(Fed::Finish).expect("the stream's task is there");
    }

    fn finish_throwing(&self, error: AnyError) {
        self.0.send(Fed::Fail(error)).expect("the stream's task is there");
    }
}

fn stream(cancel: &CancelFlag) -> (AskTokenStream, Feed) {
    let (sender, receiver) = channel::<Fed>();
    let tokens = stream_from_task(cancel, move |task| {
        loop {
            match receiver.recv() {
                Ok(Fed::Token(token)) => task.yield_value(token),
                Ok(Fed::Fail(error)) => return Err(error),
                // A feed that is dropped ends its stream (no Swift test does that).
                Ok(Fed::Finish) | Err(_) => return Ok(()),
            }
        }
    });
    (tokens, Feed(sender))
}

fn start(jobs: &mut MinutesJobs, id: &str, dir: &Path) -> (Feed, PathBuf) {
    let cancel = CancelFlag::new();
    let (tokens, feed) = stream(&cancel);
    let url = dir.join(format!("{id}.minutes.md"));
    assert!(jobs.start(MinutesJobStart::new(id, id, &url, tokens, cancel, "p", "m")));
    assert!(jobs.job(id).is_some());
    (feed, url)
}

/// `await settle()`.
fn settle(jobs: &mut MinutesJobs, until: impl Fn(&MinutesJobs) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        jobs.pump();
        if until(jobs) || Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn body(url: &Path) -> Option<String> {
    let text = nf::string_with_contents_of_file(url).ok()?;
    text.split("\n\n---\n").next().map(str::to_string)
}

fn text_of(jobs: &MinutesJobs, id: &str) -> Option<String> {
    jobs.job(id).map(|j| j.text().to_string())
}

/// two jobs fed in turns each write only their own minutes
#[test]
fn parallel_jobs_do_not_mix() {
    let dir = StudioFixtures::temp_dir("minutes-parallel");
    let mut jobs = MinutesJobs::new();
    let finished = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = std::rc::Rc::clone(&finished);
    jobs.on_finished = Some(Box::new(move |job, saved| {
        if saved {
            log.borrow_mut().push(job.id().to_string());
        }
    }));
    let (a, a_url) = start(&mut jobs, "a", &dir);
    let (b, b_url) = start(&mut jobs, "b", &dir);
    for i in 1..=5 {
        a.yield_token(&format!("A{i} "));
        b.yield_token(&format!("B{i} "));
    }
    settle(&mut jobs, |jobs| {
        text_of(jobs, "a").is_some_and(|t| t.ends_with("A5 ")) && text_of(jobs, "b").is_some_and(|t| t.ends_with("B5 "))
    });
    assert_eq!(text_of(&jobs, "a").as_deref(), Some("A1 A2 A3 A4 A5 "));
    assert_eq!(text_of(&jobs, "b").as_deref(), Some("B1 B2 B3 B4 B5 "));
    assert_eq!(jobs.running().len(), 2);
    b.finish();
    jobs.wait("b");
    assert!(jobs.is_running("a"));
    a.yield_token("A6");
    a.finish();
    jobs.wait("a");
    assert_eq!(body(&a_url).as_deref(), Some("A1 A2 A3 A4 A5 A6"));
    assert_eq!(body(&b_url).as_deref(), Some("B1 B2 B3 B4 B5"));
    assert!(jobs.jobs().is_empty());
    assert_eq!(*finished.borrow(), ["b", "a"]);
}

/// a second start for the same recording is refused while the first runs
#[test]
fn one_job_per_recording() {
    let dir = StudioFixtures::temp_dir("minutes-second");
    let mut jobs = MinutesJobs::new();
    let (a, url) = start(&mut jobs, "a", &dir);
    let cancel = CancelFlag::new();
    let (other, _other_feed) = stream(&cancel);
    assert!(!jobs.start(MinutesJobStart::new("a", "a", &url, other, cancel, "p", "m")));
    a.yield_token("first");
    a.finish();
    jobs.wait("a");
    assert_eq!(body(&url).as_deref(), Some("first"));
}

/// stopping one job writes nothing for it and lets the other finish
#[test]
fn stop_one() {
    let dir = StudioFixtures::temp_dir("minutes-stop");
    let mut jobs = MinutesJobs::new();
    let (a, a_url) = start(&mut jobs, "a", &dir);
    let (b, b_url) = start(&mut jobs, "b", &dir);
    nf::write_string_atomically("old minutes", &a_url).unwrap();
    a.yield_token("half");
    b.yield_token("whole");
    settle(&mut jobs, |jobs| {
        text_of(jobs, "a").as_deref() == Some("half") && text_of(jobs, "b").as_deref() == Some("whole")
    });
    jobs.stop("a");
    jobs.wait("a");
    assert!(jobs.job("a").is_none());
    assert_eq!(nf::string_with_contents_of_file(&a_url).unwrap(), "old minutes");
    b.finish();
    jobs.wait("b");
    assert_eq!(body(&b_url).as_deref(), Some("whole"));
}

/// a failure keeps the earlier minutes and the job's error
#[test]
fn failure_keeps_old_file() {
    #[derive(Debug)]
    struct Boom;
    impl std::fmt::Display for Boom {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "The operation couldn’t be completed. (Boom error 1.)")
        }
    }
    impl std::error::Error for Boom {}

    let dir = StudioFixtures::temp_dir("minutes-fail");
    let mut jobs = MinutesJobs::new();
    let (a, url) = start(&mut jobs, "a", &dir);
    nf::write_string_atomically("old minutes", &url).unwrap();
    a.yield_token("partial");
    a.finish_throwing(Box::new(Boom));
    jobs.wait("a");
    assert_eq!(nf::string_with_contents_of_file(&url).unwrap(), "old minutes");
    assert!(jobs.job("a").and_then(|j| j.error()).is_some_and(|e| e.starts_with("Minutes failed")));
    assert!(!jobs.is_running("a"));
    assert!(jobs.running_job_in_folder(&dir).is_none());
    jobs.dismiss_error("a");
    assert!(jobs.job("a").is_none());
}

/// the folder of a running job is reported busy
#[test]
fn busy_folder() {
    let dir = StudioFixtures::temp_dir("minutes-busy");
    let mut jobs = MinutesJobs::new();
    let (a, _) = start(&mut jobs, "a", &dir);
    assert_eq!(jobs.running_job_in_folder(&dir).map(|j| j.id()), Some("a"));
    assert!(jobs.running_job_in_folder(&nf::deleting_last_path_component(&dir)).is_none());
    a.finish();
    jobs.wait("a");
    assert!(jobs.running_job_in_folder(&dir).is_none());
}

// MARK: - MinutesScopeTests

/// the request says which side the transcript is
#[test]
fn prompt_note() {
    let text = |scope: MinutesScope| {
        StudioAsk::minutes_user_text("[00:05] Microphone: coffee?", "m", t0(), 60.0, None, scope)
    };
    assert!(text(MinutesScope::Microphone).contains("only what the microphone recorded"));
    assert!(text(MinutesScope::System).contains("only the system audio"));
    assert!(
        !text(MinutesScope::Whole).contains("only what the microphone")
            && !text(MinutesScope::Whole).contains("only the system audio")
    );
    assert!(text(MinutesScope::Microphone).contains("Write the minutes of this meeting with these sections"));
}

/// jobs of one recording's scopes are told apart and found by recording
#[test]
fn jobs_per_scope() {
    let dir = StudioFixtures::temp_dir("minutes-scope-jobs");
    let mut jobs = MinutesJobs::new();
    let mut feeds: Vec<(MinutesScope, Feed)> = Vec::new();
    for scope in [MinutesScope::Microphone, MinutesScope::System] {
        let cancel = CancelFlag::new();
        let (s, feed) = stream(&cancel);
        feeds.push((scope, feed));
        assert!(jobs.start(
            MinutesJobStart::new(
                scope.job_id("rec"),
                "rec",
                dir.join(format!("rec.{}", scope.file_suffix())),
                s,
                cancel,
                "p",
                "m"
            )
            .recording_id("rec")
        ));
    }
    assert_eq!(jobs.jobs_of_recording("rec").len(), 2);
    assert!(jobs.is_recording_running("rec"));
    assert!(!jobs.is_running("rec"));
    let feed = |scope: MinutesScope| &feeds.iter().find(|(s, _)| *s == scope).expect("a feed per scope").1;
    feed(MinutesScope::Microphone).yield_token("room talk");
    feed(MinutesScope::System).yield_token("call talk");
    feed(MinutesScope::Microphone).finish();
    feed(MinutesScope::System).finish();
    // `while jobs.isRunning(recording: "rec") { await Task.yield() }`
    jobs.wait(&MinutesScope::Microphone.job_id("rec"));
    jobs.wait(&MinutesScope::System.job_id("rec"));
    assert!(!jobs.is_recording_running("rec"));
    assert_eq!(body(&dir.join("rec.mic.minutes.md")).as_deref(), Some("room talk"));
    assert_eq!(body(&dir.join("rec.system.minutes.md")).as_deref(), Some("call talk"));
}
