//! Transcribing audio in which the language changes.
//!
//! Cohere Transcribe 2 writes foreign words inside a sentence correctly
//! ("το deployment στο production"), but when a whole sentence in another
//! language follows, it often leaves it out without a word. So:
//!
//! 1. the speech is found, on a copy of the audio with even loudness;
//! 2. the language of each stretch of speech is recognised, among those
//!    expected, and the audio is cut where it changes;
//! 3. each run is transcribed in its language;
//! 4. speech for which no word came back is transcribed again, alone.
//!
//! The values were chosen on 152 clips and checked on 219 others: errors at
//! a change of language fell from 38–46 % of the words to 4–10 %, and clean
//! Greek did not change (`docs/plans/plan-001-cohere-transcribe.md`).

/// Samples per millisecond (16 kHz).
const MS: usize = 16;

/// A stretch of speech shorter than this is joined to its neighbour: too
/// short to recognise its language.
const MIN_PIECE: usize = 1_000 * MS;
/// How sure another language than the first one expected must be. English
/// terms in a Greek sentence make it look English.
const OTHER_LANGUAGE: f32 = 0.97;
/// Speech without words shorter than this is let go.
const MIN_LOST: usize = 600 * MS;
/// Words reach this much further than their times.
const WORD_MARGIN: usize = 250 * MS;
/// Longest a word can last. The model spreads its last words over speech it
/// left out.
const MAX_WORD: usize = 1_200 * MS;
/// Lost speech is heard again with this much around it.
const LOST_MARGIN: usize = 150 * MS;
/// Speech separated by less than this is one stretch when looking for words.
const SHORT_PAUSE: usize = 600 * MS;

/// A range of samples.
pub type Span = (usize, usize);

pub struct TimedWord {
    pub span: Span,
    pub text: String,
}

pub struct Heard {
    pub text: String,
    pub words: Vec<TimedWord>,
}

/// The three models.
pub trait SpeechEngine {
    /// Stretches of speech, in order.
    fn speech(&mut self, samples: &[f32]) -> Result<Vec<Span>, String>;
    /// The most likely of `allowed` and its probability; `None` when the
    /// audio is too short to say.
    fn language(&mut self, samples: &[f32], allowed: &[String]) -> Result<Option<(String, f32)>, String>;
    /// Whether the model writes words for a sound without speech: it is then
    /// not given one.
    fn makes_up_words(&self) -> bool {
        false
    }
    /// `language: None` lets the model find it.
    fn transcribe(&mut self, samples: &[f32], language: Option<&str>) -> Result<Heard, String>;
}

/// The text of `samples`. `expected`: the languages it may be in, the main
/// one first; empty when unknown.
pub fn transcribe(engine: &mut dyn SpeechEngine, samples: &[f32], expected: &[String]) -> Result<String, String> {
    let speech = engine.speech(&even_loudness(samples))?;
    let runs = language_runs(engine, samples, &speech, expected)?;
    if runs.is_empty() && engine.makes_up_words() {
        return Ok(String::new());
    }
    if runs.is_empty() {
        let main = expected.first().map(String::as_str);
        return Ok(engine.transcribe(samples, main)?.text.trim().to_string());
    }
    let mut texts = Vec::new();
    let mut lost = 0;
    for (index, run) in runs.iter().enumerate() {
        // Cut in the middle of the pause.
        let start = if index == 0 { 0 } else { (runs[index - 1].span.1 + run.span.0) / 2 };
        let end = runs.get(index + 1).map_or(samples.len(), |next| (run.span.1 + next.span.0) / 2);
        let here: Vec<Span> = speech
            .iter()
            .filter(|s| s.0 >= start && s.1 <= end)
            .map(|s| (s.0 - start, s.1 - start))
            .collect();
        let (text, again) = with_lost_speech(engine, &samples[start..end], &here, run.language.as_deref())?;
        lost += again;
        if !text.is_empty() {
            texts.push(text);
        }
    }
    log::debug!(
        "on-device chunk: {} samples, runs {:?}, {lost} stretches heard again",
        samples.len(),
        runs.iter().map(|r| (r.span.0 / MS, r.span.1 / MS, r.language.as_deref())).collect::<Vec<_>>()
    );
    Ok(texts.join(" "))
}

struct Run {
    span: Span,
    language: Option<String>,
}

fn language_runs(engine: &mut dyn SpeechEngine, samples: &[f32], speech: &[Span], expected: &[String]) -> Result<Vec<Run>, String> {
    let mut pieces: Vec<Span> = Vec::new();
    for s in speech {
        match pieces.last_mut() {
            Some(last) if last.1 - last.0 < MIN_PIECE || s.1 - s.0 < MIN_PIECE => last.1 = s.1,
            _ => pieces.push(*s),
        }
    }
    let main = expected.first();
    let mut runs: Vec<Run> = Vec::new();
    for span in pieces {
        let language = match expected {
            [only] => Some(only.clone()),
            _ => match engine.language(&samples[span.0..span.1], expected)? {
                Some((language, sure)) if main.is_none() || sure >= OTHER_LANGUAGE => Some(language),
                _ => main.cloned(),
            },
        };
        match runs.last_mut() {
            Some(last) if last.language == language => last.span.1 = span.1,
            _ => runs.push(Run { span, language }),
        }
    }
    Ok(runs)
}

