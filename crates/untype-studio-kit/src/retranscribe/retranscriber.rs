//! Port of `Sources/UntypeStudioKit/Retranscribe/Retranscriber.swift` — plan-024 T7.
//!
//! Runs a finished recording through one of ntakker's batch
//! transcription providers and writes a new transcript next to it.
//!
//!   * Provider settings come from the same place as ntakker's:
//!     `ConfigResolver::new("untype-studio")` reads the shell env and
//!     `~/.tool-agents/untype-studio/.env`; the provider id (and optionally
//!     the languages) are passed as overrides.
//!   * Audio is decoded to 16 kHz mono and cut into chunks at quiet
//!     moments, the way the live batch pipeline does, but with longer
//!     chunks since there is no latency to keep down.
//!   * Each chunk becomes one segment stamped `audioStart + chunk
//!     start`, so the new transcript's timing is exact; its filename is
//!     added to the recording's `exactTimingTranscripts`.
//!
//! Output: `<stem>.<provider>-<yyyyMMdd-HHmm>.transcript.jsonl`, and for
//! a split recording one file per track
//! (`<stem>.microphone.<provider>-….transcript.jsonl`, `…system…`).
//! Streaming-only providers (apple, apple-cloud, soniox,
//! azure-openai-realtime) are refused.
//!
//! Not in Swift: `cohere` and `whisper` (models on this Mac), providers of
//! this app that ntakker does not know, and what `prepare` says while it
//! downloads a model.
//!
//! Differences in form from Swift (project conventions):
//!
//! * `run` is a blocking function. The cancellation of the Swift task is
//!   a [`CancelFlag`]: it is read before each chunk, where Swift calls
//!   `Task.checkCancellation()`, and the error is then
//!   [`CancellationError`]. The same flag given to
//!   [`Retranscriber::make_provider`] reaches the provider, so a call that
//!   is under way ends as the Swift call does when its task is cancelled.
//! * `progress` is called on the thread that runs `run`.
//! * `now` is always given (Swift's default is `Date()`).

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use apple_av::{
    AudioConverter, AudioFile, AudioFormat, CommonFormat, ConverterInputStatus, ConverterOutputStatus, PcmBuffer,
};
use jiff::Timestamp;
use ntakker_core::config::config_resolver::keys;
use ntakker_core::foundation::{AnyError, Uuid, date as nfdate};
use ntakker_core::{
    CancelFlag, ChunkPolicy, ConfigResolver, Logger, TranscriptSanitizer, TranscriptSegment, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider,
};
use ntakker_providers::{OnDeviceModelKind, OnDeviceTranscribeProvider, TranscriptionProviderFactory, TranscriptionProviderFactoryInput};
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSDateFormatter, NSLocale, NSTemporaryDirectory};

pub use crate::audio::echo_cleaner::CancellationError;
use crate::cutting::cut_plan::{swift_max, swift_min};
use crate::foundation_ext as fx;
use crate::library::recording::Recording;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::TranscriptDocument;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetranscribeError {
    NotBatchCapable(String),
    Decode(PathBuf, String),
}

impl fmt::Display for RetranscribeError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RetranscribeError::NotBatchCapable(id) => write!(
                f,
                "{id} only transcribes live audio. Pick one of: {}.",
                Retranscriber::BATCH_PROVIDER_IDS.join(", ")
            ),
            RetranscribeError::Decode(url, why) => {
                write!(f, "Could not decode {}: {why}", fx::last_path_component(url))
            }
        }
    }
}

impl std::error::Error for RetranscribeError {}

#[derive(Debug, Clone, PartialEq)]
pub struct RetranscribeProgress {
    /// 0…1 over all tracks.
    pub fraction: f64,
    pub segments_so_far: usize,
    pub last_text: Option<String>,
}

