//! Differential test against Swift.
//!
//! `reference/av_reference.swift` performs, with the framework calls of
//! the Swift app, the operations the wrappers expose, and prints one
//! `key=value` line per result. This test does the same through
//! `apple_av` and compares:
//!
//! * always against `reference/expected.txt` (the Swift program's output
//!   as recorded — see `reference/README.md`);
//! * and, when `swiftc` is installed, against a fresh build and run of
//!   the Swift program on this machine, including the `live.` keys
//!   (paths, error texts) that the fixture leaves out.
//!
//! Samples decoded from AAC are the exception to "identical checksums":
//! the system's AAC decoder gives one of two results that differ in the
//! last bits (at most about 3e-7) for the same file, in Swift as much as
//! here, depending on where its buffers happen to be allocated. Those
//! results (`aac.` keys) are compared sample by sample against the
//! Swift run's dump, within [`DECODE_TOLERANCE`]; everything from PCM
//! files, and everything that is not samples, must be identical.
//!
//! Set `APPLE_AV_REQUIRE_SWIFT=1` to fail instead of skipping the live
//! half when `swiftc` is missing.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use apple_av::vdsp::{self, DftDirection, DftSetup};
use apple_av::{
    files, AudioConverter, AudioFile, AudioFormat, AudioSettings, CommonFormat, ConverterInputStatus,
    ConverterOutputStatus, Error, PcmBuffer,
};
use common::{aac_settings, file_sha, pcm_settings, synth, write_synth, SampleHasher};

type Lines = BTreeMap<String, String>;

/// Largest difference allowed between two decodings of the same AAC
/// file (observed: up to 3.3e-7).
const DECODE_TOLERANCE: f32 = 1e-5;
/// …and after such samples went through the AAC encoder and decoder
/// again (the cut of an AAC file): the encoder amplifies the last-bit
/// differences of its input.
const REENCODE_TOLERANCE: f32 = 2e-2;

/// A result made of samples: `key=shape` and the checksum under
/// `key.sha` — or, for samples that went through the AAC decoder, under
/// `aac.key.sha` with the samples in `dump/key.f32`.
fn emit_samples(lines: &mut Lines, dump: &Path, key: &str, shape: String, h: &SampleHasher, lossy: bool) {
    lines.insert(key.to_owned(), shape);
    if lossy {
        lines.insert(format!("aac.{key}.sha"), h.done());
        std::fs::write(dump.join(format!("{key}.f32")), h.bytes()).unwrap();
    } else {
        lines.insert(format!("{key}.sha"), h.done());
    }
}

fn err_text(e: &Error) -> String {
    match e.ns_error() {
        Some(ns) => format!("{}|{}", ns.domain, ns.code),
        None => "exception".to_owned(),
    }
}

fn common_name(f: &AudioFormat) -> &'static str {
    match f.common_format() {
        CommonFormat::Float32 => "f32",
        CommonFormat::Float64 => "f64",
        CommonFormat::Int16 => "i16",
        CommonFormat::Int32 => "i32",
        CommonFormat::Other => "other",
    }
}

fn describe(f: &AudioFormat) -> String {
    format!("{}|{}|{}|{}", f.sample_rate() as i64, f.channel_count(), common_name(f), f.is_interleaved())
}

fn info(lines: &mut Lines, name: &str, path: &Path) {
    let file = AudioFile::for_reading(path).expect("open");
    lines.insert(
        format!("{name}.info"),
        format!("{}|{}|{}", describe(&file.file_format()), describe(&file.processing_format()), file.length()),
    );
    let settings = file.file_format().settings();
    let text: Vec<String> = settings
        .keys()
        .iter()
        .map(|k| match settings.get_i64(k) {
            Some(n) => format!("{k}={n}"),
            None => format!("{k}=?"),
        })
        .collect();
    lines.insert(format!("{name}.settings"), text.join(";"));
}

