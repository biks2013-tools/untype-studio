//! Port of `Sources/untype-studio/Model/LibraryStore.swift` — plan-024 T9.
//!
//! The library: which folder, the recordings in it, the transcript
//! search, and which recording is selected.
//!
//! Library folder. The library is the shared recordings folder
//! (`UNTYPE_STUDIO_RECORDINGS_DIR` in `~/.tool-agents/untype-studio/.env`), followed
//! live. On first launch a folder chosen before is carried over once: the
//! studio's own old setting (`studio.libraryFolder`), else ntakker's
//! recording folder (`com.ntakker-cli.ui.outputFolder` in the
//! `com.giorgosmarinos.ntakker` / `com.local.ntakker` defaults); when
//! nothing is set, the app asks the user to choose a folder — there is no
//! silent default.
//!
//! The store is a GPUI entity (`Entity<LibraryStore>`); views observe it
//! (`cx.observe(&store, …)`) and every change ends in `cx.notify()`.
//!
//! How the parts around the open recording are carried over:
//!   * `workspace` is an `Entity<RecordingWorkspace>`; `minutesJobs` an
//!     `Entity<MinutesJobsModel>` whose `MinutesJobEnded` event is Swift's
//!     `onFinished`.
//!   * The `async` file operations (`rename`, `moveToTrash`, `removeTrack`,
//!     `writeSilence`, `applyCuts`) return the `Task` that ends when Swift's
//!     `await` would return. They read the open workspace, so they are
//!     called from the store's side (a view's handler), never from inside
//!     an update of the workspace.
//!   * What the app takes from the process (the player's engine, the Ask
//!     environment, the echo settings in the shared file) comes from a
//!     [`StudioEnvironment`], so tests give their own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apple_av::files;
use gpui::{App, AppContext, Context, Entity, Global, Task, WeakEntity, Window};
use jiff::Timestamp;
use native_look::prelude::*;
use ntakker_core::config::shared_settings::keys;
use ntakker_core::CancelFlag;
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};
use ntakker_settings_ui::{SharedSettingsStore, UserDefaults};
use untype_studio_kit::ask::minutes_scope::MinutesScope;
use untype_studio_kit::cutting::channel_silence::ChannelSilence;
use untype_studio_kit::cutting::recording_cut_exporter::RecordingCutExporter;
use untype_studio_kit::foundation_ext::{self as fx, TimeZone};
use untype_studio_kit::joining::recording_joiner::{JoinPart, JoinPlan, RecordingJoiner};
use untype_studio_kit::library::recording::{AudioTrackRole, Recording, RecordingKind};
use untype_studio_kit::library::recording_file_ops::{RecordingFileOps, RenameTarget};
use untype_studio_kit::library::recording_library_scanner::RecordingLibraryScanner;
use untype_studio_kit::library::recording_naming::RecordingNaming;
use untype_studio_kit::library::cloud::Cloud;
use untype_studio_kit::search::transcript_search_index::{NotIndexed, SearchHit, TranscriptSearchIndex};
use untype_studio_kit::transcript::studio_metadata::StudioMetadata;

use crate::foundation_bridge as fb;
use crate::model::main_signal::background_with_progress;
use crate::model::minutes_jobs_model::{MinutesJobEnded, MinutesJobsModel};
use crate::model::recording_workspace::RecordingWorkspace;
use crate::model::studio_environment::{StudioEnvironment, localized_description};

/// `LibraryStore.launchFolder`: the folder given on the command line
/// (`untype-studio <folder>`), set by `StudioMain` before the app starts.
static LAUNCH_FOLDER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// What a recording's minutes are doing, for its sidebar row
/// (`minutesJobs.jobs(ofRecording:)`, LibrarySidebar.swift:281–290).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MinutesRowState {
    /// No job.
    None,
    /// A job is running.
    Running,
    /// Jobs exist and none is running: writing the minutes failed.
    Failed,
}

/// `LibraryStore.RenameSource`: where a name for a recording can be taken
/// from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenameSource {
    Minutes,
    Meeting,
}

impl RenameSource {
    pub const ALL_CASES: [RenameSource; 2] = [RenameSource::Minutes, RenameSource::Meeting];

    pub fn raw_value(self) -> &'static str {
        match self {
            RenameSource::Minutes => "minutes",
            RenameSource::Meeting => "meeting",
        }
    }

    pub fn menu_title(self) -> &'static str {
        match self {
            RenameSource::Minutes => "Rename After Minutes…",
            RenameSource::Meeting => "Rename After Linked Meeting…",
        }
    }
}

/// What the store reads its preferences from: `UserDefaults.standard` and
/// ntakker's two suites in the app, throwaway suites in tests.
#[derive(Clone)]
pub struct LibraryDefaults {
    /// `UserDefaults.standard`.
    pub standard: UserDefaults,
    /// `UserDefaults(suiteName:)` of `ntakkerDefaultsSuite` and
    /// `legacyNtakkerDefaultsSuite`, in that order.
    pub ntakker_suites: Vec<Option<UserDefaults>>,
}

impl LibraryDefaults {
    /// The app's.
    pub fn standard() -> Self {
        LibraryDefaults {
            standard: UserDefaults::standard(),
            ntakker_suites: vec![
                UserDefaults::suite(LibraryStore::RECORDER_DEFAULTS_SUITE),
                UserDefaults::suite(LibraryStore::LEGACY_RECORDER_DEFAULTS_SUITE),
            ],
        }
    }
}

/// `LibraryStore.current`.
struct CurrentLibrary(Entity<LibraryStore>);

impl Global for CurrentLibrary {}

pub struct LibraryStore {
    root: Option<PathBuf>,
    focus_folders: Vec<PathBuf>,
    opened_launch_recording: bool,
    recordings: Vec<Recording>,
    is_scanning: bool,
    indexed_lines: usize,
    /// Transcripts the search does not know yet: they are in iCloud only.
    not_indexed: usize,
    /// Brings them one by one; a rescan starts it again.
    indexing: Option<Task<()>>,

    query: String,
    hits: Vec<SearchHit>,
    searching: bool,

    shown_kind: RecordingKind,
    selection: BTreeSet<String>,
    workspace: Option<Entity<RecordingWorkspace>>,
    /// Minutes being written, per recording; they outlive the open
    /// recording's workspace. (2026-11-26)
    minutes_jobs: Entity<MinutesJobsModel>,

    index: Arc<TranscriptSearchIndex>,
    search_task: Option<Task<()>>,
    pending_seek: Option<PendingSeek>,

    /// The last rename / Move to Trash that failed, for the alert.
    pub file_op_error: Option<String>,
    /// The recording the rename sheet is open for.
    pub rename_request: Option<Recording>,
    /// The recordings the Move to Trash confirmation is asking about.
    pub trash_request: Vec<Recording>,
    /// The name the rename sheet proposes instead of the current one (a
    /// name taken from the meeting or the minutes).
    pub rename_suggestion: Option<String>,