impl RetranscribeProgress {
    pub fn new(fraction: f64, segments_so_far: usize, last_text: Option<String>) -> Self {
        RetranscribeProgress { fraction, segments_so_far, last_text }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetranscribeResult {
    pub files: Vec<PathBuf>,
    pub segment_count: usize,
}

pub struct Retranscriber;

impl Retranscriber {
    /// Provider ids that can transcribe a recorded file: this app's own, then
    /// Swift's cloud ones. Swift's `parakeet` and `whisperkit` are not here
    /// any more: `cohere` and `whisper` (transcribe.cpp) took their place.
    pub const BATCH_PROVIDER_IDS: [&'static str; 5] =
        [OnDeviceModelKind::Cohere.id(), OnDeviceModelKind::Whisper.id(), "gemini", "azure", "elevenlabs"];

    /// Chunking for cloud providers (`ChunkPolicy.drainAll` live):
    /// aim for 20 s, cut at the first quiet frame, never past 30 s.
    pub const CLOUD_CHUNKING: ChunkPolicy = ChunkPolicy::SilenceCut { target_seconds: 20.0, max_seconds: 30.0 };

    pub(crate) const SAMPLE_RATE: f64 = 16_000.0;
    /// 50 ms at 16 kHz
    pub(crate) const FRAME_SAMPLES: usize = 800;

    /// The label of the logger the provider is built with.
    pub const LOGGER_LABEL: &'static str = "untype-studio.retranscribe.provider";

    /// Build the provider and its options from ntakker's configuration.
    ///
    /// `cancel`: the flag `run` will be given (see the module's note).
    pub fn make_provider(
        provider_id: &str,
        languages: &[String],
        cancel: &CancelFlag,
    ) -> Result<(Box<dyn TranscriptionProvider>, TranscriptionOptions), AnyError> {
        Self::make_provider_with(&ConfigResolver::new("untype-studio"), provider_id, languages, cancel)
    }

    /// `make_provider` with the resolver given (tests inject the three
    /// sources of settings instead of reading the user's).
    pub(crate) fn make_provider_with(
        resolver: &ConfigResolver,
        provider_id: &str,
        languages: &[String],
        cancel: &CancelFlag,
    ) -> Result<(Box<dyn TranscriptionProvider>, TranscriptionOptions), AnyError> {
        if !Self::BATCH_PROVIDER_IDS.contains(&provider_id) {
            return Err(RetranscribeError::NotBatchCapable(provider_id.to_string()).into());
        }
        // ntakker's settings do not know the provider: only the languages are
        // read from there, when none are given.
        let own = OnDeviceModelKind::from_id(provider_id);
        let mut overrides: HashMap<String, String> = HashMap::from([
            (
                keys::OUTPUT.to_string(),
                format!("{}untype-studio-retranscribe.m4a", autoreleasepool(|_| NSTemporaryDirectory().to_string())),
            ),
            (keys::TRANSCRIBE.to_string(), if own.is_some() { "none" } else { provider_id }.to_string()),
        ]);
        if !languages.is_empty() {
            overrides.insert(keys::TRANSCRIBE_LANGUAGE.to_string(), languages.join(","));
        }
        let options = resolver.resolve(&overrides)?;
        if let Some(model) = own {
            let hints = options.transcription_language_hints;
            let provider = OnDeviceTranscribeProvider::new(model, &hints, Some(cancel.clone()))?;
            return Ok((Box::new(provider), TranscriptionOptions::new(provider_id, None, None, hints, None, None)));
        }
        let logger = Logger::new(Self::LOGGER_LABEL);
        let provider = TranscriptionProviderFactory::build_cancellable(
            &TranscriptionProviderFactoryInput::from_options(&options, logger),
            cancel.clone(),
        )?;
        if !provider.supported_modes().contains(&TranscriptionMode::Batch) {
            return Err(RetranscribeError::NotBatchCapable(provider_id.to_string()).into());
        }
        let tr_options = TranscriptionOptions::new(
            provider.id(),
            options.transcription_api_key.clone(),
            options.transcription_model_id.clone(),
            options.transcription_language_hints.clone(),
            None,
            options.transcription_key_expires_at,
        );
        Ok((provider, tr_options))
    }

    /// Transcribe every track of `recording` with `provider`.
    pub fn run(
        recording: &Recording,
        provider: &dyn TranscriptionProvider,
        options: &TranscriptionOptions,
        audio_start: Timestamp,
        now: Timestamp,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(RetranscribeProgress),
    ) -> Result<RetranscribeResult, AnyError> {
        Self::run_in(recording, provider, options, audio_start, now, None, cancel, progress)
    }

    /// `run` with the time zone of the file name's `yyyyMMdd-HHmm` given
    /// (`None`: the formatter's own, the current zone — what `run` uses).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_in(
        recording: &Recording,
        provider: &dyn TranscriptionProvider,
        options: &TranscriptionOptions,
        audio_start: Timestamp,
        now: Timestamp,
        time_zone: Option<&fx::TimeZone>,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(RetranscribeProgress),
    ) -> Result<RetranscribeResult, AnyError> {
        let prepared = provider.prepare_reporting(&mut |doing| {
            progress(RetranscribeProgress::new(0.0, 0, Some(doing.to_string())));
        });
        if cancel.is_cancelled() {
            return Err(CancellationError.into());
        }
        prepared?;
        let policy =
            if provider.chunk_policy() == ChunkPolicy::DrainAll { Self::CLOUD_CHUNKING } else { provider.chunk_policy() };
        let stamp = autoreleasepool(|_| {
            let f = NSDateFormatter::new();
            f.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&fx::ns("en_US_POSIX"))));
            if let Some(zone) = time_zone {
                f.setTimeZone(Some(&zone.ns()));
            }
            f.setDateFormat(Some(&fx::ns("yyyyMMdd-HHmm")));
            f.stringFromDate(&fx::ns_date(now)).to_string()
        });
        let suffix = format!("{}-{stamp}", options.provider_id);
        let split = recording.tracks.len() > 1;

