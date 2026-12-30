//! Port of `Sources/NtakkerSettingsUI/Panes/SharedCorePanes.swift` — plan-025.
//!
//! Recording, Transcription and Studio panes over the shared settings file.
//! Values that are unset show the default the tools use for them; a change
//! is written to ~/.tool-agents/ntakker/.env at once and seen by ntakker,
//! ntakker-cli and untype studio.
//!
//! Each pane is a model (the `…Settings` types: what the controls show and
//! what a change writes, no GPUI) and a view (`…SettingsPane`).

use ntakker_core::config::shared_settings::keys;
use ntakker_core::foundation;
use ntakker_core::{AudioInputDevice, OutputFormat, RawRepresentable, TrackLayout, TranscriptFormat, TranscriptionSource};

use crate::panes::scroll_pane::{PaneItem, ScrollPane};
use crate::settings_file::SettingsFile;
use crate::settings_row_helpers::SettingsTextRow;
use crate::shared_settings_store::{SharedBoolSetting, SharedSetting, SharedSettingsStore};

/// A menu or segmented picker's option: the stored value and its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub tag: String,
    pub label: String,
}

impl Choice {
    pub fn new(tag: impl Into<String>, label: impl Into<String>) -> Self {
        Choice { tag: tag.into(), label: label.into() }
    }
}

/// The index of the option a SwiftUI `Picker` shows as selected: the one
/// whose tag equals the selection; none when no tag does.
pub fn selected_index(choices: &[Choice], selection: &str) -> Option<usize> {
    choices.iter().position(|c| c.tag == selection)
}

/// A short "where this lives" footer shown under every shared pane.
pub struct SharedFileFootnote;

impl SharedFileFootnote {
    pub fn text(file: &SettingsFile, keys: &[&str]) -> String {
        format!(
            "Saved in {} as {} — shared by ntakker, ntakker-cli and untype studio.",
            file.display_path(),
            keys.join(", ")
        )
    }
}

// MARK: - Recording

pub struct RecordingSettings;

impl RecordingSettings {
    pub const FOLDER: SharedSetting = SharedSetting::new(keys::RECORDINGS_DIR, "");
    pub const FORMAT: SharedSetting = SharedSetting::new(keys::FORMAT, "m4a");
    pub const LAYOUT: SharedSetting = SharedSetting::new(keys::LAYOUT, "mixed");
    pub const MIC: SharedSetting = SharedSetting::new(keys::MIC_DEVICE, "");
    pub const MIC_AEC: SharedBoolSetting = SharedBoolSetting::new(keys::MIC_AEC, false);

