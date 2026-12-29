//! `BlockReader` against the original Swift `BlockReader`.
//!
//! Each scenario is a script (the format of `swiftref player-render`, see
//! `test_scripts/swift-reference/README.md`) run over synthetic PCM files.
//! The script is run here against the Rust reader, with this test standing
//! where the player node stands, and the result — one line per block the
//! reader hands over, with a SHA-256 of its samples — must equal the
//! golden file `tests/fixtures/player_render/<scenario>.txt`, which is the
//! output of `swiftref player-render` (the Swift reader) for the same
//! script and files.
//!
//! With `SWIFTREF_BIN` set, every scenario is also run through that
//! binary and compared live. With `PLAYER_RENDER_UPDATE_GOLDENS=1` as
//! well, the golden files are rewritten from the Swift output.

mod common;

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use untype_studio_kit::audio::echo_processor::{Adaptation, EchoFilterSettings, Suppression};
use untype_studio_kit::cutting::channel_silence::ChannelSilence;
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::library::recording::{AudioTrack, AudioTrackRole};
use untype_studio_player::BlockReader;

use common::{microphone_sample, noise, system_sample, write_wav_f32, write_wav_i16};

#[derive(Default)]
struct State {
    lines: Vec<String>,
    outstanding: VecDeque<(usize, i64)>,
    next_index: usize,
}

fn role(raw: &str) -> AudioTrackRole {
    AudioTrackRole::from_raw_value(raw).unwrap_or_else(|| panic!("'{raw}' is not a role"))
}

/// The Rust side of `swiftref player-render`.
fn run_rust(script: &str) -> String {
    let state = Arc::new(Mutex::new(State::default()));
    let line = |text: String| state.lock().unwrap().lines.push(text);
    let pop = || state.lock().unwrap().outstanding.pop_front();
    let mut tracks: Vec<AudioTrack> = Vec::new();
    let mut reader: Option<BlockReader> = None;
    let mut silence = ChannelSilence::new();
    // `blockConsumed`, then wait for the reader queue to have answered.
    let consumed = |reader: &BlockReader, generation: i64| -> bool {
        let current = reader.block_consumed(generation);
        let _ = reader.is_running();
        current
    };

    for raw_line in script.split('\n') {
        let text = raw_line.trim_matches(' ');
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
        let (command, rest) = (words[0], &words[1..]);
        let opened = || reader.as_ref().expect("the script uses the reader before a successful `open`");
        match command {
            "track" => {
                let after_command = text["track".len()..].trim_start_matches(' ');
                let path = after_command[rest[0].len()..].trim_start_matches(' ');
                tracks.push(AudioTrack::new(PathBuf::from(path), role(rest[0])));
            }
            "open" => match BlockReader::new(&tracks) {
                Ok(r) => {
                    let sink = Arc::clone(&state);
                    r.set_on_block(Some(Box::new(move |buffer, last, generation| {
                        let n = buffer.frame_length() as usize;
                        let channels = buffer.format().channel_count() as usize;
                        let mut hasher = Sha256::new();
                        for c in 0..channels {
                            for sample in buffer.float_channel(c).unwrap() {
                                hasher.update(sample.to_bits().to_le_bytes());
                            }
                        }
                        let digest: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
                        let mut state = sink.lock().unwrap();
                        let index = state.next_index;
                        state.lines.push(format!(
                            "block {index} gen={generation} frames={n} channels={channels} last={last} sha256={digest}"
                        ));
                        state.outstanding.push_back((index, generation));
                        state.next_index += 1;
                    })));
                    line(format!(
                        "open rate={} channels={} length={} echo={}",
                        r.format().sample_rate() as i64,
                        r.format().channel_count(),
                        r.length(),
                        r.has_echo_reference()
                    ));
                    reader = Some(r);
                }
                Err(error) => {
                    line(format!("open-error {error}"));
                    break;
                }
            },
            "filter" => opened().set_echo_filter(rest[0] == "on"),
            "settings" => opened().set_settings(EchoFilterSettings::new(
                rest[0].parse().unwrap(),
                Suppression::from_raw_value(rest[1]).unwrap(),
                Adaptation::from_raw_value(rest[2]).unwrap(),
            )),
            "mute" => opened().set_muted(rest.iter().map(|r| role(r)).collect::<HashSet<_>>()),
            "silence-clear" => {
                silence.clear();
                opened().set_silence(silence.clone());
            }
            "silence-add" => {
                silence.add(
                    CutRange::new(rest[1].parse().unwrap(), rest[2].parse().unwrap()),
                    role(rest[0]),
                    rest[3].parse().unwrap(),
                );
                opened().set_silence(silence.clone());
            }
            "delay" => opened().set_reference_delay(rest[0].parse().unwrap()),
            "start" => {
                let frame: i64 = rest[0].parse().unwrap();
                line(format!("start {frame}"));
                opened().start(frame);
            }
            "consume" => {
                for _ in 0..rest[0].parse::<usize>().unwrap() {
                    match pop() {
                        None => line("consumed none".to_string()),
                        Some((index, generation)) => {
                            let current = consumed(opened(), generation);
                            line(format!("consumed block={index} gen={generation} -> {current}"));
                        }
                    }
                }
            }
            "drain" => {
                while let Some((index, generation)) = pop() {
                    let current = consumed(opened(), generation);
                    line(format!("consumed block={index} gen={generation} -> {current}"));
                }
            }
            "stale" => {
                let generation: i64 = rest[0].parse().unwrap();
                let current = consumed(opened(), generation);
                line(format!("stale gen={generation} -> {current}"));
            }
            "cancel" => {
                opened().cancel();
                line("cancel".to_string());
            }
            "drop" => {
                while let Some((index, generation)) = pop() {
                    let current = consumed(opened(), generation);
                    line(format!("dropped block={index} gen={generation} -> {current}"));
                }
            }
            "running" => line(format!("running {}", opened().is_running())),
            other => panic!("`{text}`: unknown script command {other}"),
        }
    }
    if let Some(reader) = &reader {
        let _ = reader.is_running();
    }
    drop(reader);
    let lines = &state.lock().unwrap().lines;
    lines.join("\n") + "\n"
}

