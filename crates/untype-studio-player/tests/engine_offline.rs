//! `PlayerController` on an engine in manual (offline) rendering mode: the
//! whole player — reader, player node, time-pitch, mixer — with no audio
//! device and no sound. The test stands where the output device stands
//! (it pulls the audio with `render_offline`) and where the app's main
//! thread stands (it calls `pump` and, every 1024 rendered frames,
//! `tick`).
//!
//! The Swift `PlayerController` cannot be run this way (its engine is
//! private and always on the output device), so what is checked here is
//! the behaviour its code describes, not a recording of it.

mod common;

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_int};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use apple_av::{AudioFormat, ManualRenderingStatus, PcmBuffer};
use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::cutting::channel_silence::ChannelSilence;
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::library::recording::{AudioTrack, AudioTrackRole};
use untype_studio_player::{BlockReader, PlayerController};

use common::{microphone_sample, system_sample, write_wav_i16};

const RATE: u32 = 16_000;
/// Frames rendered between two ticks (64 ms at 16 kHz; the app ticks every 50 ms).
const STEP: u32 = 1_024;

/// The tests wait on other threads with deadlines; one at a time keeps
/// those waits honest on a busy machine.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner())
}

/// A 500 Hz tone whose amplitude is `amplitude(second)`.
fn tone(path: &Path, seconds: usize, channels: u16, amplitude: impl Fn(usize) -> f64) {
    write_wav_i16(path, RATE, channels, seconds * RATE as usize, |i, _| {
        let a = amplitude(i / RATE as usize);
        ((i as f64 * 500.0 * std::f64::consts::TAU / f64::from(RATE)).sin() * a * 32_767.0) as i16
    });
}

struct Rig {
    controller: PlayerController,
    out: PcmBuffer,
    /// Everything rendered, channel 0.
    rendered: Vec<f32>,
    notified: Arc<AtomicUsize>,
    length: i64,
}

impl Rig {
    fn new() -> Rig {
        let notified = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&notified);
        let format = AudioFormat::standard(f64::from(RATE), 1).unwrap();
        let mut controller = PlayerController::new_offline(
            Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
            &format,
            4_096,
            // Not the user's settings file: the tests' settings are fixed.
            EchoFilterSettings::STANDARD,
        )
        .unwrap();
        // Not the user's settings file: the tests' settings are fixed.
        controller.set_echo_settings(EchoFilterSettings::STANDARD);
        let out = PcmBuffer::new(&format, 4_096).unwrap();
        Rig { controller, out, rendered: Vec::new(), notified, length: 0 }
    }

    fn loaded(tracks: &[AudioTrack]) -> Rig {
        let mut rig = Rig::new();
        rig.load(tracks);
        rig
    }

    fn load(&mut self, tracks: &[AudioTrack]) {
        self.controller.load(tracks);
        assert_eq!(self.controller.load_error(), None);
        self.length = self.controller.reader().unwrap().length();
    }

    /// Render `STEP` frames, then do what the main thread does.
    fn step(&mut self) {
        let status = self.controller.render_offline(STEP, &mut self.out).unwrap();
        assert_eq!(status, ManualRenderingStatus::Success);
        self.rendered.extend_from_slice(self.out.float_channel(0).unwrap());
        self.controller.pump();
        self.controller.tick();
        self.wait_fed();
    }

    /// Wait until the reader has caught up with what was just consumed:
    /// offline rendering runs as fast as it is asked to, a device does not.
    fn wait_fed(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.controller.pump();
            if !self.controller.is_playing() {
                return;
            }
            let scheduled = self.controller.scheduled_until_frame();
            let played = (self.controller.current_time() * f64::from(RATE)) as i64;
            if played >= self.length {
                // Everything has been pulled: the last block's completion
                // handler is on its way (a device would be playing the
                // tail meanwhile). Give it a moment before rendering on.
                let patience = Instant::now() + Duration::from_millis(250);
                while self.controller.is_playing() && Instant::now() < patience {
                    std::thread::sleep(Duration::from_millis(1));
                    self.controller.pump();
                }
                return;
            }
            if scheduled >= self.length || scheduled - played >= 2 * i64::from(BlockReader::BLOCK_FRAMES) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the reader did not keep up ({scheduled} scheduled, {played} played)"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            self.step();
        }
    }

    /// Step until `done`; fails after `limit` steps.
    fn run_until(&mut self, limit: usize, done: impl Fn(&PlayerController) -> bool) {
        for _ in 0..limit {
            if done(&self.controller) {
                return;
            }
            self.step();
        }
        panic!("not reached after {limit} steps (time {})", self.controller.current_time());
    }

    /// Step until playback has stopped (the end was reached).
    fn run_to_end(&mut self) {
        self.run_until(2_000, |c| !c.is_playing());
    }

    fn peak(&self, from: usize, to: usize) -> f32 {
        self.rendered[from.min(self.rendered.len())..to.min(self.rendered.len())].iter().fold(0f32, |m, v| m.max(v.abs()))
    }

    fn count_above(&self, level: f32) -> usize {
        self.rendered.iter().filter(|v| v.abs() > level).count()
    }
}