    pub const FOLDER_HEADER: &'static str = "Recordings folder";
    pub const FOLDER_UNSET: &'static str = "Not set";
    pub const CHOOSE: &'static str = "Choose…";
    pub const CHOOSE_PROMPT: &'static str = "Use This Folder";
    pub const SHOW_IN_FINDER: &'static str = "Show in Finder";
    pub const FOLDER_NOTE: &'static str = "ntakker saves recordings here; untype studio shows the recordings in it.";
    pub const AUDIO_HEADER: &'static str = "Audio";
    pub const FORMAT_LABEL: &'static str = "Format";
    pub const LAYOUT_LABEL: &'static str = "Layout";
    pub const LAYOUT_NOTE: &'static str =
        "Split keeps the two sides apart, which untype studio needs for its echo filter.";
    pub const MICROPHONE_HEADER: &'static str = "Microphone";
    pub const DEVICE_LABEL: &'static str = "Device";
    pub const AEC_LABEL: &'static str = "Echo cancellation while recording";
    pub const AEC_NOTE: &'static str = "Removes the speakers' sound from the microphone as it is recorded (ntakker's live echo canceller). Off by default.";
    pub const FOOTNOTE_KEYS: [&'static str; 5] =
        [keys::RECORDINGS_DIR, keys::FORMAT, keys::LAYOUT, keys::MIC_DEVICE, keys::MIC_AEC];

    pub fn format_choices() -> Vec<Choice> {
        OutputFormat::ALL_CASES.iter().map(|f| Choice::new(f.raw_value(), f.raw_value())).collect()
    }

    pub fn layout_choices() -> Vec<Choice> {
        vec![
            Choice::new(TrackLayout::Mixed.raw_value(), "Mixed — one track"),
            Choice::new(TrackLayout::Split.raw_value(), "Split — mic and system files"),
            Choice::new(TrackLayout::StereoSplit.raw_value(), "Stereo split — mic left, system right"),
        ]
    }

    /// "System default", the connected devices, and the stored device when
    /// it is not among them.
    pub fn device_choices(devices: &[AudioInputDevice], mic: &str) -> Vec<Choice> {
        let mut choices = vec![Choice::new("", "System default")];
        choices.extend(devices.iter().map(|d| Choice::new(d.uid.clone(), d.name.clone())));
        if !mic.is_empty() && !devices.iter().any(|d| d.uid == mic) {
            choices.push(Choice::new(mic, format!("{mic} (not connected)")));
        }
        choices
    }
}

// MARK: - Transcription

/// The Transcription pane's own state: the languages field's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptionSettings {
    pub language_draft: String,
}

impl TranscriptionSettings {
    /// CLI default when unset: Apple on-device.
    pub const PROVIDER: SharedSetting = SharedSetting::new(keys::TRANSCRIBE, "apple");
    pub const SOURCE: SharedSetting = SharedSetting::new(keys::TRANSCRIBE_SOURCE, "mixed");
    pub const FORMAT: SharedSetting = SharedSetting::new(keys::TRANSCRIBE_FORMAT, "jsonl");
    pub const LANGUAGES: SharedSetting = SharedSetting::new(keys::TRANSCRIBE_LANGUAGE, "");