/// The text, with speech that got no words transcribed on its own and put in
/// its place; and how many stretches that were.
fn with_lost_speech(
    engine: &mut dyn SpeechEngine,
    samples: &[f32],
    speech: &[Span],
    language: Option<&str>,
) -> Result<(String, usize), String> {
    let heard = engine.transcribe(samples, language)?;
    let lost = without_words(speech, &heard.words);
    if lost.is_empty() {
        return Ok((heard.text.trim().to_string(), 0));
    }
    let mut parts: Vec<(usize, String)> = heard.words.into_iter().map(|w| (w.span.0, w.text)).collect();
    for (start, end) in &lost {
        let around = &samples[start.saturating_sub(LOST_MARGIN)..(end + LOST_MARGIN).min(samples.len())];
        parts.push((*start, engine.transcribe(around, None)?.text));
    }
    parts.sort_by_key(|part| part.0);
    let texts: Vec<&str> = parts.iter().map(|part| part.1.trim()).filter(|text| !text.is_empty()).collect();
    Ok((texts.join(" "), lost.len()))
}

fn without_words(speech: &[Span], words: &[TimedWord]) -> Vec<Span> {
    let mut stretches: Vec<Span> = Vec::new();
    for s in speech {
        match stretches.last_mut() {
            Some(last) if s.0.saturating_sub(last.1) < SHORT_PAUSE => last.1 = s.1,
            _ => stretches.push(*s),
        }
    }
    let mut lost = Vec::new();
    for (start, end) in stretches {
        let mut at = start;
        for word in words {
            let from = word.span.0.saturating_sub(WORD_MARGIN);
            let to = word.span.1.min(word.span.0 + MAX_WORD) + WORD_MARGIN;
            if to <= at {
                continue;
            }
            if from >= end {
                break;
            }
            if from >= at + MIN_LOST {
                lost.push((at, from));
            }
            at = to;
        }
        if end >= at + MIN_LOST {
            lost.push((at, end));
        }
    }
    lost
}