fn mixed(dir: &Path, seconds: usize, amplitude: impl Fn(usize) -> f64) -> Vec<AudioTrack> {
    let path = dir.join("rec.wav");
    tone(&path, seconds, 1, amplitude);
    vec![AudioTrack::new(path, AudioTrackRole::Mixed)]
}

/// Mic = its own noise + the system side 120 ms later.
fn split(dir: &Path, frames: usize) -> Vec<AudioTrack> {
    let (mic, sys) = (dir.join("rec.mic.wav"), dir.join("rec.system.wav"));
    write_wav_i16(&mic, RATE, 1, frames, |i, _| microphone_sample(i, 1_920));
    write_wav_i16(&sys, RATE, 1, frames, |i, _| system_sample(i));
    vec![AudioTrack::new(mic, AudioTrackRole::Microphone), AudioTrack::new(sys, AudioTrackRole::System)]
}

fn temp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("untype-studio-player-engine-").tempdir().unwrap()
}

unsafe extern "C" {
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
}

/// How many file descriptors of this process are open on `path`.
fn descriptors_open_on(path: &Path) -> usize {
    const F_GETPATH: c_int = 50;
    let want = std::fs::canonicalize(path).unwrap();
    (0..4_096)
        .filter(|fd| {
            let mut buffer = [0 as c_char; 1_024];
            // SAFETY: F_GETPATH writes at most MAXPATHLEN (1024) bytes,
            // NUL-terminated, into the buffer; a descriptor that is not
            // open gives -1.
            if unsafe { fcntl(*fd, F_GETPATH, buffer.as_mut_ptr()) } == -1 {
                return false;
            }
            // SAFETY: the buffer holds a NUL-terminated string written above.
            let open = PathBuf::from(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned());
            std::fs::canonicalize(&open).map(|p| p == want).unwrap_or(false)
        })
        .count()
}

#[test]
fn a_new_controller_has_swifts_initial_values() {
    let _guard = serial();
    let rig = Rig::new();
    let c = &rig.controller;
    assert_eq!(c.duration(), 0.0);
    assert_eq!(c.current_time(), 0.0);
    assert!(!c.is_playing());
    assert_eq!(c.load_error(), None);
    assert!(!c.can_filter_echo());
    assert!(!c.echo_filter());
    assert_eq!(c.echo_delay_override(), None);
    assert_eq!(c.echo_delay(), None);
    assert_eq!(c.effective_echo_delay(), None);
    assert_eq!(c.rate(), 1.0);
    assert!(c.skip_ranges().is_empty());
    assert!(c.muted_roles().is_empty());
    assert!(c.silence().is_empty());
    assert!(!c.timer_is_scheduled());
    assert_eq!(PlayerController::AVAILABLE_RATES, [0.75, 1.0, 1.25, 1.5, 1.75, 2.0]);
    assert_eq!(PlayerController::TICK_INTERVAL, Duration::from_millis(50));
    assert_eq!(BlockReader::BLOCK_FRAMES, 8_192);
    assert_eq!(BlockReader::TARGET_QUEUED, 4);
}

#[test]
fn nothing_plays_before_load() {
    let _guard = serial();
    let mut rig = Rig::new();
    rig.controller.play();
    assert!(!rig.controller.is_playing());
    rig.controller.toggle_play();
    assert!(!rig.controller.is_playing());
    // seek(to:) clamps to 0…duration, and duration is 0.
    rig.controller.seek(12.0);
    assert_eq!(rig.controller.current_time(), 0.0);
    assert!(!rig.controller.tick());
    assert!(!rig.controller.pump());
}