fn run_swift(bin: &str, script: &str, dir: &Path) -> String {
    let script_path = dir.join("script.txt");
    let out_path = dir.join("swift-out.txt");
    std::fs::write(&script_path, script).unwrap();
    let output = Command::new(bin)
        .arg("player-render")
        .arg("--script")
        .arg(&script_path)
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("swiftref runs");
    assert!(output.status.success(), "swiftref player-render: {}", String::from_utf8_lossy(&output.stderr));
    std::fs::read_to_string(&out_path).unwrap()
}

/// Run one scenario: `files` writes the audio into the folder, `script`
/// is the script with `{dir}` standing for that folder.
fn scenario(name: &str, files: impl FnOnce(&Path), script: &str) {
    let dir = tempfile::Builder::new().prefix("untype-studio-player-render-").tempdir().unwrap();
    files(dir.path());
    let script = script.replace("{dir}", dir.path().to_str().unwrap());
    let rust = run_rust(&script);

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/player_render").join(format!("{name}.txt"));
    if let Ok(bin) = std::env::var("SWIFTREF_BIN") {
        let swift = run_swift(&bin, &script, dir.path());
        if std::env::var("PLAYER_RENDER_UPDATE_GOLDENS").as_deref() == Ok("1") {
            std::fs::write(&golden_path, &swift).unwrap();
        }
        assert_eq!(rust, swift, "{name}: Rust (left) and live Swift (right) differ");
    }
    let golden = std::fs::read_to_string(&golden_path)
        .unwrap_or_else(|e| panic!("{}: {e} (run with SWIFTREF_BIN and PLAYER_RENDER_UPDATE_GOLDENS=1)", golden_path.display()));
    assert_eq!(rust, golden, "{name}: Rust (left) and the Swift golden file (right) differ");
    assert!(rust.lines().count() > 0);
}

/// 100 000 frames at 16 kHz (6.25 s; 12 whole blocks and one of 1696
/// frames), mono 16-bit: microphone with the system side as an echo 40 ms
/// behind, and the system side.
fn split(dir: &Path) {
    write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 1, 100_000, |i, _| microphone_sample(i, 640));
    write_wav_i16(&dir.join("rec.system.wav"), 16_000, 1, 100_000, |i, _| system_sample(i));
}

const SPLIT: &str = "track microphone {dir}/rec.mic.wav\ntrack system {dir}/rec.system.wav\nopen\n";

#[test]
fn plain_playback_of_a_split_recording() {
    scenario("plain_split", split, &format!("{SPLIT}running\nstart 0\nrunning\ndrain\nrunning\nconsume 1\n"));
}

#[test]
fn echo_filter_toggled_mid_stream() {
    scenario(
        "filter_toggle",
        split,
        &format!("{SPLIT}start 0\nconsume 3\nfilter on\nconsume 4\nfilter off\nconsume 2\nfilter on\ndrain\n"),
    );
}