    pub const HEADER: &'static str = "Live transcription";
    pub const PROVIDER_LABEL: &'static str = "Provider";
    pub const SOURCE_LABEL: &'static str = "Transcribe";
    pub const FORMAT_LABEL: &'static str = "Transcript file";
    pub const LANGUAGES_LABEL: &'static str = "Languages, e.g. el-GR, en-US";
    pub const SAVE: &'static str = "Save";
    pub const NOTE: &'static str = "Comma-separated. Leave empty to let the provider detect the language. Provider keys and models are in each provider's pane.";
    pub const FOOTNOTE_KEYS: [&'static str; 4] =
        [keys::TRANSCRIBE, keys::TRANSCRIBE_SOURCE, keys::TRANSCRIBE_FORMAT, keys::TRANSCRIBE_LANGUAGE];

    /// `TranscriptionSettingsPane.providers`, without [`Self::NTAKKER_ONLY`].
    pub const PROVIDERS: [(&'static str, &'static str); 8] = [
        ("none", "Off — no transcription"),
        ("apple", "Apple (on this Mac)"),
        ("apple-cloud", "Apple Cloud"),
        ("soniox", "Soniox"),
        ("gemini", "Google Gemini"),
        ("azure", "Azure OpenAI"),
        ("azure-openai-realtime", "Azure OpenAI Realtime"),
        ("elevenlabs", "ElevenLabs"),
    ];

    /// Providers ntakker still has and the studio does not offer: shown only
    /// while the settings file names one.
    pub const NTAKKER_ONLY: [(&'static str, &'static str); 2] =
        [("parakeet", "Parakeet (set in ntakker)"), ("whisperkit", "WhisperKit (set in ntakker)")];

    pub fn provider_choices(current: &str) -> Vec<Choice> {
        let kept = Self::NTAKKER_ONLY.iter().filter(|(id, _)| *id == current);
        Self::PROVIDERS.iter().chain(kept).map(|(id, name)| Choice::new(*id, *name)).collect()
    }

    pub fn source_choices() -> Vec<Choice> {
        vec![
            Choice::new(TranscriptionSource::Mixed.raw_value(), "Everything (mixed)"),
            Choice::new(TranscriptionSource::Mic.raw_value(), "Microphone only"),
            Choice::new(TranscriptionSource::System.raw_value(), "System audio only"),
            Choice::new(TranscriptionSource::Both.raw_value(), "Both, separately"),
        ]
    }

    pub fn format_choices() -> Vec<Choice> {
        TranscriptFormat::ALL_CASES.iter().map(|f| Choice::new(f.raw_value(), f.raw_value())).collect()
    }

    /// `.onAppear { languageDraft = languages }` and
    /// `.onChange(of: languages) { _, v in languageDraft = v }`.
    pub fn languages_changed(&mut self, languages: &str) {
        self.language_draft = languages.to_string();
    }

    pub fn normalized(s: &str) -> String {
        foundation::split_character(s, ",", true)
            .into_iter()
            .map(foundation::trimming_whitespaces)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// `.disabled(normalized(languageDraft) == languages)` of the Save button.
    pub fn save_disabled(&self, store: &SharedSettingsStore) -> bool {
        Self::normalized(&self.language_draft) == Self::LANGUAGES.get(store)
    }

    /// `saveLanguages()`. Returns whether the store changed.
    pub fn save_languages(&self, store: &mut SharedSettingsStore) -> bool {
        Self::LANGUAGES.set(store, &Self::normalized(&self.language_draft))
    }
}

// MARK: - Studio

pub struct StudioSettings;

impl StudioSettings {
    pub const STRENGTH: SharedSetting = SharedSetting::new(keys::STUDIO_ECHO_STRENGTH, "1");
    pub const SUPPRESSION: SharedSetting = SharedSetting::new(keys::STUDIO_ECHO_SUPPRESSION, "high");
    pub const ADAPTATION: SharedSetting = SharedSetting::new(keys::STUDIO_ECHO_ADAPTATION, "fast");

    pub const ECHO_HEADER: &'static str = "Echo filter";
    pub const STRENGTH_LABEL: &'static str = "Strength";
    pub const SUPPRESSION_LABEL: &'static str = "Extra suppression";
    pub const ADAPTATION_LABEL: &'static str = "Adaptation";
    pub const ECHO_NOTE: &'static str = "Used by untype studio's Remove echo while listening, by Remove Echo into a Copy and by Export Copy with echo removal. The echo delay is set per recording, in the studio's player.";
    pub const CALENDAR_HEADER: &'static str = "Calendar";
    pub const FOOTNOTE_KEYS: [&'static str; 5] = [
        keys::STUDIO_ECHO_STRENGTH,
        keys::STUDIO_ECHO_SUPPRESSION,
        keys::STUDIO_ECHO_ADAPTATION,
        keys::CALENDAR_COMMAND,
        keys::CALENDAR_IGNORED_WORDS,
    ];

    /// The slider's value: `Double(strength) ?? 1`.
    pub fn strength_value(strength: &str) -> f64 {
        foundation::parse_double(strength).unwrap_or(1.0)
    }

    /// `"\(Int(((Double(strength) ?? 1) * 100).rounded())) %"`.
    ///
    /// Swift's `Int(_:)` traps when the value is not finite or does not fit
    /// (a stored `nan`, `inf` or `1e300` crashes the pane). The port does
    /// not crash: Rust's conversion gives 0 for NaN and the nearest `i64`
    /// otherwise.
    pub fn strength_percent(strength: &str) -> String {
        format!("{} %", (Self::strength_value(strength) * 100.0).round() as i64)
    }

    /// What the slider writes: `String(format: "%.2f", value)`.
    pub fn strength_text(value: f64) -> String {
        format!("{value:.2}")
    }

    pub fn suppression_choices() -> Vec<Choice> {
        vec![Choice::new("off", "Off"), Choice::new("low", "Low"), Choice::new("high", "High")]
    }

    pub fn adaptation_choices() -> Vec<Choice> {
        vec![Choice::new("stable", "Stable"), Choice::new("fast", "Fast")]
    }

    /// The two `SettingsTextRow`s of the Calendar section, as a row list.
    pub fn calendar_rows(file: &SettingsFile) -> ScrollPane {
        let mut pane = ScrollPane::new(file);
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Calendar command",
            keys::CALENDAR_COMMAND,
            "/full/path/fixer calendar export --from {from} --to {to} --no-description",
            Some("A command line that prints your calendar as JSON. {from} and {to} are replaced by the first and last day (YYYY-MM-DD). Give the program's full path: apps started from the Dock do not see your shell's PATH. Used by the studio to find the meeting a recording is (Info ▸ Meeting, and `untype-studio match-meetings`)."),
            None,
        )));
        pane.push(PaneItem::TextRow(SettingsTextRow::new(
            file,
            "Words to ignore",
            keys::CALENDAR_IGNORED_WORDS,
            "acme, bank, prep",
            Some("Words of your recording names that say nothing about which meeting it was, separated by commas: your company's name, a team's, prep or test. A word of the name that is also in a meeting's subject counts towards that meeting, so these would match the wrong one. The studio itself already ignores the words untype puts in file names (recording, meeting, call, copy, clean, …), dates and words shorter than three letters."),
            None,
        )));
        pane
    }
}