/// The whole file in 262144-frame blocks with `read(into:)`, as WaveformPeaks does.
fn read_all(lines: &mut Lines, dump: &Path, name: &str, path: &Path, lossy: bool) {
    let mut file = AudioFile::for_reading(path).expect("open");
    let mut buf = PcmBuffer::new(&file.processing_format(), 262_144).expect("buffer");
    let mut h = SampleHasher::new();
    let mut position: i64 = 0;
    let mut blocks = 0;
    while position < file.length() {
        file.read(&mut buf).expect("read");
        let n = buf.frame_length();
        if n == 0 {
            break;
        }
        h.add_buffer(&buf);
        position += i64::from(n);
        blocks += 1;
    }
    let shape = format!("{position}|{blocks}|{}", file.frame_position());
    emit_samples(lines, dump, &format!("{name}.read_all"), shape, &h, lossy);
}

/// `framePosition = p; read(into:frameCount:)`, as EchoCleaner and the player do.
fn read_at(lines: &mut Lines, dump: &Path, key: String, path: &Path, position: i64, frames: u32, lossy: bool) {
    let mut file = AudioFile::for_reading(path).expect("open");
    let mut buf = PcmBuffer::new(&file.processing_format(), frames).expect("buffer");
    let from = if position < 0 { file.length() + position } else { position };
    file.set_frame_position(from);
    let error = match file.read_frames(&mut buf, frames) {
        Ok(()) => "ok".to_owned(),
        Err(e) => err_text(&e),
    };
    let mut h = SampleHasher::new();
    h.add_buffer(&buf);
    let shape = format!("{}|{}|{error}", buf.frame_length(), file.frame_position() - from);
    emit_samples(lines, dump, &key, shape, &h, lossy);
}

/// AudioCutter.cut without silence: kept ranges into a new file in the source's own settings.
fn cut(source: &Path, destination: &Path, ranges: &[(f64, f64)]) {
    let mut input = AudioFile::for_reading(source).expect("open");
    let rate = input.file_format().sample_rate();
    let processing = input.processing_format();
    let mut output = AudioFile::for_writing(
        destination,
        &input.file_format().settings(),
        processing.common_format(),
        processing.is_interleaved(),
    )
    .expect("create");
    let chunk_frames: u32 = 65_536;
    let mut buffer = PcmBuffer::new(&processing, chunk_frames).expect("buffer");
    let kept: Vec<(i64, i64)> = ranges
        .iter()
        .map(|r| ((r.0 * rate).round() as i64, input.length().min((r.1 * rate).round() as i64)))
        .collect();
    for (from, to) in kept {
        if to <= from {
            continue;
        }
        input.set_frame_position(from);
        let mut remaining = to - from;
        while remaining > 0 {
            let want = i64::from(chunk_frames).min(remaining) as u32;
            input.read_frames(&mut buffer, want).expect("read");
            if buffer.frame_length() == 0 {
                break;
            }
            output.write(&buffer).expect("write");
            remaining -= i64::from(buffer.frame_length());
        }
    }
}

fn status_digit(s: ConverterOutputStatus) -> char {
    match s {
        ConverterOutputStatus::HaveData => '0',
        ConverterOutputStatus::InputRanDry => '1',
        ConverterOutputStatus::EndOfStream => '2',
        ConverterOutputStatus::Error => '3',
    }
}

