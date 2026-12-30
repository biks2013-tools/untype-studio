//! Port of `Sources/UntypeStudioKit/Ask/StudioAsk.swift` — plan-024 T5.
//!
//! Questions and minutes over a whole recording. Uses ntakker's Ask
//! configuration (`UNTYPE_STUDIO_ASK_PROVIDER` & co. in
//! `~/.tool-agents/untype-studio/.env`, loaded into the process at launch) and
//! its provider clients; only the prompts are the studio's own.
//!
//! The transcript goes in as `[hh:mm:ss] Speaker: text` lines, and the
//! model is told to cite those timecodes, which the UI turns into links
//! that seek the player.
//!
//! Differences in form from Swift (project conventions):
//!
//! * `ask` and `minutes` take the environment explicitly (Swift's default
//!   argument is `ProcessInfo.processInfo.environment`:
//!   `ntakker_core::foundation::process_environment()`), and the
//!   [`CancelFlag`] that stands for the cancellation of the Swift task
//!   which consumes the stream.
//! * The token stream is a blocking iterator
//!   ([`ntakker_asking::AskTokenStream`]); the request starts at once, on
//!   its own thread, as in Swift.

use std::collections::HashMap;
use std::path::Path;

use jiff::Timestamp;
use ntakker_asking::{AskClientFactory, AskConfigResolver, AskProvider, AskTokenStream};
use ntakker_core::foundation::{self as nf, FoundationError, date as nfdate};
use ntakker_core::{CancelFlag, NtakkerError, SourceTag, TranscriptSegment};
use objc2::rc::autoreleasepool;
use objc2_foundation::{
    NSData, NSDataWritingOptions, NSDateFormatter, NSDateFormatterStyle, NSFileHandle, NSLocale, NSURL,
};

use crate::ask::minutes_scope::MinutesScope;
use crate::cutting::cut_plan::swift_max;
use crate::foundation_ext as fx;
use crate::transcript::studio_metadata::StudioMetadata;
use crate::transcript::transcript_document::TranscriptEntry;

#[derive(Debug, Clone, PartialEq)]
pub struct AskExchange {
    pub question: String,
    pub answer: String,
    pub asked_at: Timestamp,
}

impl AskExchange {
    pub fn new(question: impl Into<String>, answer: impl Into<String>, asked_at: Timestamp) -> Self {
        AskExchange { question: question.into(), answer: answer.into(), asked_at }
    }
}

/// A request that is under way: its tokens, and who answers.
pub struct StudioAskStream {
    /// The answer's text, piece by piece. An `Err` item is the stream's
    /// error and its last item.
    pub tokens: AskTokenStream,
    pub provider: AskProvider,
    pub model: String,
}

pub struct StudioAsk;

impl StudioAsk {
    /// Consecutive lines of one speaker closer than this are merged in
    /// the prompt, which keeps it shorter without losing anything.
    pub const MERGE_GAP_SECONDS: f64 = 3.0;
    /// Earlier exchanges included with a follow-up question.
    pub const HISTORY_LIMIT: usize = 6;