#[test]
fn play_to_the_end_reaches_the_end_once() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::loaded(&mixed(dir.path(), 3, |_| 0.5));
    assert_eq!(rig.controller.duration(), 3.0);
    assert!(!rig.controller.can_filter_echo());
    assert!(rig.controller.timer_is_scheduled());

    rig.controller.play();
    assert!(rig.controller.is_playing());
    let mut last = 0.0;
    for _ in 0..2_000 {
        if !rig.controller.is_playing() {
            break;
        }
        rig.step();
        // Time only moves forward and never passes the duration.
        assert!(rig.controller.current_time() >= last && rig.controller.current_time() <= 3.0);
        last = rig.controller.current_time();
    }
    assert!(!rig.controller.is_playing());
    assert_eq!(rig.controller.current_time(), rig.controller.duration());
    // About three seconds were rendered until the end was reported, and
    // about three seconds of tone came out.
    let frames = rig.rendered.len() as f64;
    assert!((2.7..=3.4).contains(&(frames / f64::from(RATE))), "{frames} frames rendered");

    // Nothing more arrives: the end was queued exactly once.
    rig.steps(20);
    let audible = rig.count_above(0.005) as f64 / f64::from(RATE);
    assert!((2.6..=3.05).contains(&audible), "{audible} s audible");
    std::thread::sleep(Duration::from_millis(100));
    assert!(!rig.controller.pump());
    assert_eq!(rig.notified.load(Ordering::SeqCst), 1);
    assert!(!rig.controller.is_playing());
    assert_eq!(rig.controller.current_time(), 3.0);
    assert!(!rig.controller.reader().unwrap().is_running());
}

#[test]
fn play_at_the_end_starts_again_from_the_beginning() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::loaded(&mixed(dir.path(), 2, |_| 0.5));
    rig.controller.play();
    rig.run_to_end();
    assert_eq!(rig.controller.current_time(), 2.0);
    rig.controller.play();
    assert!(rig.controller.is_playing());
    assert_eq!(rig.controller.current_time(), 0.0);
    rig.steps(4);
    assert!(rig.controller.current_time() > 0.0 && rig.controller.current_time() < 0.8);
    rig.run_to_end();
    assert_eq!(rig.controller.current_time(), 2.0);
    assert_eq!(rig.notified.load(Ordering::SeqCst), 2);
}

#[test]
fn seek_while_playing() {
    let _guard = serial();
    let dir = temp();
    // Second k of the file has amplitude 0.1 · (k + 1).
    let mut rig = Rig::loaded(&mixed(dir.path(), 6, |k| 0.1 * (k + 1) as f64));
    rig.controller.play();
    rig.run_until(200, |c| c.current_time() >= 1.0);
    assert!(rig.controller.current_time() < 1.3);

    rig.controller.seek(4.0);
    assert_eq!(rig.controller.current_time(), 4.0);
    assert!(rig.controller.is_playing());
    assert!(rig.controller.reader().unwrap().is_running());
    let mark = rig.rendered.len();
    rig.steps(14); // 0.9 s
    let t = rig.controller.current_time();
    assert!(t > 4.5 && t < 5.2, "time {t} after 0.9 s from 4.0");
    // After what the time-pitch unit still held from before the seek, the
    // audio is that of second 4 (amplitude 0.5), not of second 1 or 2.
    let peak = rig.peak(mark + 8_192, mark + 12_000);
    assert!((0.42..=0.56).contains(&peak), "peak {peak} after seeking to 4.0");

    // skip(by:) is a seek from the current time.
    rig.controller.skip(-10.0);
    assert_eq!(rig.controller.current_time(), 0.0);
    rig.controller.skip(2.5);
    assert_eq!(rig.controller.current_time(), 2.5);
    rig.controller.seek(1e9);
    assert_eq!(rig.controller.current_time(), 6.0);
}

