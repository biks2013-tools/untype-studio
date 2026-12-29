//! Port of `Sources/untype-studio/Model/RecordingWorkspace.swift` — plan-024 T9.
//!
//! Everything about the recording open in the detail view: its
//! transcripts placed on the timeline, the player, the waveform, the
//! cut being prepared, and the Ask / minutes / re-transcribe jobs.
//!
//! How the Swift class is carried over:
//!
//!   * It is a GPUI entity; every change ends in `cx.notify()`. The
//!     properties Swift declares `var` without a `didSet` are public
//!     fields here (`filter_text`, `selection`, …): a view that sets one
//!     calls `cx.notify()` in the same update. Those with a `didSet` have
//!     a setter (`set_visible_transcripts`, `set_preview_cuts`).
//!   * `let player = PlayerController()` is the entity [`player`](Self::player).
//!   * A Swift `Task { … await Task.detached { work }.value … }` is a
//!     foreground task that awaits the work on the background executor;
//!     progress and tokens come back through a queue and are applied on
//!     the main thread in the order they were produced. Like Swift's
//!     tasks, these hold the workspace itself, so a copy being written
//!     when another recording is opened still ends in `on_files_changed`.
//!   * Swift's `Task.cancel()` is a `CancelFlag` given to the kit.
//!   * `minutesJobs` is the library's [`MinutesJobsModel`] entity, so the
//!     computed properties that read a job take `cx`.
//!   * `documents` is a dictionary in Swift (no order); here the
//!     transcripts keep the order they were loaded in, and lines that
//!     start at the same instant keep that order (RecordingWorkspace.swift:179–182).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use apple_av::files;
use gpui::{App, AppContext, Context, Entity, Task};
use jiff::Timestamp;
use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};
use ntakker_core::{CancelFlag, NtakkerError, RawRepresentable as _, TranscriptSegment, Uuid};
use ntakker_settings_ui::{SharedSettingsStore, UserDefaults};
use untype_studio_kit::ask::minutes_jobs::MinutesJobStart;
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::ask::studio_ask::{AskExchange, StudioAsk, StudioNotes};
use untype_studio_kit::audio::echo_cleaner::CancellationError;
use untype_studio_kit::audio::waveform_peaks::WaveformPeaks;
use untype_studio_kit::calendar::calendar_command::CalendarCommand;
use untype_studio_kit::calendar::calendar_event::CalendarEvent;
use untype_studio_kit::calendar::meeting_matcher::{MeetingMatchResult, MeetingMatcher};
use untype_studio_kit::cutting::channel_silence::ChannelSilence;
use untype_studio_kit::cutting::cut_plan::{CutPlan, CutRange};
use untype_studio_kit::cutting::recording_cut_exporter::{CutExportOptions, CutExportResult, RecordingCutExporter};
use untype_studio_kit::foundation_ext::{self as fx, Calendar};
use untype_studio_kit::library::recording::{AudioTrackRole, Recording, TranscriptFile};
use untype_studio_kit::library::trash::Trash;
use untype_studio_kit::retranscribe::retranscriber::{RetranscribeProgress, RetranscribeResult, Retranscriber};
use untype_studio_kit::search::transcript_search_index::TranscriptSearchIndex;
use untype_studio_kit::transcript::studio_metadata::{LinkedMeeting, StudioMetadata};
use untype_studio_kit::transcript::transcript_document::{TranscriptDocument, TranscriptEntry};

use crate::model::main_signal::{CloseOnDrop, Mailbox, background_with_progress};
use crate::model::minutes_jobs_model::MinutesJobsModel;
use crate::model::player_controller::PlayerController;
use crate::model::studio_environment::{StudioEnvironment, localized_description};

/// One of `speakers`: a distinct speaker of the visible transcripts.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerSummary {
    pub key: String,
    /// The raw speaker id of the transcript (`None`: labelled by source).
    pub raw: Option<String>,
    pub label: String,
    /// Lines.
    pub count: usize,
    /// Where the speaker's first line starts.
    pub first: f64,
}

/// `onFilesChanged`'s closure.
pub type OnFilesChanged = Rc<dyn Fn(Option<Vec<PathBuf>>, &mut App)>;

type ExportWork = Box<dyn FnOnce(&mut dyn FnMut(f64)) -> Result<CutExportResult, AnyError> + Send>;

pub struct RecordingWorkspace {
    recording: Recording,
    player: Entity<PlayerController>,
    /// `player.duration`, as of the last `load` (it changes nowhere else).
    player_duration: f64,

    metadata: StudioMetadata,
    metadata_error: Option<String>,
    metadata_pending: bool,
    downloading: bool,
    documents: Vec<(TranscriptFile, TranscriptDocument)>,
    visible_transcripts: BTreeSet<PathBuf>,
    entries: Vec<TranscriptEntry>,
    waveform: WaveformPeaks,
    channel_waveforms: HashMap<AudioTrackRole, WaveformPeaks>,
    is_loaded: bool,
    closed: bool,

    // Transcript pane
    pub follow_playback: bool,
    pub filter_text: String,
    pub hidden_speakers: HashSet<String>,
    pub editing_id: Option<Uuid>,
    pub last_error: Option<String>,

    // Cut
    pub selection: Option<CutRange>,
    /// The channel lane the selection was dragged on (`None`: the whole
    /// recording's strip).
    pub selection_role: Option<AudioTrackRole>,
    silence: ChannelSilence,
    cuts: Vec<CutRange>,
    preview_cuts: bool,
    /// Clean the mic of the system track's echo in the exported copy.
    pub export_removes_echo: bool,
    export_progress: Option<f64>,
    last_export: Option<CutExportResult>,
    last_export_note: Option<String>,

    // Ask
    exchanges: Vec<AskExchange>,
    pending_question: Option<String>,
    streaming_answer: String,
    ask_provider_line: Option<String>,
    ask_cancel: Option<CancelFlag>,

    // Minutes
    /// The library's minutes jobs (`nil` in Swift until the store sets it).
    pub minutes_jobs: Option<Entity<MinutesJobsModel>>,
    /// Which minutes the panel shows and writes: of the whole recording,
    /// or of one channel's lines alone (2026-11-26).
    pub minutes_scope: MinutesScope,
    saved_minutes: HashMap<MinutesScope, String>,