        let mut files: Vec<PathBuf> = Vec::new();
        let mut total = 0usize;
        for (i, track) in recording.tracks.iter().enumerate() {
            let mut segments: Vec<TranscriptSegment> = Vec::new();
            let base = i as f64 / recording.tracks.len() as f64;
            let share = 1.0 / recording.tracks.len() as f64;
            Self::for_each_chunk(&track.url, policy, &mut |samples, start_sec, fraction| {
                if cancel.is_cancelled() {
                    return Err(CancellationError.into());
                }
                let raw = provider.transcribe(samples, track.role.source_tag(), options)?;
                let text = TranscriptSanitizer::clean(&raw, Some(TranscriptSanitizer::peak(samples)));
                if !text.is_empty() {
                    let ts = nfdate::adding_time_interval(audio_start, start_sec);
                    segments.push(TranscriptSegment {
                        id: Uuid::new(),
                        timestamp: ts,
                        last_updated: ts,
                        text: text.clone(),
                        source: track.role.source_tag(),
                        confidence: None,
                        model: Some(options.provider_id.clone()),
                        duration_sec: Some(samples.len() as f64 / Self::SAMPLE_RATE),
                        language: if options.language_hints.len() == 1 {
                            Some(options.language_hints[0].clone())
                        } else {
                            None
                        },
                        speaker: None,
                    });
                }
                progress(RetranscribeProgress {
                    fraction: base + fraction * share,
                    segments_so_far: total + segments.len(),
                    last_text: if text.is_empty() { None } else { Some(text) },
                });
                Ok(())
            })?;
            let label = if split { format!("{}.{suffix}", track.role.file_token()) } else { suffix.clone() };
            let url = recording.transcript_url(&label);
            TranscriptDocument::write(&segments, &url, false)?;
            files.push(url);
            total += segments.len();
        }