/// Retranscriber.forEachChunk's decoding: 16 kHz mono through AVAudioConverter with downmix.
fn to_16k(lines: &mut Lines, dump: &Path, name: &str, path: &Path, lossy: bool) {
    let mut file = AudioFile::for_reading(path).expect("open");
    let target = AudioFormat::with_common_format(CommonFormat::Float32, 16_000.0, 1, false).expect("format");
    let mut converter = AudioConverter::new(&file.processing_format(), &target).expect("converter");
    let mut in_buf = PcmBuffer::new(&file.processing_format(), 32_768).expect("buffer");
    let mut out_buf = PcmBuffer::new(&target, 16_384).expect("buffer");
    converter.set_downmix(true);
    let mut h = SampleHasher::new();
    let mut total = 0usize;
    let mut calls = 0;
    let mut statuses = String::new();
    let mut finished = false;
    while !finished {
        out_buf.set_frame_length(0);
        let mut read_error: Option<Error> = None;
        let outcome = converter.convert(&mut out_buf, &mut in_buf, |in_buf, _| {
            if file.frame_position() >= file.length() {
                return ConverterInputStatus::EndOfStream;
            }
            if let Err(e) = file.read(in_buf) {
                read_error = Some(e);
                return ConverterInputStatus::EndOfStream;
            }
            if in_buf.frame_length() == 0 {
                return ConverterInputStatus::EndOfStream;
            }
            ConverterInputStatus::HaveData
        });
        assert!(read_error.is_none(), "{read_error:?}");
        assert_ne!(outcome.status, ConverterOutputStatus::Error, "{:?}", outcome.error);
        if out_buf.frame_length() > 0 {
            h.add(out_buf.float_channel(0).expect("float data"));
            total += out_buf.frame_length() as usize;
        }
        calls += 1;
        statuses.push(status_digit(outcome.status));
        if outcome.status == ConverterOutputStatus::EndOfStream
            || (outcome.status == ConverterOutputStatus::InputRanDry && out_buf.frame_length() == 0)
        {
            finished = true;
        }
    }
    emit_samples(lines, dump, &format!("{name}.to16k"), format!("{total}|{calls}|{statuses}"), &h, lossy);
}

/// AudioJoiner.convert: into another sample rate / channel count, up to `limit` frames.
fn join_convert(lines: &mut Lines, dump: &Path, name: &str, path: &Path, rate: f64, channels: u32, lossy: bool) {
    let mut input = AudioFile::for_reading(path).expect("open");
    let format = AudioFormat::standard(rate, channels).expect("format");
    let source = input.processing_format();
    let chunk_frames: u32 = 65_536;
    let mut converter = AudioConverter::new(&source, &format).expect("converter");
    let mut in_buffer = PcmBuffer::new(&source, chunk_frames).expect("buffer");
    let mut out_buffer = PcmBuffer::new(&format, chunk_frames).expect("buffer");
    let limit = (input.length() as f64 / source.sample_rate() * rate).round() as i64;
    let mut h = SampleHasher::new();
    let mut written: i64 = 0;
    let mut finished = false;
    let mut statuses = String::new();
    while written < limit {
        let outcome = converter.convert(&mut out_buffer, &mut in_buffer, |in_buffer, _| {
            let left = input.length() - input.frame_position();
            if finished || left <= 0 {
                finished = true;
                return ConverterInputStatus::EndOfStream;
            }
            if input.read_frames(in_buffer, i64::from(chunk_frames).min(left) as u32).is_err() {
                finished = true;
                return ConverterInputStatus::EndOfStream;
            }
            if in_buffer.frame_length() == 0 {
                finished = true;
                return ConverterInputStatus::EndOfStream;
            }
            ConverterInputStatus::HaveData
        });
        assert_ne!(outcome.status, ConverterOutputStatus::Error, "{:?}", outcome.error);
        statuses.push(status_digit(outcome.status));
        if out_buffer.frame_length() > 0 {
            let keep = i64::from(out_buffer.frame_length()).min(limit - written);
            out_buffer.set_frame_length(keep as u32);
            h.add_buffer(&out_buffer);
            written += keep;
        }
        if outcome.status == ConverterOutputStatus::EndOfStream || (finished && out_buffer.frame_length() == 0) {
            break;
        }
    }
    let key = format!("{name}.join_{}_{channels}", rate as i64);
    emit_samples(lines, dump, &key, format!("{written}|{limit}|{statuses}"), &h, lossy);
}

fn bits(f: f32) -> String {
    format!("{:08x}", f.to_bits())
}