    // Re-transcribe
    retranscribe_progress: Option<RetranscribeProgress>,
    retranscribe_done: Option<RetranscribeResult>,
    /// `retranscribeTask`: its cancellation, while it runs.
    retranscribe_cancel: Option<CancelFlag>,

    // Meeting (calendar)
    meeting_result: Option<MeetingMatchResult>,
    meeting_error: Option<String>,
    finding_meeting: bool,

    /// Called when files of this recording changed on disk (new
    /// transcript, cut copy) so the library rescans.
    pub on_files_changed: Option<OnFilesChanged>,

    environment: StudioEnvironment,
    settings: Entity<SharedSettingsStore>,
}

impl RecordingWorkspace {
    /// `init(recording:)`.
    pub fn new(
        recording: Recording,
        environment: StudioEnvironment,
        defaults: UserDefaults,
        settings: Entity<SharedSettingsStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        // In iCloud only: read by `load`, when it has come. Until then
        // nothing is saved over it.
        let metadata_pending = environment.cloud.is_missing(&recording.metadata_url());
        let (metadata, metadata_error) =
            if metadata_pending { (StudioMetadata::default(), None) } else { Self::read_metadata(&recording) };
        let player = {
            let (environment, settings) = (environment.clone(), settings.clone());
            cx.new(|cx| PlayerController::new(&environment, defaults, settings, cx))
        };
        let visible_transcripts = recording.transcripts.iter().map(|t| t.url.clone()).collect();
        let mut workspace = RecordingWorkspace {
            recording,
            player,
            player_duration: 0.0,
            metadata,
            metadata_error,
            metadata_pending,
            downloading: false,
            documents: Vec::new(),
            visible_transcripts,
            entries: Vec::new(),
            waveform: WaveformPeaks::empty(),
            channel_waveforms: HashMap::new(),
            is_loaded: false,
            closed: false,
            follow_playback: true,
            filter_text: String::new(),
            hidden_speakers: HashSet::new(),
            editing_id: None,
            last_error: None,
            selection: None,
            selection_role: None,
            silence: ChannelSilence::new(),
            cuts: Vec::new(),
            preview_cuts: false,
            export_removes_echo: false,
            export_progress: None,
            last_export: None,
            last_export_note: None,
            exchanges: Vec::new(),
            pending_question: None,
            streaming_answer: String::new(),
            ask_provider_line: None,
            ask_cancel: None,
            minutes_jobs: None,
            minutes_scope: MinutesScope::Whole,
            saved_minutes: HashMap::new(),
            retranscribe_progress: None,
            retranscribe_done: None,
            retranscribe_cancel: None,
            meeting_result: None,
            meeting_error: None,
            finding_meeting: false,
            on_files_changed: None,
            environment,
            settings,
        };
        workspace.reload_minutes_files();
        workspace
    }

    fn read_metadata(recording: &Recording) -> (StudioMetadata, Option<String>) {
        match StudioMetadata::load(&recording.metadata_url()) {
            Ok(metadata) => (metadata, None),
            Err(error) => (StudioMetadata::default(), Some(Self::metadata_unread(recording, &error.to_string()))),
        }
    }

    fn metadata_unread(recording: &Recording, error: &str) -> String {
        format!(
            "{} could not be read ({error}); changes to speakers and timing will not be saved until it is fixed or removed.",
            fx::last_path_component(&recording.metadata_url())
        )
    }

    // MARK: - State

    /// What the panes say while files come from iCloud.
    pub const DOWNLOADING: &'static str = "Downloading from iCloud…";

    /// Files of this recording are being brought from iCloud.
    pub fn is_downloading(&self) -> bool {
        self.downloading
    }

