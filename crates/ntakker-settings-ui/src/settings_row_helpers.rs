//! Port of `Sources/NtakkerSettingsUI/SettingsRowHelpers.swift` —
//! reusable rows used by every per-provider settings section.
//!
//! All rows persist their value to `~/.tool-agents/untype-studio/.env`
//! (mode 0600) via `EnvFileStore.upsert(...)`, AND `setenv` the new
//! value into the running process so the next Start picks it up
//! without an app restart. This mirrors `ProviderKeyField` and
//! matches the documented four-tier resolution chain.
//!
//! Each Swift row view is split in two here: the type of the same name in
//! this module is its state and behaviour (what `@State`, `.onAppear`,
//! `.onChange`, `.onSubmit` and the timers do), testable without a window;
//! `settings_row_views` draws it and feeds it the events.
//!
//! SwiftUI behaviour the models reproduce on purpose (verified with the
//! original views, see `tests/fixtures/open_pane/README.md`): a row's
//! `@State` starts at `false` / `""`, `.onAppear` loads the stored value or
//! the default into it, and `.onChange` then fires for that load as for a
//! user's change. A toggle whose stored-or-default value is `true` and a
//! picker whose stored-or-default option is not `""` therefore WRITE that
//! value when their pane is opened (`SettingsRowHelpers.swift:208-210, 218`
//! and `295-297, 305`).

use std::ops::RangeInclusive;

use ntakker_core::config::shared_settings::SharedSettings;
use ntakker_core::foundation;

use crate::settings_file::SettingsFile;

/// Tool name passed to every `EnvFileStore` call.
pub struct SettingsConstants;

impl SettingsConstants {
    pub const TOOL_AGENTS_NAME: &'static str = SharedSettings::TOOL_NAME;
}

/// The auto-save delay of the text rows (`Task.sleep(nanoseconds: 600_000_000)`).
pub const DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(600);
/// How long a text row's "Saved." stays (`2_500_000_000` ns).
pub const TEXT_FEEDBACK_CLEAR: std::time::Duration = std::time::Duration::from_millis(2500);
/// How long a number row's check mark stays (`2_000_000_000` ns).
pub const SAVED_FLASH: std::time::Duration = std::time::Duration::from_millis(2000);

/// What a row asks its view to do after an event.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RowEffects {
    /// `scheduleDebouncedSave()`: after [`DEBOUNCE`], call
    /// `debounce_elapsed(token)`.
    pub debounce: Option<u64>,
    /// `scheduleFeedbackClear()`: after [`TEXT_FEEDBACK_CLEAR`], call
    /// `feedback_clear_elapsed(snapshot)`.
    pub feedback_clear: Option<Option<String>>,
    /// `flashSaved()`: after [`SAVED_FLASH`], call `saved_flash_elapsed()`.
    pub saved_flash: bool,
}

impl RowEffects {
    fn debounce(token: u64) -> Self {
        RowEffects { debounce: Some(token), ..Default::default() }
    }
}

// MARK: - Generic single-line text row

/// `.dirty` while the user has typed a value that does not yet
/// match disk. `.saved` once the autosave has flushed. `.error`
/// when the most recent save threw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    Clean,
    Dirty,
    Saved,
    Error(String),
}

/// Plain text row with debounced auto-save (~600 ms after the last
/// keystroke) PLUS instant commit on Tab / Enter. Status badge
/// (●/✓/⚠) shows whether the on-screen value matches the on-disk
/// value. Suitable for non-secret strings (endpoints, deployment
/// names, model ids, language codes). For secrets use
/// `ProviderKeyField` instead — secrets must NOT auto-save partial
/// keystrokes.
#[derive(Clone, Debug)]
pub struct SettingsTextRow {
    pub label: String,
    pub env_var_name: String,
    pub placeholder: String,
    pub help_text: Option<String>,
    /// Optional documented default. (Swift stores it and never shows it.)
    pub default_value: Option<String>,
    file: SettingsFile,
    typed: String,
    last_saved: String,
    save_counter: u64,
    feedback: Option<String>,
}

