//! Round trips through the writer and the reader, and the error
//! conditions the Swift code relies on.

mod common;

use apple_av::{
    AudioConverter, AudioFile, AudioFormat, CommonFormat, ConverterInputStatus, ConverterOutputStatus, PcmBuffer,
};
use common::{aac_settings, pcm_settings, read_all_channels, synth, write_synth};

fn expected(channels: usize, frames: usize) -> Vec<Vec<f32>> {
    (0..channels).map(|c| synth(0, frames, c)).collect()
}

#[test]
fn wav_float32_round_trip_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f32.wav");
    write_synth(&path, &pcm_settings(44_100.0, 2, 32, true), 2, 100_000).unwrap();

    let file = AudioFile::for_reading(&path).unwrap();
    let (ff, pf) = (file.file_format(), file.processing_format());
    assert_eq!(file.length(), 100_000);
    assert_eq!(file.frame_position(), 0);
    assert_eq!((ff.sample_rate(), ff.channel_count(), ff.common_format(), ff.is_interleaved()), (44_100.0, 2, CommonFormat::Float32, true));
    assert_eq!((pf.sample_rate(), pf.channel_count(), pf.common_format(), pf.is_interleaved()), (44_100.0, 2, CommonFormat::Float32, false));
    assert!(pf.is_standard());
    assert_eq!(pf, AudioFormat::standard(44_100.0, 2).unwrap());
    assert_eq!(file.path().unwrap().file_name().unwrap(), "f32.wav");
    drop(file);

    assert_eq!(read_all_channels(&path), expected(2, 100_000));
}

#[test]
fn wav_int16_round_trip_is_the_quantised_signal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("i16.wav");
    write_synth(&path, &pcm_settings(48_000.0, 1, 16, false), 1, 50_000).unwrap();

    let file = AudioFile::for_reading(&path).unwrap();
    assert_eq!(file.length(), 50_000);
    assert_eq!(file.file_format().common_format(), CommonFormat::Int16);
    assert_eq!(file.file_format().settings().get_i64("AVLinearPCMBitDepthKey"), Some(16));
    assert_eq!(file.file_format().settings().get_f64("AVSampleRateKey"), Some(48_000.0));
    drop(file);

    // Every sample is a multiple of 1/32768 within one step of the source.
    let read = read_all_channels(&path);
    let source = synth(0, 50_000, 0);
    for (r, s) in read[0].iter().zip(&source) {
        assert_eq!((r * 32_768.0).fract(), 0.0);
        assert!((r - s).abs() <= 1.0 / 32_768.0, "{r} vs {s}");
    }

    // The same file read as Int16 (`commonFormat: .pcmFormatInt16`).
    let mut file = AudioFile::for_reading_with_format(&path, CommonFormat::Int16, false).unwrap();
    assert_eq!(file.processing_format().common_format(), CommonFormat::Int16);
    let mut buffer = PcmBuffer::new(&file.processing_format(), 50_000).unwrap();
    let mut ints: Vec<i16> = Vec::new();
    while file.frame_position() < file.length() {
        // One read does not always fill the buffer (here: 49152 frames, then 848).
        file.read(&mut buffer).unwrap();
        assert!(buffer.float_channel(0).is_none());
        ints.extend_from_slice(buffer.int16_channel(0).unwrap());
    }
    assert_eq!(ints.len(), 50_000);
    for (i, r) in ints.iter().zip(&read[0]) {
        assert_eq!(f32::from(*i) / 32_768.0, *r);
    }
}

fn aac_round_trip(name: &str, rate: f64, channels: usize, frames: usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    write_synth(&path, &aac_settings(rate, channels as i64), channels, frames).unwrap();

    // Observed (macOS 27): AVAudioFile hides the encoder's priming and
    // the padding of the last packet, so the length is the frames written.
    let file = AudioFile::for_reading(&path).unwrap();
    assert_eq!(file.length(), frames as i64, "{name}");
    assert_eq!(file.file_format().common_format(), CommonFormat::Other);
    assert_eq!(file.file_format().sample_rate(), rate);
    assert_eq!(file.file_format().channel_count() as usize, channels);
    assert_eq!(file.file_format().settings().get_i64("AVFormatIDKey"), Some(apple_av::format::AUDIO_FORMAT_MPEG4_AAC));
    assert_eq!(file.processing_format(), AudioFormat::standard(rate, channels as u32).unwrap());
    drop(file);

    // Lossy, but the same signal at the same place: strongly correlated
    // with the source, sample for sample (no shift by the priming frames).
    let read = read_all_channels(&path);
    for (c, source) in expected(channels, frames).iter().enumerate() {
        assert_eq!(read[c].len(), frames);
        let dot: f64 = read[c].iter().zip(source).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
        let ea: f64 = read[c].iter().map(|a| f64::from(*a).powi(2)).sum();
        let eb: f64 = source.iter().map(|b| f64::from(*b).powi(2)).sum();
        let correlation = dot / (ea.sqrt() * eb.sqrt());
        assert!(correlation > 0.9, "{name} channel {c}: correlation {correlation}");
    }
}