fn vdsp_lines(lines: &mut Lines) {
    let x = synth(0, 4096, 0);
    let y = synth(0, 4096, 1);
    lines.insert("vdsp.maxmgv".into(), bits(vdsp::maxmgv(&x)));
    lines.insert("vdsp.maxmgv_1024".into(), bits(vdsp::maxmgv(&x[1000..2024])));
    lines.insert("vdsp.rmsqv".into(), bits(vdsp::rmsqv(&x)));
    let (lag, n) = (17, 4096);
    lines.insert("vdsp.dotpr".into(), bits(vdsp::dotpr(&x[..n - lag], &y[lag..n])));

    let mut h = SampleHasher::new();
    let mut out = vec![0f32; 4096];
    vdsp::vmul(&x, &y, &mut out);
    h.add(&out);
    let scale: f32 = 1.0 / 512.0;
    vdsp::vsmul(&x, scale, &mut out);
    h.add(&out);
    vdsp::vadd(&x, &y, &mut out);
    h.add(&out);
    let mut t = x.clone();
    vdsp::vsmul_in_place(&mut t, scale);
    vdsp::vmul_in_place(&mut t, &y);
    let mut acc = y.clone();
    vdsp::vadd_in_place(&mut acc, &t);
    h.add(&t);
    h.add(&acc);
    lines.insert("vdsp.vector".into(), h.done());

    let size = 512;
    let forward = DftSetup::new(size, DftDirection::Forward).expect("setup");
    let inverse = DftSetup::new(size, DftDirection::Inverse).expect("setup");
    let frame = &x[..size];
    let zero = vec![0f32; size];
    let (mut re, mut im, mut tr, mut ti) = (zero.clone(), zero.clone(), zero.clone(), zero.clone());
    forward.execute(frame, &zero, &mut re, &mut im);
    inverse.execute(&re, &im, &mut tr, &mut ti);
    let mut hd = SampleHasher::new();
    hd.add(&re);
    hd.add(&im);
    hd.add(&tr);
    hd.add(&ti);
    lines.insert("vdsp.dft".into(), hd.done());
    lines.insert(
        "vdsp.dft_bad_length".into(),
        if DftSetup::new(500, DftDirection::Forward).is_none() { "nil" } else { "setup" }.into(),
    );
}

fn result_text<T>(r: &apple_av::Result<T>) -> String {
    match r {
        Ok(_) => "ok".to_owned(),
        Err(e) => err_text(e),
    }
}

fn last_component(p: &Option<PathBuf>) -> String {
    p.as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "nil".to_owned())
}