impl SettingsTextRow {
    pub fn new(
        file: &SettingsFile,
        label: &str,
        env_var_name: &str,
        placeholder: &str,
        help_text: Option<&str>,
        default_value: Option<&str>,
    ) -> Self {
        SettingsTextRow {
            label: label.to_string(),
            env_var_name: env_var_name.to_string(),
            placeholder: placeholder.to_string(),
            help_text: help_text.map(str::to_string),
            default_value: default_value.map(str::to_string),
            file: file.clone(),
            typed: String::new(),
            last_saved: String::new(),
            save_counter: 0,
            feedback: None,
        }
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    pub fn state(&self) -> SaveState {
        if let Some(feedback) = &self.feedback {
            if feedback.starts_with("Saved") {
                return SaveState::Saved;
            }
            return SaveState::Error(feedback.clone());
        }
        if foundation::trimming_whitespaces_and_newlines(&self.typed)
            == foundation::trimming_whitespaces_and_newlines(&self.last_saved)
        {
            SaveState::Clean
        } else {
            SaveState::Dirty
        }
    }

    /// The `.help` of the badge for a state.
    pub fn badge_help(state: &SaveState) -> &'static str {
        match state {
            SaveState::Clean => "On disk.",
            SaveState::Dirty => "Editing… auto-save in ~600 ms (or press Enter).",
            SaveState::Saved => "Saved.",
            SaveState::Error(_) => "Save failed.",
        }
    }

    /// `.onAppear { reload() }`, and the `.onChange(of: typed)` that follows
    /// when the stored value is not empty.
    pub fn appear(&mut self) -> RowEffects {
        let before = self.typed.clone();
        self.reload();
        if self.typed != before { RowEffects::debounce(self.schedule_debounced_save()) } else { RowEffects::default() }
    }

    fn reload(&mut self) {
        self.typed = self.file.read(&self.env_var_name).unwrap_or_default();
        self.last_saved = self.typed.clone();
    }

    /// The user edited the field (`.onChange(of: typed)`).
    pub fn typed_changed(&mut self, typed: &str) -> RowEffects {
        if self.typed == typed {
            return RowEffects::default();
        }
        self.typed = typed.to_string();
        RowEffects::debounce(self.schedule_debounced_save())
    }

    fn schedule_debounced_save(&mut self) -> u64 {
        self.save_counter += 1;
        self.save_counter
    }

    /// The 600 ms after `token` was handed out have passed.
    pub fn debounce_elapsed(&mut self, token: u64) -> RowEffects {
        if token != self.save_counter {
            return RowEffects::default(); // user typed again
        }
        self.commit()
    }

    /// `.onSubmit { commit() }` and the debounced save.
    pub fn commit(&mut self) -> RowEffects {
        let trimmed = foundation::trimming_whitespaces_and_newlines(&self.typed).to_string();
        // Skip no-op writes (also resets the badge cleanly).
        if trimmed == foundation::trimming_whitespaces_and_newlines(&self.last_saved) {
            self.feedback = None;
            return RowEffects::default();
        }
        match self.file.upsert(&self.env_var_name, &trimmed) {
            Ok(()) => {
                self.last_saved = trimmed;
                self.feedback = Some("Saved.".to_string());
                RowEffects { feedback_clear: Some(self.feedback.clone()), ..Default::default() }
            }
            Err(error) => {
                self.feedback = Some(format!("Save failed: {}", error.localized_description()));
                RowEffects::default()
            }
        }
    }

    /// The 2.5 s of a `scheduleFeedbackClear()` have passed.
    pub fn feedback_clear_elapsed(&mut self, snapshot: &Option<String>) {
        if &self.feedback == snapshot {
            self.feedback = None;
        }
    }
}

// MARK: - Boolean toggle row

#[derive(Clone, Debug)]
pub struct SettingsToggleRow {
    pub label: String,
    pub env_var_name: String,
    pub help_text: Option<String>,
    pub default_value: bool,
    file: SettingsFile,
    value: bool,
}