#[test]
fn aac_m4a_round_trip() {
    aac_round_trip("mono.m4a", 44_100.0, 1, 110_250);
    aac_round_trip("stereo.m4a", 48_000.0, 2, 96_000);
}

#[test]
fn aac_caf_round_trip() {
    aac_round_trip("stereo.caf", 48_000.0, 2, 96_000);
}

#[test]
fn length_of_a_file_being_written_follows_the_frames_written() {
    // EchoCleaner uses `out.length` while writing. It can lag behind the
    // frames handed over by less than 4096; `reference/README.md` has
    // the numbers Swift reports for the same writes.
    let dir = tempfile::tempdir().unwrap();
    for (name, settings) in [("w.wav", pcm_settings(48_000.0, 1, 16, false)), ("w.m4a", aac_settings(48_000.0, 1))] {
        let path = dir.path().join(name);
        let mut file = AudioFile::for_writing(&path, &settings, CommonFormat::Float32, false).unwrap();
        let mut buffer = PcmBuffer::new(&file.processing_format(), 8_192).unwrap();
        assert_eq!(file.length(), 0);
        let mut written = 0i64;
        let mut lengths = Vec::new();
        for n in [8_192u32, 100, 5_000] {
            buffer.set_frame_length(n);
            buffer.float_channel_mut(0).unwrap().fill(0.25);
            file.write(&buffer).unwrap();
            written += i64::from(n);
            lengths.push(file.length());
            assert!(file.length() <= written && file.length() > written - 4_096, "{name}: {lengths:?}");
        }
        if name == "w.wav" {
            assert_eq!(lengths, [8_192, 8_292, 12_388]);
        }
        eprintln!("{name}: lengths while writing {lengths:?}");
        // Closed on drop: everything is in the file.
        drop(file);
        assert_eq!(AudioFile::for_reading(&path).unwrap().length(), written, "{name}");
    }
}

#[test]
fn reading_at_the_end_is_an_error_and_a_short_read_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("short.wav");
    write_synth(&path, &pcm_settings(48_000.0, 1, 16, false), 1, 10_000).unwrap();
    let mut file = AudioFile::for_reading(&path).unwrap();
    let mut buffer = PcmBuffer::new(&file.processing_format(), 4_096).unwrap();

    // 1000 frames before the end: 1000 frames, no error.
    file.set_frame_position(9_000);
    file.read_frames(&mut buffer, 4_096).unwrap();
    assert_eq!(buffer.frame_length(), 1_000);
    assert_eq!(file.frame_position(), 10_000);

    // At the end: eofErr, as the comments in AudioJoiner and Retranscriber say.
    let error = file.read_frames(&mut buffer, 4_096).unwrap_err();
    assert_eq!(error.domain(), Some("NSOSStatusErrorDomain"));
    assert_eq!(error.code(), Some(apple_av::error::EOF_ERR));
    assert!(!error.localized_description().is_empty());
    assert_eq!(error.to_string(), error.localized_description());
    assert_eq!(buffer.frame_length(), 0);
}

#[test]
fn opening_what_is_not_there_gives_the_nserror() {
    let dir = tempfile::tempdir().unwrap();
    let error = AudioFile::for_reading(dir.path().join("missing.wav")).unwrap_err();
    assert_eq!(error.domain(), Some(apple_av::error::AVF_AUDIO_ERROR_DOMAIN));
    assert_eq!(error.code(), Some(2_003_334_207)); // 'wht?' kAudioFileUnspecifiedError
    assert!(error.localized_description().contains("com.apple.coreaudio.avfaudio"));
}

