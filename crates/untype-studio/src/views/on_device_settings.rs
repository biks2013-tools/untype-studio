//! Settings ▸ Cohere Transcribe 2 and Settings ▸ Whisper Large v3 Turbo: the
//! app's own models for re-transcription on this Mac, one pane each. Not in
//! Swift. The panes belong to the app, not to the settings shared with
//! ntakker, which does not have the models.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, Global, IntoElement, ParentElement, Render, Styled, Window, div, px,
};
use native_look::dialogs;
use native_look::prelude::*;
use ntakker_core::CancelFlag;
use ntakker_settings_ui::UserDefaults;
use untype_studio_kit::retranscribe::{OnDeviceModel, OnDeviceModelKind, OnDeviceModelStatus};

use crate::views::content_view::StudioGeneralSettingsPane;
use crate::views::inspector_pane::RetranscribePanel;

/// Set when the languages of the Re-transcribe tab change, there or in
/// Settings, so that the other place shows them too.
pub struct RetranscribeLanguagesChanged;

impl Global for RetranscribeLanguagesChanged {}

/// Shows the stored languages in `field`, unless it shows them already.
pub fn follow_languages(field: &Entity<InputState>, defaults: &UserDefaults, window: &mut Window, cx: &mut App) {
    let stored = defaults.string(RetranscribePanel::LANGUAGES_KEY).unwrap_or_default();
    if field.read(cx).value().as_ref() != stored {
        field.update(cx, |state, cx| state.set_value(stored, window, cx));
    }
}

/// Stores what `field` shows.
pub fn store_languages(field: &Entity<InputState>, defaults: &UserDefaults, cx: &mut App) {
    let value = field.read(cx).value().to_string();
    if defaults.string(RetranscribePanel::LANGUAGES_KEY).unwrap_or_default() != value {
        defaults.set_string(RetranscribePanel::LANGUAGES_KEY, &value);
        cx.set_global(RetranscribeLanguagesChanged);
    }
}

#[derive(Default)]
struct SharedDownloads(HashMap<OnDeviceModelKind, Entity<OnDeviceModelDownload>>);

impl Global for SharedDownloads {}

/// The model's files and their download, which goes on while another pane
/// is shown or the window is closed.
pub struct OnDeviceModelDownload {
    model: Result<OnDeviceModel, String>,
    /// The running download: what stops it and what it says.
    running: Option<(CancelFlag, String)>,
    error: Option<String>,
}

impl OnDeviceModelDownload {
    pub fn shared(kind: OnDeviceModelKind, cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<SharedDownloads>().and_then(|downloads| downloads.0.get(&kind)) {
            return shared.clone();
        }
        Self::install(kind, OnDeviceModel::of_this_mac(kind), cx)
    }