impl SettingsToggleRow {
    pub fn new(file: &SettingsFile, label: &str, env_var_name: &str, help_text: Option<&str>, default_value: bool) -> Self {
        SettingsToggleRow {
            label: label.to_string(),
            env_var_name: env_var_name.to_string(),
            help_text: help_text.map(str::to_string),
            default_value,
            file: file.clone(),
            value: false,
        }
    }

    pub fn value(&self) -> bool {
        self.value
    }

    /// `.onAppear { reload() }`, and the `.onChange(of: value)` that follows
    /// when the loaded value is `true`: it is written to the file.
    pub fn appear(&mut self) {
        let before = self.value;
        self.reload();
        if self.value != before {
            self.commit(self.value);
        }
    }

    fn reload(&mut self) {
        self.value = match self.file.read(&self.env_var_name) {
            Some(stored) => match stored.to_lowercase().as_str() {
                "1" | "true" | "yes" => true,
                "0" | "false" | "no" => false,
                _ => self.default_value,
            },
            None => self.default_value,
        };
    }

    /// The user flipped the toggle.
    pub fn set(&mut self, value: bool) {
        if self.value == value {
            return;
        }
        self.value = value;
        self.commit(value);
    }

    fn commit(&mut self, new_value: bool) {
        let _ = self.file.upsert(&self.env_var_name, if new_value { "true" } else { "false" });
    }
}

// MARK: - Enum picker row

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PickerOption {
    /// env-var value
    pub id: String,
    pub display_name: String,
}

impl PickerOption {
    pub fn new(id: &str, display_name: &str) -> Self {
        PickerOption { id: id.to_string(), display_name: display_name.to_string() }
    }
}

#[derive(Clone, Debug)]
pub struct SettingsPickerRow {
    pub label: String,
    pub env_var_name: String,
    pub options: Vec<PickerOption>,
    pub help_text: Option<String>,
    pub default_value: String,
    file: SettingsFile,
    selection: String,
}

impl SettingsPickerRow {
    pub fn new(
        file: &SettingsFile,
        label: &str,
        env_var_name: &str,
        options: Vec<PickerOption>,
        help_text: Option<&str>,
        default_value: &str,
    ) -> Self {
        SettingsPickerRow {
            label: label.to_string(),
            env_var_name: env_var_name.to_string(),
            options,
            help_text: help_text.map(str::to_string),
            default_value: default_value.to_string(),
            file: file.clone(),
            selection: String::new(),
        }
    }

    pub fn selection(&self) -> &str {
        &self.selection
    }

    /// The index of the selected option; `None` when no option has the
    /// selection's id.
    pub fn selected_index(&self) -> Option<usize> {
        self.options.iter().position(|o| o.id == self.selection)
    }

    /// `.onAppear { reload() }`, and the `.onChange(of: selection)` that
    /// follows when the loaded option is not `""`: it is written to the file.
    pub fn appear(&mut self) {
        let before = self.selection.clone();
        self.reload();
        if self.selection != before {
            self.commit();
        }
    }

    fn reload(&mut self) {
        let normalised = self.file.read(&self.env_var_name).unwrap_or_else(|| self.default_value.clone());
        self.selection =
            if self.options.iter().any(|o| o.id == normalised) { normalised } else { self.default_value.clone() };
    }

    /// The user chose an option.
    pub fn select(&mut self, id: &str) {
        if self.selection == id {
            return;
        }
        self.selection = id.to_string();
        self.commit();
    }

    fn commit(&mut self) {
        let _ = self.file.upsert(&self.env_var_name, &self.selection);
    }
}

// MARK: - Numeric rows

/// The badge of a number row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberBadge {
    Error,
    Saved,
    Dirty,
    Clean,
}

/// What `SettingsIntRow` and `SettingsFloatRow` share (in Swift the two are
/// the same code but for the parse and the texts).
#[derive(Clone, Debug)]
struct NumberRowState {
    file: SettingsFile,
    env_var_name: String,
    raw: String,
    last_saved: String,
    save_counter: u64,
    error_text: Option<String>,
    saved_flash: bool,
}