    /// Loaded, and the player has its audio (or cannot have it).
    pub fn is_ready_to_play(&self) -> bool {
        self.is_loaded && !self.downloading
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    /// `workspace.player`.
    pub fn player(&self) -> &Entity<PlayerController> {
        &self.player
    }

    pub fn metadata(&self) -> &StudioMetadata {
        &self.metadata
    }

    pub fn metadata_error(&self) -> Option<&str> {
        self.metadata_error.as_deref()
    }

    /// The transcripts read so far, in the order they were loaded.
    pub fn documents(&self) -> &[(TranscriptFile, TranscriptDocument)] {
        &self.documents
    }

    /// Transcripts shown in the pane (and used by Ask / minutes / cut).
    pub fn visible_transcripts(&self) -> &BTreeSet<PathBuf> {
        &self.visible_transcripts
    }

    /// `visibleTranscripts = …` (its `didSet` rebuilds the entries).
    pub fn set_visible_transcripts(&mut self, visible: BTreeSet<PathBuf>, cx: &mut Context<Self>) {
        self.visible_transcripts = visible;
        self.rebuild_entries();
        cx.notify();
    }

    /// `visibleTranscripts.insert(url)` / `.remove(url)` (the picker's toggles).
    pub fn set_transcript_visible(&mut self, url: &std::path::Path, on: bool, cx: &mut Context<Self>) {
        if on {
            self.visible_transcripts.insert(url.to_path_buf());
        } else {
            self.visible_transcripts.remove(url);
        }
        self.rebuild_entries();
        cx.notify();
    }

    pub fn entries(&self) -> &[TranscriptEntry] {
        &self.entries
    }

    pub fn waveform(&self) -> &WaveformPeaks {
        &self.waveform
    }

    /// Per-channel envelopes of a split recording (mic and system lanes).
    pub fn channel_waveforms(&self) -> &HashMap<AudioTrackRole, WaveformPeaks> {
        &self.channel_waveforms
    }

    pub fn is_loaded(&self) -> bool {
        self.is_loaded
    }

    /// Ranges of one channel to replace with silence in Export Copy;
    /// heard as silence while listening (2026-10-21).
    pub fn silence(&self) -> &ChannelSilence {
        &self.silence
    }

    pub fn cuts(&self) -> &[CutRange] {
        &self.cuts
    }

    pub fn preview_cuts(&self) -> bool {
        self.preview_cuts
    }

    /// `previewCuts = …` ("Skip cuts"; its `didSet` applies the skip ranges).
    pub fn set_preview_cuts(&mut self, on: bool, cx: &mut Context<Self>) {
        self.preview_cuts = on;
        self.apply_skip_ranges(cx);
        cx.notify();
    }

    pub fn can_remove_echo(&self) -> bool {
        self.recording.tracks.iter().any(|t| t.role == AudioTrackRole::Microphone)
            && self.recording.tracks.iter().any(|t| t.role == AudioTrackRole::System)
    }

    /// Whether the channels can be examined and silenced one by one
    /// (a split recording: separate mic and system files).
    pub fn can_silence(&self) -> bool {
        self.can_remove_echo()
    }

    pub fn export_progress(&self) -> Option<f64> {
        self.export_progress
    }

    pub fn last_export(&self) -> Option<&CutExportResult> {
        self.last_export.as_ref()
    }

    /// What the last split wrote besides `last_export`.
    pub fn last_export_note(&self) -> Option<&str> {
        self.last_export_note.as_deref()
    }

    pub fn exchanges(&self) -> &[AskExchange] {
        &self.exchanges
    }

    pub fn pending_question(&self) -> Option<&str> {
        self.pending_question.as_deref()
    }

    pub fn streaming_answer(&self) -> &str {
        &self.streaming_answer
    }

    pub fn ask_provider_line(&self) -> Option<&str> {
        self.ask_provider_line.as_deref()
    }

    pub fn retranscribe_progress(&self) -> Option<&RetranscribeProgress> {
        self.retranscribe_progress.as_ref()
    }

    pub fn retranscribe_done(&self) -> Option<&RetranscribeResult> {
        self.retranscribe_done.as_ref()
    }

    /// The last lookup for this recording.
    pub fn meeting_result(&self) -> Option<&MeetingMatchResult> {
        self.meeting_result.as_ref()
    }

    pub fn meeting_error(&self) -> Option<&str> {
        self.meeting_error.as_deref()
    }

    pub fn finding_meeting(&self) -> bool {
        self.finding_meeting
    }

    pub fn audio_start(&self) -> Timestamp {
        self.metadata.audio_start.unwrap_or(self.recording.created_at)
    }

    /// `max(player.duration, waveform.duration)`.
    pub fn duration(&self) -> f64 {
        // Swift's `max(a, b)`: `b >= a ? b : a`.
        if self.waveform.duration >= self.player_duration { self.waveform.duration } else { self.player_duration }
    }

    // MARK: - Load

    /// `load() async`: the transcripts (read off the main thread), the
    /// player, then the waveforms.
    ///
    /// Not as in Swift: files that are in iCloud only are first brought to
    /// this Mac on another thread; Swift opens them on the main thread,
    /// which stops until they have come. The transcript is shown while the
    /// audio is still on its way.
    pub fn load(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let rec = self.recording.clone();
        let cloud = self.environment.cloud.clone();
        let small: Vec<PathBuf> = std::iter::once(rec.metadata_url())
            .chain(MinutesScope::ALL_CASES.iter().map(|scope| scope.url(&rec)))
            .chain(rec.transcripts.iter().map(|t| t.url.clone()))
            .filter(|file| cloud.is_missing(file))
            .collect();
        let had_missing = !small.is_empty();
        self.downloading = had_missing;
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let (transcripts, tracks, from) = (rec.transcripts.clone(), rec.tracks.clone(), cloud.clone());
            let metadata_url = rec.metadata_url();
            let (docs, metadata_came, audio_missing) = cx
                .background_spawn(async move {
                    let mut metadata_came = Ok(());
                    for file in &small {
                        let came = from.bring(file);
                        if let Err(error) = &came {
                            log::error!("iCloud: {} did not come: {error}", file.display());
                        }
                        if *file == metadata_url {
                            metadata_came = came.map_err(|e| e.to_string());
                        }
                    }
                    let docs = transcripts.into_iter().map(|t| (t.clone(), TranscriptDocument::load(t))).collect::<Vec<_>>();
                    (docs, metadata_came, tracks.iter().any(|t| from.is_missing(&t.url)))
                })
                .await;
            let open = this.update(cx, |this, cx| {
                // A workspace closed meanwhile is not shown any more; Swift
                // goes on loading it (RecordingWorkspace.swift:128–143), which
                // nothing can observe. Here it stops, so no file is opened.
                if this.closed {
                    return false;
                }
                if this.metadata_pending {
                    (this.metadata, this.metadata_error) = match metadata_came {
                        Ok(()) => Self::read_metadata(&this.recording),
                        Err(error) => (StudioMetadata::default(), Some(Self::metadata_unread(&this.recording, &error))),
                    };
                    this.metadata_pending = false;
                }
                if had_missing {
                    this.reload_minutes_files();
                }
                this.documents = docs;
                this.rebuild_entries();
                this.is_loaded = true;
                this.downloading = audio_missing;
                if !audio_missing {
                    this.open_audio(cx);
                }
                cx.notify();
                true
            });
            if !open {
                return;
            }
            if audio_missing {
                let (tracks, from) = (rec.tracks.clone(), cloud.clone());
                let came = cx
                    .background_spawn(async move {
                        tracks.iter().try_for_each(|t| {
                            from.bring(&t.url).map_err(|error| {
                                format!("{} could not be downloaded from iCloud ({error}).", fx::last_path_component(&t.url))
                            })
                        })
                    })
                    .await;
                let open = this.update(cx, |this, cx| {
                    if this.closed {
                        return false;
                    }
                    this.downloading = false;
                    cx.notify();
                    match came {
                        Ok(()) => {
                            this.open_audio(cx);
                            true
                        }
                        Err(message) => {
                            this.player.update(cx, |player, cx| player.load_failed(message, cx));
                            false
                        }
                    }
                });
                if !open {
                    return;
                }
            }
            let split = this.update(cx, |this, _| this.can_silence());
            let tracks = rec.tracks.clone();
            let (lanes, combined) = cx
                .background_spawn(async move {
                    // A detached task is never cancelled.
                    let never = CancelFlag::new();
                    if split {
                        let lanes = WaveformPeaks::load_per_track(&tracks, 2400, &never).unwrap_or_default();
                        // `Array(lanes.values)`, in a fixed order.
                        let parts: Vec<WaveformPeaks> = AudioTrackRole::ALL_CASES
                            .iter()
                            .filter_map(|role| lanes.get(role).cloned())
                            .collect();
                        let combined = WaveformPeaks::combined(&parts);
                        return (lanes, combined);
                    }
                    let urls: Vec<PathBuf> = tracks.iter().map(|t| t.url.clone()).collect();
                    (HashMap::new(), WaveformPeaks::load(&urls, 2400, None, &never).unwrap_or_else(|_| WaveformPeaks::empty()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.channel_waveforms = lanes;
                this.waveform = combined;
                cx.notify();
            });
        })
    }

    /// `await player.load(tracks:)`: the files are on this Mac.
    fn open_audio(&mut self, cx: &mut Context<Self>) {
        let delay = self.metadata.echo_delay_ms.map(|ms| ms / 1000.0);
        let tracks = self.recording.tracks.clone();
        self.player_duration = self.player.update(cx, |player, cx| {
            player.set_echo_delay_override(delay, cx);
            player.load(&tracks, cx);
            player.duration()
        });
    }

    /// The library rescanned this recording. Load transcripts that are
    /// new (a re-transcription); when `show_only` is given, show just those.
    pub fn adopt(&mut self, updated: Recording, show_only: Option<Vec<PathBuf>>, cx: &mut Context<Self>) -> Task<()> {
        if updated.id() != self.recording.id() {
            return Task::ready(());
        }
        let known: HashSet<PathBuf> = self.documents.iter().map(|(file, _)| file.url.clone()).collect();
        let added: Vec<TranscriptFile> =
            updated.transcripts.iter().filter(|t| !known.contains(&t.url)).cloned().collect();
        if !self.metadata_pending
            && !self.environment.cloud.is_missing(&updated.metadata_url())
            && let Ok(m) = StudioMetadata::load(&updated.metadata_url())
        {
            self.metadata = m;
        }
        self.recording = updated;
        cx.notify();
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let files = added.clone();
            let loaded = cx
                .background_spawn(async move {
                    files.into_iter().map(|t| (t.clone(), TranscriptDocument::load(t))).collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                for (file, doc) in loaded {
                    match this.documents.iter_mut().find(|(f, _)| *f == file) {
                        Some(slot) => slot.1 = doc,
                        None => this.documents.push((file, doc)),
                    }
                }
                match show_only {
                    Some(show_only) if !show_only.is_empty() => {
                        // By name: they are all in the recording's folder, and
                        // in a library that is a link the paths of the scan
                        // are written differently.
                        let names: HashSet<_> = show_only.iter().filter_map(|url| url.file_name()).collect();
                        let transcripts = this.recording.transcripts.iter();
                        this.visible_transcripts = transcripts
                            .filter(|t| t.url.file_name().is_some_and(|name| names.contains(name)))
                            .map(|t| t.url.clone())
                            .collect();
                    }
                    _ => this.visible_transcripts.extend(added.iter().map(|t| t.url.clone())),
                }
                this.rebuild_entries();
                cx.notify();
            });
        })
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        if let Some(cancel) = &self.ask_cancel {
            cancel.cancel();
        }
        // A minutes job is not this workspace's: it goes on.
        if let Some(cancel) = &self.retranscribe_cancel {
            cancel.cancel();
        }
        self.player.update(cx, |player, cx| player.teardown(cx));
    }

    // MARK: - Entries

    pub fn is_exact(&self, file: &TranscriptFile) -> bool {
        let name = fx::last_path_component(&file.url);
        self.metadata.exact_timing_transcripts.iter().any(|n| nf::string_equal(n, &name))
    }

    fn rebuild_entries(&mut self) {
        let mut all: Vec<TranscriptEntry> = Vec::new();
        for (file, doc) in &self.documents {
            if self.visible_transcripts.contains(&file.url) {
                all.extend(doc.entries(self.audio_start(), self.is_exact(file), self.metadata.sync_offset_sec));
            }
        }
        all.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        self.entries = all;
    }

    /// Entries after the speaker and text filters.
    pub fn shown_entries(&self) -> Vec<TranscriptEntry> {
        let folded = TranscriptSearchIndex::fold(&self.filter_text);
        let words: Vec<&str> = fx::split_where(&folded, fx::character_is_whitespace);
        self.entries
            .iter()
            .filter(|e| {
                if self.hidden_speakers.contains(&self.speaker_key(&e.segment)) {
                    return false;
                }
                if words.is_empty() {
                    return true;
                }
                let text = TranscriptSearchIndex::fold(&e.segment.text);
                words.iter().all(|w| fx::contains(&text, w))
            })
            .cloned()
            .collect()
    }

    /// The line being played: the last one that started at or before now.
    pub fn active_entry_id(&self, cx: &App) -> Option<Uuid> {
        self.active_entry_id_at(self.player.read(cx).current_time())
    }

    /// `activeEntryID` for a playback position.
    pub fn active_entry_id_at(&self, t: f64) -> Option<Uuid> {
        let (mut lo, mut hi) = (0usize, self.entries.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.entries[mid].start <= t {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 {
            return None;
        }
        let e = &self.entries[lo - 1];
        let reach = if e.start + 1.0 >= e.end { e.start + 1.0 } else { e.end };
        if t - reach < 8.0 { Some(e.id()) } else { None }
    }

    pub fn speaker_key(&self, s: &TranscriptSegment) -> String {
        match s.speaker.as_deref() {
            Some(speaker) if !speaker.is_empty() => speaker.to_string(),
            _ => format!("source:{}", s.source.raw_value()),
        }
    }

    pub fn speaker_label(&self, s: &TranscriptSegment) -> String {
        StudioAsk::speaker_label(s, &self.metadata)
    }

    /// Distinct speakers in the visible transcripts: key, raw id, lines.
    /// (Swift collects them in a dictionary and sorts by first line; two
    /// speakers whose first lines start together come in no set order
    /// there, in the order met here.)
    pub fn speakers(&self) -> Vec<SpeakerSummary> {
        let mut seen: Vec<SpeakerSummary> = Vec::new();
        for e in &self.entries {
            let k = self.speaker_key(&e.segment);
            match seen.iter_mut().find(|s| s.key == k) {
                Some(s) => s.count += 1,
                None => seen.push(SpeakerSummary {
                    key: k,
                    raw: e.segment.speaker.clone(),
                    label: self.speaker_label(&e.segment),
                    count: 1,
                    first: e.start,
                }),
            }
        }
        seen.sort_by(|a, b| a.first.partial_cmp(&b.first).unwrap_or(std::cmp::Ordering::Equal));
        seen
    }

    pub fn transcript_text(&self) -> String {
        StudioAsk::transcript_text(&self.entries, &self.metadata, self.duration())
    }

    // MARK: - Metadata edits

    fn save_metadata(&mut self, change: impl FnOnce(&mut StudioMetadata), cx: &mut Context<Self>) {
        cx.notify();
        if self.metadata_pending {
            self.last_error = Some(format!(
                "{} is still coming from iCloud; the change was not saved. Try again when it is here.",
                fx::last_path_component(&self.recording.metadata_url())
            ));
            return;
        }
        if self.metadata_error.is_some() {
            self.last_error = self.metadata_error.clone();
            return;
        }
        let mut m = self.metadata.clone();
        change(&mut m);
        match m.save(&self.recording.metadata_url()) {
            Ok(()) => {
                self.metadata = m;
                self.rebuild_entries();
            }
            Err(error) => {
                self.last_error = Some(format!(
                    "Could not save {}: {error}",
                    fx::last_path_component(&self.recording.metadata_url())
                ));
            }
        }
    }

    // MARK: - Meeting (calendar)

    /// Run the calendar command for the recording's days and match it.
    pub fn find_meeting(&mut self, cx: &mut Context<Self>) {
        if self.finding_meeting {
            return;
        }
        self.finding_meeting = true;
        self.meeting_error = None;
        let (start, length) = (self.audio_start(), self.duration());
        let name = format!("{} {}", self.recording.display_name(), self.recording.stem);
        let values = self.settings.read(cx).values().clone();
        let ignoring = MeetingMatcher::ignored_words(values.get(keys::CALENDAR_IGNORED_WORDS).map(String::as_str));
        cx.notify();
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let events = cx
                .background_spawn(async move {
                    let command = CalendarCommand::configured(&values).map_err(|e| -> AnyError { e.into() })?;
                    command.events(start, nfdate::adding_time_interval(start, length), &Calendar::current())
                })
                .await;
            this.update(cx, |this, cx| {
                match events {
                    Ok(events) => {
                        this.meeting_result =
                            Some(MeetingMatcher::r#match(start, length, Some(&name), &ignoring, &events));
                    }
                    Err(error) => {
                        this.meeting_result = None;
                        this.meeting_error = Some(localized_description(&error));
                    }
                }
                this.finding_meeting = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn link_meeting(&mut self, event: &CalendarEvent, cx: &mut Context<Self>) {
        let meeting = LinkedMeeting::from_event(event);
        self.save_metadata(|m| m.meeting = Some(meeting), cx);
    }

    pub fn unlink_meeting(&mut self, cx: &mut Context<Self>) {
        self.save_metadata(|m| m.meeting = None, cx);
    }

    pub fn rename_speaker(&mut self, raw: &str, name: &str, cx: &mut Context<Self>) {
        let trimmed = nf::trimming_whitespaces_and_newlines(name).to_string();
        self.save_metadata(
            |m| {
                if trimmed.is_empty() {
                    m.speaker_names.remove(raw);
                } else {
                    m.speaker_names.insert(raw.to_string(), trimmed);
                }
            },
            cx,
        );
    }

    /// Set the echo delay by hand (ms), or `None` to use the measured one.
    /// Saved with the recording.
    pub fn set_echo_delay_override(&mut self, ms: Option<f64>, cx: &mut Context<Self>) {
        let rounded = ms.map(|ms| (ms / 5.0).round() * 5.0);
        self.save_metadata(|m| m.echo_delay_ms = rounded, cx);
        let seconds = self.metadata.echo_delay_ms.map(|ms| ms / 1000.0);
        self.player.update(cx, |player, cx| player.set_echo_delay_override(seconds, cx));
    }

    pub fn set_sync_offset(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.save_metadata(|m| m.sync_offset_sec = (seconds * 100.0).round() / 100.0, cx);
    }

    // MARK: - Text edits

    pub fn update_text(&mut self, entry: &TranscriptEntry, text: &str, cx: &mut Context<Self>) {
        let Some(index) = self.documents.iter().position(|(file, _)| file.url == entry.transcript_url) else { return };
        let trimmed = nf::trimming_whitespaces_and_newlines(text).to_string();
        if trimmed.is_empty() || trimmed == entry.segment.text {
            return;
        }
        let (file, doc) = &mut self.documents[index];
        doc.update_text(entry.id(), &trimmed);
        if let Err(error) = doc.save() {
            self.last_error =
                Some(format!("Could not save {}: {}", fx::last_path_component(&file.url), localized_description(&error)));
        }
        self.rebuild_entries();
        cx.notify();
    }

    // MARK: - Cuts

    pub fn add_selection_as_cut(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.selection.filter(|s| s.duration() > 0.05) else { return };
        let mut ranges = self.cuts.clone();
        ranges.push(s);
        self.cuts = CutPlan::new(&ranges, self.duration()).ranges().to_vec();
        self.selection = None;
        self.apply_skip_ranges(cx);
        cx.notify();
    }

    pub fn add_cut(&mut self, r: CutRange, cx: &mut Context<Self>) {
        let mut ranges = self.cuts.clone();
        ranges.push(r);
        self.cuts = CutPlan::new(&ranges, self.duration()).ranges().to_vec();
        self.apply_skip_ranges(cx);
        cx.notify();
    }

    pub fn remove_cut(&mut self, r: CutRange, cx: &mut Context<Self>) {
        self.cuts.retain(|c| *c != r);
        self.apply_skip_ranges(cx);
        cx.notify();
    }

    pub fn clear_cuts(&mut self, cx: &mut Context<Self>) {
        self.cuts = Vec::new();
        self.apply_skip_ranges(cx);
        cx.notify();
    }

    fn apply_skip_ranges(&mut self, cx: &mut Context<Self>) {
        let ranges = if self.preview_cuts { self.cuts.iter().map(|c| c.start..=c.end).collect() } else { Vec::new() };
        self.player.update(cx, |player, cx| player.set_skip_ranges(ranges, cx));
    }

    pub fn cut_plan(&self) -> CutPlan {
        CutPlan::new(&self.cuts, self.duration())
    }

    // MARK: - Silencing one channel

    /// `silence`'s `didSet`: the player hears the same ranges as silence.
    fn silence_changed(&mut self, cx: &mut Context<Self>) {
        let silence = self.silence.clone();
        self.player.update(cx, |player, cx| player.set_silence(silence, cx));
        cx.notify();
    }

    /// Silence the selection on `role` (the channel it was dragged on,
    /// or the one chosen).
    pub fn silence_selection(&mut self, role: AudioTrackRole, cx: &mut Context<Self>) {
        let Some(s) = self.selection.filter(|s| s.duration() > 0.01) else { return };
        self.silence.add(s, role, self.duration());
        self.silence_changed(cx);
        self.selection = None;
        self.selection_role = None;
    }

    /// Silence `role` over the whole recording.
    pub fn silence_whole_track(&mut self, role: AudioTrackRole, cx: &mut Context<Self>) {
        let duration = self.duration();
        self.silence.add(CutRange::new(0.0, duration), role, duration);
        self.silence_changed(cx);
    }

    pub fn remove_silence(&mut self, r: CutRange, role: AudioTrackRole, cx: &mut Context<Self>) {
        self.silence.remove(r, role);
        self.silence_changed(cx);
    }

    pub fn clear_silences(&mut self, cx: &mut Context<Self>) {
        self.silence.clear();
        self.silence_changed(cx);
    }

    /// Whether Export Copy has anything to do.
    pub fn has_edits(&self) -> bool {
        !self.cuts.is_empty() || !self.silence.is_empty() || (self.export_removes_echo && self.can_remove_echo())
    }

    pub fn export_cut(&mut self, cx: &mut Context<Self>) {
        let remove_echo = self.export_removes_echo && self.can_remove_echo();
        if self.export_progress.is_some() || !self.has_edits() {
            return;
        }
        let (rec, plan, start, meta) = (self.recording.clone(), self.cut_plan(), self.audio_start(), self.metadata.clone());
        let echo_settings = self.player.read(cx).echo_settings();
        let silence = self.silence.clone();
        let entries_by_file = self.placed_entries();
        self.run_export(
            Box::new(move |progress| {
                RecordingCutExporter::export(
                    &rec,
                    &plan,
                    &entries_by_file,
                    start,
                    &meta,
                    &CutExportOptions { remove_echo, echo_settings, silence, ..CutExportOptions::default() },
                    nfdate::now(),
                    // The export task is never cancelled in Swift.
                    &CancelFlag::new(),
                    progress,
                )
            }),
            cx,
        );
    }

    /// Write a new recording from `range` of this one (the whole of it
    /// when `None`), with every track or `only_role`'s only (2026-11-22).
    /// Cuts are not applied; silenced ranges are written silent.
    pub fn new_recording(&mut self, range: Option<CutRange>, only_role: Option<AudioTrackRole>, cx: &mut Context<Self>) {
        if self.export_progress.is_some() || !(range.is_some() || only_role.is_some()) {
            return;
        }
        if let Some(range) = range
            && range.duration() <= 0.05
        {
            return;
        }
        let (rec, start, meta, length) =
            (self.recording.clone(), self.audio_start(), self.metadata.clone(), self.duration());
        let silence = self.silence.clone();
        let entries_by_file = self.placed_entries();
        self.run_export(
            Box::new(move |progress| {
                RecordingCutExporter::extract(
                    &rec,
                    range,
                    only_role,
                    length,
                    &entries_by_file,
                    start,
                    &meta,
                    &silence,
                    nfdate::now(),
                    progress,
                )
            }),
            cx,
        );
    }

    /// Write two new recordings, one with the microphone track and its
    /// lines and one with the system track and its lines (2026-11-26):
    /// the two sides were different conversations. This recording is
    /// not changed. Each new recording takes that channel's minutes, when
    /// they were written, as its own.
    pub fn split_channels(&mut self, cx: &mut Context<Self>) {
        if self.export_progress.is_some() || !self.can_silence() {
            return;
        }
        let (rec, start, meta, length) =
            (self.recording.clone(), self.audio_start(), self.metadata.clone(), self.duration());
        let silence = self.silence.clone();
        let entries_by_file = self.placed_entries();
        self.export_progress = Some(0.0);
        self.last_export = None;
        self.last_export_note = None;
        cx.notify();
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let progress_of = this.clone();
            let results = background_with_progress(
                cx,
                move |progress: &mut dyn FnMut(f64)| -> Result<Vec<CutExportResult>, AnyError> {
                    let mut out: Vec<CutExportResult> = Vec::new();
                    for (i, role) in [AudioTrackRole::Microphone, AudioTrackRole::System].into_iter().enumerate() {
                        let result = RecordingCutExporter::extract(
                            &rec,
                            None,
                            Some(role),
                            length,
                            &entries_by_file,
                            start,
                            &meta,
                            &silence,
                            nfdate::now(),
                            &mut |p| progress((i as f64 + p) / 2.0),
                        )?;
                        // The channel's minutes describe exactly the copy.
                        let scope =
                            if role == AudioTrackRole::Microphone { MinutesScope::Microphone } else { MinutesScope::System };
                        let from = scope.url(&rec);
                        let to = fx::appending_path_component(
                            &result.folder,
                            &format!("{}.minutes.md", result.recording_stem),
                        );
                        if nf::file_exists(&from) && !nf::file_exists(&to) {
                            let _ = files::copy_item(&from, &to);
                        }
                        out.push(result);
                    }
                    Ok(out)
                },
                move |p, cx| {
                    progress_of.update(cx, |this, cx| {
                        if this.export_progress.is_some() {
                            this.export_progress = Some(p);
                            cx.notify();
                        }
                    });
                },
            )
            .await;
            this.update(cx, |this, cx| {
                match results {
                    Ok(results) => {
                        this.last_export = results.last().cloned();
                        if let Some(mic) = results.first() {
                            this.last_export_note = Some(format!(
                                "The microphone side is in {}.",
                                fx::last_path_component(&mic.folder)
                            ));
                        }
                        this.files_changed(None, cx);
                    }
                    Err(error) => this.last_error = Some(format!("Split failed: {}", localized_description(&error))),
                }
                this.export_progress = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Every transcript's lines as the user sees them placed.
    pub fn placed_entries(&self) -> HashMap<TranscriptFile, Vec<TranscriptEntry>> {
        self.documents
            .iter()
            .map(|(file, doc)| {
                (file.clone(), doc.entries(self.audio_start(), self.is_exact(file), self.metadata.sync_offset_sec))
            })
            .collect()
    }

    fn run_export(&mut self, work: ExportWork, cx: &mut Context<Self>) {
        self.export_progress = Some(0.0);
        self.last_export = None;
        self.last_export_note = None;
        cx.notify();
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let progress_of = this.clone();
            let result = background_with_progress(cx, work, move |p, cx| {
                progress_of.update(cx, |this, cx| {
                    if this.export_progress.is_some() {
                        this.export_progress = Some(p);
                        cx.notify();
                    }
                });
            })
            .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(result) => {
                        this.last_export = Some(result);
                        this.files_changed(None, cx);
                    }
                    Err(error) => this.last_error = Some(format!("Export failed: {}", localized_description(&error))),
                }
                this.export_progress = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// `onFilesChanged?(showOnly)`.
    fn files_changed(&self, show_only: Option<Vec<PathBuf>>, cx: &mut Context<Self>) {
        if let Some(on_files_changed) = self.on_files_changed.clone() {
            on_files_changed(show_only, cx);
        }
    }

    /// Before a track file is removed or replaced: store the audio start
    /// in `studio.json` if it is only known from the files' creation
    /// dates, so the recording keeps its start time.
    pub fn pin_audio_start(&mut self, cx: &mut Context<Self>) {
        if self.metadata.audio_start.is_some() || self.metadata_error.is_some() {
            return;
        }
        let start = self.audio_start();
        self.save_metadata(|m| m.audio_start = Some(start), cx);
    }

    // MARK: - Ask

    pub fn is_asking(&self) -> bool {
        self.pending_question.is_some()
    }

    pub fn ask(&mut self, question: &str, cx: &mut Context<Self>) {
        let q = nf::trimming_whitespaces_and_newlines(question).to_string();
        if q.is_empty() || self.is_asking() {
            return;
        }
        let cancel = CancelFlag::new();
        let stream = match StudioAsk::ask(
            &q,
            &self.transcript_text(),
            &self.recording.display_name(),
            self.audio_start(),
            self.duration(),
            &self.exchanges,
            &(self.environment.ask_environment)(),
            &cancel,
        ) {
            Ok(stream) => stream,
            Err(error) => {
                self.last_error = Some(Self::describe_ntakker(&error));
                cx.notify();
                return;
            }
        };
        self.ask_provider_line = Some(format!("{} · {}", stream.provider.display_name(), stream.model));
        self.pending_question = Some(q.clone());
        self.streaming_answer = String::new();
        self.ask_cancel = Some(cancel);
        cx.notify();

        let (provider, model) = (stream.provider.raw_value().to_string(), stream.model.clone());
        let mailbox = Mailbox::<Result<String, AnyError>>::new();
        {
            let (mailbox, tokens) = (mailbox.clone(), stream.tokens);
            cx.background_spawn(async move {
                let _close = CloseOnDrop(mailbox.clone());
                // `for try await token in stream.tokens`
                for item in tokens {
                    let failed = item.is_err();
                    mailbox.post(item);
                    if failed {
                        break;
                    }
                }
            })
            .detach();
        }
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let mut failure: Option<AnyError> = None;
            while let Some(item) = mailbox.next().await {
                match item {
                    Ok(token) => this.update(cx, |this, cx| {
                        this.streaming_answer.push_str(&token);
                        cx.notify();
                    }),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            this.update(cx, |this, cx| {
                match failure {
                    None => {
                        let x = AskExchange::new(q, this.streaming_answer.clone(), nfdate::now());
                        this.exchanges.push(x.clone());
                        let _ = StudioNotes::append_exchange(&x, &provider, &model, &this.recording.studio_qa_url());
                    }
                    Some(error) if error.is::<CancellationError>() => {}
                    Some(error) => this.last_error = Some(format!("Ask failed: {}", Self::describe(&error))),
                }
                this.pending_question = None;
                this.streaming_answer = String::new();
                this.ask_cancel = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn stop_asking(&mut self) {
        if let Some(cancel) = &self.ask_cancel {
            cancel.cancel();
        }
    }

    // MARK: - Minutes

    fn job_id(&self, scope: MinutesScope) -> String {
        scope.job_id(&self.recording.id())
    }

    pub fn minutes_url(&self) -> PathBuf {
        self.minutes_scope.url(&self.recording)
    }

    pub fn minutes_generating(&self, cx: &App) -> bool {
        self.is_minutes_running(self.minutes_scope, cx)
    }

    /// The text being received while a job runs, else the saved minutes.
    pub fn minutes(&self, cx: &App) -> String {
        let id = self.job_id(self.minutes_scope);
        if let Some(jobs) = &self.minutes_jobs
            && let Some(job) = jobs.read(cx).jobs().job(&id)
            && job.is_running()
        {
            return job.text().to_string();
        }
        self.saved_minutes.get(&self.minutes_scope).cloned().unwrap_or_default()
    }

    /// Why the last attempt failed, until dismissed or started again.
    pub fn minutes_error(&self, cx: &App) -> Option<String> {
        let id = self.job_id(self.minutes_scope);
        self.minutes_jobs.as_ref()?.read(cx).jobs().job(&id)?.error().map(str::to_string)
    }

    /// The scopes this recording's lines allow: one channel's minutes
    /// need lines of both channels (else they are the whole).
    pub fn minutes_scopes(&self) -> Vec<MinutesScope> {
        let has = |source| self.entries.iter().any(|e| e.segment.source == source);
        if has(ntakker_core::SourceTag::Microphone) && has(ntakker_core::SourceTag::System) {
            MinutesScope::ALL_CASES.to_vec()
        } else {
            vec![MinutesScope::Whole]
        }
    }

    /// The lines the shown minutes are written from.
    pub fn minutes_entries(&self) -> Vec<TranscriptEntry> {
        self.minutes_scope.entries(&self.entries)
    }

    pub fn is_minutes_running(&self, scope: MinutesScope, cx: &App) -> bool {
        let id = self.job_id(scope);
        self.minutes_jobs.as_ref().is_some_and(|jobs| jobs.read(cx).jobs().is_running(&id))
    }

    pub fn has_minutes(&self, scope: MinutesScope) -> bool {
        !self.saved_minutes.get(&scope).map(String::as_str).unwrap_or("").is_empty()
    }

    fn reload_minutes_files(&mut self) {
        for scope in MinutesScope::ALL_CASES {
            let url = scope.url(&self.recording);
            // One that is in iCloud only is read again when it has come (`load`).
            let text = if self.environment.cloud.is_missing(&url) {
                String::new()
            } else {
                nf::string_with_contents_of_file(&url).unwrap_or_default()
            };
            self.saved_minutes.insert(scope, text);
        }
    }

    /// Read the minutes files again (a job just wrote one).
    pub fn reload_minutes(&mut self, cx: &mut Context<Self>) {
        self.reload_minutes_files();
        cx.notify();
    }

    pub fn generate_minutes(&mut self, language: Option<&str>, cx: &mut Context<Self>) {
        let Some(jobs) = self.minutes_jobs.clone() else { return };
        if self.minutes_generating(cx) {
            return;
        }
        let scope = self.minutes_scope;
        let lines = self.minutes_entries();
        if lines.is_empty() {
            return;
        }
        let name = if scope == MinutesScope::Whole {
            self.recording.display_name()
        } else {
            format!("{} ({})", self.recording.display_name(), scope.label())
        };
        let cancel = CancelFlag::new();
        let stream = match StudioAsk::minutes(
            &StudioAsk::transcript_text(&lines, &self.metadata, self.duration()),
            &self.recording.display_name(),
            self.audio_start(),
            self.duration(),
            language,
            scope,
            &(self.environment.ask_environment)(),
            &cancel,
        ) {
            Ok(stream) => stream,
            Err(error) => {
                self.last_error = Some(Self::describe_ntakker(&error));
                cx.notify();
                return;
            }
        };
        self.ask_provider_line = Some(format!("{} · {}", stream.provider.display_name(), stream.model));
        let start = MinutesJobStart::new(
            self.job_id(scope),
            name,
            scope.url(&self.recording),
            stream.tokens,
            cancel,
            stream.provider.raw_value(),
            stream.model,
        )
        .recording_id(self.recording.id())
        .describe(Self::describe);
        jobs.update(cx, |jobs, cx| jobs.start(start, cx));
        cx.notify();
    }

    pub fn stop_minutes(&mut self, cx: &mut Context<Self>) {
        let id = self.job_id(self.minutes_scope);
        if let Some(jobs) = self.minutes_jobs.clone() {
            jobs.update(cx, |jobs, cx| jobs.stop(&id, cx));
        }
    }

    pub fn dismiss_minutes_error(&mut self, cx: &mut Context<Self>) {
        let id = self.job_id(self.minutes_scope);
        if let Some(jobs) = self.minutes_jobs.clone() {
            jobs.update(cx, |jobs, cx| jobs.dismiss_error(&id, cx));
        }
        cx.notify();
    }

    /// Move the shown minutes' file to the Trash (Put Back restores it).
    pub fn delete_minutes(&mut self, cx: &mut Context<Self>) {
        if self.minutes_generating(cx) {
            return;
        }
        let url = self.minutes_url();
        if !nf::file_exists(&url) {
            return;
        }
        match Trash::move_(&url) {
            Ok(_) => {
                self.dismiss_minutes_error(cx);
                self.reload_minutes(cx);
                self.files_changed(None, cx);
            }
            Err(error) => {
                self.last_error =
                    Some(format!("Could not move {} to the Trash: {error}", fx::last_path_component(&url)));
            }
        }
        cx.notify();
    }

    // MARK: - Re-transcribe

    pub fn is_retranscribing(&self) -> bool {
        self.retranscribe_cancel.is_some()
    }

    pub fn retranscribe(&mut self, provider_id: &str, languages: &[String], cx: &mut Context<Self>) {
        if self.retranscribe_cancel.is_some() {
            return;
        }
        let cancel = CancelFlag::new();
        let (provider, options) = match (self.environment.make_provider)(provider_id, languages, &cancel) {
            Ok(built) => built,
            Err(error) => {
                self.last_error = Some(Self::describe(&error));
                cx.notify();
                return;
            }
        };
        let (rec, start) = (self.recording.clone(), self.audio_start());
        self.retranscribe_done = None;
        self.retranscribe_progress = Some(RetranscribeProgress::new(0.0, 0, None));
        self.retranscribe_cancel = Some(cancel.clone());
        cx.notify();
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let progress_of = this.clone();
            let result = background_with_progress(
                cx,
                move |progress: &mut dyn FnMut(RetranscribeProgress)| {
                    Retranscriber::run(&rec, provider.as_ref(), &options, start, nfdate::now(), &cancel, progress)
                },
                move |p, cx| {
                    progress_of.update(cx, |this, cx| {
                        if this.retranscribe_cancel.is_some() {
                            this.retranscribe_progress = Some(p);
                            cx.notify();
                        }
                    });
                },
            )
            .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(result) => {
                        let files = result.files.clone();
                        this.retranscribe_done = Some(result);
                        this.files_changed(Some(files), cx);
                    }
                    Err(error) if error.is::<CancellationError>() => {}
                    Err(error) => {
                        this.last_error = Some(format!("Re-transcription failed: {}", Self::describe(&error)));
                    }
                }
                this.retranscribe_cancel = None;
                this.retranscribe_progress = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel_retranscribe(&mut self) {
        if let Some(cancel) = &self.retranscribe_cancel {
            cancel.cancel();
        }
    }

    /// `static func describe(_ error: Error) -> String`: an
    /// `NtakkerError`'s `description`, else the `localizedDescription`.
    pub fn describe(error: &AnyError) -> String {
        if let Some(e) = error.downcast_ref::<NtakkerError>() {
            return Self::describe_ntakker(e);
        }
        error.to_string()
    }

    fn describe_ntakker(error: &NtakkerError) -> String {
        error.to_string()
    }
}