    job_progress: Option<f64>,
    job_label: Option<String>,

    /// The join of the selected recordings, when two or more are selected.
    join_plan: Option<JoinPlan>,
    join_plan_error: Option<String>,
    join_preparing: bool,
    join_progress: Option<f64>,
    join_error: Option<String>,
    join_prepare_task: Option<Task<()>>,

    /// Counts the changes of the selection and of the recordings: what the
    /// menu bar's enabled states depend on.
    revision: u64,

    defaults: LibraryDefaults,
    settings: Entity<SharedSettingsStore>,
    environment: StudioEnvironment,
}

/// `pendingSeek`: the line a search hit asked for, in a recording that is
/// not open yet.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingSeek {
    pub id: String,
    pub time: f64,
    pub transcript: Option<PathBuf>,
}

impl LibraryStore {
    pub const FOLDER_KEY: &'static str = "studio.libraryFolder";
    pub const RECORDER_DEFAULTS_SUITE: &'static str = "com.giorgosmarinos.ntakker";
    /// ntakker's bundle id before the public release; its preferences
    /// still hold the folder until ntakker has run once under the new id.
    pub const LEGACY_RECORDER_DEFAULTS_SUITE: &'static str = "com.local.ntakker";
    pub const RECORDER_FOLDER_KEY: &'static str = "com.ntakker-cli.ui.outputFolder";
    /// `"library.shownKind"`.
    pub const SHOWN_KIND_KEY: &'static str = "library.shownKind";
    /// The pause after the last keystroke before the transcripts are searched.
    pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);
    /// The most transcript lines a search shows.
    pub const SEARCH_LIMIT: i64 = 300;

    // MARK: - launchFolder

    pub fn launch_folder() -> Option<PathBuf> {
        LAUNCH_FOLDER.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_launch_folder(folder: Option<PathBuf>) {
        *LAUNCH_FOLDER.lock().unwrap_or_else(|e| e.into_inner()) = folder;
    }

    // MARK: - init

    /// `LibraryStore()` as the app makes it: the user's defaults and the
    /// app's shared settings store. Becomes `LibraryStore.current`.
    pub fn new_current(cx: &mut App) -> Entity<LibraryStore> {
        let settings = SharedSettingsStore::shared(cx);
        Self::install_with(LibraryDefaults::standard(), settings, StudioEnvironment::app(), cx)
    }

    /// `LibraryStore()` over the given defaults and settings store; becomes
    /// `LibraryStore.current` and follows the shared recordings folder.
    pub fn install(
        defaults: LibraryDefaults,
        settings: Entity<SharedSettingsStore>,
        cx: &mut App,
    ) -> Entity<LibraryStore> {
        Self::install_with(defaults, settings, StudioEnvironment::app(), cx)
    }

    /// `install` with what the open recording takes from the process
    /// given (tests: an offline player, a scripted Ask provider).
    pub fn install_with(
        defaults: LibraryDefaults,
        settings: Entity<SharedSettingsStore>,
        environment: StudioEnvironment,
        cx: &mut App,
    ) -> Entity<LibraryStore> {
        let store = cx.new(|cx| {
            // `.onChange(of: SharedSettingsStore.shared.string(recordingsDir))`
            // (ContentView.swift:44): followed here, so it holds for every window.
            cx.observe(&settings, |this: &mut LibraryStore, _, cx| this.follow_shared_folder(cx)).detach();
            LibraryStore::new(defaults, settings.clone(), environment, cx)
        });
        cx.set_global(CurrentLibrary(store.clone()));
        store
    }

    /// The app's one library (for the app delegate's quit check).
    pub fn current(cx: &App) -> Option<Entity<LibraryStore>> {
        cx.try_global::<CurrentLibrary>().map(|c| c.0.clone())
    }

    fn new(
        defaults: LibraryDefaults,
        settings: Entity<SharedSettingsStore>,
        environment: StudioEnvironment,
        cx: &mut Context<Self>,
    ) -> Self {
        let listens = environment.listens;
        let minutes_jobs = cx.new(|cx| MinutesJobsModel::new(listens, cx));
        // minutesJobs.onFinished = { [weak self] job, saved in … }
        cx.subscribe(&minutes_jobs, |this: &mut LibraryStore, _, event: &MinutesJobEnded, cx| {
            let job = &event.0;
            if !job.saved {
                return;
            }
            if let Some(ws) = this.workspace.clone()
                && ws.read(cx).recording().id() == job.recording_id
            {
                ws.update(cx, |ws, cx| ws.reload_minutes(cx));
            }
            // The sidebar's "has minutes" mark.
            this.rescan(cx).detach();
        })
        .detach();
        // The rows' "minutes…" mark and the quit question follow the jobs.
        cx.observe(&minutes_jobs, |_, _, cx| cx.notify()).detach();
        let shown_kind = defaults
            .standard
            .string(Self::SHOWN_KIND_KEY)
            .and_then(|raw| [RecordingKind::Meeting, RecordingKind::Video].into_iter().find(|k| k.raw_value() == raw))
            .unwrap_or(RecordingKind::Meeting);
        let mut store = LibraryStore {
            root: None,
            focus_folders: Vec::new(),
            opened_launch_recording: false,
            recordings: Vec::new(),
            is_scanning: false,
            indexed_lines: 0,
            not_indexed: 0,
            indexing: None,
            query: String::new(),
            hits: Vec::new(),
            searching: false,
            shown_kind,
            selection: BTreeSet::new(),
            workspace: None,
            minutes_jobs,
            index: Arc::new(TranscriptSearchIndex::new()),
            search_task: None,
            pending_seek: None,
            file_op_error: None,
            rename_request: None,
            trash_request: Vec::new(),
            rename_suggestion: None,
            job_progress: None,
            job_label: None,
            join_plan: None,
            join_plan_error: None,
            join_preparing: false,
            join_progress: None,
            join_error: None,
            join_prepare_task: None,
            revision: 0,
            defaults,
            settings,
            environment,
        };
        if let Some(folder) = Self::launch_folder() {
            store.root = Some(nf::deleting_last_path_component(&folder));
            store.focus_folders = vec![folder];
            return store;
        }
        // plan-025: the library is the shared recordings folder
        // (UNTYPE_STUDIO_RECORDINGS_DIR in ~/.tool-agents/untype-studio/.env), the one
        // ntakker records into. Carry over a folder chosen before, once.
        if store.settings.read(cx).string(keys::RECORDINGS_DIR).is_none() {
            let mut previous: Vec<Option<String>> = vec![store.defaults.standard.string(Self::FOLDER_KEY)];
            previous.extend(
                store.defaults.ntakker_suites.iter().map(|d| d.as_ref().and_then(|d| d.string(Self::RECORDER_FOLDER_KEY))),
            );
            if let Some(folder) = previous.into_iter().flatten().find(|f| !f.is_empty()) {
                let settings = store.settings.clone();
                SharedSettingsStore::set_in(&settings, keys::RECORDINGS_DIR, Some(&folder), cx);
            }
        }
        store.root = store.settings.read(cx).string(keys::RECORDINGS_DIR).map(|p| nf::file_url_with_path(&p));
        store
    }

    // MARK: - State

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// One-folder mode: the app was started on a recording's folder. Only
    /// these folders are scanned, not a library: the given folder, and the
    /// folders next to it whose name starts with its name (the copies the
    /// studio writes: `…-clean-…`, `…-cut-…`, `…-part-…`). `root` is then
    /// the folder that holds them, so a recording's folder can be renamed
    /// and copies land where they always do. The shared recordings-folder
    /// setting is neither read nor changed.
    pub fn focus_folders(&self) -> &[PathBuf] {
        &self.focus_folders
    }

    pub fn is_focused(&self) -> bool {
        !self.focus_folders.is_empty()
    }

    pub fn recordings(&self) -> &[Recording] {
        &self.recordings
    }

    pub fn is_scanning(&self) -> bool {
        self.is_scanning
    }

    /// Transcripts the search does not know yet: they are in iCloud only.
    pub fn not_indexed(&self) -> usize {
        self.not_indexed
    }

    pub fn indexed_lines(&self) -> usize {
        self.indexed_lines
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// `query = …` (its `didSet` schedules the search).
    pub fn set_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.query = query.into();
        self.schedule_search(cx);
        cx.notify();
    }

    pub fn hits(&self) -> &[SearchHit] {
        &self.hits
    }

    pub fn searching(&self) -> bool {
        self.searching
    }

    /// Which recordings the sidebar lists: the meetings, or the videos
    /// untype digested (2026-11-27). Remembered across launches.
    pub fn shown_kind(&self) -> RecordingKind {
        self.shown_kind
    }

    pub fn set_shown_kind(&mut self, kind: RecordingKind, cx: &mut Context<Self>) {
        self.shown_kind = kind;
        self.defaults.standard.set_string(Self::SHOWN_KIND_KEY, kind.raw_value());
        let kept: BTreeSet<String> = self
            .selection
            .iter()
            .filter(|id| self.recordings.iter().find(|r| &r.id() == *id).map(|r| r.kind) == Some(kind))
            .cloned()
            .collect();
        if kept != self.selection {
            self.set_selection(kept, cx);
        }
        cx.notify();
    }

    /// The recordings of the kind the sidebar lists.
    pub fn shown_recordings(&self) -> Vec<Recording> {
        self.recordings.iter().filter(|r| r.kind == self.shown_kind).cloned().collect()
    }

    /// The search hits in recordings of the kind the sidebar lists.
    pub fn shown_hits(&self) -> Vec<SearchHit> {
        let ids: BTreeSet<String> =
            self.recordings.iter().filter(|r| r.kind == self.shown_kind).map(|r| r.id()).collect();
        self.hits.iter().filter(|h| ids.contains(&h.recording_id)).cloned().collect()
    }

    pub fn count(&self, kind: RecordingKind) -> usize {
        self.recordings.iter().filter(|r| r.kind == kind).count()
    }

    /// The recordings selected in the sidebar. One opens in the detail
    /// view; several show the join panel.
    pub fn selection(&self) -> &BTreeSet<String> {
        &self.selection
    }

    /// `selection = …` with its `didSet`.
    pub fn set_selection(&mut self, selection: BTreeSet<String>, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.selection, selection);
        // A recording opened from elsewhere (the launch folder, a copy
        // just written) shows its own kind's list.
        if self.selection.len() == 1
            && let Some(kind) =
                self.recordings.iter().find(|r| Some(&r.id()) == self.selection.first()).map(|r| r.kind)
            && kind != self.shown_kind
        {
            self.set_shown_kind(kind, cx);
        }
        let old_id = if old.len() == 1 { old.first().cloned() } else { None };
        if self.selected_id() != old_id {
            self.open_selected(cx);
        }
        if self.selection != old {
            self.prepare_join(cx);
            self.revision += 1;
        }
        cx.notify();
    }

    /// The one selected recording (`None` when none or several are).
    pub fn selected_id(&self) -> Option<String> {
        if self.selection.len() == 1 { self.selection.first().cloned() } else { None }
    }

    pub fn set_selected_id(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.set_selection(id.into_iter().collect(), cx);
    }

    /// The open recording (one is selected).
    pub fn workspace(&self) -> Option<&Entity<RecordingWorkspace>> {
        self.workspace.as_ref()
    }

    /// The selected recordings, oldest first.
    pub fn selected_recordings(&self) -> Vec<Recording> {
        let mut selected: Vec<Recording> =
            self.recordings.iter().filter(|r| self.selection.contains(&r.id())).cloned().collect();
        selected.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        selected
    }

    /// The other parts of `recording`'s session (same folder, same stem
    /// without `.partNN`), itself included, when it has any.
    pub fn session_parts(&self, recording: &Recording) -> Vec<Recording> {
        if recording.part_number().is_none() {
            return Vec::new();
        }
        let base = RecordingJoiner::base_stem(&recording.stem);
        let folder = files::standardized_file_url(&recording.folder);
        let parts: Vec<Recording> = self
            .recordings
            .iter()
            .filter(|r| {
                files::standardized_file_url(&r.folder) == folder
                    && r.part_number().is_some()
                    && nf::string_equal(&RecordingJoiner::base_stem(&r.stem), &base)
            })
            .cloned()
            .collect();
        if parts.len() >= 2 { parts } else { Vec::new() }
    }

    /// What the menu bar's enabled states were computed from: changes with
    /// the selection, the recordings and the file job.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    // MARK: - Minutes jobs

    /// `minutesJobs`.
    pub fn minutes_jobs(&self) -> &Entity<MinutesJobsModel> {
        &self.minutes_jobs
    }

    /// `minutesJobs.running.map(\.recordingName)`.
    pub fn running_minutes(&self, cx: &App) -> Vec<String> {
        self.minutes_jobs.read(cx).running().iter().map(|j| j.recording_name().to_string()).collect()
    }

    /// The state of a recording's minutes jobs, for its row
    /// (`minutesJobs.jobs(ofRecording:)`, LibrarySidebar.swift:281–290).
    pub fn minutes_row_state(&self, recording_id: &str, cx: &App) -> MinutesRowState {
        let jobs = self.minutes_jobs.read(cx);
        let jobs = jobs.jobs().jobs_of_recording(recording_id);
        if jobs.is_empty() {
            MinutesRowState::None
        } else if jobs.iter().any(|j| j.is_running()) {
            MinutesRowState::Running
        } else {
            MinutesRowState::Failed
        }
    }

    // MARK: - Folder

    /// The shared recordings folder changed (here, in ntakker, or by hand).
    pub fn follow_shared_folder(&mut self, cx: &mut Context<Self>) {
        if self.is_focused() {
            return;
        }
        let url = self.settings.read(cx).string(keys::RECORDINGS_DIR).map(|p| nf::file_url_with_path(&p));
        if url.as_deref().map(files::standardized_file_url) == self.root.as_deref().map(files::standardized_file_url) {
            return;
        }
        self.root = url;
        self.set_selected_id(None, cx);
        self.rescan(cx).detach();
        cx.notify();
    }

    /// The folder panel (`NSOpenPanel.runModal()`), then the chosen folder
    /// becomes the shared recordings folder.
    pub fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut panel = OpenPanel::folders()
            .prompt("Use as library")
            .message("Choose the folder that holds your recordings.");
        if let Some(root) = &self.root {
            panel = panel.directory(root.clone());
        }
        let this = cx.entity().downgrade();
        panel.show(window, cx, move |paths, _, cx| {
            let Some(url) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| this.use_folder(&url, cx));
        });
    }

    /// What `chooseFolder` does with the panel's answer.
    pub fn use_folder(&mut self, url: &Path, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        SharedSettingsStore::set_in(&settings, keys::RECORDINGS_DIR, Some(&nf::path_string(url)), cx);
        // Choosing a library leaves one-folder mode.
        if self.is_focused() {
            self.focus_folders = Vec::new();
            self.root = None;
        }
        self.follow_shared_folder(cx);
        cx.notify();
    }

    /// Scan the library again, off the main thread; then bring the search
    /// index up to date. The task ends when both are done.
    pub fn rescan(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(root) = self.root.clone() else { return Task::ready(()) };
        self.is_scanning = true;
        if self.is_focused() {
            self.focus_folders = Self::with_copies(&self.focus_folders, &root);
        }
        let focus = self.focus_folders.clone();
        let (index, cloud) = (self.index.clone(), self.environment.cloud.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    if focus.is_empty() {
                        return RecordingLibraryScanner::scan(&root);
                    }
                    let mut seen = BTreeSet::new();
                    let mut all: Vec<Recording> = focus
                        .iter()
                        .flat_map(|f| RecordingLibraryScanner::scan(f))
                        .filter(|r| seen.insert(r.id()))
                        .collect();
                    all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                    all
                })
                .await;
            let published = this.update(cx, |this, cx| {
                this.recordings = found.clone();
                this.is_scanning = false;
                this.revision += 1;
                // One-folder mode: open the folder's recording straight away.
                if this.is_focused()
                    && !this.opened_launch_recording
                    && this.selection.is_empty()
                    && let Some(launch) = Self::launch_folder()
                    && let Some(first) = found.iter().find(|r| RecordingFileOps::is_inside(&r.folder, &launch))
                {
                    this.opened_launch_recording = true;
                    this.set_selection(BTreeSet::from([first.id()]), cx);
                }
                cx.notify();
                let ws = this.workspace.clone()?;
                let id = ws.read(cx).recording().id();
                let updated = found.iter().find(|r| r.id() == id)?.clone();
                Some(ws.update(cx, |ws, cx| ws.adopt(updated, None, cx)))
            });
            match published {
                Err(_) => return,
                Ok(Some(adopt)) => adopt.await,
                Ok(None) => {}
            }
            let (reading, from) = (index.clone(), cloud.clone());
            let (lines, missing) = cx
                .background_spawn(async move {
                    let missing = reading.update_local(&found, &from);
                    (reading.line_count(), missing)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.indexed_lines = lines;
                this.index_missing(missing, index, cloud, cx);
                if !this.query.is_empty() {
                    this.schedule_search(cx);
                }
                cx.notify();
            });
        })
    }

    /// Bring the transcripts that are in iCloud only and add them to the
    /// search, one at a time, after everything that is on this Mac. (Swift
    /// reads all in one go, and the search waits for the slowest.)
    fn index_missing(&mut self, missing: Vec<NotIndexed>, index: Arc<TranscriptSearchIndex>, cloud: Cloud, cx: &mut Context<Self>) {
        /// So many failures in a row: no connection. The next rescan tries again.
        const GIVE_UP_AFTER: usize = 3;
        self.not_indexed = missing.len();
        if missing.is_empty() {
            self.indexing = None;
            return;
        }
        self.indexing = Some(cx.spawn(async move |this, cx| {
            let mut failures = 0;
            for item in missing {
                let (index, cloud) = (index.clone(), cloud.clone());
                let lines = cx
                    .background_spawn(async move {
                        cloud.bring(&item.recording.metadata_url())?;
                        cloud.bring(&item.transcript.url)?;
                        index.index(&item);
                        std::io::Result::Ok(index.line_count())
                    })
                    .await;
                match lines {
                    Ok(lines) => {
                        failures = 0;
                        let shown = this.update(cx, |this, cx| {
                            this.indexed_lines = lines;
                            this.not_indexed -= 1;
                            cx.notify();
                        });
                        if shown.is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        log::error!("iCloud: a transcript did not come: {error}");
                        failures += 1;
                        if failures == GIVE_UP_AFTER {
                            break;
                        }
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if !this.query.is_empty() {
                    this.schedule_search(cx);
                }
            });
        }));
    }

    /// Rescan after a workspace wrote files; show `show_only` transcripts.
    pub fn files_changed(
        &mut self,
        ws: WeakEntity<RecordingWorkspace>,
        show_only: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        let scan = self.rescan(cx);
        cx.spawn(async move |this, cx| {
            scan.await;
            let Some(show_only) = show_only else { return };
            let Some(ws) = ws.upgrade() else { return };
            let adopt = this.update(cx, |this, cx| {
                let id = ws.read(cx).recording().id();
                let updated = this.recordings.iter().find(|r| r.id() == id)?.clone();
                Some(ws.update(cx, |ws, cx| ws.adopt(updated, Some(show_only), cx)))
            });
            if let Ok(Some(adopt)) = adopt {
                adopt.await;
            }
        })
        .detach();
    }

    /// `folders` that still exist, plus the folders in `root` named after
    /// one of them (`<name>-…`), in a stable order.
    pub fn with_copies(folders: &[PathBuf], root: &Path) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = folders.iter().filter(|f| nf::file_exists(f)).cloned().collect();
        // Keep the launch folder in the list even while it is being moved.
        if out.is_empty() {
            out = folders.to_vec();
        }
        let names: Vec<String> = out.iter().map(|f| fx::last_path_component(f)).collect();
        let mut siblings: Vec<PathBuf> = files::contents_of_directory(root, true, false)
            .unwrap_or_default()
            .into_iter()
            .filter(|s| fx::resource_values(s).map(|v| v.is_directory) == Some(true))
            .collect();
        siblings.sort_by(|a, b| fx::string_compare(&fx::last_path_component(a), &fx::last_path_component(b)));
        for s in siblings {
            let name = fx::last_path_component(&s);
            if !names.iter().any(|n| fx::has_prefix(&name, &format!("{n}-"))) {
                continue;
            }
            let standard = files::standardized_file_url(&s);
            if !out.iter().any(|o| files::standardized_file_url(o) == standard) {
                out.push(s);
            }
        }
        out
    }

    // MARK: - Selection

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(ws) = self.workspace.take() {
            ws.update(cx, |ws, cx| ws.close(cx));
        }
        let Some(id) = self.selected_id() else { return };
        let Some(rec) = self.recordings.iter().find(|r| r.id() == id).cloned() else { return };
        let (environment, defaults, settings) =
            (self.environment.clone(), self.defaults.standard.clone(), self.settings.clone());
        let jobs = self.minutes_jobs.clone();
        let store = cx.entity().downgrade();
        let ws = cx.new(|cx| {
            let mut ws = RecordingWorkspace::new(rec, environment, defaults, settings, cx);
            ws.minutes_jobs = Some(jobs);
            let weak = cx.entity().downgrade();
            ws.on_files_changed = Some(Rc::new(move |show_only, cx| {
                let weak = weak.clone();
                let _ = store.update(cx, |store, cx| store.files_changed(weak, show_only, cx));
            }));
            ws
        });
        self.workspace = Some(ws.clone());
        let load = ws.update(cx, |ws, cx| ws.load(cx));
        cx.spawn(async move |this, cx| {
            load.await;
            let _ = this.update(cx, |this, cx| {
                if this.pending_seek.as_ref().map(|p| p.id.as_str()) != Some(id.as_str()) {
                    return;
                }
                let Some(p) = this.pending_seek.take() else { return };
                ws.update(cx, |ws, cx| {
                    if let Some(t) = &p.transcript {
                        ws.set_transcript_visible(t, true, cx);
                    }
                    ws.player().clone().update(cx, |player, cx| player.seek(p.time, cx));
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// The seek waiting for a recording to open.
    pub fn pending_seek(&self) -> Option<&PendingSeek> {
        self.pending_seek.as_ref()
    }

    /// Open a search hit: select its recording and seek to the line.
    pub fn open(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if self.selected_id().as_deref() == Some(hit.recording_id.as_str())
            && let Some(ws) = self.workspace.clone()
            && ws.read(cx).is_ready_to_play()
        {
            ws.update(cx, |ws, cx| {
                ws.set_transcript_visible(&hit.transcript_url, true, cx);
                ws.player().clone().update(cx, |player, cx| player.seek(hit.start, cx));
            });
            return;
        }
        self.pending_seek =
            Some(PendingSeek { id: hit.recording_id.clone(), time: hit.start, transcript: Some(hit.transcript_url.clone()) });
        self.set_selected_id(Some(hit.recording_id.clone()), cx);
    }

    /// Open a recording by folder (after a cut export or a join).
    pub fn reveal(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let standard = files::standardized_file_url(folder);
        // One-folder mode: a copy written elsewhere joins the list first.
        if self.is_focused()
            && !self.focus_folders.iter().any(|f| files::standardized_file_url(f) == standard)
            && nf::file_exists(folder)
        {
            self.focus_folders.push(folder.to_path_buf());
            let scan = self.rescan(cx);
            let folder = folder.to_path_buf();
            cx.spawn(async move |this, cx| {
                scan.await;
                let _ = this.update(cx, |this, cx| this.reveal(&folder, cx));
            })
            .detach();
            return;
        }
        if let Some(id) =
            self.recordings.iter().find(|r| files::standardized_file_url(&r.folder) == standard).map(|r| r.id())
        {
            self.set_selected_id(Some(id), cx);
        }
    }

    // MARK: - Rename and Trash

    fn ids_or_selection(&self, ids: Option<&BTreeSet<String>>) -> BTreeSet<String> {
        ids.cloned().unwrap_or_else(|| self.selection.clone())
    }

    /// Ask to rename the one selected recording (menu, context menu).
    pub fn request_rename(&mut self, ids: Option<&BTreeSet<String>>, cx: &mut Context<Self>) {
        let Some(rec) = self.single(ids) else { return };
        self.rename_suggestion = None;
        self.rename_request = Some(rec);
        cx.notify();
    }

    /// The name `recording` would take when named after `title`: the
    /// title in front of `recording-<date>-<time>` and what follows it
    /// (see `RecordingNaming`). `start` is when the recording started.
    pub fn name(&self, recording: &Recording, title: &str, start: Timestamp) -> Option<String> {
        RecordingNaming::name(title, &self.rename_name(recording), start, &TimeZone::current())
    }

    /// The title `source` gives `recording`, read from its files: the
    /// first heading of its minutes (of the whole recording; else of the
    /// microphone side, else of the system side), or the subject of the
    /// meeting saved in its `studio.json`. `None` when there is none.
    pub fn rename_title(&self, recording: &Recording, source: RenameSource) -> Option<String> {
        Self::title_from(recording, source, &self.environment.cloud)
    }

    /// [`rename_title`](Self::rename_title) without a library.
    pub(crate) fn title_from(recording: &Recording, source: RenameSource, cloud: &Cloud) -> Option<String> {
        match source {
            RenameSource::Minutes => {
                for scope in MinutesScope::ALL_CASES {
                    // (Asked for each time a menu is built: nothing is waited for.)
                    if !cloud.is_missing(&scope.url(recording))
                        && let Ok(text) = nf::string_with_contents_of_file(&scope.url(recording))
                        && let Some(title) = RecordingNaming::minutes_title(&text)
                    {
                        return Some(title);
                    }
                }
                None
            }
            RenameSource::Meeting => {
                if cloud.is_missing(&recording.metadata_url()) {
                    return None;
                }
                let subject = StudioMetadata::load(&recording.metadata_url()).ok()?.meeting?.subject;
                if nf::trimming_whitespaces_and_newlines(&subject).is_empty() { None } else { Some(subject) }
            }
        }
    }

    /// The name `source` proposes for `recording` (see `RecordingNaming`).
    pub fn rename_proposal(&self, recording: &Recording, source: RenameSource) -> Option<String> {
        let title = self.rename_title(recording, source)?;
        if self.environment.cloud.is_missing(&recording.metadata_url()) {
            return None;
        }
        let start = StudioMetadata::load(&recording.metadata_url())
            .ok()
            .and_then(|m| m.audio_start)
            .unwrap_or(recording.created_at);
        self.name(recording, &title, start)
    }

    /// The one recording of `ids` (the selection by default).
    pub fn single(&self, ids: Option<&BTreeSet<String>>) -> Option<Recording> {
        let ids = self.ids_or_selection(ids);
        if ids.len() != 1 {
            return None;
        }
        self.recordings.iter().find(|r| ids.contains(&r.id())).cloned()
    }

    pub fn can_rename(&self, ids: Option<&BTreeSet<String>>, source: RenameSource) -> bool {
        self.single(ids).map(|r| self.rename_title(&r, source).is_some()).unwrap_or(false)
    }

    /// Open the rename sheet with the name `source` proposes filled in
    /// (menu, context menu).
    pub fn request_rename_from(
        &mut self,
        ids: Option<&BTreeSet<String>>,
        source: RenameSource,
        cx: &mut Context<Self>,
    ) {
        let Some(rec) = self.single(ids) else { return };
        let Some(proposed) = self.rename_proposal(&rec, source) else { return };
        self.rename_suggestion = Some(proposed);
        self.rename_request = Some(rec);
        cx.notify();
    }

    /// Open the rename sheet for `recording` with the name it would take
    /// after `title` filled in; the user confirms or edits it.
    pub fn request_rename_after(
        &mut self,
        recording: &Recording,
        title: &str,
        start: Timestamp,
        cx: &mut Context<Self>,
    ) {
        match self.name(recording, title, start) {
            Some(proposed) => {
                self.rename_suggestion = Some(proposed);
                self.rename_request = Some(recording.clone());
            }
            None => self.file_op_error = Some(format!("“{title}” leaves nothing to name the recording with.")),
        }
        cx.notify();
    }

    /// Ask to move recordings to the Trash (the selection by default).
    pub fn request_trash(&mut self, ids: Option<&BTreeSet<String>>, cx: &mut Context<Self>) {
        let ids = self.ids_or_selection(ids);
        self.trash_request = self.recordings.iter().filter(|r| ids.contains(&r.id())).cloned().collect();
        cx.notify();
    }

    /// What `revealInFinder` shows: the tracks of a recording that shares
    /// its folder, else the folder.
    pub fn finder_items(&self, ids: &BTreeSet<String>) -> Vec<PathBuf> {
        self.recordings
            .iter()
            .filter(|r| ids.contains(&r.id()))
            .flat_map(|r| if r.shares_folder { r.tracks.iter().map(|t| t.url.clone()).collect() } else { vec![r.folder.clone()] })
            .collect()
    }

    /// Show recordings in Finder.
    pub fn reveal_in_finder(&self, ids: &BTreeSet<String>) {
        let urls = self.finder_items(ids);
        if !urls.is_empty() {
            fb::activate_file_viewer_selecting(&urls);
        }
    }

    /// The name a rename of `recording` edits (its folder's or its stem).
    pub fn rename_name(&self, recording: &Recording) -> String {
        let Some(root) = &self.root else { return recording.stem.clone() };
        RecordingFileOps::current_name(recording, root)
    }

    /// Whether renaming `recording` renames its session folder, and with
    /// it every part of the session.
    pub fn rename_renames_session(&self, recording: &Recording) -> bool {
        let Some(root) = &self.root else { return false };
        if !matches!(RecordingFileOps::rename_target(recording, root), RenameTarget::Folder(_)) {
            return false;
        }
        let (id, folder) = (recording.id(), files::standardized_file_url(&recording.folder));
        self.recordings.iter().any(|r| r.id() != id && files::standardized_file_url(&r.folder) == folder)
    }

    /// Rename a recording, then keep it selected under its new name.
    /// Gives why it could not, or `None` when it was renamed.
    pub fn rename(&mut self, recording: &Recording, name: &str, cx: &mut Context<Self>) -> Task<Option<String>> {
        let Some(root) = self.root.clone() else {
            return Task::ready(Some("No library folder is chosen.".to_string()));
        };
        let moves_folder = matches!(RecordingFileOps::rename_target(recording, &root), RenameTarget::Folder(_));
        if let Some(busy) = self.minutes_busy(recording, moves_folder, cx) {
            return Task::ready(Some(busy));
        }
        let id = recording.id();
        let was_selected = self.selection.contains(&id);
        let was_open = self.open_id(cx).as_deref() == Some(id.as_str());
        // The open recording's player holds its files.
        if was_open {
            self.set_selection(BTreeSet::new(), cx);
        }
        match RecordingFileOps::rename(recording, name, &root, nfdate::now()) {
            Ok((folder, stem)) => {
                // One-folder mode: follow a renamed folder.
                let old_folder = files::standardized_file_url(&recording.folder);
                if let Some(i) = self.focus_folders.iter().position(|f| files::standardized_file_url(f) == old_folder) {
                    self.focus_folders[i] = folder.clone();
                    if Self::launch_folder().map(files::standardized_file_url) == Some(old_folder) {
                        Self::set_launch_folder(Some(folder.clone()));
                    }
                }
                let scan = self.rescan(cx);
                cx.spawn(async move |this, cx| {
                    scan.await;
                    let _ = this.update(cx, |this, cx| {
                        let new_id = nf::path_string(&fx::appending_path_component(&folder, &stem));
                        if (was_selected || was_open) && this.recordings.iter().any(|r| r.id() == new_id) {
                            this.set_selection(BTreeSet::from([new_id]), cx);
                        }
                    });
                    None
                })
            }
            Err(error) => {
                if was_selected || was_open {
                    self.set_selection(BTreeSet::from([id]), cx);
                }
                Task::ready(Some(localized_description(&error)))
            }
        }
    }

    /// `workspace?.recording.id`.
    fn open_id(&self, cx: &App) -> Option<String> {
        self.workspace.as_ref().map(|ws| ws.read(cx).recording().id())
    }

    /// Why `recording` can't be renamed or trashed right now: its
    /// minutes are being written, or the operation moves its folder
    /// (`moves_folder`) while minutes of a recording in it are. The job
    /// holds the path of the file it will write. Other recordings of a
    /// shared folder are not held up.
    pub fn minutes_busy(&self, recording: &Recording, moves_folder: bool, cx: &App) -> Option<String> {
        let jobs = self.minutes_jobs.read(cx).jobs();
        let own = jobs.jobs_of_recording(&recording.id()).into_iter().find(|j| j.is_running());
        let job = match own {
            Some(own) => Some(own),
            None if moves_folder => jobs.running_job_in_folder(&recording.folder),
            None => None,
        }?;
        Some(format!(
            "The minutes of “{}” are being written. Wait for them to finish, or stop them, first.",
            job.recording_name()
        ))
    }

    /// Move recordings to the Trash (Finder's Put Back restores them).
    pub fn move_to_trash(&mut self, recs: &[Recording], cx: &mut Context<Self>) -> Task<()> {
        let Some(root) = self.root.clone() else { return Task::ready(()) };
        if recs.is_empty() {
            return Task::ready(());
        }
        if let Some(busy) = recs.iter().find_map(|rec| {
            let moves_folder = RecordingFileOps::trash_items(rec, &root) == vec![rec.folder.clone()];
            self.minutes_busy(rec, moves_folder, cx)
        }) {
            self.file_op_error = Some(busy);
            cx.notify();
            return Task::ready(());
        }
        let ids: BTreeSet<String> = recs.iter().map(|r| r.id()).collect();
        if let Some(open) = self.open_id(cx)
            && ids.contains(&open)
        {
            self.set_selection(BTreeSet::new(), cx);
        }
        let kept: BTreeSet<String> = self.selection.difference(&ids).cloned().collect();
        self.set_selection(kept, cx);
        let mut failures: Vec<String> = Vec::new();
        for rec in recs {
            if let Err(error) = RecordingFileOps::move_to_trash(rec, &root, nfdate::now()) {
                failures.push(localized_description(&error));
            }
        }
        let scan = self.rescan(cx);
        cx.spawn(async move |this, cx| {
            scan.await;
            if !failures.is_empty() {
                let _ = this.update(cx, |this, cx| {
                    this.file_op_error = Some(failures.join("\n"));
                    cx.notify();
                });
            }
        })
    }

    // MARK: - Remove echo into a copy (2026-11-21)

    /// Progress (0…1) of the one background job on a recording's files
    /// (a cleaned copy, silence being written), and what it is.
    pub fn job_progress(&self) -> Option<f64> {
        self.job_progress
    }

    pub fn job_label(&self) -> Option<&str> {
        self.job_label.as_deref()
    }

    /// `jobProgress = 0; jobLabel = …`: a file job starts.
    fn begin_job(&mut self, label: String, cx: &mut Context<Self>) {
        self.job_progress = Some(0.0);
        self.job_label = Some(label);
        self.revision += 1;
        cx.notify();
    }

    /// `jobProgress = nil` (the label stays, as in Swift).
    fn end_job(&mut self, cx: &mut Context<Self>) {
        self.job_progress = None;
        self.revision += 1;
        cx.notify();
    }

    /// `Task { @MainActor in if self.jobProgress != nil { self.jobProgress = p } }`.
    fn job_progressed(this: &WeakEntity<Self>, p: f64, cx: &mut gpui::AsyncApp) {
        let _ = this.update(cx, |this, cx| {
            if this.job_progress.is_some() {
                this.job_progress = Some(p);
                cx.notify();
            }
        });
    }

    /// Whether `ids` (the selection by default) is one recording with
    /// separate microphone and system tracks, and no copy is being written.
    pub fn can_remove_echo(&self, ids: Option<&BTreeSet<String>>) -> bool {
        let ids = self.ids_or_selection(ids);
        if self.job_progress.is_some() || ids.len() != 1 {
            return false;
        }
        let Some(rec) = self.recordings.iter().find(|r| ids.contains(&r.id())) else { return false };
        rec.has_echo_reference()
    }

    /// Write a copy of the recording with the echo removed from its
    /// microphone track (`RecordingCutExporter.cleanCopy`), then open it.
    /// The original is not changed.
    pub fn remove_echo_into_copy(&mut self, ids: Option<&BTreeSet<String>>, cx: &mut Context<Self>) {
        let ids = self.ids_or_selection(ids);
        if !self.can_remove_echo(Some(&ids)) {
            return;
        }
        let Some(rec) = self.recordings.iter().find(|r| ids.contains(&r.id())).cloned() else { return };
        let settings = (self.environment.echo_settings)();
        self.begin_job(format!("Removing echo from {}", rec.display_name()), cx);
        cx.spawn(async move |this, cx| {
            let progress_of = this.clone();
            let result = background_with_progress(
                cx,
                move |progress: &mut dyn FnMut(f64)| {
                    RecordingCutExporter::clean_copy(&rec, settings, nfdate::now(), &CancelFlag::new(), progress)
                },
                move |p, cx| Self::job_progressed(&progress_of, p, cx),
            )
            .await;
            match result {
                Ok(result) => {
                    let Ok(scan) = this.update(cx, |this, cx| {
                        this.end_job(cx);
                        this.rescan(cx)
                    }) else {
                        return;
                    };
                    scan.await;
                    let _ = this.update(cx, |this, cx| this.reveal(&result.folder, cx));
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.end_job(cx);
                        this.file_op_error =
                            Some(format!("Removing the echo failed: {}", localized_description(&error)));
                    });
                }
            }
        })
        .detach();
    }

    // MARK: - Changing a recording itself (2026-11-22)

    /// What the three operations below end with: `await rescan()`, then
    /// the recording is selected again when it still exists.
    async fn rescan_and_reselect(this: &WeakEntity<Self>, id: String, reselect: bool, cx: &mut gpui::AsyncApp) {
        let Ok(scan) = this.update(cx, |this, cx| this.rescan(cx)) else { return };
        scan.await;
        let _ = this.update(cx, |this, cx| {
            if reselect && this.recordings.iter().any(|r| r.id() == id) {
                this.set_selection(BTreeSet::from([id]), cx);
            }
        });
    }

    /// Move the mic or system track of `rec` to the Trash and reopen it.
    /// The open recording is closed first: its player holds the files.
    pub fn remove_track(&mut self, role: AudioTrackRole, rec: &Recording, cx: &mut Context<Self>) -> Task<()> {
        let Some(root) = self.root.clone() else { return Task::ready(()) };
        if self.job_progress.is_some() {
            return Task::ready(());
        }
        let id = rec.id();
        let was_open = self.open_id(cx).as_deref() == Some(id.as_str());
        if was_open {
            self.set_selection(BTreeSet::new(), cx);
        }
        let rec = rec.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { RecordingFileOps::remove_track(role, &rec, &root, nfdate::now()) })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.file_op_error = Some(format!("Removing the track failed: {}", localized_description(&error)));
                    cx.notify();
                });
            }
            Self::rescan_and_reselect(&this, id, was_open, cx).await;
        })
    }

    /// Write the silenced ranges into the track files of `rec` (the files
    /// as they were go to the Trash) and reopen it.
    pub fn write_silence(&mut self, silence: &ChannelSilence, rec: &Recording, cx: &mut Context<Self>) -> Task<()> {
        let Some(root) = self.root.clone() else { return Task::ready(()) };
        if self.job_progress.is_some() {
            return Task::ready(());
        }
        let id = rec.id();
        let was_open = self.open_id(cx).as_deref() == Some(id.as_str());
        if was_open {
            self.set_selection(BTreeSet::new(), cx);
        }
        self.begin_job(format!("Writing silence into {}", rec.display_name()), cx);
        let (rec, silence) = (rec.clone(), silence.clone());
        cx.spawn(async move |this, cx| {
            let progress_of = this.clone();
            let result = background_with_progress(
                cx,
                move |progress: &mut dyn FnMut(f64)| {
                    RecordingFileOps::write_silence(&silence, &rec, &root, nfdate::now(), progress)
                },
                move |p, cx| Self::job_progressed(&progress_of, p, cx),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.file_op_error = Some(format!("Writing the silence failed: {}", localized_description(&error)));
                }
                this.end_job(cx);
            });
            Self::rescan_and_reselect(&this, id, was_open, cx).await;
        })
    }

    /// Remove the cuts of the open recording from the recording itself
    /// (`RecordingCutExporter.applyInPlace`), then reopen it. The open
    /// recording is closed first: its player holds the files.
    pub fn apply_cuts(&mut self, ws: &Entity<RecordingWorkspace>, cx: &mut Context<Self>) -> Task<()> {
        let Some(root) = self.root.clone() else { return Task::ready(()) };
        let (rec, plan, entries, start, meta, silence) = {
            let ws = ws.read(cx);
            if self.job_progress.is_some() || ws.cuts().is_empty() {
                return Task::ready(());
            }
            (
                ws.recording().clone(),
                ws.cut_plan(),
                ws.placed_entries(),
                ws.audio_start(),
                ws.metadata().clone(),
                ws.silence().clone(),
            )
        };
        if let Some(busy) = self.minutes_busy(&rec, false, cx) {
            self.file_op_error = Some(busy);
            cx.notify();
            return Task::ready(());
        }
        self.set_selection(BTreeSet::new(), cx);
        self.begin_job(format!("Removing the cuts from {}", rec.display_name()), cx);
        let id = rec.id();
        cx.spawn(async move |this, cx| {
            let progress_of = this.clone();
            let result = background_with_progress(
                cx,
                move |progress: &mut dyn FnMut(f64)| {
                    RecordingCutExporter::apply_in_place(
                        &rec,
                        &plan,
                        &entries,
                        start,
                        &meta,
                        &silence,
                        &root,
                        nfdate::now(),
                        progress,
                    )
                },
                move |p, cx| Self::job_progressed(&progress_of, p, cx),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.file_op_error = Some(format!("Removing the cuts failed: {}", localized_description(&error)));
                }
                this.end_job(cx);
            });
            Self::rescan_and_reselect(&this, id, true, cx).await;
        })
    }

    // MARK: - Join

    pub fn join_plan(&self) -> Option<&JoinPlan> {
        self.join_plan.as_ref()
    }

    pub fn join_plan_error(&self) -> Option<&str> {
        self.join_plan_error.as_deref()
    }

    pub fn join_preparing(&self) -> bool {
        self.join_preparing
    }

    pub fn join_progress(&self) -> Option<f64> {
        self.join_progress
    }

    pub fn join_error(&self) -> Option<&str> {
        self.join_error.as_deref()
    }

    /// A copy, cut or join is being written (no update is installed then).
    pub fn is_busy_with_files(&self) -> bool {
        self.job_progress.is_some() || self.join_progress.is_some()
    }

    /// Read the selected recordings and check they can be joined.
    fn prepare_join(&mut self, cx: &mut Context<Self>) {
        // Dropping the task cancels it.
        self.join_prepare_task = None;
        self.join_plan = None;
        self.join_plan_error = None;
        self.join_error = None;
        let recs = self.selected_recordings();
        if recs.len() < 2 {
            self.join_preparing = false;
            return;
        }
        self.join_preparing = true;
        self.join_prepare_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let parts = recs.iter().map(JoinPart::load).collect::<Result<Vec<JoinPart>, AnyError>>()?;
                    RecordingJoiner::plan(&parts).map_err(|e| -> AnyError { e.into() })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(plan) => this.join_plan = Some(plan),
                    Err(error) => this.join_plan_error = Some(localized_description(&error)),
                }
                this.join_preparing = false;
                cx.notify();
            });
        }));
    }

    /// Write the joined recording, then open it.
    pub fn join(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.join_plan.clone() else { return };
        if self.join_progress.is_some() {
            return;
        }
        self.join_progress = Some(0.0);
        self.join_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let progress_of = this.clone();
            let result = background_with_progress(
                cx,
                move |progress: &mut dyn FnMut(f64)| RecordingJoiner::join(&plan, nfdate::now(), progress),
                move |p, cx| {
                    let _ = progress_of.update(cx, |this, cx| {
                        if this.join_progress.is_some() {
                            this.join_progress = Some(p);
                            cx.notify();
                        }
                    });
                },
            )
            .await;
            match result {
                Ok(result) => {
                    let Ok(scan) = this.update(cx, |this, cx| {
                        this.join_progress = None;
                        cx.notify();
                        this.rescan(cx)
                    }) else {
                        return;
                    };
                    scan.await;
                    let _ = this.update(cx, |this, cx| this.reveal(&result.folder, cx));
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.join_progress = None;
                        this.join_error = Some(format!("Join failed: {}", localized_description(&error)));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    // MARK: - Search

    pub fn filtered_recordings(&self) -> Vec<Recording> {
        let folded = TranscriptSearchIndex::fold(&self.query);
        let words: Vec<&str> = fx::split_where(&folded, fx::character_is_whitespace);
        if words.is_empty() {
            return self.shown_recordings();
        }
        self.shown_recordings()
            .into_iter()
            .filter(|r| {
                let name = TranscriptSearchIndex::fold(&format!("{} {}", r.display_name(), r.stem));
                words.iter().all(|w| fx::contains(&name, w))
            })
            .collect()
    }

    fn schedule_search(&mut self, cx: &mut Context<Self>) {
        // Dropping the task cancels it.
        self.search_task = None;
        let q = self.query.clone();
        if nf::character_count(nf::trimming_whitespaces(&q)) < 2 {
            self.hits = Vec::new();
            self.searching = false;
            cx.notify();
            return;
        }
        self.searching = true;
        let index = self.index.clone();
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Self::SEARCH_DEBOUNCE).await;
            let found = cx.background_spawn(async move { index.search(&q, Self::SEARCH_LIMIT) }).await;
            let _ = this.update(cx, |this, cx| {
                this.hits = found;
                this.searching = false;
                cx.notify();
            });
        }));
        cx.notify();
    }
}