fn file_ops(lines: &mut Lines, dir: &Path, root: &Path) {
    let side_folder = format!("{}/rust", root.file_name().unwrap().to_string_lossy());
    let norm = |s: &str| s.replace(&side_folder, "<dir>").replace("“rust”", "“<side>”");

    // Creation date: set (as the cutter and joiner do), read back (as the scanner does).
    let dated = dir.join("dated.tmp");
    std::fs::write(&dated, "x").unwrap();
    for (i, t) in [700_000_000.123456_f64, 812_345_678.987654321, 0.5].into_iter().enumerate() {
        files::set_creation_date(&dated, files::FileDate::from_reference_date(t)).expect("set date");
        let back = files::creation_date(&dated);
        lines.insert(
            format!("date.{i}"),
            back.map(|d| format!("{:016x}", d.since_reference_date.to_bits())).unwrap_or_else(|| "nil".into()),
        );
    }
    lines.insert("date.modified_is_date".into(), files::modification_date(&dated).is_some().to_string());
    lines.insert("date.missing".into(), files::creation_date(dir.join("nope")).is_none().to_string());
    lines.insert(
        "date.set_missing".into(),
        result_text(&files::set_creation_date(dir.join("nope"), files::FileDate::from_reference_date(1.0))),
    );

    // replaceItemAt, as TranscriptDocument.write does.
    let original = dir.join("doc.jsonl");
    let temp = dir.join(".doc.jsonl.tmp");
    std::fs::write(&original, "old").unwrap();
    std::fs::write(&temp, "new").unwrap();
    let result = files::replace_item_at(&original, &temp).expect("replace");
    lines.insert(
        "replace.existing".into(),
        format!(
            "{}|{}|{}",
            last_component(&result),
            std::fs::read_to_string(&original).unwrap_or_else(|_| "?".into()),
            files::file_exists(&temp)
        ),
    );
    let absent = dir.join("absent.jsonl");
    let temp2 = dir.join(".absent.jsonl.tmp");
    std::fs::write(&temp2, "new").unwrap();
    let r = files::replace_item_at(&absent, &temp2);
    lines.insert(
        "replace.missing_original".into(),
        match &r {
            Ok(p) => format!("ok|{}|{}|{}", last_component(p), files::file_exists(&absent), files::file_exists(&temp2)),
            Err(e) => format!("{}|{}|{}", err_text(e), files::file_exists(&absent), files::file_exists(&temp2)),
        },
    );
    let r = files::replace_item_at(&original, dir.join("no-such.tmp"));
    lines.insert(
        "replace.missing_new".into(),
        match &r {
            Ok(p) => format!("ok|{}|{}", last_component(p), files::file_exists(&original)),
            Err(e) => format!("{}|{}", err_text(e), files::file_exists(&original)),
        },
    );

    // moveItem onto an existing file: the error the app shows.
    let (a, b) = (dir.join("move-a.tmp"), dir.join("move-b.tmp"));
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "b").unwrap();
    let moved = files::move_item(&a, &b);
    lines.insert("move.onto_existing".into(), result_text(&moved));
    if let Err(e) = &moved {
        lines.insert("live.move.onto_existing_text".into(), norm(e.localized_description()));
    }
    lines.insert("copy.onto_existing".into(), result_text(&files::copy_item(&a, &b)));
    lines.insert("remove.missing".into(), result_text(&files::remove_item(dir.join("nope"))));
    lines.insert("trash.missing".into(), result_text(&files::trash_item(dir.join("nope"))));

    // Listing, as the scanner does.
    let listing = dir.join("listing");
    files::create_directory(listing.join("sub/deeper"), true).expect("create");
    for name in ["b.m4a", "a.wav", ".hidden", "flagged.txt"] {
        std::fs::write(listing.join(name), name).unwrap();
    }
    let status = Command::new("/usr/bin/chflags").arg("hidden").arg(listing.join("flagged.txt")).status().unwrap();
    assert!(status.success());
    let mut visible: Vec<String> = files::contents_of_directory(&listing, true, false)
        .expect("list")
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    visible.sort();
    lines.insert("list.visible_sorted".into(), visible.join(","));
    let mut names = files::contents_of_directory_names(&listing).expect("list");
    names.sort();
    lines.insert("list.names_sorted".into(), names.join(","));

    // Folders the system picks.
    lines.insert(
        "live.trashdir".into(),
        files::trash_directory(root, false).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "error".into()),
    );
    let work = files::item_replacement_directory(root, true).expect("replacement folder");
    let count = files::contents_of_directory_names(&work).map(|n| n.len()).unwrap_or(1);
    lines.insert("replacementdir.exists_empty".into(), format!("{}|{count}", work.is_dir()));
    let _ = files::remove_item(&work);
    let bad = files::item_replacement_directory("/nonexistent-apple-av/x", true);
    lines.insert("replacementdir.bad_location".into(), result_text(&bad));
    if let Ok(w) = bad {
        let _ = files::remove_item(w);
    }

    // Paths, as RecordingFileOps.isInside compares them.
    let link = dir.join("link");
    std::os::unix::fs::symlink(&listing, &link).unwrap();
    let root_s = root.to_string_lossy().into_owned();
    let link_s = link.to_string_lossy().into_owned();
    let listing_s = listing.to_string_lossy().into_owned();
    let paths = [
        "/tmp/apple-av-x/../y".to_owned(),
        "/private/tmp/apple-av-zz".to_owned(),
        "/var/folders".to_owned(),
        "/private/var/tmp/zz".to_owned(),
        "/etc/hosts".to_owned(),
        format!("{root_s}/./a/../b"),
        format!("{link_s}/sub/../a.wav"),
        link_s.clone(),
        format!("{listing_s}/sub/"),
        "/".to_owned(),
    ];
    for (i, p) in paths.iter().enumerate() {
        let key = if p.starts_with(&root_s) { "live.path" } else { "path" };
        let text = |p: PathBuf| norm(&p.to_string_lossy());
        lines.insert(format!("{key}.resolved.{i}"), text(files::resolving_symlinks_in_path(p)));
        lines.insert(format!("{key}.standardized.{i}"), text(files::standardized_file_url(p)));
        lines.insert(
            format!("{key}.both.{i}"),
            text(files::resolving_symlinks_in_path(files::standardized_file_url(p))),
        );
    }
}