#[test]
fn misuse_that_raises_in_objective_c_is_an_error_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let mut file =
        AudioFile::for_writing(dir.path().join("x.wav"), &pcm_settings(48_000.0, 1, 16, false), CommonFormat::Float32, false)
            .unwrap();
    // A buffer of another channel count than the processing format.
    let mut wrong = PcmBuffer::new(&AudioFormat::standard(48_000.0, 2).unwrap(), 1_024).unwrap();
    wrong.set_frame_length(1_024);
    // Observed: an NSError (com.apple.coreaudio.avfaudio, -50 paramErr), not an exception.
    let error = file.write(&wrong).unwrap_err();
    assert!(error.is(apple_av::error::AVF_AUDIO_ERROR_DOMAIN, -50), "{error:?}");
}

#[test]
#[should_panic(expected = "exceeds frameCapacity")]
fn frame_length_beyond_capacity_panics() {
    let mut buffer = PcmBuffer::new(&AudioFormat::standard(48_000.0, 1).unwrap(), 16).unwrap();
    buffer.set_frame_length(17);
}

#[test]
fn buffer_channels() {
    let format = AudioFormat::standard(48_000.0, 2).unwrap();
    let mut buffer = PcmBuffer::new(&format, 64).unwrap();
    assert_eq!((buffer.frame_capacity(), buffer.frame_length(), buffer.stride()), (64, 0, 1));
    assert_eq!(buffer.format(), format);
    buffer.set_frame_length(48);
    {
        let mut channels = buffer.float_channels_mut().unwrap();
        assert_eq!(channels.len(), 2);
        channels[0].fill(1.0);
        channels[1].fill(-1.0);
    }
    assert_eq!(buffer.float_channel(0).unwrap(), &[1.0f32; 48][..]);
    assert_eq!(buffer.float_channel(1).unwrap(), &[-1.0f32; 48][..]);
    assert!(buffer.float_channel(2).is_none());
    assert!(buffer.int16_channel(0).is_none());
    assert!(buffer.int32_channel(0).is_none());

    let interleaved = AudioFormat::with_common_format(CommonFormat::Int16, 48_000.0, 2, true).unwrap();
    let mut buffer = PcmBuffer::new(&interleaved, 8).unwrap();
    buffer.set_frame_length(8);
    assert_eq!(buffer.stride(), 2);
    assert!(buffer.float_channels_mut().is_none());
    assert_eq!(buffer.int16_channel_mut(0).unwrap().len(), 8);
}

#[test]
#[should_panic(expected = "boom")]
fn a_panic_in_the_converter_input_comes_out_of_convert() {
    let from = AudioFormat::standard(48_000.0, 2).unwrap();
    let to = AudioFormat::standard(16_000.0, 1).unwrap();
    let mut converter = AudioConverter::new(&from, &to).unwrap();
    let mut input = PcmBuffer::new(&from, 1_024).unwrap();
    let mut output = PcmBuffer::new(&to, 1_024).unwrap();
    converter.convert(&mut output, &mut input, |_, _| panic!("boom"));
}

#[test]
fn converter_statuses() {
    let from = AudioFormat::standard(48_000.0, 1).unwrap();
    let to = AudioFormat::standard(48_000.0, 2).unwrap();
    let mut converter = AudioConverter::new(&from, &to).unwrap();
    assert_eq!(converter.input_format(), from);
    assert_eq!(converter.output_format(), to);
    assert!(!converter.downmix());
    let mut input = PcmBuffer::new(&from, 256).unwrap();
    let mut output = PcmBuffer::new(&to, 1_024).unwrap();

    // One block of input, then "nothing now": the output holds the block.
    let mut given = false;
    let outcome = converter.convert(&mut output, &mut input, |buffer, _| {
        if given {
            return ConverterInputStatus::NoDataNow;
        }
        given = true;
        buffer.set_frame_length(256);
        buffer.float_channel_mut(0).unwrap().fill(0.5);
        ConverterInputStatus::HaveData
    });
    assert_eq!(outcome.error, None);
    assert_eq!(output.frame_length(), 256);
    assert_eq!(output.float_channel(0).unwrap(), &[0.5f32; 256][..]);
    assert_eq!(output.float_channel(1).unwrap(), &[0.5f32; 256][..]);
    eprintln!("status with 256 frames then noDataNow: {:?}", outcome.status);

    // End of stream with nothing left.
    let outcome = converter.convert(&mut output, &mut input, |_, _| ConverterInputStatus::EndOfStream);
    assert_eq!(outcome.status, ConverterOutputStatus::EndOfStream);
    assert_eq!(output.frame_length(), 0);
}
