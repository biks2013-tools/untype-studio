//! The three models, loaded with transcribe.cpp.

use std::path::Path;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ntakker_core::CancelFlag;
use transcribe_cpp::{
    Error, LangIdOptions, LangIdSession, Model, RunOptions, Session, TimestampKind, Transcript, VadOptions, VadSession,
};

use super::language_runs::{Heard, Span, SpeechEngine, TimedWord};
use super::model::OnDeviceModelKind;
use super::model_files;

/// Engines that exist or are being loaded.
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The process is ending: nothing is loaded or transcribed any more.
static ENDING: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn atexit(handler: extern "C" fn()) -> std::ffi::c_int;
}

/// transcribe.cpp aborts the process at its end when a model is still
/// loaded (`GGML_ASSERT([rsets->data count] == 0)`), which macOS reports as
/// a crash. Runs before the library's own clean-up, being registered after.
extern "C" fn unload_before_the_end() {
    ENDING.store(true, Ordering::SeqCst);
    let started = Instant::now();
    while LIVE.load(Ordering::SeqCst) > 0 && started.elapsed() < Duration::from_secs(5) {
        super::on_device_transcribe_provider::unload();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn not_ending() -> Result<(), String> {
    if ENDING.load(Ordering::SeqCst) { Err("the application is closing".to_string()) } else { Ok(()) }
}

/// Counts an engine from the start of its loading to its end.
struct Counted;

impl Counted {
    fn new() -> Self {
        LIVE.fetch_add(1, Ordering::SeqCst);
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

// The models go before `counted`: fields are dropped in this order.
pub(crate) struct OnDeviceEngine {
    speech: VadSession,
    language: LangIdSession,
    /// Asked which languages can be told apart.
    languages: Model,
    transcribe: Session,
    kind: OnDeviceModelKind,
    _counted: Counted,
}

impl OnDeviceEngine {
    pub(crate) fn load(
        kind: OnDeviceModelKind,
        folder: &Path,
        cancel: Option<&CancelFlag>,
        report: &mut dyn FnMut(&str),
    ) -> Result<Self, String> {
        // It writes hundreds of lines to standard error otherwise.
        static QUIET: Once = Once::new();
        QUIET.call_once(transcribe_cpp::disable_logging);

        let speech = model_files::SPEECH.ensure(folder, cancel, report)?;
        let language = model_files::LANGUAGE.ensure(folder, cancel, report)?;
        let transcribe = model_files::writer(kind).ensure(folder, cancel, report)?;
        report("Loading the model…");
        let counted = Counted::new();
        not_ending()?;
        let load = |path: &Path| {
            Model::load(path).map_err(|e| format!("{e} ({}; if it stays, delete the file and it is downloaded again)", path.display()))
        };
        let languages = load(&language)?;
        let engine = OnDeviceEngine {
            speech: load(&speech)?.vad_session().map_err(text)?,
            language: languages.langid_session().map_err(text)?,
            languages,
            transcribe: load(&transcribe)?.session().map_err(text)?,
            kind,
            _counted: counted,
        };
        static AT_THE_END: Once = Once::new();
        // SAFETY: the handler is a plain function that lives for ever.
        AT_THE_END.call_once(|| unsafe {
            atexit(unload_before_the_end);
        });
        Ok(engine)
    }
}

impl OnDeviceEngine {
    fn run(&mut self, audio: &[f32], language: Option<&str>, timestamps: TimestampKind) -> Result<Transcript, String> {
        let options = RunOptions { language: language.map(str::to_string), timestamps, ..RunOptions::default() };
        match self.transcribe.run(audio, &options) {
            Ok(transcript) => Ok(transcript),
            // The model went round in circles: what came before is kept.
            Err(Error::OutputTruncated { partial: Some(partial), .. } | Error::OutputRepetition { partial: Some(partial), .. }) => {
                log::warn!("on-device model: the text of a stretch of {} s may be incomplete", audio.len() / 16_000);
                Ok(*partial)
            }
            Err(error) => Err(text(error)),
        }
    }

    /// In place of speech it did not catch, often where the audio begins
    /// within a word, Whisper makes something up. It is then asked again with
    /// a little silence in front. Nothing, when that does not help.
    /// The library knows when a sentence was said, not a word; without asking
    /// for these times, Whisper also leaves out more.
    fn whisper(&mut self, audio: &[f32], language: Option<&str>) -> Result<Heard, String> {
        for silence in SILENCES_MS.map(samples) {
            not_ending()?;
            let mut padded = vec![0.0; silence];
            padded.extend_from_slice(audio);
            let heard = self.run(&padded, language, TimestampKind::Segment)?;
            let sentences: Vec<(usize, usize, &str)> =
                heard.segments.iter().map(|s| (samples(s.t0_ms), samples(s.t1_ms), s.text.as_str())).collect();
            if !is_made_up(&sentences, padded.len()) {
                return Ok(from_sentences(&sentences, silence));
            }
        }
        Ok(Heard { text: String::new(), words: Vec::new() })
    }
}

/// Tried in this order.
const SILENCES_MS: [i64; 4] = [0, 500, 300, 1_000];

fn text(error: Error) -> String {
    error.to_string()
}

fn samples(ms: i64) -> usize {
    usize::try_from(ms).unwrap_or(0) * 16
}

impl SpeechEngine for OnDeviceEngine {
    fn speech(&mut self, audio: &[f32]) -> Result<Vec<Span>, String> {
        if audio.is_empty() {
            return Ok(Vec::new());
        }
        let options = VadOptions { min_silence_ms: 150, ..VadOptions::default() };
        let found = self.speech.run(audio, &options).map_err(text)?;
        let at = |sample: i64| usize::try_from(sample).unwrap_or(0).min(audio.len());
        Ok(found.segments.iter().map(|s| (at(s.start_sample), at(s.end_sample))).collect())
    }

    fn language(&mut self, audio: &[f32], allowed: &[String]) -> Result<Option<(String, f32)>, String> {
        let expected = if allowed.is_empty() {
            self.kind.languages().iter().map(|language| language.to_string()).collect()
        } else {
            allowed.to_vec()
        };
        // Whisper knows some that cannot be told apart here.
        let allowed: Vec<String> =
            expected.into_iter().filter(|code| self.languages.langid_label_index(code).is_some()).collect();
        if allowed.is_empty() {
            return Ok(None);
        }
        match self.language.run(audio, &LangIdOptions { allowed: Some(allowed) }) {
            Ok(result) => Ok(result.candidates.into_iter().next().map(|best| (best.code, best.p))),
            Err(Error::InputTooShort(_)) => Ok(None),
            Err(error) => Err(text(error)),
        }
    }

    /// Whisper writes subtitles' credits for silence.
    fn makes_up_words(&self) -> bool {
        self.kind == OnDeviceModelKind::Whisper
    }

    fn transcribe(&mut self, audio: &[f32], language: Option<&str>) -> Result<Heard, String> {
        not_ending()?;
        // Under 20 ms the library refuses.
        if audio.len() < 320 {
            return Ok(Heard { text: String::new(), words: Vec::new() });
        }
        if self.makes_up_words() {
            return self.whisper(audio, language);
        }
        let transcript = self.run(audio, language, TimestampKind::Word)?;
        let words = transcript.words.into_iter();
        Ok(Heard {
            text: transcript.text,
            words: words.map(|w| TimedWord { span: (samples(w.t0_ms), samples(w.t1_ms)), text: w.text }).collect(),
        })
    }
}

/// Whether Whisper made the text up: the credits of subtitles it was taught
/// with, or a sentence that ends long after the audio.
fn is_made_up(sentences: &[(usize, usize, &str)], end: usize) -> bool {
    sentences.iter().any(|(_, to, sentence)| *to > end + samples(1_000) || sentence.contains("AUTHORWAVE"))
}

/// The words of a sentence are spread evenly over its time. `silence`: how
/// much was put in front of the audio.
fn from_sentences(sentences: &[(usize, usize, &str)], silence: usize) -> Heard {
    let (mut texts, mut words) = (Vec::new(), Vec::new());
    for (start, end, sentence) in sentences {
        let (start, end) = (start.saturating_sub(silence), end.saturating_sub(silence));
        let said: Vec<&str> = sentence.split_whitespace().collect();
        let at = |index: usize| start + end.saturating_sub(start) * index / said.len();
        words.extend(said.iter().enumerate().map(|(i, word)| TimedWord { span: (at(i), at(i + 1)), text: word.to_string() }));
        texts.push(sentence.trim());
    }
    Heard { text: texts.join(" "), words }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whispers_sentences_become_words() {
        let heard = from_sentences(&[(100, 400, " Θέλω να πάω."), (900, 900, "")], 100);
        assert_eq!(heard.text.trim(), "Θέλω να πάω.");
        let words: Vec<_> = heard.words.iter().map(|w| (w.span, w.text.as_str())).collect();
        assert_eq!(words, [((0, 100), "Θέλω"), ((100, 200), "να"), ((200, 300), "πάω.")]);
    }

    #[test]
    fn what_whisper_makes_up_is_told_by_its_words_or_its_times() {
        let end = samples(12_000);
        assert!(is_made_up(&[(0, end, " Υπότιτλοι AUTHORWAVE")], end));
        assert!(is_made_up(&[(0, samples(29_980), " Σας ευχαριστώ.")], end));
        assert!(!is_made_up(&[(0, end + samples(300), " Σας ευχαριστώ.")], end));
    }
}
