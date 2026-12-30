//! Port of `Sources/untype-studio/Model/StudioUpdateModel.swift` — FR-STU-32 (2026-11-27).
//!
//! The updater as the app sees it: a look at GitHub 30 s after the start
//! and every 6 hours (Settings ▸ General ▸ Updates can turn it off), an
//! offer window once per version, and Install and Restart. The steps that
//! need no interface are in `untype_studio_kit::update::studio_updater`.
//!
//! The model is a GPUI entity; `StudioUpdateModel::shared(cx)` is the
//! app's one (`StudioUpdateModel.shared`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, Global, IntoElement, ParentElement, Render, Styled, Task,
    Window, div, prelude::*, px,
};
use jiff::Timestamp;
use native_look::prelude::*;
use native_look::shell::{self, WindowConfig, content_root};
use ntakker_core::foundation::{self as nf, AnyError, date as nfdate};
use ntakker_core::logging::logger_factory::Logger;
use ntakker_settings_ui::UserDefaults;
use untype_studio_kit::update::studio_updater::{
    StudioRelease, StudioUpdateError, StudioUpdateInstaller, StudioUpdatePolicy, StudioVersion,
};

use crate::foundation_bridge as fb;
use crate::views::markdown_text::MarkdownText;

/// `StudioUpdateModel.Phase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Installing(String),
    Failed(String),
}

/// Asks for the latest release (`StudioUpdateInstaller.latestRelease()`).
pub type ReleaseSource = Arc<dyn Fn() -> Result<Option<StudioRelease>, AnyError> + Send + Sync>;

/// What the model is made of in the app; tests give their own (a
/// throwaway defaults suite, a local server).
#[derive(Clone)]
pub struct UpdateEnvironment {
    /// `UserDefaults.standard`.
    pub defaults: UserDefaults,
    /// `StudioVersion.current`.
    pub current: Option<StudioVersion>,
    /// `StudioUpdateInstaller.isDeveloperIDSigned()`.
    pub is_signed: bool,
    /// `Bundle.main.bundleURL`.
    pub bundle_url: PathBuf,
    /// `StudioUpdateInstaller.latestRelease()`.
    pub latest_release: ReleaseSource,
}

impl UpdateEnvironment {
    /// The running app's.
    pub fn app() -> Self {
        UpdateEnvironment {
            defaults: UserDefaults::standard(),
            current: StudioVersion::current(),
            is_signed: StudioUpdateInstaller::is_developer_id_signed(),
            bundle_url: fb::main_bundle_url(),
            latest_release: Arc::new(StudioUpdateInstaller::latest_release),
        }
    }
}

struct SharedModel(Entity<StudioUpdateModel>);

impl Global for SharedModel {}

pub struct StudioUpdateModel {
    phase: Phase,
    release: Option<StudioRelease>,
    last_checked: Option<Timestamp>,
    checks_automatically: bool,

    /// What the studio is busy with, if anything (then nothing is installed).
    pub busy_reason: Box<dyn Fn(&App) -> Option<String>>,

    defaults: UserDefaults,
    logger: Logger,
    policy: StudioUpdatePolicy,
    timer: Option<Task<()>>,
    window: Option<AnyWindowHandle>,
    current: Option<StudioVersion>,
    /// Only a Developer ID signed, installed app can take a release.
    is_signed: bool,
    bundle_url: PathBuf,
    latest_release: ReleaseSource,
}

impl StudioUpdateModel {
    pub const AUTOMATIC_KEY: &'static str = "studio.updates.automatic";
    const SKIPPED_KEY: &'static str = "studio.updates.skipped";
    /// Between two ticks of the timer.
    pub const TICK_INTERVAL: Duration = Duration::from_secs(15 * 60);
    /// From `start()` to the first tick.
    pub const FIRST_TICK_DELAY: Duration = Duration::from_secs(30);

