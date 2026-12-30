//! What a model writes about a recording: `ask`, `minutes …`, `retranscribe`.

use ntakker_core::CancelFlag;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};
use ntakker_settings_ui::UserDefaults;
use untype_studio_kit::ask::minutes_jobs::{MinutesJobStart, MinutesJobs};
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::ask::studio_ask::{AskExchange, StudioAsk, StudioNotes};
use untype_studio_kit::library::trash::Trash;
use untype_studio_kit::retranscribe::OnDeviceModelKind;
use untype_studio_kit::retranscribe::retranscriber::Retranscriber;

use super::recordings::{Found, chosen_transcripts, entries, has_both_sides, labels};
use super::settings::{app_value, load};
use super::{Args, Command, Failure, Outcome, Output, note, object, progress, strings};
use crate::foundation_bridge::JsonAny;
use crate::views::inspector_pane::{MinutesPanel, RetranscribePanel};

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "ask",
        help: "RECORDING QUESTION [--transcript LABEL]… [--library DIR]
  Asks the provider of the settings about a recording. Question and answer are
  added to its Q&A file. Each question stands alone.
      --transcript L    only this transcript; without it all of them are sent, also
                        those that hold the same words (see: info)
      --library DIR     the library folder",
        values: &["--transcript", "--library"],
        flags: &[],
        words: 2..=2,
        run: ask,
    },
    Command {
        name: "minutes write",
        help: "RECORDING [--scope whole|microphone|system] [--language TEXT]
      [--transcript LABEL]… [--library DIR]
  Writes the minutes of a recording, in place of earlier ones.
      --scope SCOPE     of the whole recording (default) or of one side of it
      --language TEXT   e.g. Greek (default: the setting studio.minutesLanguage)
      --transcript L    only this transcript, as in ask
      --library DIR     the library folder",
        values: &["--scope", "--language", "--transcript", "--library"],
        flags: &[],
        words: 1..=1,
        run: write_minutes,
    },
    Command {
        name: "minutes show",
        help: "RECORDING [--scope whole|microphone|system] [--text] [--library DIR]
  The minutes that were written.
      --scope SCOPE     of the whole recording (default) or of one side of it
      --text            the Markdown alone, instead of JSON
      --library DIR     the library folder",
        values: &["--scope", "--library"],
        flags: &["--text"],
        words: 1..=1,
        run: |args| {
            let scope = scope(args)?;
            let url = scope.url(&Found::of(args)?.recording);
            let text = there(&url, scope)
                .and_then(|()| nf::string_with_contents_of_file(&url).map_err(|e| Failure::failed(e.to_string())))?;
            if args.has("--text") {
                return Ok(Output::Text(text));
            }
            Ok(Output::Json(object(vec![
                ("file", JsonAny::string(nf::path_string(&url))),
                ("scope", JsonAny::string(scope.raw_value())),
                ("minutes", JsonAny::string(text)),
            ])))
        },
    },
    Command {
        name: "minutes delete",
        help: "RECORDING [--scope whole|microphone|system] [--dry-run] [--library DIR]
  Moves minutes to the Trash.
      --scope SCOPE     of the whole recording (default) or of one side of it
      --dry-run         move nothing
      --library DIR     the library folder",
        values: &["--scope", "--library"],
        flags: &["--dry-run"],
        words: 1..=1,
        run: |args| {
            let scope = scope(args)?;
            let url = scope.url(&Found::of(args)?.recording);
            there(&url, scope)?;
            let mut out = vec![
                ("file", JsonAny::string(nf::path_string(&url))),
                ("dryRun", JsonAny::Bool(args.has("--dry-run"))),
            ];
            if !args.has("--dry-run") {
                let trashed = Trash::move_(&url).map_err(|e| Failure::failed(e.to_string()))?;
                out.push(("inTrash", JsonAny::string(nf::path_string(&trashed))));
            }
            Ok(Output::Json(object(out)))
        },
    },
    Command {
        name: "retranscribe",
        help: "RECORDING [--provider ID] [--languages LIST] [--library DIR]
  Transcribes the recording again, into a new transcript next to the others.
      --provider ID     cohere or whisper (on this Mac), gemini, azure or elevenlabs
                        (default: the setting studio.retranscribeProvider)
      --languages LIST  the languages spoken, the main one first, e.g. el,en
                        (default: the setting studio.retranscribeLanguages)
      --library DIR     the library folder",
        values: &["--provider", "--languages", "--library"],
        flags: &[],
        words: 1..=1,
        run: retranscribe,
    },
];