impl NumberRowState {
    fn new(file: &SettingsFile, env_var_name: &str) -> Self {
        NumberRowState {
            file: file.clone(),
            env_var_name: env_var_name.to_string(),
            raw: String::new(),
            last_saved: String::new(),
            save_counter: 0,
            error_text: None,
            saved_flash: false,
        }
    }

    fn badge(&self) -> NumberBadge {
        if self.error_text.is_some() {
            NumberBadge::Error
        } else if self.saved_flash {
            NumberBadge::Saved
        } else if self.raw != self.last_saved {
            NumberBadge::Dirty
        } else {
            NumberBadge::Clean
        }
    }

    fn appear(&mut self) -> RowEffects {
        let before = self.raw.clone();
        self.raw = self.file.read(&self.env_var_name).unwrap_or_default();
        self.last_saved = self.raw.clone();
        if self.raw != before { RowEffects::debounce(self.schedule()) } else { RowEffects::default() }
    }

    fn raw_changed(&mut self, raw: &str) -> RowEffects {
        if self.raw == raw {
            return RowEffects::default();
        }
        self.raw = raw.to_string();
        RowEffects::debounce(self.schedule())
    }

    fn schedule(&mut self) -> u64 {
        self.save_counter += 1;
        self.save_counter
    }

    /// `commit()`: `parse` gives the text to store, or the error text.
    fn commit(&mut self, parse: impl FnOnce(&str) -> Result<String, String>) -> RowEffects {
        let trimmed = foundation::trimming_whitespaces_and_newlines(&self.raw).to_string();
        if trimmed == self.last_saved {
            return RowEffects::default();
        }
        if trimmed.is_empty() {
            let _ = self.file.upsert(&self.env_var_name, "");
            self.last_saved = trimmed;
            self.error_text = None;
            return self.flash_saved();
        }
        match parse(&trimmed) {
            Err(message) => {
                self.error_text = Some(message);
                RowEffects::default()
            }
            Ok(text) => {
                let _ = self.file.upsert(&self.env_var_name, &text);
                self.last_saved = trimmed;
                self.error_text = None;
                self.flash_saved()
            }
        }
    }

    fn flash_saved(&mut self) -> RowEffects {
        self.saved_flash = true;
        RowEffects { saved_flash: true, ..Default::default() }
    }
}

// MARK: - Numeric (Int) row

#[derive(Clone, Debug)]
pub struct SettingsIntRow {
    pub label: String,
    pub env_var_name: String,
    pub range: RangeInclusive<i64>,
    pub help_text: Option<String>,
    pub default_value: Option<i64>,
    state: NumberRowState,
}

impl SettingsIntRow {
    pub fn new(
        file: &SettingsFile,
        label: &str,
        env_var_name: &str,
        range: RangeInclusive<i64>,
        help_text: Option<&str>,
        default_value: Option<i64>,
    ) -> Self {
        SettingsIntRow {
            label: label.to_string(),
            env_var_name: env_var_name.to_string(),
            range,
            help_text: help_text.map(str::to_string),
            default_value,
            state: NumberRowState::new(file, env_var_name),
        }
    }

    pub fn raw(&self) -> &str {
        &self.state.raw
    }
    pub fn error_text(&self) -> Option<&str> {
        self.state.error_text.as_deref()
    }
    pub fn badge(&self) -> NumberBadge {
        self.state.badge()
    }

    pub fn default_placeholder(&self) -> String {
        match self.default_value {
            Some(value) => format!("default {value}"),
            None => "(unset)".to_string(),
        }
    }

    pub fn appear(&mut self) -> RowEffects {
        self.state.appear()
    }
    pub fn raw_changed(&mut self, raw: &str) -> RowEffects {
        self.state.raw_changed(raw)
    }
    pub fn debounce_elapsed(&mut self, token: u64) -> RowEffects {
        if token != self.state.save_counter {
            return RowEffects::default();
        }
        self.commit()
    }
    pub fn saved_flash_elapsed(&mut self) {
        self.state.saved_flash = false;
    }