struct Input {
    name: &'static str,
    settings: AudioSettings,
    channels: usize,
    frames: usize,
}

impl Input {
    /// Whether the file is AAC (its samples go through the decoder).
    fn lossy(&self) -> bool {
        self.settings.get_i64("AVFormatIDKey") == Some(apple_av::format::AUDIO_FORMAT_MPEG4_AAC)
    }
}

fn inputs() -> Vec<Input> {
    vec![
        Input { name: "a_f32_mono_44k.wav", settings: pcm_settings(44_100.0, 1, 32, true), channels: 1, frames: 110_250 },
        Input { name: "b_i16_stereo_48k.wav", settings: pcm_settings(48_000.0, 2, 16, false), channels: 2, frames: 144_000 },
        Input { name: "c_aac_mono_44k.m4a", settings: aac_settings(44_100.0, 1), channels: 1, frames: 110_250 },
        Input { name: "d_aac_stereo_48k.m4a", settings: aac_settings(48_000.0, 2), channels: 2, frames: 144_000 },
        Input { name: "e_aac_stereo_48k.caf", settings: aac_settings(48_000.0, 2), channels: 2, frames: 144_000 },
        Input { name: "f_i16_mono_16k.caf", settings: pcm_settings(16_000.0, 1, 16, false), channels: 1, frames: 40_000 },
    ]
}