#[test]
fn echo_filter_on_from_the_start() {
    scenario("filter_on", split, &format!("{SPLIT}filter on\nstart 0\ndrain\n"));
}

#[test]
fn echo_settings_changes() {
    scenario(
        "settings",
        split,
        &format!(
            "{SPLIT}filter on\nsettings 0.5 low stable\nstart 0\nconsume 3\nsettings 1 off fast\nconsume 3\n\
             settings 0.25 high fast\nconsume 2\nsettings 0.25 off fast\nconsume 2\nfilter off\nsettings 1 high stable\n\
             consume 1\nfilter on\ndrain\n"
        ),
    );
}

#[test]
fn muted_channels() {
    scenario(
        "mute",
        split,
        &format!(
            "{SPLIT}mute microphone\nstart 0\nconsume 2\nmute system\nconsume 2\nmute microphone system\nconsume 2\n\
             mute\nfilter on\nconsume 2\nmute system\nconsume 2\nmute microphone\ndrain\n"
        ),
    );
}

#[test]
fn silenced_ranges_with_fades() {
    scenario(
        "silence",
        split,
        &format!(
            "{SPLIT}silence-add microphone 0.5 1.2 6.25\nsilence-add system 2.0 2.005 6.25\n\
             silence-add microphone 3.0 4.0 6.25\nsilence-add system 0.9 1.6 6.25\nstart 0\nconsume 5\nfilter on\n\
             consume 3\nsilence-clear\nconsume 1\nsilence-add system 5.0 9.0 6.25\nsilence-add microphone 5.5 5.6 6.25\ndrain\n"
        ),
    );
}

#[test]
fn seeks_bump_the_generation() {
    scenario(
        "seeks",
        split,
        &format!(
            "{SPLIT}filter on\nstart 0\nconsume 2\ncancel\nrunning\ndrop\nstale 1\nstart 40000\nstale 1\nstale 2\nconsume 1\n\
             cancel\ndrop\nstart 99990\nrunning\ndrain\nrunning\nstart 200000\nrunning\ndrain\nstart -5\nconsume 1\n\
             start 12345\nconsume 6\ncancel\nconsume 2\nrunning\nstart 91808\ndrain\nstale 9\nstale 10\n"
        ),
    );
}

#[test]
fn reference_delay_changes() {
    scenario(
        "delay",
        split,
        &format!(
            "{SPLIT}filter on\ndelay 0.1\nstart 0\nconsume 3\ndelay 0.02\nconsume 3\ndelay -1\nconsume 2\n\
             delay 0.75\ncancel\ndrop\nstart 4000\ndrain\n"
        ),
    );
}

#[test]
fn tracks_of_different_lengths() {
    let script = format!("{SPLIT}start 0\nconsume 6\nfilter on\ndrain\n");
    scenario(
        "short_system",
        |dir| {
            write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 1, 100_000, |i, _| microphone_sample(i, 640));
            write_wav_i16(&dir.join("rec.system.wav"), 16_000, 1, 60_000, |i, _| system_sample(i));
        },
        &script,
    );
    scenario(
        "short_microphone",
        |dir| {
            write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 1, 45_001, |i, _| microphone_sample(i, 640));
            write_wav_i16(&dir.join("rec.system.wav"), 16_000, 1, 100_000, |i, _| system_sample(i));
        },
        &script,
    );
}

#[test]
fn stereo_microphone_file() {
    scenario(
        "stereo_microphone",
        |dir| {
            write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 2, 70_000, |i, c| {
                if c == 0 { microphone_sample(i, 640) } else { (noise(31, i, 1_800) + i32::from(system_sample(i.saturating_sub(700))) / 3) as i16 }
            });
            write_wav_i16(&dir.join("rec.system.wav"), 16_000, 1, 70_000, |i, _| system_sample(i));
        },
        &format!(
            "{SPLIT}silence-add microphone 0.3 0.6 4.375\nstart 0\nconsume 2\nfilter on\nconsume 2\nmute system\nconsume 2\n\
             mute\nfilter off\ndrain\n"
        ),
    );
}

#[test]
fn stereo_system_file_and_listing_order() {
    // The system track listed first, and in stereo.
    scenario(
        "stereo_system",
        |dir| {
            write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 1, 50_000, |i, _| microphone_sample(i, 640));
            write_wav_i16(&dir.join("rec.system.wav"), 16_000, 2, 50_000, |i, c| {
                if c == 0 { system_sample(i) } else { noise(41, i, 3_000) as i16 }
            });
        },
        "track system {dir}/rec.system.wav\ntrack microphone {dir}/rec.mic.wav\nopen\ndelay 0.03\nstart 0\nconsume 2\n\
         filter on\nsilence-add system 1.0 1.5 3.125\ndrain\n",
    );
}