    pub fn commit(&mut self) -> RowEffects {
        let range = self.range.clone();
        self.state.commit(|trimmed| match foundation::parse_int(trimmed) {
            Some(parsed) if range.contains(&parsed) => Ok(parsed.to_string()),
            _ => Err(format!("Must be an integer in {}..{}.", range.start(), range.end())),
        })
    }
}

// MARK: - Numeric (Float) row

#[derive(Clone, Debug)]
pub struct SettingsFloatRow {
    pub label: String,
    pub env_var_name: String,
    pub range: RangeInclusive<f32>,
    pub help_text: Option<String>,
    pub default_value: Option<f32>,
    state: NumberRowState,
}

impl SettingsFloatRow {
    pub fn new(
        file: &SettingsFile,
        label: &str,
        env_var_name: &str,
        range: RangeInclusive<f32>,
        help_text: Option<&str>,
        default_value: Option<f32>,
    ) -> Self {
        SettingsFloatRow {
            label: label.to_string(),
            env_var_name: env_var_name.to_string(),
            range,
            help_text: help_text.map(str::to_string),
            default_value,
            state: NumberRowState::new(file, env_var_name),
        }
    }

    pub fn raw(&self) -> &str {
        &self.state.raw
    }
    pub fn error_text(&self) -> Option<&str> {
        self.state.error_text.as_deref()
    }
    pub fn badge(&self) -> NumberBadge {
        self.state.badge()
    }

    pub fn default_placeholder(&self) -> String {
        match self.default_value {
            Some(value) => format!("default {value:.2}"),
            None => "(unset)".to_string(),
        }
    }

    pub fn appear(&mut self) -> RowEffects {
        self.state.appear()
    }
    pub fn raw_changed(&mut self, raw: &str) -> RowEffects {
        self.state.raw_changed(raw)
    }
    pub fn debounce_elapsed(&mut self, token: u64) -> RowEffects {
        if token != self.state.save_counter {
            return RowEffects::default();
        }
        self.commit()
    }
    pub fn saved_flash_elapsed(&mut self) {
        self.state.saved_flash = false;
    }

    pub fn commit(&mut self) -> RowEffects {
        let range = self.range.clone();
        self.state.commit(|trimmed| match foundation::parse_float(trimmed) {
            Some(parsed) if range.contains(&parsed) => Ok(float_description(parsed)),
            _ => Err(format!("Must be a decimal in {:.2}..{:.2}.", range.start(), range.end())),
        })
    }
}

/// Swift `String(float)` / `float.description`: the shortest digits that
/// read back to the same `Float`, as a decimal between 1e-4 and 2^24 and in
/// exponent form (`1e-05`, `1.5e+08`) outside. (The `Float` counterpart of
/// `ntakker_core::foundation::double_description`.)
pub fn float_description(value: f32) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf".to_string() } else { "inf".to_string() };
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let magnitude = value.abs();
    if magnitude == 0.0 {
        return format!("{sign}0.0");
    }
    let scientific = format!("{magnitude:e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("exponent");
    let exponent: i32 = exponent.parse().expect("exponent digits");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();

    if exponent < -4 || magnitude > 16_777_216.0 {
        let (head, tail) = digits.split_at(1);
        let fraction = if tail.is_empty() { String::new() } else { format!(".{tail}") };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        return format!("{sign}{head}{fraction}e{exponent_sign}{:02}", exponent.abs());
    }
    if exponent < 0 {
        let zeros = "0".repeat((-exponent - 1) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let integer_len = exponent as usize + 1;
    if digits.len() <= integer_len {
        let zeros = "0".repeat(integer_len - digits.len());
        format!("{sign}{digits}{zeros}.0")
    } else {
        let (integer, fraction) = digits.split_at(integer_len);
        format!("{sign}{integer}.{fraction}")
    }
}