/// Everything `av_reference.swift` does, through the wrappers.
fn run_rust(root: &Path) -> Lines {
    let dir = root.join("rust");
    let _ = std::fs::remove_dir_all(&dir);
    let dump = dir.join("dump");
    std::fs::create_dir_all(&dump).unwrap();
    let mut lines = Lines::new();

    for input in inputs() {
        let name = input.name;
        let path = dir.join(name);
        write_synth(&path, &input.settings, input.channels, input.frames).expect("write input");
        let nondet = if name.ends_with(".m4a") { "nondet." } else { "" };
        lines.insert(format!("{nondet}{name}.sha256"), file_sha(&path));
        lines.insert(format!("{name}.size"), std::fs::metadata(&path).unwrap().len().to_string());
        info(&mut lines, name, &path);
        let lossy = input.lossy();
        read_all(&mut lines, &dump, name, &path, lossy);
        read_at(&mut lines, &dump, format!("{name}.read_at"), &path, 12_345, 20_000, lossy);
        read_at(&mut lines, &dump, format!("{name}.read_tail"), &path, -1_000, 4_096, lossy);
        {
            // Reading exactly at the end: an error, not an empty buffer.
            let mut file = AudioFile::for_reading(&path).expect("open");
            let length = file.length();
            file.set_frame_position(length);
            let mut buf = PcmBuffer::new(&file.processing_format(), 4_096).expect("buffer");
            match file.read_frames(&mut buf, 4_096) {
                Ok(()) => {
                    lines.insert(format!("{name}.read_eof"), format!("ok|{}", buf.frame_length()));
                }
                Err(e) => {
                    lines.insert(format!("{name}.read_eof"), format!("{}|{}", err_text(&e), buf.frame_length()));
                    lines.insert(format!("live.{name}.read_eof_text"), e.localized_description().to_owned());
                }
            }
            file.set_frame_position(length + 500);
            let r = file.read(&mut buf);
            lines.insert(format!("{name}.read_past"), format!("{}|{}", result_text(&r), buf.frame_length()));
        }
        let cut_path = dir.join(format!("cut-{name}"));
        cut(&path, &cut_path, &[(0.5, 1.0), (1.5, 2.0)]);
        // A cut of AAC is decoded and encoded again: what goes into the
        // encoder differs in the last bits from run to run, so the bytes
        // that come out (and possibly their number) do too.
        let cut_prefix = if lossy { "aac." } else { "" };
        lines.insert(format!("{cut_prefix}{name}.cut.sha256"), file_sha(&cut_path));
        lines.insert(format!("{cut_prefix}{name}.cut.size"), std::fs::metadata(&cut_path).unwrap().len().to_string());
        info(&mut lines, &format!("{name}.cut"), &cut_path);
        read_all(&mut lines, &dump, &format!("{name}.cut"), &cut_path, lossy);
        to_16k(&mut lines, &dump, name, &path, lossy);
        join_convert(&mut lines, &dump, name, &path, 48_000.0, 2, lossy);
        join_convert(&mut lines, &dump, name, &path, 44_100.0, 1, lossy);
    }

    // Errors on opening.
    let missing = AudioFile::for_reading(dir.join("missing.wav"));
    lines.insert("open.missing".into(), result_text(&missing));
    if let Err(e) = &missing {
        lines.insert("live.open.missing_text".into(), e.localized_description().to_owned());
    }
    let text = dir.join("not-audio.wav");
    std::fs::write(&text, "this is not audio").unwrap();
    lines.insert("open.not_audio".into(), result_text(&AudioFile::for_reading(&text)));
    lines.insert(
        "open.write_no_folder".into(),
        result_text(&AudioFile::for_writing(
            dir.join("no-such-folder/x.wav"),
            &pcm_settings(48_000.0, 1, 16, false),
            CommonFormat::Float32,
            false,
        )),
    );
    let standard = AudioFormat::standard(48_000.0, 2).unwrap();
    lines.insert(
        "format.equal".into(),
        format!(
            "{}|{}",
            standard == AudioFormat::with_common_format(CommonFormat::Float32, 48_000.0, 2, false).unwrap(),
            standard == AudioFormat::standard(44_100.0, 2).unwrap()
        ),
    );

    vdsp_lines(&mut lines);
    file_ops(&mut lines, &dir, root);
    lines
}

fn parse(text: &str) -> Lines {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (k, v) = l.split_once('=').unwrap_or_else(|| panic!("not key=value: {l}"));
            (k.to_owned(), v.to_owned())
        })
        .collect()
}