// MARK: - Views

use gpui::{App, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription, Window, div, prelude::*, px};
use native_look::dialogs;
use native_look::prelude::*;
use ntakker_core::AudioDeviceEnumerator;

use crate::panes::scroll_pane_view::{PaneModel, RowLayout, ScrollPaneView};

/// The value of a string setting among `choices`, and the handler that
/// writes the chosen option's tag.
fn setting_choice(
    setting: SharedSetting,
    choices: Vec<Choice>,
    store: &Entity<SharedSettingsStore>,
    cx: &App,
) -> (Vec<gpui::SharedString>, Option<usize>, Box<dyn Fn(&usize, &mut Window, &mut App)>) {
    let current = setting.get(store.read(cx));
    let selected = selected_index(&choices, &current);
    let labels = choices.iter().map(|c| c.label.clone().into()).collect();
    let store = store.clone();
    let on_change = Box::new(move |index: &usize, _: &mut Window, cx: &mut App| {
        if let Some(choice) = choices.get(*index) {
            setting.set_in(&store, &choice.tag, cx);
        }
    });
    (labels, selected, on_change)
}

/// A menu `Picker` bound to a string setting, as a grouped form draws it.
fn setting_picker(
    id: &'static str,
    setting: SharedSetting,
    choices: Vec<Choice>,
    store: &Entity<SharedSettingsStore>,
    cx: &App,
) -> Picker {
    let (labels, selected, on_change) = setting_choice(setting, choices, store, cx);
    crate::extras::widgets::form_menu_picker(id, labels, selected, on_change)
}

/// A segmented `Picker` bound to a string setting.
fn setting_segments(
    id: &'static str,
    setting: SharedSetting,
    choices: Vec<Choice>,
    store: &Entity<SharedSettingsStore>,
    cx: &App,
) -> Picker {
    let (labels, selected, on_change) = setting_choice(setting, choices, store, cx);
    let mut picker = Picker::new(id, labels, selected.unwrap_or(0)).style(PickerStyle::Segmented);
    if selected.is_none() {
        picker = picker.no_selection();
    }
    picker.on_change(on_change)
}

fn note(content: &str) -> FormRow {
    FormRow::custom(div().w_full().child(text(content.to_string()).font(Font::CAPTION).fg(Fg::Secondary)))
}

fn footnote(file: &SettingsFile, keys: &[&str], cx: &App) -> Section {
    Section::new().row(FormRow::custom(div().w_full().child(crate::extras::widgets::selectable_text(
        "shared-file-footnote",
        SharedFileFootnote::text(file, keys),
        Font::CAPTION,
        Fg::Secondary,
        cx,
    ))))
}