#[test]
fn seek_while_paused_then_play_starts_there() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::loaded(&mixed(dir.path(), 6, |k| 0.1 * (k + 1) as f64));
    rig.controller.seek(3.0);
    assert_eq!(rig.controller.current_time(), 3.0);
    assert!(!rig.controller.is_playing());
    assert!(!rig.controller.reader().unwrap().is_running());
    rig.controller.play();
    assert_eq!(rig.controller.scheduled_until_frame(), 3 * i64::from(RATE) + 4 * 8_192);
    rig.steps(8);
    let t = rig.controller.current_time();
    assert!(t > 3.2 && t < 3.9, "time {t}");
    let peak = rig.peak(4_096, 7_000);
    assert!((0.33..=0.45).contains(&peak), "peak {peak} from second 3");
}

#[test]
fn pause_and_resume_keep_the_time() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::loaded(&mixed(dir.path(), 4, |_| 0.5));
    rig.controller.toggle_play();
    rig.run_until(200, |c| c.current_time() >= 1.0);

    rig.controller.toggle_play();
    assert!(!rig.controller.is_playing());
    let paused_at = rig.controller.current_time();
    assert!(!rig.controller.tick());
    rig.steps(30); // two seconds go by
    assert_eq!(rig.controller.current_time(), paused_at);
    // The reader keeps its schedule while paused.
    assert!(rig.controller.reader().unwrap().is_running());
    let scheduled = rig.controller.scheduled_until_frame();

    rig.controller.play();
    assert!(rig.controller.is_playing());
    assert_eq!(rig.controller.scheduled_until_frame(), scheduled);
    rig.step();
    let t = rig.controller.current_time();
    assert!(t >= paused_at && t < paused_at + 0.4, "time {t} after resuming at {paused_at}");
    rig.run_to_end();
    assert_eq!(rig.controller.current_time(), 4.0);
    // All of the audio was heard, around the two silent seconds.
    rig.steps(20);
    let audible = rig.count_above(0.005) as f64 / f64::from(RATE);
    assert!((3.4..=4.05).contains(&audible), "{audible} s audible");
}

#[test]
fn rate_two_halves_the_rendered_duration() {
    let _guard = serial();
    let dir = temp();
    let tracks = mixed(dir.path(), 6, |_| 0.5);

    let mut normal = Rig::loaded(&tracks);
    normal.controller.play();
    normal.run_to_end();
    let at_one = normal.rendered.len() as f64 / f64::from(RATE);
    drop(normal);

    let mut fast = Rig::loaded(&tracks);
    fast.controller.set_rate(2.0);
    assert_eq!(fast.controller.rate(), 2.0);
    fast.controller.play();
    fast.run_to_end();
    let at_two = fast.rendered.len() as f64 / f64::from(RATE);
    assert_eq!(fast.controller.current_time(), 6.0);

    assert!((5.6..=6.5).contains(&at_one), "{at_one} s rendered at 1×");
    assert!((2.7..=3.4).contains(&at_two), "{at_two} s rendered at 2×");
}

#[test]
fn skip_ranges_are_jumped_over() {
    let _guard = serial();
    let dir = temp();
    // Loud between 2 s and 4 s, quiet elsewhere.
    let mut rig = Rig::loaded(&mixed(dir.path(), 6, |k| if (2..4).contains(&k) { 0.8 } else { 0.2 }));
    rig.controller.set_skip_ranges(vec![2.0..=4.0]);
    assert_eq!(rig.controller.skip_ranges(), &[2.0..=4.0]);
    rig.controller.play();
    let mut jumped = false;
    for _ in 0..2_000 {
        if !rig.controller.is_playing() {
            break;
        }
        rig.step();
        let t = rig.controller.current_time();
        // The tick that finds the time inside the range seeks to its end.
        assert!(!(t > 2.0 && t < 4.0), "time {t} inside the skipped range");
        jumped |= t == 4.0;
    }
    assert!(jumped);
    assert_eq!(rig.controller.current_time(), 6.0);
    let rendered = rig.rendered.len() as f64 / f64::from(RATE);
    assert!((3.7..=4.6).contains(&rendered), "{rendered} s rendered");
    // Of the two loud seconds, at most what the player had pulled when
    // the tick saw it.
    let loud = rig.count_above(0.5) as f64 / f64::from(RATE);
    assert!(loud < 0.3, "{loud} s of the skipped range were heard");

    // Within 50 ms of a range's end the tick lets playback run on
    // (`t < upperBound - 0.05`): seeking to just before the end is not a loop.
    rig.controller.seek(3.97);
    rig.controller.play();
    rig.step();
    assert!(rig.controller.current_time() >= 3.97);
    rig.run_to_end();
}