#[test]
fn a_mixed_single_file_recording() {
    scenario(
        "mixed_stereo",
        |dir| {
            write_wav_i16(&dir.join("rec.wav"), 16_000, 2, 40_000, |i, c| {
                if c == 0 { microphone_sample(i, 640) } else { system_sample(i) }
            });
        },
        "track mixed {dir}/rec.wav\nopen\nfilter on\nmute microphone system\nsilence-add microphone 0.2 0.9 2.5\n\
         delay 0.1\nstart 0\nconsume 2\ncancel\ndrop\nstart 20000\ndrain\n",
    );
    scenario(
        "mixed_mono",
        |dir| write_wav_i16(&dir.join("rec.wav"), 16_000, 1, 20_000, |i, _| microphone_sample(i, 640)),
        "track mixed {dir}/rec.wav\nopen\nstart 0\ndrain\n",
    );
}

#[test]
fn one_side_only() {
    scenario(
        "microphone_only",
        |dir| write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 1, 30_000, |i, _| microphone_sample(i, 640)),
        "track microphone {dir}/rec.mic.wav\nopen\nfilter on\nsilence-add microphone 0.5 0.8 1.875\nstart 0\nconsume 1\n\
         mute microphone\nconsume 1\nmute\ndrain\n",
    );
    scenario(
        "system_only",
        |dir| write_wav_i16(&dir.join("rec.system.wav"), 16_000, 1, 30_000, |i, _| system_sample(i)),
        "track system {dir}/rec.system.wav\nopen\nfilter on\nsilence-add system 0.5 0.8 1.875\nstart 0\nconsume 1\n\
         mute system\nconsume 1\nmute\ndrain\n",
    );
}

#[test]
fn float_files_at_48_khz() {
    scenario(
        "float_48k",
        |dir| {
            write_wav_f32(&dir.join("rec.mic.wav"), 48_000, 1, 120_000, |i, _| {
                f32::from(microphone_sample(i, 1_920)) / 32_768.0
            });
            write_wav_f32(&dir.join("rec.system.wav"), 48_000, 1, 120_000, |i, _| f32::from(system_sample(i)) / 32_768.0);
        },
        &format!("{SPLIT}delay 0.02\nfilter on\nstart 0\nconsume 4\nsilence-add microphone 1.0 1.3 2.5\ndrain\n"),
    );
}

#[test]
fn two_recordings_summed_and_a_third_channel() {
    // Roles repeated and a file with three channels: the reader takes
    // whatever list it is given.
    scenario(
        "odd_lists",
        |dir| {
            write_wav_i16(&dir.join("a.wav"), 16_000, 3, 20_000, |i, c| noise(50 + c as u32, i, 2_000) as i16);
            write_wav_i16(&dir.join("b.wav"), 16_000, 1, 25_000, |i, _| microphone_sample(i, 640));
            write_wav_i16(&dir.join("c.wav"), 16_000, 1, 18_000, |i, _| noise(61, i, 2_000) as i16);
            write_wav_i16(&dir.join("d.wav"), 16_000, 1, 22_000, |i, _| system_sample(i));
        },
        "track mixed {dir}/a.wav\ntrack microphone {dir}/b.wav\ntrack microphone {dir}/c.wav\ntrack system {dir}/d.wav\n\
         open\nstart 0\nconsume 1\nfilter on\ndrain\n",
    );
}

#[test]
fn files_that_cannot_be_opened() {
    scenario("error_no_tracks", |_| {}, "open\n");
    scenario(
        "error_rates_differ",
        |dir| {
            write_wav_i16(&dir.join("rec.mic.wav"), 16_000, 1, 10_000, |i, _| microphone_sample(i, 640));
            write_wav_i16(&dir.join("rec.system.wav"), 48_000, 1, 10_000, |i, _| system_sample(i));
        },
        SPLIT,
    );
    scenario("error_missing_file", |_| {}, "track mixed {dir}/nothing.wav\nopen\n");
    scenario(
        "error_not_audio",
        |dir| std::fs::write(dir.join("rec.wav"), b"this is not audio").unwrap(),
        "track mixed {dir}/rec.wav\nopen\n",
    );
    scenario(
        "empty_file",
        |dir| write_wav_i16(&dir.join("rec.wav"), 16_000, 1, 0, |_, _| 0),
        "track mixed {dir}/rec.wav\nopen\nstart 0\nrunning\ndrain\n",
    );
}