/// A section after the first, as SwiftUI's grouped form spaces it: 10 pt
/// under the section before, and 20 pt more over a header. (native-look's
/// `Form` puts 20 pt between all sections.)
fn later(section: Section, has_header: bool) -> gpui::Div {
    div().w_full().mt(px(if has_header { 11. } else { -9.5 })).child(section)
}

fn form_scroll(id: &'static str, scroll: &gpui::ScrollHandle, form: Form) -> gpui::Div {
    crate::extras::widgets::scroll_view(id, scroll, form)
}

pub struct RecordingSettingsPane {
    store: Entity<SharedSettingsStore>,
    devices: Vec<AudioInputDevice>,
    scroll: gpui::ScrollHandle,
}

impl RecordingSettingsPane {
    pub fn new(store: Entity<SharedSettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        // `.onAppear { devices = (try? AudioDeviceEnumerator.listInputs()) ?? [] }`
        let devices = AudioDeviceEnumerator::list_inputs().unwrap_or_default();
        RecordingSettingsPane { store, devices, scroll: gpui::ScrollHandle::new() }
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = RecordingSettings::FOLDER.get(self.store.read(cx));
        let mut panel =
            OpenPanel::folders().can_create_directories(true).prompt(RecordingSettings::CHOOSE_PROMPT);
        if !folder.is_empty() {
            panel = panel.directory(folder);
        }
        let store = self.store.clone();
        panel.show(window, cx, move |paths, _, cx| {
            if let Some(path) = paths.first() {
                RecordingSettings::FOLDER.set_in(&store, &foundation::path_string(path), cx);
            }
        });
    }
}

impl Render for RecordingSettingsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let file = store.file().clone();
        let folder = RecordingSettings::FOLDER.get(store);
        let mic = RecordingSettings::MIC.get(store);
        let mic_aec = RecordingSettings::MIC_AEC.get(store);
        let aec_store = self.store.clone();
        let shown_folder = folder.clone();
        form_scroll(
            "recording-pane",
            &self.scroll.clone(),
            Form::new()
                .child(
                    Section::new()
                        .header(RecordingSettings::FOLDER_HEADER)
                        .row(FormRow::custom(
                            hstack()
                                .w_full()
                                .py(px(2.))
                                .child(div().flex_1().min_w_0().child(if folder.is_empty() {
                                    text(RecordingSettings::FOLDER_UNSET).fg(Fg::Secondary).line_limit(1).truncation(Truncation::Middle)
                                } else {
                                    text(folder.clone()).line_limit(1).truncation(Truncation::Middle)
                                }))
                                .child(
                                    Button::new("choose-folder", RecordingSettings::CHOOSE)
                                        .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))),
                                )
                                .when(!folder.is_empty(), |this| {
                                    this.child(Button::icon("open-folder", "folder").help(RecordingSettings::SHOW_IN_FINDER).on_click(
                                        move |_, _, _| {
                                            dialogs::open_path(std::path::Path::new(&shown_folder));
                                        },
                                    ))
                                }),
                        ))
                        .row(note(RecordingSettings::FOLDER_NOTE)),
                )
                .child(later(
                    Section::new()
                        .header(RecordingSettings::AUDIO_HEADER)
                        .row(FormRow::new(RecordingSettings::FORMAT_LABEL).control(setting_picker(
                            "format",
                            RecordingSettings::FORMAT,
                            RecordingSettings::format_choices(),
                            &self.store,
                            cx,
                        )))
                        .row(FormRow::new(RecordingSettings::LAYOUT_LABEL).control(setting_picker(
                            "layout",
                            RecordingSettings::LAYOUT,
                            RecordingSettings::layout_choices(),
                            &self.store,
                            cx,
                        )))
                        .row(note(RecordingSettings::LAYOUT_NOTE)),
                    true,
                ))
                .child(later(
                    Section::new()
                        .header(RecordingSettings::MICROPHONE_HEADER)
                        .row(FormRow::new(RecordingSettings::DEVICE_LABEL).control(setting_picker(
                            "mic-device",
                            RecordingSettings::MIC,
                            RecordingSettings::device_choices(&self.devices, &mic),
                            &self.store,
                            cx,
                        )))
                        .row(
                            FormRow::new(RecordingSettings::AEC_LABEL).control(
                                Toggle::new("mic-aec", "", mic_aec)
                                    .style(ToggleStyle::Switch)
                                    .control_size(ControlSize::Mini)
                                    .on_toggle(move |on: &bool, _, cx| RecordingSettings::MIC_AEC.set_in(&aec_store, *on, cx)),
                            ),
                        )
                        .row(note(RecordingSettings::AEC_NOTE)),
                    true,
                ))
                .child(later(footnote(&file, &RecordingSettings::FOOTNOTE_KEYS, cx), false)),
        )
    }
}