/// Quiet speakers brought up, at most ten times, by the loudest tenth of a
/// second within a second. Only for finding speech.
fn even_loudness(samples: &[f32]) -> Vec<f32> {
    const BLOCK: usize = 100 * MS;
    const REACH: usize = 10;
    let level: Vec<f32> =
        samples.chunks(BLOCK).map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let gain: Vec<f32> = (0..level.len())
        .map(|i| {
            let near = &level[i.saturating_sub(REACH)..(i + REACH + 1).min(level.len())];
            (0.1 / near.iter().copied().fold(1e-6, f32::max)).clamp(1.0, 10.0)
        })
        .collect();
    samples
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let (block, part) = (i / BLOCK, (i % BLOCK) as f32 / BLOCK as f32);
            let next = gain[(block + 1).min(gain.len() - 1)];
            (x * (gain[block] * (1.0 - part) + next * part)).clamp(-1.0, 1.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: usize = 1_000 * MS;

    /// Says what it was asked, and answers from a script. Audio is made of
    /// constant samples: 0.1 is Greek, 0.2 English, 0 silence.
    #[derive(Default)]
    struct Fake {
        sure: f32,
        /// Greek audio longer than this many samples loses its English.
        drops: bool,
        asked: Vec<(usize, Option<String>)>,
        languages_asked: usize,
        /// As Whisper: words also for silence.
        makes_up: bool,
    }

    fn stretches(samples: &[f32]) -> Vec<(Span, &'static str)> {
        let kind = |x: f32| if x == 0.0 { "" } else if x < 0.15 { "el" } else { "en" };
        let mut out: Vec<(Span, &'static str)> = Vec::new();
        for (i, x) in samples.iter().enumerate() {
            match out.last_mut() {
                Some((span, k)) if *k == kind(*x) => span.1 = i + 1,
                _ => out.push(((i, i + 1), kind(*x))),
            }
        }
        out.retain(|s| !s.1.is_empty());
        out
    }

    impl SpeechEngine for Fake {
        fn speech(&mut self, samples: &[f32]) -> Result<Vec<Span>, String> {
            let mut spans: Vec<Span> = Vec::new();
            for (i, x) in samples.iter().enumerate() {
                match spans.last_mut() {
                    Some(last) if *x != 0.0 && last.1 == i => last.1 = i + 1,
                    _ if *x != 0.0 => spans.push((i, i + 1)),
                    _ => {}
                }
            }
            Ok(spans)
        }
        fn language(&mut self, samples: &[f32], _: &[String]) -> Result<Option<(String, f32)>, String> {
            self.languages_asked += 1;
            Ok(stretches(samples).first().map(|s| (s.1.to_string(), self.sure)))
        }
        fn makes_up_words(&self) -> bool {
            self.makes_up
        }
        fn transcribe(&mut self, samples: &[f32], language: Option<&str>) -> Result<Heard, String> {
            self.asked.push((samples.len(), language.map(str::to_string)));
            let mut words = Vec::new();
            let found = stretches(samples);
            for ((start, end), kind) in &found {
                if self.drops && *kind == "en" && found.iter().any(|f| f.1 == "el") {
                    continue;
                }
                let mut at = *start;
                while at < *end {
                    words.push(TimedWord { span: (at, (at + S / 2).min(*end)), text: kind.to_string() });
                    at += S / 2;
                }
            }
            Ok(Heard { text: words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), words })
        }
    }

    fn audio(parts: &[(f32, usize)]) -> Vec<f32> {
        parts.iter().flat_map(|(value, ms)| std::iter::repeat_n(*value, ms * MS)).collect()
    }

    fn languages(list: &[&str]) -> Vec<String> {
        list.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn a_change_of_language_is_cut_in_the_pause() {
        let mut fake = Fake { sure: 0.99, ..Fake::default() };
        let text = transcribe(&mut fake, &audio(&[(0.1, 2_000), (0.0, 400), (0.2, 2_000)]), &languages(&["el", "en"])).unwrap();
        assert_eq!(text, "el el el el en en en en");
        assert_eq!(fake.asked, [(2_200 * MS, Some("el".to_string())), (2_200 * MS, Some("en".to_string()))]);
    }

    #[test]
    fn an_unsure_change_stays_in_the_main_language() {
        let mut fake = Fake { sure: 0.96, ..Fake::default() };
        transcribe(&mut fake, &audio(&[(0.1, 2_000), (0.0, 400), (0.2, 2_000)]), &languages(&["el", "en"])).unwrap();
        assert_eq!(fake.asked, [(4_400 * MS, Some("el".to_string()))]);
    }

    #[test]
    fn with_one_language_none_is_looked_for() {
        let mut fake = Fake { sure: 0.99, ..Fake::default() };
        transcribe(&mut fake, &audio(&[(0.1, 2_000), (0.0, 400), (0.2, 2_000)]), &languages(&["el"])).unwrap();
        assert_eq!((fake.asked.len(), fake.languages_asked), (1, 0));
        // None expected: whatever is heard counts.
        let mut fake = Fake { sure: 0.5, ..Fake::default() };
        transcribe(&mut fake, &audio(&[(0.1, 2_000), (0.0, 400), (0.2, 2_000)]), &[]).unwrap();
        assert_eq!(fake.asked.len(), 2);
    }

    #[test]
    fn speech_without_words_is_heard_again_and_put_in_its_place() {
        let mut fake = Fake { sure: 0.5, drops: true, ..Fake::default() };
        let samples = audio(&[(0.1, 1_000), (0.0, 700), (0.2, 2_000), (0.0, 700), (0.1, 1_000)]);
        let text = transcribe(&mut fake, &samples, &languages(&["el", "en"])).unwrap();
        assert_eq!(text, "el el en en en en el el");
        assert_eq!(fake.asked.len(), 2);
        assert_eq!(fake.asked[1].1, None);
    }

    /// The last word spread over the lost sentence does not hide it.
    #[test]
    fn a_stretched_word_covers_only_its_beginning() {
        let word = |a: usize, b: usize| TimedWord { span: (a * MS, b * MS), text: String::new() };
        assert_eq!(without_words(&[(0, 6 * S)], &[word(0, 500), word(500, 6_000)]), [(1_950 * MS, 6 * S)]);
        assert!(without_words(&[(0, 2 * S)], &[word(0, 500), word(900, 1_500)]).is_empty());
        assert_eq!(without_words(&[(0, S)], &[]), [(0, S)]);
    }

    #[test]
    fn silence_is_one_plain_transcription() {
        let mut fake = Fake::default();
        assert_eq!(transcribe(&mut fake, &audio(&[(0.0, 3_000)]), &languages(&["el", "en"])).unwrap(), "");
        assert_eq!(fake.asked.len(), 1);
        assert_eq!(transcribe(&mut fake, &[], &[]).unwrap(), "");
    }

    #[test]
    fn quiet_speech_is_raised_at_most_ten_times() {
        let raised = even_loudness(&[vec![0.05; 3 * S], vec![0.001; 3 * S]].concat());
        assert!((raised[S] - 0.1).abs() < 1e-4, "{}", raised[S]);
        assert!((raised[5 * S] - 0.01).abs() < 1e-4, "{}", raised[5 * S]);
        assert_eq!(even_loudness(&vec![0.5; S])[10], 0.5);
    }

    #[test]
    fn silence_is_not_given_to_a_model_that_makes_up_words() {
        for makes_up in [true, false] {
            let mut fake = Fake { makes_up, ..Fake::default() };
            assert_eq!(transcribe(&mut fake, &audio(&[(0.0, 3_000)]), &languages(&["el", "en"])).unwrap(), "");
            assert_eq!(fake.asked.is_empty(), makes_up);
        }
    }
}