    /// `StudioUpdateModel.shared`.
    pub fn shared(cx: &mut App) -> Entity<StudioUpdateModel> {
        if let Some(shared) = cx.try_global::<SharedModel>() {
            return shared.0.clone();
        }
        Self::install(UpdateEnvironment::app(), cx)
    }

    /// Makes the app's model one over `environment` (tests).
    pub fn install(environment: UpdateEnvironment, cx: &mut App) -> Entity<StudioUpdateModel> {
        let model = cx.new(|_| StudioUpdateModel::new(environment));
        cx.set_global(SharedModel(model.clone()));
        model
    }

    pub fn new(environment: UpdateEnvironment) -> Self {
        let defaults = environment.defaults;
        // `defaults.object(forKey:) as? Bool ?? true`
        let checks_automatically = if defaults.has(Self::AUTOMATIC_KEY) { defaults.bool(Self::AUTOMATIC_KEY) } else { true };
        let policy = StudioUpdatePolicy::new(None, defaults.string(Self::SKIPPED_KEY), None);
        StudioUpdateModel {
            phase: Phase::Idle,
            release: None,
            last_checked: None,
            checks_automatically,
            busy_reason: Box::new(|_| None),
            defaults,
            logger: Logger::new("untype-studio.update"),
            policy,
            timer: None,
            window: None,
            current: environment.current,
            is_signed: environment.is_signed,
            bundle_url: environment.bundle_url,
            latest_release: environment.latest_release,
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn release(&self) -> Option<&StudioRelease> {
        self.release.as_ref()
    }

    pub fn last_checked(&self) -> Option<Timestamp> {
        self.last_checked
    }

    pub fn current(&self) -> Option<&StudioVersion> {
        self.current.as_ref()
    }

    pub fn is_signed(&self) -> bool {
        self.is_signed
    }

    /// The version already offered since the studio started.
    pub fn offered(&self) -> Option<&str> {
        self.policy.offered.as_deref()
    }

    /// The version the user said to skip.
    pub fn skipped(&self) -> Option<&str> {
        self.policy.skipped.as_deref()
    }

    /// Look for new versions without being asked (on until switched off).
    pub fn checks_automatically(&self) -> bool {
        self.checks_automatically
    }

    pub fn set_checks_automatically(&mut self, on: bool, cx: &mut Context<Self>) {
        self.checks_automatically = on;
        self.defaults.set_bool(Self::AUTOMATIC_KEY, on);
        cx.notify();
    }

    pub fn is_installed_app(&self) -> bool {
        self.current.is_some() && untype_studio_kit::foundation_ext::path_extension(&self.bundle_url) == "app"
    }

    pub fn can_update(&self) -> bool {
        self.is_installed_app() && self.is_signed
    }

    pub fn is_update_available(&self) -> bool {
        self.release.as_ref().map(|r| StudioUpdatePolicy::is_newer(r, self.current.as_ref())).unwrap_or(false)
    }

    pub fn version_label(&self) -> String {
        self.current.as_ref().map(|v| v.to_string()).unwrap_or_else(|| "development build".to_string())
    }

    /// Looks a little after the start, then keeps looking.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if !self.can_update() || self.timer.is_some() {
            return;
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            // The first look (`Task.sleep(for: .seconds(30))`), then the
            // repeating timer's ticks, counted from the start.
            cx.background_executor().timer(Self::FIRST_TICK_DELAY).await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                return;
            }
            cx.background_executor().timer(Self::TICK_INTERVAL - Self::FIRST_TICK_DELAY).await;
            loop {
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Self::TICK_INTERVAL).await;
            }
        }));
    }

    /// One tick of the timer.
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        if !self.checks_automatically {
            return;
        }
        if self.policy.is_check_due(nfdate::now()) {
            self.check(false, cx);
        } else {
            self.offer_if_due(cx);
        }
    }

    /// Looks for a newer release now.
    pub fn check(&mut self, user_asked: bool, cx: &mut Context<Self>) {
        if !self.can_update() || self.phase == Phase::Checking {
            return;
        }
        if matches!(self.phase, Phase::Installing(_)) {
            return;
        }
        self.phase = Phase::Checking;
        cx.notify();
        let source = self.latest_release.clone();
        cx.spawn(async move |this, cx| {
            let answer = cx.background_spawn(async move { source().map_err(|e| e.to_string()) }).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(latest) => {
                        this.policy.last_check = Some(nfdate::now());
                        this.last_checked = this.policy.last_check;
                        match latest.filter(|l| StudioUpdatePolicy::is_newer(l, this.current.as_ref())) {
                            Some(latest) => {
                                if this.release.as_ref().map(|r| &r.version) != Some(&latest.version) {
                                    log::info!(
                                        target: this.logger.label(),
                                        "update: {} is available (this is {})",
                                        latest.version,
                                        this.version_label()
                                    );
                                }
                                let version = latest.version.to_string();
                                this.release = Some(latest);
                                this.phase = Phase::Available;
                                if user_asked {
                                    this.policy.offered = Some(version);
                                    this.show_offer(cx);
                                } else {
                                    this.offer_if_due(cx);
                                }
                            }
                            None => {
                                this.release = None;
                                this.phase = Phase::UpToDate;
                            }
                        }
                    }
                    Err(description) => {
                        // An automatic look that fails is tried again later, quietly.
                        this.phase = if user_asked {
                            Phase::Failed(format!("Could not look for updates: {description}"))
                        } else {
                            Phase::Idle
                        };
                        log::warn!(target: this.logger.label(), "update check failed: {description}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn offer_if_due(&mut self, cx: &mut Context<Self>) {
        let Some(release) = &self.release else { return };
        let busy = (self.busy_reason)(cx).is_some();
        if !self.policy.should_offer(release, self.current.as_ref(), busy) {
            return;
        }
        self.policy.offered = Some(release.version.to_string());
        self.show_offer(cx);
    }

    /// "Skip This Version": not offered again; the next one is.
    pub fn skip(&mut self, cx: &mut Context<Self>) {
        let Some(release) = &self.release else { return };
        let version = release.version.to_string();
        self.defaults.set_string(Self::SKIPPED_KEY, &version);
        self.policy.skipped = Some(version);
        cx.notify();
    }

    /// Downloads, checks and installs the release, then restarts the studio.
    pub fn install_release(&mut self, cx: &mut Context<Self>) {
        let (Some(release), Some(current)) = (self.release.clone(), self.current.clone()) else { return };
        if matches!(self.phase, Phase::Installing(_)) {
            return;
        }
        if let Some(reason) = (self.busy_reason)(cx) {
            self.phase = Phase::Failed(StudioUpdateError::Busy(reason).to_string());
            cx.notify();
            return;
        }
        self.phase = Phase::Installing("Starting…".to_string());
        cx.notify();
        log::info!(target: self.logger.label(), "update: installing {}", release.version);
        let installed = self.bundle_url.clone();
        // The progress messages come from the worker; the latest one is
        // picked up here (Swift hops to the main actor for each).
        let message: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        cx.spawn({
            let (message, done) = (message.clone(), done.clone());
            async move |this, cx| {
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    let latest = message.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let Some(latest) = latest {
                        let alive = this.update(cx, |this, cx| {
                            if matches!(this.phase, Phase::Installing(_)) {
                                this.phase = Phase::Installing(latest);
                                cx.notify();
                            }
                        });
                        if alive.is_err() {
                            return;
                        }
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_spawn({
                    let (release, installed, message) = (release.clone(), installed.clone(), message.clone());
                    async move {
                        let progress = move |text: &str| {
                            *message.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.to_string());
                        };
                        StudioUpdateInstaller::prepare(&release, &installed, &current, None, &progress)
                            .map_err(|e| e.to_string())
                    }
                })
                .await;
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = this.update(cx, |this, cx| {
                let result: Result<(), String> = (|| {
                    let new = prepared?;
                    // The download took a while: minutes may have started.
                    if let Some(reason) = (this.busy_reason)(cx) {
                        return Err(StudioUpdateError::Busy(reason).to_string());
                    }
                    this.phase = Phase::Installing("Restarting untype studio…".to_string());
                    let log = nf::home_directory_for_current_user().join(".tool-agents/untype-studio/update.log");
                    StudioUpdateInstaller::start_swap(&new, &installed, &log).map_err(|e| e.to_string())?;
                    log::info!(
                        target: this.logger.label(),
                        "update: {} downloaded and checked; restarting",
                        release.version
                    );
                    cx.quit();
                    Ok(())
                })();
                if let Err(description) = result {
                    log::warn!(target: this.logger.label(), "update not installed: {description}");
                    this.phase = Phase::Failed(description);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The offer window, in front without taking the keyboard.
    pub fn show_offer(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.window
            && window.update(cx, |_, window, _| window.activate_window()).is_ok()
        {
            return;
        }
        let model = cx.entity();
        let weak = model.downgrade();
        let opening = shell::open_window(WindowConfig::panel("untype studio update", 480., 420.), cx, move |_, cx| {
            cx.new(|cx| StudioUpdateView::new(model, cx))
        });
        cx.spawn(async move |_, cx| {
            if let Ok(handle) = opening.await {
                let _ = weak.update(cx, |this, _| this.window = Some(handle.into()));
            }
        })
        .detach();
    }

    /// `close` of the offer window.
    pub fn close_offer(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

/// `StudioUpdateView`: the content of the offer window.
pub struct StudioUpdateView {
    model: Entity<StudioUpdateModel>,
}

impl StudioUpdateView {
    pub fn new(model: Entity<StudioUpdateModel>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        StudioUpdateView { model }
    }

    fn status(&self, cx: &App) -> gpui::AnyElement {
        match self.model.read(cx).phase() {
            Phase::Installing(message) => hstack()
                .gap(px(6.))
                .child(ProgressView::spinner().control_size(ControlSize::Small))
                .child(text(message.clone()).font(Font::CAPTION).fg(Fg::Secondary))
                .into_any_element(),
            Phase::Failed(message) => hstack()
                .items_start()
                .gap(px(4.))
                .native_font(Font::CAPTION)
                .fg(Fg::Orange, cx)
                .child(sf_symbol("exclamationmark.triangle"))
                .child(div().flex_1().min_w_0().child(message.clone()))
                .into_any_element(),
            _ => text(
                "The download is checked against the release's checksum and this app's own signature before anything is replaced. The studio restarts; your settings and recordings stay.",
            )
            .font(Font::CAPTION)
            .fg(Fg::Secondary)
            .into_any_element(),
        }
    }
}

impl Render for StudioUpdateView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        let model = self.model.read(cx);
        let is_installing = matches!(model.phase(), Phase::Installing(_));
        let mut column = vstack().gap(px(12.)).p(px(18.)).w(px(480.));
        let close = |model: &Entity<StudioUpdateModel>| {
            let model = model.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| model.update(cx, |m, cx| m.close_offer(cx))
        };
        match model.release().cloned() {
            Some(release) => {
                let page = release.page.absolute_string().to_string();
                let (skip_model, install_model) = (self.model.clone(), self.model.clone());
                column = column
                    .child(text(format!("untype studio {} is available", release.version)).font(Font::HEADLINE))
                    .child(text(format!("You have {}.", model.version_label())).font(Font::CAPTION).fg(Fg::Secondary))
                    .child(
                        div()
                            .id("update-changes")
                            .w_full()
                            .h(px(220.))
                            .overflow_y_scroll()
                            .rounded(px(8.))
                            .bg(theme.secondary_label.opacity(theme.secondary_label.a * 0.08))
                            .child(div().p(px(8.)).w_full().child(MarkdownText::new("update-notes", release.changes()))),
                    )
                    .child(self.status(cx))
                    .child(
                        hstack()
                            .w_full()
                            .child(
                                Button::new("skip", "Skip This Version").disabled(is_installing).on_click(move |_, _, cx| {
                                    skip_model.update(cx, |m, cx| {
                                        m.skip(cx);
                                        m.close_offer(cx);
                                    })
                                }),
                            )
                            .child(Button::new("page", "Release Page").on_click(move |_, _, _| {
                                fb::open_url(&page);
                            }))
                            .child(spacer())
                            .child(Button::new("later", "Later").disabled(is_installing).on_click(close(&self.model)))
                            .child(
                                Button::new("install", "Install and Restart")
                                    .default_action()
                                    .disabled(is_installing)
                                    .on_click(move |_, _, cx| install_model.update(cx, |m, cx| m.install_release(cx))),
                            ),
                    );
            }
            None => {
                column = column
                    .child(text("untype studio is up to date."))
                    .child(Button::new("close", "Close").on_click(close(&self.model)));
            }
        }
        content_root(cx).child(column)
    }
}

/// Settings ▸ General ▸ Updates.
pub struct StudioUpdateSettingsSection;

impl StudioUpdateSettingsSection {
    /// `statusText`.
    pub fn status_text(model: &StudioUpdateModel) -> String {
        if !model.is_installed_app() {
            return "This copy of untype studio is not an installed app".to_string();
        }
        if !model.is_signed() {
            return "This copy was built locally (not Developer ID signed), so it cannot update itself. Install a release once."
                .to_string();
        }
        match model.phase() {
            Phase::Checking => "Looking…".to_string(),
            Phase::Available => model
                .release()
                .map(|r| format!("{} is available", r.version))
                .unwrap_or_else(|| "A new version is available".to_string()),
            Phase::Installing(message) => message.clone(),
            Phase::Failed(message) => message.clone(),
            Phase::UpToDate => format!("untype studio is up to date ({})", model.version_label()),
            Phase::Idle => format!("untype studio {}", model.version_label()),
        }
    }

    /// The section's header, drawn by the pane (see `StudioGeneralSettingsPane`).
    pub const HEADER: &'static str = "Updates";

    /// `Section("Updates") { … }`: the rows.
    pub fn section(model: &Entity<StudioUpdateModel>, cx: &App) -> Section {
        let state = model.read(cx);
        let (toggle_model, show_model, check_model) = (model.clone(), model.clone(), model.clone());
        let mut buttons = hstack();
        if state.is_update_available() {
            buttons = buttons.child(
                Button::new("update-show", "Show…").on_click(move |_, _, cx| show_model.update(cx, |m, cx| m.show_offer(cx))),
            );
        }
        buttons = buttons.child(
            Button::new("update-check", "Check Now")
                .disabled(!state.can_update() || *state.phase() == Phase::Checking)
                .on_click(move |_, _, cx| check_model.update(cx, |m, cx| m.check(true, cx))),
        );
        Section::new()
            .row(
                FormRow::new("Look for new versions automatically").control(
                    Toggle::new("update-automatic", "", state.checks_automatically())
                        .style(ToggleStyle::Switch)
                        .control_size(ControlSize::Mini)
                        .disabled(!state.can_update())
                        .on_toggle(move |on: &bool, _, cx| {
                            toggle_model.update(cx, |m, cx| m.set_checks_automatically(*on, cx))
                        }),
                ),
            )
            // `LabeledContent`: the status wraps beside the buttons.
            .row(FormRow::custom(
                div()
                    .w_full()
                    .flex()
                    // The buttons sit on the status's first line, as
                    // SwiftUI aligns them (measured on the Swift app).
                    .items_start()
                    .py(px(2.))
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(Self::status_text(state)))
                    .child(div().flex_none().mt(px(-4.)).mb(px(-4.)).child(buttons)),
            ))
    }
}