#[test]
fn completions_of_an_older_schedule_are_ignored() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::loaded(&mixed(dir.path(), 6, |_| 0.5));
    rig.controller.play();
    rig.steps(3);
    // Every seek drops four scheduled blocks, whose completion handlers
    // then report back with the generation they were scheduled in.
    for i in 0..60 {
        rig.controller.seek(f64::from(i % 5));
    }
    rig.controller.seek(1.0);
    std::thread::sleep(Duration::from_millis(300));
    let _ = rig.controller.reader().unwrap().is_running();
    // Exactly the four blocks of the last schedule: a stale completion
    // that was counted would have made the reader produce a fifth.
    assert_eq!(rig.controller.scheduled_until_frame(), i64::from(RATE) + 4 * 8_192);
    assert!(rig.controller.is_playing());
    assert!(!rig.controller.pump());
    assert_eq!(rig.notified.load(Ordering::SeqCst), 0);

    // Seeks with a little playback in between, then on to the end.
    for i in 0..10 {
        rig.controller.seek(f64::from(i % 4));
        rig.step();
    }
    rig.controller.seek(5.0);
    rig.run_to_end();
    assert_eq!(rig.controller.current_time(), 6.0);
    rig.steps(10);
    std::thread::sleep(Duration::from_millis(100));
    rig.controller.pump();
    assert_eq!(rig.notified.load(Ordering::SeqCst), 1);
}

#[test]
fn a_split_recording_measures_its_echo_delay() {
    let _guard = serial();
    let dir = temp();
    let tracks = split(dir.path(), 6 * RATE as usize);
    let mut rig = Rig::new();
    // What RecordingWorkspace.load does first.
    rig.controller.set_echo_delay_override(Some(0.2));
    rig.load(&tracks);
    assert!(rig.controller.can_filter_echo());
    assert_eq!(rig.controller.duration(), 6.0);
    assert_eq!(rig.controller.effective_echo_delay(), Some(0.2));

    // The measurement arrives through notify + pump.
    let deadline = Instant::now() + Duration::from_secs(20);
    while rig.notified.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "no echo delay was measured");
        assert_eq!(rig.controller.echo_delay(), None);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(rig.controller.echo_delay(), None, "nothing changes before pump");
    assert!(rig.controller.pump());
    assert_eq!(rig.controller.echo_delay(), Some(0.12));
    assert_eq!(rig.controller.effective_echo_delay(), Some(0.2));
    rig.controller.set_echo_delay_override(None);
    assert_eq!(rig.controller.effective_echo_delay(), Some(0.12));

    // It plays, with the filter switched while playing.
    rig.controller.set_echo_filter(true);
    assert!(rig.controller.echo_filter());
    rig.controller.play();
    rig.steps(20);
    rig.controller.set_echo_filter(false);
    rig.controller.set_echo_settings(EchoFilterSettings::new(
        0.5,
        untype_studio_kit::audio::echo_processor::Suppression::Low,
        untype_studio_kit::audio::echo_processor::Adaptation::Stable,
    ));
    assert_eq!(rig.controller.echo_settings().strength, 0.5);
    rig.run_to_end();
    assert_eq!(rig.controller.current_time(), 6.0);
    assert!(rig.count_above(0.02) > RATE as usize);
}

#[test]
fn muting_and_silence_set_before_load_reach_the_reader() {
    let _guard = serial();
    let dir = temp();
    let tracks = split(dir.path(), 6 * RATE as usize);
    let mut rig = Rig::new();
    let both: HashSet<AudioTrackRole> = [AudioTrackRole::Microphone, AudioTrackRole::System].into();
    rig.controller.set_muted_roles(both.clone());
    assert_eq!(rig.controller.muted_roles(), &both);
    rig.load(&tracks);
    rig.controller.play();
    rig.run_until(200, |c| c.current_time() >= 1.0);
    assert_eq!(rig.peak(0, rig.rendered.len()), 0.0, "both channels are muted");

    // Unmuted: heard from the next blocks on, after the four already
    // scheduled (2 s at 16 kHz).
    rig.controller.set_muted_roles(HashSet::new());
    rig.run_until(200, |c| c.current_time() >= 4.0);
    assert!(rig.peak(rig.rendered.len() - 8_000, rig.rendered.len()) > 0.05);

    // Everything from 0 to the end silenced on both channels, then a seek
    // so that the new blocks are the ones playing.
    let mut silence = ChannelSilence::new();
    silence.add(CutRange::new(0.0, 6.0), AudioTrackRole::Microphone, 6.0);
    silence.add(CutRange::new(0.0, 6.0), AudioTrackRole::System, 6.0);
    rig.controller.set_silence(silence.clone());
    assert_eq!(rig.controller.silence(), &silence);
    rig.controller.seek(1.0);
    let mark = rig.rendered.len() + 8_192;
    rig.steps(24);
    assert_eq!(rig.peak(mark, rig.rendered.len()), 0.0, "both channels are silenced");
}