fn without(lines: &Lines, prefixes: &[&str]) -> Lines {
    lines
        .iter()
        .filter(|(k, _)| !prefixes.iter().any(|p| k.starts_with(p)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The differences between two sets of lines, readable.
fn differences(what: &str, swift: &Lines, rust: &Lines) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in swift {
        match rust.get(k) {
            Some(r) if r == v => {}
            Some(r) => out.push(format!("{what}: {k}\n    swift: {v}\n    rust:  {r}")),
            None => out.push(format!("{what}: {k} missing on the Rust side (swift: {v})")),
        }
    }
    for k in rust.keys().filter(|k| !swift.contains_key(*k)) {
        out.push(format!("{what}: {k} missing on the Swift side (rust: {})", rust[k]));
    }
    out
}

fn swiftc_available() -> bool {
    Command::new("swiftc").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Build and run `av_reference.swift`; its output lines.
fn run_swift(root: &Path) -> Lines {
    let reference = Path::new(env!("CARGO_MANIFEST_DIR")).join("reference/av_reference.swift");
    let build = root.join("build");
    std::fs::create_dir_all(&build).unwrap();
    // A copy: on a shared volume swiftc can see the source "modified
    // during the build".
    let source = build.join("av_reference.swift");
    std::fs::copy(&reference, &source).unwrap();
    let binary = build.join("av_reference");
    let compiled = Command::new("swiftc")
        .arg("-O")
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("run swiftc");
    assert!(
        compiled.status.success(),
        "swiftc failed:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let run = Command::new(&binary).arg(root).output().expect("run av_reference");
    assert!(run.status.success(), "av_reference failed:\n{}", String::from_utf8_lossy(&run.stderr));
    parse(&String::from_utf8(run.stdout).expect("utf-8 output"))
}

/// An .m4a written twice differs only in the times in its header.
fn differing_bytes(a: &Path, b: &Path) -> usize {
    let (a, b) = (std::fs::read(a).unwrap(), std::fs::read(b).unwrap());
    assert_eq!(a.len(), b.len(), "sizes differ");
    a.iter().zip(&b).filter(|(x, y)| x != y).count()
}

fn load_samples(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// The `aac.*.sha` results: identical, or the same samples within the
/// tolerance. Returns (identical, within tolerance, largest difference).
fn compare_decoded(root: &Path, swift: &Lines, rust: &Lines, problems: &mut Vec<String>) -> (usize, usize, f32) {
    let (mut identical, mut close, mut largest) = (0, 0, 0f32);
    for (key, swift_sha) in swift.iter().filter(|(k, _)| k.starts_with("aac.") && k.ends_with(".sha")) {
        let Some(rust_sha) = rust.get(key) else {
            problems.push(format!("live: {key} missing on the Rust side"));
            continue;
        };
        if rust_sha == swift_sha {
            identical += 1;
            continue;
        }
        let name = key.strip_prefix("aac.").unwrap().strip_suffix(".sha").unwrap();
        let a = load_samples(&root.join("swift/dump").join(format!("{name}.f32")));
        let b = load_samples(&root.join("rust/dump").join(format!("{name}.f32")));
        if a.len() != b.len() {
            problems.push(format!("live: {name}: {} samples from Swift, {} from Rust", a.len(), b.len()));
            continue;
        }
        let diff = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        let tolerance = if name.contains(".cut.") { REENCODE_TOLERANCE } else { DECODE_TOLERANCE };
        eprintln!("  {name}: decoded samples differ by at most {diff:e}");
        if diff.is_nan() || diff > tolerance {
            problems.push(format!("live: {name}: samples differ by up to {diff:e} (tolerance {tolerance:e})"));
        } else {
            close += 1;
            largest = largest.max(diff);
        }
    }
    (identical, close, largest)
}

#[test]
fn rust_wrappers_match_swift() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("apple-av-differential");
    std::fs::create_dir_all(&root).unwrap();
    let rust = run_rust(&root);
    let exact = |lines: &Lines| without(lines, &["nondet.", "aac."]);

    // 1. Against the recorded output of the Swift program.
    let expected = parse(include_str!("../reference/expected.txt"));
    let mut problems = differences("fixture", &expected, &without(&exact(&rust), &["live."]));

    // 2. Against the Swift program, here and now.
    if swiftc_available() {
        let swift = run_swift(&root);
        problems.extend(differences("live", &exact(&swift), &exact(&rust)));
        let (identical, close, largest) = compare_decoded(&root, &swift, &rust, &mut problems);
        // The .m4a files written from the test signal: same bytes apart
        // from the creation and modification times in the movie, track
        // and media headers (3 headers × 2 times × 4 bytes).
        for input in inputs().iter().filter(|i| i.name.ends_with(".m4a")) {
            let n = differing_bytes(&root.join("swift").join(input.name), &root.join("rust").join(input.name));
            if n > 24 {
                problems.push(format!("live: {}: {n} bytes differ between the Swift and the Rust file", input.name));
            }
        }
        eprintln!(
            "apple-av differential: {} results identical to a live Swift run; of {} results decoded from AAC, \
             {identical} identical and {close} within tolerance (largest difference {largest:e})",
            exact(&swift).len(),
            identical + close,
        );
    } else {
        assert!(
            std::env::var_os("APPLE_AV_REQUIRE_SWIFT").is_none(),
            "APPLE_AV_REQUIRE_SWIFT is set but swiftc is not available"
        );
        eprintln!("apple-av differential: swiftc not found, compared with reference/expected.txt only");
    }

    assert!(problems.is_empty(), "{} difference(s):\n{}", problems.len(), problems.join("\n"));
}