    pub const QA_SYSTEM_PROMPT: &'static str = concat!(
        "You answer questions about one recorded conversation, using its transcript.\n",
        "Each transcript line starts with a timecode [hh:mm:ss] or [mm:ss], then the speaker.\n",
        "Rules:\n",
        "- Base every statement on the transcript. If it does not contain the answer, say so plainly.\n",
        "- Cite the moments you rely on with their timecodes, copied exactly as they appear, e.g. [12:34].\n",
        "- The transcript comes from speech recognition and may contain misheard words; read through them.\n",
        "- Answer in the language of the question. Be concise; use Markdown lists when they help.",
    );

    pub const MINUTES_SYSTEM_PROMPT: &'static str = concat!(
        "You write meeting minutes from the transcript of one recorded meeting.\n",
        "Each transcript line starts with a timecode [hh:mm:ss] or [mm:ss], then the speaker.\n",
        "Rules:\n",
        "- Use only what the transcript supports; never invent names, numbers, dates or decisions.\n",
        "- Cite the moment each item comes from with its timecode, copied exactly, e.g. [12:34].\n",
        "- The transcript comes from speech recognition and may contain misheard words; read through them.\n",
        "- Output Markdown only, with no preamble.",
    );

    /// The minutes request, in the user turn.
    pub fn minutes_instruction(language: Option<&str>) -> String {
        let lang = match language {
            Some(language) => format!("Write the minutes in {language}."),
            None => "Write the minutes in the language mostly spoken in the transcript.".to_string(),
        };
        format!(
            concat!(
                "Write the minutes of this meeting with these sections:\n",
                "# <a short title>\n",
                "**Date:** … · **Length:** … · **Participants:** …\n",
                "## Summary — 3 to 6 sentences.\n",
                "## Topics discussed — one bullet per topic, with timecodes.\n",
                "## Decisions — each with its timecode; \"None recorded\" if there are none.\n",
                "## Action items — \"- [ ] owner — task — due date if stated [timecode]\"; \"None recorded\" if there are none.\n",
                "## Open questions — unresolved points, with timecodes.\n",
                "{}",
            ),
            lang
        )
    }

    /// `[hh:mm:ss]` for a recording longer than an hour, else `[mm:ss]`.
    ///
    /// Swift: `Int(seconds.rounded(.down))` stops the program for a value
    /// that is not finite or does not fit an `Int`; here such a value is
    /// clamped (NaN counts as 0). `String(format: "%02d", …)` prints the
    /// low 32 bits of each number, which is kept.
    pub fn timecode(seconds: f64, long_form: bool) -> String {
        let t: i64 = (seconds.floor() as i64).max(0);
        let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
        if long_form {
            format!("{:02}:{:02}:{:02}", h as i32, m as i32, s as i32)
        } else {
            format!("{:02}:{:02}", (m + h * 60) as i32, s as i32)
        }
    }

    /// The transcript as prompt text.
    pub fn transcript_text(entries: &[TranscriptEntry], metadata: &StudioMetadata, duration: f64) -> String {
        struct Current {
            start: f64,
            end: f64,
            who: String,
            text: String,
        }
        let long = duration >= 3600.0;
        let mut lines: Vec<String> = Vec::new();
        let mut current: Option<Current> = None;
        let flush = |current: &Option<Current>, lines: &mut Vec<String>| {
            if let Some(c) = current {
                lines.push(format!("[{}] {}: {}", Self::timecode(c.start, long), c.who, c.text));
            }
        };
        for e in entries {
            let who = Self::speaker_label(&e.segment, metadata);
            let text = nf::trimming_whitespaces_and_newlines(&e.segment.text);
            match &mut current {
                // Swift `String` `==`: canonically equivalent names are the same.
                Some(c) if nf::string_equal(&c.who, &who) && e.start - c.end <= Self::MERGE_GAP_SECONDS => {
                    c.text.push(' ');
                    c.text.push_str(text);
                    c.end = swift_max(c.end, e.end);
                }
                _ => {
                    flush(&current, &mut lines);
                    current = Some(Current { start: e.start, end: swift_max(e.start, e.end), who, text: text.to_string() });
                }
            }
        }
        flush(&current, &mut lines);
        lines.join("\n")
    }

    /// Speaker name, else the source ("Microphone" / "System audio").
    pub fn speaker_label(segment: &TranscriptSegment, metadata: &StudioMetadata) -> String {
        if let Some(name) = metadata.speaker_name(segment.speaker.as_deref()) {
            return name;
        }
        if segment.source == SourceTag::Microphone { "Microphone".to_string() } else { "System audio".to_string() }
    }

    /// `header(recordingName:recordedAt:duration:)`. The date is written
    /// by a new `DateFormatter` with `dateStyle = .full` and
    /// `timeStyle = .short` — in the user's locale (with their own date and
    /// time settings) and the current time zone, e.g. for `en_US`:
    /// `Friday, January 15, 2027 at 10:00 AM` (the space before `AM` is
    /// U+202F). The same Foundation class is asked here.
    pub(crate) fn header(recording_name: &str, recorded_at: Timestamp, duration: f64) -> String {
        Self::header_with(recording_name, recorded_at, duration, None)
    }

    /// `header` with the formatter's locale and time zone set by their
    /// identifiers (tests: the Swift reference ran in a given locale and
    /// zone).
    #[cfg(test)]
    pub(crate) fn header_in(
        recording_name: &str,
        recorded_at: Timestamp,
        duration: f64,
        locale: &str,
        time_zone: &fx::TimeZone,
    ) -> String {
        Self::header_with(recording_name, recorded_at, duration, Some((locale, time_zone)))
    }

    fn header_with(recording_name: &str, recorded_at: Timestamp, duration: f64, fixed: Option<(&str, &fx::TimeZone)>) -> String {
        let date = autoreleasepool(|_| {
            let f = NSDateFormatter::new();
            if let Some((locale, time_zone)) = fixed {
                f.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&fx::ns(locale))));
                f.setTimeZone(Some(&time_zone.ns()));
            }
            f.setDateStyle(NSDateFormatterStyle::FullStyle);
            f.setTimeStyle(NSDateFormatterStyle::ShortStyle);
            f.stringFromDate(&fx::ns_date(recorded_at)).to_string()
        });
        format!("Recording: {recording_name}\nRecorded: {date}\nLength: {}", Self::timecode(duration, true))
    }

    // MARK: - Requests

    /// The user turn of a question: the header, the transcript, the last
    /// `HISTORY_LIMIT` exchanges and the question (`ask`, Swift lines
    /// 138–145). `header` is `header(recordingName:recordedAt:duration:)`.
    pub(crate) fn ask_user_text(header: &str, question: &str, transcript: &str, history: &[AskExchange]) -> String {
        let mut user = header.to_string();
        user.push_str(&format!("\n\n<transcript>\n{transcript}\n</transcript>\n"));
        let earlier = &history[history.len().saturating_sub(Self::HISTORY_LIMIT)..];
        if !earlier.is_empty() {
            user.push_str("\nEarlier questions in this session:\n");
            for x in earlier {
                user.push_str(&format!("Q: {}\nA: {}\n\n", x.question, x.answer));
            }
        }
        user.push_str(&format!("\nQuestion: {}", nf::trimming_whitespaces_and_newlines(question)));
        user
    }

    /// Ask a question. `history` is the earlier exchanges of this session.
    ///
    /// `env`: Swift's default is the process environment. `cancel`: the
    /// cancellation of the task that reads the tokens (see
    /// [`ntakker_asking::AskClient::stream_chat`]).
    #[allow(clippy::too_many_arguments)]
    pub fn ask(
        question: &str,
        transcript: &str,
        recording_name: &str,
        recorded_at: Timestamp,
        duration: f64,
        history: &[AskExchange],
        env: &HashMap<String, String>,
        cancel: &CancelFlag,
    ) -> Result<StudioAskStream, NtakkerError> {
        let config = AskConfigResolver::resolve(env)?;
        let user =
            Self::ask_user_text(&Self::header(recording_name, recorded_at, duration), question, transcript, history);
        let client = AskClientFactory::make(&config);
        Ok(StudioAskStream {
            tokens: client.stream_chat(Self::QA_SYSTEM_PROMPT, &user, cancel),
            provider: config.provider,
            model: config.model,
        })
    }

    /// The user turn of a minutes request.
    pub(crate) fn minutes_user_text(
        transcript: &str,
        recording_name: &str,
        recorded_at: Timestamp,
        duration: f64,
        language: Option<&str>,
        scope: MinutesScope,
    ) -> String {
        Self::minutes_user_text_with(&Self::header(recording_name, recorded_at, duration), transcript, language, scope)
    }

    /// `minutes_user_text` after its header.
    pub(crate) fn minutes_user_text_with(
        header: &str,
        transcript: &str,
        language: Option<&str>,
        scope: MinutesScope,
    ) -> String {
        let mut user = header.to_string();
        user.push_str(&format!("\n\n<transcript>\n{transcript}\n</transcript>\n\n"));
        if let Some(note) = scope.prompt_note() {
            user.push_str(note);
            user.push_str("\n\n");
        }
        user.push_str(&Self::minutes_instruction(language));
        user
    }

    /// Generate minutes (of the whole transcript given; `scope` says
    /// which side of the recording it is; Swift's default is `.whole`).
    ///
    /// `env` and `cancel`: as for [`ask`](Self::ask).
    #[allow(clippy::too_many_arguments)]
    pub fn minutes(
        transcript: &str,
        recording_name: &str,
        recorded_at: Timestamp,
        duration: f64,
        language: Option<&str>,
        scope: MinutesScope,
        env: &HashMap<String, String>,
        cancel: &CancelFlag,
    ) -> Result<StudioAskStream, NtakkerError> {
        let config = AskConfigResolver::resolve(env)?;
        let user = Self::minutes_user_text(transcript, recording_name, recorded_at, duration, language, scope);
        let client = AskClientFactory::make(&config);
        Ok(StudioAskStream {
            tokens: client.stream_chat(Self::MINUTES_SYSTEM_PROMPT, &user, cancel),
            provider: config.provider,
            model: config.model,
        })
    }
}