#[test]
fn load_errors_are_reported_and_nothing_plays() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::new();
    rig.controller.load(&[AudioTrack::new(dir.path().join("nothing.wav"), AudioTrackRole::Mixed)]);
    // The text is `error.localizedDescription` of the Swift reader (see
    // tests/fixtures/player_render/error_missing_file.txt).
    assert_eq!(
        rig.controller.load_error(),
        Some("The operation couldn’t be completed. (com.apple.coreaudio.avfaudio error 2003334207.)")
    );
    // The timer is scheduled whether the load worked or not.
    assert!(rig.controller.timer_is_scheduled());
    assert_eq!(rig.controller.duration(), 0.0);
    rig.controller.play();
    assert!(!rig.controller.is_playing());
    assert!(!rig.controller.tick());

    let mut rig = Rig::new();
    rig.controller.load(&[]);
    assert_eq!(rig.controller.load_error(), Some("The file couldn’t be opened because it doesn’t exist."));

    let mut rig = Rig::new();
    let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
    write_wav_i16(&a, 16_000, 1, 1_000, |_, _| 0);
    write_wav_i16(&b, 48_000, 1, 1_000, |_, _| 0);
    rig.controller
        .load(&[AudioTrack::new(a, AudioTrackRole::Microphone), AudioTrack::new(b, AudioTrackRole::System)]);
    assert_eq!(
        rig.controller.load_error(),
        Some("The file couldn’t be opened because it isn’t in the correct format.")
    );
    assert!(!rig.controller.can_filter_echo());
}

#[test]
fn teardown_stops_and_dropping_the_controller_releases_the_files() {
    let _guard = serial();
    let dir = temp();
    let tracks = split(dir.path(), 4 * RATE as usize);
    let (mic, sys) = (tracks[0].url.clone(), tracks[1].url.clone());
    let mut rig = Rig::loaded(&tracks);
    // The echo delay measurement reads both files on its own thread
    // (in Swift a detached task): let it finish, so only the reader's
    // handles are counted.
    let deadline = Instant::now() + Duration::from_secs(20);
    while rig.notified.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "no echo delay was measured");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    rig.controller.play();
    rig.steps(10);
    // The reader holds the mic file once and the system file twice (the
    // track and the echo reference).
    assert_eq!(descriptors_open_on(&mic), 1);
    assert_eq!(descriptors_open_on(&sys), 2);

    rig.controller.teardown();
    assert!(!rig.controller.timer_is_scheduled());
    assert!(!rig.controller.reader().unwrap().is_running());
    // Swift's teardown leaves `isPlaying` as it was.
    assert!(rig.controller.is_playing());
    assert!(!rig.controller.tick(), "the engine is stopped: no render time, no tick");

    drop(rig);
    assert_eq!(descriptors_open_on(&mic), 0);
    assert_eq!(descriptors_open_on(&sys), 0);
    // What the app does next with a closed recording: move or delete it.
    let moved = dir.path().join("moved.mic.wav");
    std::fs::rename(&mic, &moved).unwrap();
    std::fs::remove_file(&moved).unwrap();
    std::fs::remove_file(&sys).unwrap();
}

#[test]
fn dropping_a_playing_controller_does_not_hang() {
    let _guard = serial();
    let dir = temp();
    let mut rig = Rig::loaded(&mixed(dir.path(), 4, |_| 0.5));
    let path = dir.path().join("rec.wav");
    rig.controller.play();
    rig.steps(5);
    assert_eq!(descriptors_open_on(&path), 1);
    drop(rig);
    assert_eq!(descriptors_open_on(&path), 0);
}