fn scope(args: &Args) -> Result<MinutesScope, Failure> {
    let Some(raw) = args.value("--scope") else { return Ok(MinutesScope::Whole) };
    MinutesScope::from_raw_value(raw).ok_or_else(|| {
        let there = MinutesScope::ALL_CASES.map(MinutesScope::raw_value).join(", ");
        Failure::usage(format!("--scope is one of {there}, not {raw}"))
    })
}

fn there(url: &std::path::Path, scope: MinutesScope) -> Result<(), Failure> {
    if nf::file_exists(url) { Ok(()) } else { Err(Failure::failed(format!("no minutes were written ({})", scope.raw_value()))) }
}

fn ask(args: &Args) -> Outcome {
    let question = nf::trimming_whitespaces_and_newlines(&args.words[1]);
    if question.is_empty() {
        return Err(Failure::usage("the question is empty"));
    }
    let found = Found::of(args)?;
    let transcripts = chosen_transcripts(args, &found.recording)?;
    let part = found.load()?;
    let lines = entries(&part, &transcripts);
    if lines.is_empty() {
        return Err(Failure::failed(format!("{} has no transcript to ask about", found.recording.display_name())));
    }
    let stream = StudioAsk::ask(
        question,
        &StudioAsk::transcript_text(&lines, &part.metadata, part.duration),
        &found.recording.display_name(),
        part.audio_start,
        part.duration,
        &[],
        &load()?,
        &CancelFlag::new(),
    )?;
    note(&format!("asking {} · {}", stream.provider.display_name(), stream.model));
    let answer = stream.tokens.collect::<Result<String, AnyError>>()?;
    let url = found.recording.studio_qa_url();
    let exchange = AskExchange::new(question, answer, nfdate::now());
    let provider = stream.provider.raw_value();
    let mut out = vec![
        ("id", JsonAny::string(found.recording.id())),
        ("question", JsonAny::string(question)),
        ("answer", JsonAny::string(&exchange.answer)),
        ("provider", JsonAny::string(provider)),
        ("model", JsonAny::string(&stream.model)),
        ("transcripts", labels(&transcripts)),
    ];
    match StudioNotes::append_exchange(&exchange, provider, &stream.model, &url) {
        Ok(()) => out.push(("savedIn", JsonAny::string(nf::path_string(&url)))),
        // The answer was paid for: it is printed all the same.
        Err(error) => out.push(("notSaved", JsonAny::string(error.to_string()))),
    }
    Ok(Output::Json(object(out)))
}