pub struct TranscriptionSettingsPane {
    store: Entity<SharedSettingsStore>,
    model: TranscriptionSettings,
    /// The languages setting as last seen (`.onChange(of: languages)`).
    languages: String,
    draft: Entity<InputState>,
    scroll: gpui::ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl TranscriptionSettingsPane {
    pub fn new(store: Entity<SharedSettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let languages = TranscriptionSettings::LANGUAGES.get(store.read(cx));
        let mut model = TranscriptionSettings::default();
        model.languages_changed(&languages);
        let draft = cx.new(|cx| InputState::new(window, cx).default_value(languages.clone()));
        let subscriptions = vec![
            cx.observe_in(&store, window, |this, store, window, cx| {
                let languages = TranscriptionSettings::LANGUAGES.get(store.read(cx));
                if languages != this.languages {
                    this.languages = languages.clone();
                    this.model.languages_changed(&languages);
                    this.draft.update(cx, |state, cx| state.set_value(languages, window, cx));
                }
                cx.notify();
            }),
            cx.subscribe_in(&draft, window, |this, state, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.model.language_draft = state.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.save_languages(cx),
                _ => {}
            }),
        ];
        TranscriptionSettingsPane { store, model, languages, draft, scroll: gpui::ScrollHandle::new(), _subscriptions: subscriptions }
    }

    fn save_languages(&mut self, cx: &mut Context<Self>) {
        let model = self.model.clone();
        self.store.update(cx, |store, cx| {
            if model.save_languages(store) {
                cx.notify();
            }
        });
    }
}

impl Render for TranscriptionSettingsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let file = store.file().clone();
        let save_disabled = self.model.save_disabled(store);
        form_scroll(
            "transcription-pane",
            &self.scroll.clone(),
            Form::new()
                .child(
                    Section::new()
                        .header(TranscriptionSettings::HEADER)
                        .row(FormRow::new(TranscriptionSettings::PROVIDER_LABEL).control(setting_picker(
                            "provider",
                            TranscriptionSettings::PROVIDER,
                            TranscriptionSettings::provider_choices(&TranscriptionSettings::PROVIDER.get(store)),
                            &self.store,
                            cx,
                        )))
                        .row(FormRow::new(TranscriptionSettings::SOURCE_LABEL).control(setting_picker(
                            "source",
                            TranscriptionSettings::SOURCE,
                            TranscriptionSettings::source_choices(),
                            &self.store,
                            cx,
                        )))
                        .row(FormRow::new(TranscriptionSettings::FORMAT_LABEL).control(setting_picker(
                            "transcript-format",
                            TranscriptionSettings::FORMAT,
                            TranscriptionSettings::format_choices(),
                            &self.store,
                            cx,
                        )))
                        .row(FormRow::custom(
                            hstack()
                                .w_full()
                                .child(div().flex_none().child(TranscriptionSettings::LANGUAGES_LABEL))
                                .child(crate::extras::widgets::trailing_field(&self.draft, window, cx))
                                .child(
                                    Button::new("save-languages", TranscriptionSettings::SAVE)
                                        .disabled(save_disabled)
                                        .on_click(cx.listener(|this, _, _, cx| this.save_languages(cx))),
                                ),
                        ))
                        .row(note(TranscriptionSettings::NOTE)),
                )
                .child(later(footnote(&file, &TranscriptionSettings::FOOTNOTE_KEYS, cx), false)),
        )
    }
}