        let mut meta = StudioMetadata::load(&recording.metadata_url())?;
        if meta.audio_start.is_none() {
            meta.audio_start = Some(audio_start);
        }
        meta.exact_timing_transcripts.extend(files.iter().map(|f| fx::last_path_component(f)));
        meta.save(&recording.metadata_url())?;
        Ok(RetranscribeResult { files, segment_count: total })
    }

    // MARK: - Decoding and chunking

    /// Decode `url` to 16 kHz mono and hand out chunks cut by `policy`.
    /// `body` gets the samples, the chunk's start in seconds and the
    /// fraction of the file read so far.
    pub(crate) fn for_each_chunk(
        url: &Path,
        policy: ChunkPolicy,
        body: &mut dyn FnMut(&[f32], f64, f64) -> Result<(), AnyError>,
    ) -> Result<(), AnyError> {
        let decode = |why: &str| -> AnyError { RetranscribeError::Decode(url.to_path_buf(), why.to_string()).into() };
        let mut file = AudioFile::for_reading(url).map_err(|e| decode(e.localized_description()))?;
        let processing_format = file.processing_format();
        let (Some(target), Some(mut in_buf)) = (
            AudioFormat::with_common_format(CommonFormat::Float32, Self::SAMPLE_RATE, 1, false),
            PcmBuffer::new(&processing_format, 32_768),
        ) else {
            return Err(decode("unsupported audio format"));
        };
        let (Some(mut converter), Some(mut out_buf)) =
            (AudioConverter::new(&processing_format, &target), PcmBuffer::new(&target, 16_384))
        else {
            return Err(decode("unsupported audio format"));
        };
        // Mono: mix the channels down rather than keeping only the first.
        converter.set_downmix(true);

        let (target_sec, max_sec): (f64, f64) = match policy {
            ChunkPolicy::DrainAll => (20.0, 30.0),
            ChunkPolicy::SilenceCut { target_seconds, max_seconds } => (target_seconds, max_seconds),
        };
        let target_n = (target_sec * Self::SAMPLE_RATE) as usize;
        let max_n = (max_sec * Self::SAMPLE_RATE) as usize;

        let mut pending: Vec<f32> = Vec::new();
        let mut pending_start = 0.0_f64;
        let mut finished = false;
        let length = swift_max(1.0, file.length() as f64);

        while !finished {
            out_buf.set_frame_length(0);
            let mut read_error: Option<apple_av::Error> = None;
            let outcome = converter.convert(&mut out_buf, &mut in_buf, |input, _| {
                // Reading at the end throws eofErr (-39) instead of
                // returning an empty buffer.
                if file.frame_position() >= file.length() {
                    return ConverterInputStatus::EndOfStream;
                }
                if let Err(error) = file.read(input) {
                    read_error = Some(error);
                    return ConverterInputStatus::EndOfStream;
                }
                if input.frame_length() == 0 {
                    return ConverterInputStatus::EndOfStream;
                }
                ConverterInputStatus::HaveData
            });
            let status = outcome.status;
            if let Some(read_error) = read_error {
                return Err(decode(read_error.localized_description()));
            }
            if status == ConverterOutputStatus::Error {
                return Err(decode("conversion failed"));
            }
            if out_buf.frame_length() > 0
                && let Some(ch) = out_buf.float_channel(0)
            {
                pending.extend_from_slice(ch);
            }
            if status == ConverterOutputStatus::EndOfStream
                || (status == ConverterOutputStatus::InputRanDry && out_buf.frame_length() == 0)
            {
                finished = true;
            }
            let fraction = swift_min(1.0, file.frame_position() as f64 / length);
            while pending.len() >= max_n
                || (pending.len() >= target_n && Self::quiet_cut(&pending, target_n, pending.len()).is_some())
            {
                let cut = Self::cut_point(&pending, target_n, max_n);
                let chunk: Vec<f32> = pending.drain(0..cut).collect();
                body(&chunk, pending_start, fraction)?;
                pending_start += cut as f64 / Self::SAMPLE_RATE;
            }
        }
        // A tail shorter than one 50 ms frame carries no speech.
        if pending.len() >= Self::FRAME_SAMPLES {
            body(&pending, pending_start, 1.0)?;
        }
        Ok(())
    }

    /// Where to cut `samples`: the first quiet 50 ms frame at or after
    /// `target_n`, else the quietest frame before `max_n`.
    pub(crate) fn cut_point(samples: &[f32], target_n: usize, max_n: usize) -> usize {
        let upper = samples.len().min(max_n);
        if let Some(q) = Self::quiet_cut(samples, target_n, upper) {
            return q;
        }
        let (mut best, mut best_rms) = (upper, f32::MAX);
        let mut i = target_n;
        while i + Self::FRAME_SAMPLES <= upper {
            let r = Self::rms(samples, i, Self::FRAME_SAMPLES);
            if r < best_rms {
                best_rms = r;
                best = i + Self::FRAME_SAMPLES / 2;
            }
            i += Self::FRAME_SAMPLES;
        }
        best.max(1)
    }

    pub(crate) fn quiet_cut(samples: &[f32], from: usize, to: usize) -> Option<usize> {
        let mut i = from;
        while i + Self::FRAME_SAMPLES <= to {
            if Self::rms(samples, i, Self::FRAME_SAMPLES) < TranscriptSanitizer::SILENCE_THRESHOLD {
                return Some(i + Self::FRAME_SAMPLES / 2);
            }
            i += Self::FRAME_SAMPLES;
        }
        None
    }

    pub(crate) fn rms(s: &[f32], start: usize, n: usize) -> f32 {
        let mut sum: f32 = 0.0;
        for k in start..(start + n) {
            sum += s[k] * s[k];
        }
        (sum / n as f32).sqrt()
    }
}
