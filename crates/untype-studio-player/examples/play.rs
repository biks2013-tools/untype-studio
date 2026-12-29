//! Play a recording through the real output device, to try the player by
//! ear:
//!
//! ```sh
//! cargo run -p untype-studio-player --example play -- <folder>
//! cargo run -p untype-studio-player --example play -- <file> [<file>]
//! ```
//!
//! A folder is scanned as the library does (its first recording is
//! played). Files are taken as tracks: a name ending in `.mic.<ext>` is the
//! microphone, `.system.<ext>` the system side, anything else a mixed
//! file.
//!
//! This is also the smallest owner of a `PlayerController`: it shows the
//! protocol the app follows — `notify` wakes the main loop, which calls
//! `pump`; while the timer is scheduled it calls `tick` every 50 ms.
//!
//! Keys: space play/pause · ← → skip 5 s · , . skip 10 s · 0 to the start ·
//! 1…6 speed (0.75× … 2×) · e echo filter · m mute microphone · s mute
//! system · q quit.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Instant;

use untype_studio_kit::audio::echo_processor::EchoFilterSettings;
use untype_studio_kit::library::recording::{AudioTrack, AudioTrackRole};
use untype_studio_kit::library::recording_library_scanner::RecordingLibraryScanner;
use untype_studio_player::PlayerController;

enum Wake {
    Key(u8),
    Pump,
    EndOfInput,
}

fn role_of(path: &Path) -> AudioTrackRole {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if stem.ends_with(".mic") {
        AudioTrackRole::Microphone
    } else if stem.ends_with(".system") {
        AudioTrackRole::System
    } else {
        AudioTrackRole::Mixed
    }
}

fn tracks_of(arguments: &[String]) -> Result<Vec<AudioTrack>, String> {
    if arguments.is_empty() {
        return Err("usage: play <folder> | <file> [<file>…]".to_string());
    }
    let first = PathBuf::from(&arguments[0]);
    if first.is_dir() {
        if arguments.len() != 1 {
            return Err("give one folder, or files".to_string());
        }
        let recordings = RecordingLibraryScanner::recordings_in_folder(&first);
        let Some(recording) = recordings.into_iter().next() else {
            return Err(format!("no recording in {}", first.display()));
        };
        println!("{} ({} track(s))", recording.stem, recording.tracks.len());
        return Ok(recording.tracks);
    }
    Ok(arguments.iter().map(PathBuf::from).map(|p| AudioTrack::new(p.clone(), role_of(&p))).collect())
}

/// `stty` on the controlling terminal.
fn stty(arguments: &[&str]) -> Option<String> {
    let tty = std::fs::File::open("/dev/tty").ok()?;
    let output = Command::new("stty").args(arguments).stdin(Stdio::from(tty)).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn status(player: &PlayerController) {
    let timecode = |t: f64| format!("{:02}:{:04.1}", (t / 60.0) as u64, t % 60.0);
    let muted: Vec<&str> = player.muted_roles().iter().map(|r| r.raw_value()).collect();
    print!(
        "\r{} {} / {}  {}×  echo filter {}{}  muted [{}]{}      ",
        if player.is_playing() { "▶" } else { "⏸" },
        timecode(player.current_time()),
        timecode(player.duration()),
        player.rate(),
        if !player.can_filter_echo() {
            "n/a"
        } else if player.echo_filter() {
            "on"
        } else {
            "off"
        },
        player.effective_echo_delay().map(|d| format!(" (delay {:.0} ms)", d * 1000.0)).unwrap_or_default(),
        muted.join(", "),
        player.load_error().map(|e| format!("  error: {e}")).unwrap_or_default(),
    );
    let _ = std::io::stdout().flush();
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let tracks = match tracks_of(&arguments) {
        Ok(tracks) => tracks,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(64);
        }
    };

    let (wake, woken) = channel::<Wake>();
    let from_player = wake.clone();
    // notify: called from the player's threads; only wakes the main loop.
    // The settings file's echo settings, as the app's player starts with.
    let mut player = PlayerController::new(
        Arc::new(move || {
            let _ = from_player.send(Wake::Pump);
        }),
        EchoFilterSettings::load(),
    );
    player.load(&tracks);
    if let Some(error) = player.load_error() {
        eprintln!("{error}");
        std::process::exit(1);
    }

    // Keys arrive one by one, without Enter.
    let saved = stty(&["-g"]);
    stty(&["cbreak", "-echo"]);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut byte = [0u8; 1];
        loop {
            match stdin.read(&mut byte) {
                Ok(1) => {
                    if wake.send(Wake::Key(byte[0])).is_err() {
                        return;
                    }
                }
                _ => {
                    let _ = wake.send(Wake::EndOfInput);
                    return;
                }
            }
        }
    });

    println!("space play/pause · ←/→ 5 s · ,/. 10 s · 0 start · 1…6 speed · e echo filter · m/s mute mic/system · q quit");
    let mut escape: Vec<u8> = Vec::new();
    let mut next_tick = Instant::now() + PlayerController::TICK_INTERVAL;
    player.play();
    status(&player);
    loop {
        let now = Instant::now();
        if now >= next_tick {
            // The 20 Hz timer of the Swift class.
            if player.timer_is_scheduled() && player.tick() {
                status(&player);
            }
            next_tick += PlayerController::TICK_INTERVAL;
            continue;
        }
        match woken.recv_timeout(next_tick - now) {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) | Ok(Wake::EndOfInput) => break,
            Ok(Wake::Pump) => {
                if player.pump() {
                    status(&player);
                }
            }
            Ok(Wake::Key(key)) => {
                // ← and → arrive as ESC [ D and ESC [ C.
                if !escape.is_empty() || key == 0x1b {
                    escape.push(key);
                    if escape.len() == 3 {
                        match escape[2] {
                            b'D' => player.skip(-5.0),
                            b'C' => player.skip(5.0),
                            _ => {}
                        }
                        escape.clear();
                    }
                    status(&player);
                    continue;
                }
                match key {
                    b' ' => player.toggle_play(),
                    b',' => player.skip(-10.0),
                    b'.' => player.skip(10.0),
                    b'0' => player.seek(0.0),
                    b'1'..=b'6' => player.set_rate(PlayerController::AVAILABLE_RATES[usize::from(key - b'1')]),
                    b'e' if player.can_filter_echo() => player.set_echo_filter(!player.echo_filter()),
                    b'm' | b's' => {
                        let role = if key == b'm' { AudioTrackRole::Microphone } else { AudioTrackRole::System };
                        let mut muted = player.muted_roles().clone();
                        if !muted.remove(&role) {
                            muted.insert(role);
                        }
                        player.set_muted_roles(muted);
                    }
                    b'q' => break,
                    _ => {}
                }
                status(&player);
            }
        }
    }
    player.teardown();
    drop(player);
    if let Some(saved) = saved {
        stty(&[&saved]);
    }
    println!();
}