pub struct StudioSettingsPane {
    store: Entity<SharedSettingsStore>,
    calendar: Entity<ScrollPaneView>,
    scroll: gpui::ScrollHandle,
}

impl StudioSettingsPane {
    pub fn new(store: Entity<SharedSettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let file = store.read(cx).file().clone();
        let calendar = cx.new(|cx| {
            ScrollPaneView::new(PaneModel::Rows(StudioSettings::calendar_rows(&file)), RowLayout::Form, window, cx)
        });
        cx.observe(&calendar, |_, _, cx| cx.notify()).detach();
        StudioSettingsPane { store, calendar, scroll: gpui::ScrollHandle::new() }
    }
}

impl Render for StudioSettingsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let file = store.file().clone();
        let strength = StudioSettings::STRENGTH.get(store);
        let slider_store = self.store.clone();
        let command = self.calendar.update(cx, |rows, cx| rows.row_element(0, cx));
        let words = self.calendar.update(cx, |rows, cx| rows.row_element(1, cx));
        form_scroll(
            "studio-pane",
            &self.scroll.clone(),
            Form::new()
                .child(
                    Section::new()
                        .header(StudioSettings::ECHO_HEADER)
                        .row(FormRow::custom(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .py(px(2.5))
                                .gap(px(8.))
                                .child(
                                    hstack()
                                        .w_full()
                                        .child(div().flex_none().child(StudioSettings::STRENGTH_LABEL))
                                        .child(spacer())
                                        .child(
                                            text(StudioSettings::strength_percent(&strength))
                                                .monospaced_digit()
                                                .fg(Fg::Secondary),
                                        ),
                                )
                                .child(
                                    hstack().w_full().child(spacer()).child(
                                        div().flex_none().w(gpui::relative(0.55)).child(
                                            Slider::new("echo-strength", StudioSettings::strength_value(&strength), 0.0..=1.0)
                                                .step(0.05)
                                                .on_change(move |value: &f64, _, cx| {
                                                    StudioSettings::STRENGTH.set_in(
                                                        &slider_store,
                                                        &StudioSettings::strength_text(*value),
                                                        cx,
                                                    )
                                                }),
                                        ),
                                    ),
                                ),
                        ))
                        .row(
                            FormRow::new(StudioSettings::SUPPRESSION_LABEL).control(
                                setting_segments(
                                    "suppression",
                                    StudioSettings::SUPPRESSION,
                                    StudioSettings::suppression_choices(),
                                    &self.store,
                                    cx,
                                ),
                            ),
                        )
                        .row(
                            FormRow::new(StudioSettings::ADAPTATION_LABEL).control(
                                setting_segments(
                                    "adaptation",
                                    StudioSettings::ADAPTATION,
                                    StudioSettings::adaptation_choices(),
                                    &self.store,
                                    cx,
                                ),
                            ),
                        )
                        .row(note(StudioSettings::ECHO_NOTE)),
                )
                .child(later(
                    Section::new()
                        .header(StudioSettings::CALENDAR_HEADER)
                        .row(FormRow::custom(div().w_full().py(px(2.)).child(command)))
                        .row(FormRow::custom(div().w_full().py(px(2.)).child(words))),
                    true,
                ))
                .child(later(footnote(&file, &StudioSettings::FOOTNOTE_KEYS, cx), false)),
        )
    }
}