/// Saving what Ask and minutes produced, next to the recording.
pub struct StudioNotes;

impl StudioNotes {
    /// Append one exchange to `<stem>.studio-qa.md`.
    pub fn append_exchange(x: &AskExchange, provider: &str, model: &str, url: &Path) -> Result<(), FoundationError> {
        let mut text = String::new();
        if !nf::file_exists(url) {
            text.push_str("# Questions\n\n");
        }
        text.push_str(&format!(
            "## {}\n\n_{} · {provider} · {model}_\n\n{}\n\n---\n\n",
            x.question,
            nfdate::iso8601_string(x.asked_at),
            x.answer
        ));
        Self::append(&text, url)
    }

    /// Write `<stem>.minutes.md`, replacing an earlier version.
    pub fn write_minutes(
        markdown: &str,
        provider: &str,
        model: &str,
        generated_at: Timestamp,
        url: &Path,
    ) -> Result<(), FoundationError> {
        let text = format!(
            "{}\n\n---\n_Generated by untype studio · {provider} · {model} · {}_\n",
            nf::trimming_whitespaces_and_newlines(markdown),
            nfdate::iso8601_string(generated_at)
        );
        nf::write_string_atomically(&text, url)
    }

    /// `append(_:to:)`: at the end of the file that is there (through a
    /// `FileHandle`), else a new file written atomically.
    pub(crate) fn append(text: &str, url: &Path) -> Result<(), FoundationError> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(text.as_bytes());
            let ns_url = NSURL::fileURLWithPath(&fx::ns(&nf::path_string(url)));
            if nf::file_exists(url) {
                let h = NSFileHandle::fileHandleForWritingToURL_error(&ns_url)
                    .map_err(|e| FoundationError::from_ns_error(&e))?;
                // SAFETY: a null offset pointer is allowed ("valid or null").
                let written = unsafe { h.seekToEndReturningOffset_error(std::ptr::null_mut()) }
                    .and_then(|()| h.writeData_error(&data))
                    .map_err(|e| FoundationError::from_ns_error(&e));
                // `defer { try? h.close() }`.
                let _ = h.closeAndReturnError();
                written
            } else {
                data.writeToURL_options_error(&ns_url, NSDataWritingOptions::Atomic)
                    .map_err(|e| FoundationError::from_ns_error(&e))
            }
        })
    }
}