    /// Makes the app's one for `kind` over `model` (tests).
    pub fn install(kind: OnDeviceModelKind, model: Result<OnDeviceModel, String>, cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| OnDeviceModelDownload { model, running: None, error: None });
        cx.default_global::<SharedDownloads>().0.insert(kind, entity.clone());
        entity
    }

    pub fn status(&self) -> Option<OnDeviceModelStatus> {
        self.model.as_ref().ok().map(OnDeviceModel::status)
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().or(self.model.as_ref().err().map(String::as_str))
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        let Ok(model) = self.model.clone() else { return };
        if self.is_running() {
            return;
        }
        let cancel = CancelFlag::new();
        self.running = Some((cancel.clone(), "Starting…".to_string()));
        self.error = None;
        cx.notify();
        let said: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));
        cx.spawn({
            let (said, done) = (said.clone(), done.clone());
            async move |this, cx| {
                while !done.load(Ordering::SeqCst) {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    let latest = said.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let Some(latest) = latest else { continue };
                    let alive = this.update(cx, |this, cx| {
                        if let Some((_, doing)) = &mut this.running {
                            *doing = latest;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let flag = cancel.clone();
            let result = cx
                .background_spawn(async move {
                    model.download(&flag, &mut |doing| {
                        *said.lock().unwrap_or_else(|e| e.into_inner()) = Some(doing.to_string());
                    })
                })
                .await;
            done.store(true, Ordering::SeqCst);
            let _ = this.update(cx, |this, cx| {
                this.running = None;
                // Cancelling is not an error; what came is kept.
                this.error = result.err().filter(|_| !cancel.is_cancelled());
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel(&self) {
        if let Some((cancel, _)) = &self.running {
            cancel.cancel();
        }
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        if let (Ok(model), false) = (&self.model, self.is_running()) {
            self.error = model.remove().err();
            cx.notify();
        }
    }
}

pub struct OnDeviceSettingsPane {
    kind: OnDeviceModelKind,
    download: Entity<OnDeviceModelDownload>,
    defaults: UserDefaults,
    languages: Entity<InputState>,
}

impl OnDeviceSettingsPane {
    pub const MODEL_NOTE: &'static str = "Without it, the first re-transcription downloads it. An interrupted download goes on where it stopped.";
    pub const LANGUAGES_LABEL: &'static str = "Languages, e.g. el, en";
    pub const LANGUAGES_NOTE: &'static str = "The languages spoken, the main one first; the same field as in the Re-transcribe tab. Blank: the languages of Transcription, or all it knows when none is there.";

    pub fn about(kind: OnDeviceModelKind) -> &'static str {
        match kind {
            OnDeviceModelKind::Cohere => "Transcribes finished recordings on this Mac, in 14 languages, also mixed in one recording. No key is needed and no audio leaves the Mac. It is a provider of the Re-transcribe tab; live transcription does not have it.",
            OnDeviceModelKind::Whisper => "Transcribes finished recordings on this Mac, in 100 languages, also mixed in one recording. No key is needed and no audio leaves the Mac. It is a provider of the Re-transcribe tab; live transcription does not have it. For Greek, Cohere Transcribe 2 makes far fewer mistakes. The file is the one whisper.cpp uses: when it is in ~/whisper-models, it is copied from there.",
        }
    }

    pub fn new(kind: OnDeviceModelKind, defaults: UserDefaults, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let download = OnDeviceModelDownload::shared(kind, cx);
        cx.observe(&download, |_, _, cx| cx.notify()).detach();
        let stored = defaults.string(RetranscribePanel::LANGUAGES_KEY).unwrap_or_default();
        let languages = cx.new(|cx| InputState::new(window, cx).default_value(stored));
        cx.subscribe(&languages, |this, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                store_languages(&field, &this.defaults, cx);
                cx.notify();
            }
        })
        .detach();
        cx.observe_global_in::<RetranscribeLanguagesChanged>(window, |this, window, cx| {
            follow_languages(&this.languages, &this.defaults, window, cx);
            cx.notify();
        })
        .detach();
        OnDeviceSettingsPane { kind, download, defaults, languages }
    }

    pub fn languages(&self) -> &Entity<InputState> {
        &self.languages
    }

    fn gigabytes(bytes: u64) -> String {
        format!("{:.1} GB", bytes as f64 / 1e9)
    }

    /// The line beside the buttons.
    pub fn status_text(status: OnDeviceModelStatus) -> String {
        if status.is_installed() {
            format!("Downloaded ({})", Self::gigabytes(status.total))
        } else if status.bytes > 0 {
            format!("{} of {} downloaded", Self::gigabytes(status.bytes), Self::gigabytes(status.total))
        } else {
            format!("Not downloaded ({})", Self::gigabytes(status.total))
        }
    }

    fn note(content: impl Into<gpui::SharedString>, fg: Fg) -> FormRow {
        FormRow::custom(text(content).font(Font::CAPTION).fg(fg))
    }

    fn model_section(&self, cx: &App) -> Section {
        let state = self.download.read(cx);
        let mut section = Section::new();
        if let Some(status) = state.status() {
            let entity = self.download.clone();
            let mut buttons = hstack().flex_none();
            if state.is_running() {
                buttons = buttons.child(Button::new("cohere-cancel", "Cancel").on_click(move |_, _, cx| entity.read(cx).cancel()));
            } else {
                if let Ok(model) = &state.model
                    && status.bytes > 0
                {
                    let (folder, remove) = (model.folder().to_path_buf(), entity.clone());
                    buttons = buttons
                        .child(Button::new("cohere-show", "Show in Finder").on_click(move |_, _, _| dialogs::show_in_finder(&folder)))
                        .child(
                            Button::new("cohere-remove", "Remove")
                                .help("Deletes the model's files from this Mac; they can be downloaded again")
                                .on_click(move |_, _, cx| remove.update(cx, |d, cx| d.remove(cx))),
                        );
                }
                if !status.is_installed() {
                    buttons = buttons.child(
                        Button::new("cohere-download", "Download").on_click(move |_, _, cx| entity.update(cx, |d, cx| d.start(cx))),
                    );
                }
            }
            section = section.row(FormRow::new(Self::status_text(status)).control(buttons));
            if let Some((_, doing)) = &state.running {
                section = section.row(FormRow::custom(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(ProgressView::linear(Some(status.fraction() as f32)))
                        .child(text(doing.clone()).font(Font::CAPTION).fg(Fg::Secondary)),
                ));
            }
        }
        if let Some(error) = state.error() {
            section = section.row(Self::note(error.to_string(), Fg::Orange));
        }
        section.row(Self::note(Self::MODEL_NOTE, Fg::Secondary))
    }

    fn languages_section(&self, cx: &App) -> Section {
        let listed = RetranscribePanel::language_list(self.languages.read(cx).value().as_ref());
        let mut section = Section::new().row(FormRow::custom(
            hstack()
                .w_full()
                .child(div().flex_none().child(Self::LANGUAGES_LABEL))
                .child(div().flex_1().min_w_0().child(TextField::new(&self.languages))),
        ));
        if let Some(error) = OnDeviceModel::languages_error(self.kind, &listed) {
            section = section.row(Self::note(error, Fg::Orange));
        }
        section
            .row(Self::note(Self::LANGUAGES_NOTE, Fg::Secondary))
            .row(Self::note(format!("It knows: {}.", self.kind.languages().join(", ")), Fg::Secondary))
    }
}

impl Render for OnDeviceSettingsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        StudioGeneralSettingsPane::form(self.kind.id(), cx)
            .child(StudioGeneralSettingsPane::section(
                self.kind.display_name(),
                Section::new().row(Self::note(Self::about(self.kind), Fg::Secondary)),
            ))
            .child(StudioGeneralSettingsPane::section("Model", self.model_section(cx)))
            .child(StudioGeneralSettingsPane::section("Languages", self.languages_section(cx)))
    }
}