fn write_minutes(args: &Args) -> Outcome {
    let scope = scope(args)?;
    let found = Found::of(args)?;
    let r = &found.recording;
    let transcripts = chosen_transcripts(args, r)?;
    let part = found.load()?;
    let all = entries(&part, &transcripts);
    if scope != MinutesScope::Whole && !has_both_sides(&all) {
        return Err(Failure::failed("the lines are not of both sides: only the minutes of the whole can be written"));
    }
    let lines = scope.entries(&all);
    if lines.is_empty() {
        return Err(Failure::failed(format!("{} has no transcript to write minutes from", r.display_name())));
    }
    let language = args
        .value("--language")
        .map(str::to_string)
        .or_else(|| app_value(MinutesPanel::LANGUAGE_KEY, &UserDefaults::standard()))
        .filter(|l| !l.trim().is_empty());
    let cancel = CancelFlag::new();
    let stream = StudioAsk::minutes(
        &StudioAsk::transcript_text(&lines, &part.metadata, part.duration),
        &r.display_name(),
        part.audio_start,
        part.duration,
        language.as_deref(),
        scope,
        &load()?,
        &cancel,
    )?;
    note(&format!("{} · {} writes the minutes", stream.provider.display_name(), stream.model));
    let (url, id) = (scope.url(r), scope.job_id(&r.id()));
    let (provider, model) = (stream.provider.raw_value(), stream.model.clone());
    let mut jobs = MinutesJobs::new();
    jobs.start(MinutesJobStart::new(id.clone(), r.display_name(), &url, stream.tokens, cancel, provider, stream.model));
    let ended = jobs.wait(&id).pop().ok_or_else(|| Failure::failed("the minutes were not written"))?;
    if !ended.saved {
        return Err(Failure::failed(ended.error.unwrap_or_else(|| "the minutes were not written".to_string())));
    }
    let mut out = vec![
        ("id", JsonAny::string(r.id())),
        ("file", JsonAny::string(nf::path_string(&url))),
        ("scope", JsonAny::string(scope.raw_value())),
        ("provider", JsonAny::string(provider)),
        ("model", JsonAny::string(model)),
        ("transcripts", labels(&transcripts)),
        ("minutes", JsonAny::string(nf::string_with_contents_of_file(&url).map_err(|e| Failure::failed(e.to_string()))?)),
    ];
    if let Some(language) = language {
        out.push(("language", JsonAny::string(language)));
    }
    Ok(Output::Json(object(out)))
}

fn retranscribe(args: &Args) -> Outcome {
    let defaults = UserDefaults::standard();
    let provider = args
        .value("--provider")
        .map(str::to_string)
        .or_else(|| app_value(RetranscribePanel::PROVIDER_KEY, &defaults))
        .unwrap_or_else(|| RetranscribePanel::DEFAULT_PROVIDER.to_string());
    if !Retranscriber::BATCH_PROVIDER_IDS.contains(&provider.as_str()) {
        return Err(Failure::usage(format!(
            "--provider is one of {}, not {provider}",
            Retranscriber::BATCH_PROVIDER_IDS.join(", ")
        )));
    }
    let languages = args
        .value("--languages")
        .map(str::to_string)
        .or_else(|| app_value(RetranscribePanel::LANGUAGES_KEY, &defaults))
        .map(|list| RetranscribePanel::language_list(&list))
        .unwrap_or_default();
    let found = Found::of(args)?;
    let part = found.load()?;
    let cancel = CancelFlag::new();
    let (made, options) = Retranscriber::make_provider(&provider, &languages, &cancel)?;
    let mut percent = progress("transcribing");
    let result = Retranscriber::run(
        &found.recording,
        made.as_ref(),
        &options,
        part.audio_start,
        nfdate::now(),
        &cancel,
        &mut |p| match p.last_text {
            // The download of a model, before the first line.
            Some(doing) if p.fraction == 0.0 && p.segments_so_far == 0 => note(&doing),
            _ => percent(p.fraction),
        },
    )?;
    let after = Found::of(args)?.recording;
    let new: Vec<_> = after.transcripts.iter().filter(|t| !found.recording.transcripts.contains(t)).cloned().collect();
    Ok(Output::Json(object(vec![
        ("id", JsonAny::string(found.recording.id())),
        ("provider", JsonAny::string(&provider)),
        ("onThisMac", JsonAny::Bool(OnDeviceModelKind::from_id(&provider).is_some())),
        ("languages", strings(&options.language_hints)),
        ("transcripts", labels(&new)),
        ("files", strings(result.files.iter().map(|f| nf::path_string(f)))),
        ("lines", JsonAny::Int(result.segment_count as i64)),
    ])))
}
