//! Port of `Sources/NtakkerSettingsUI/SharedSettingsView.swift` — plan-025.
//!
//! The Settings window content both apps embed: every shared setting,
//! grouped (Recording, Transcription, Ask, each provider, Studio), plus
//! the app's own panes before and after them.
//!
//! In Swift the view sits in a `Settings { }` scene, which gives it its
//! window; here [`SharedSettingsView::open`] opens that window (one per
//! app, brought forward when it is already open).

use std::rc::Rc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext, Context, Entity, FontWeight, Global, IntoElement, ParentElement,
    Render, SharedString, Styled, WeakEntity, Window, div, prelude::*, px,
};
use native_look::dialogs;
use native_look::prelude::*;
use native_look::shell::{self, WindowConfig, content_root};

use crate::panes::asking_settings_view::AskingSettingsView;
use crate::panes::azure_batch_settings_view::AzureBatchSettingsView;
use crate::panes::azure_realtime_settings_view::AzureRealtimeSettingsView;
use crate::panes::eleven_labs_settings_view::ElevenLabsSettingsView;
use crate::panes::gemini_settings_view::GeminiSettingsView;
use crate::panes::parakeet_settings_view::ParakeetSettingsView;
use crate::panes::scroll_pane::ScrollPane;
use crate::panes::scroll_pane_view::{PaneModel, RowLayout, ScrollPaneView};
use crate::panes::shared_core_panes::{RecordingSettingsPane, StudioSettingsPane, TranscriptionSettingsPane};
use crate::panes::soniox_settings_view::SonioxSettingsView;
use crate::panes::whisper_kit_settings_view::WhisperKitSettingsView;
use crate::settings_file::SettingsFile;
use crate::shared_settings_store::SharedSettingsStore;
use crate::user_defaults::UserDefaults;

/// A pane an app adds next to the shared ones.
#[derive(Clone)]
pub struct SettingsPane {
    pub id: SharedString,
    pub title: SharedString,
    pub system_image: SharedString,
    content: Rc<dyn Fn(&mut Window, &mut App) -> AnyView>,
}

impl SettingsPane {
    /// `content` builds the pane's view; it is called every time the pane
    /// is selected (SwiftUI builds the pane's view anew, so its `.onAppear`
    /// runs again and its `@State` starts over).
    pub fn new<V: Render + 'static>(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        system_image: impl Into<SharedString>,
        content: impl Fn(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Self {
        SettingsPane {
            id: id.into(),
            title: title.into(),
            system_image: system_image.into(),
            content: Rc::new(move |window, cx| content(window, cx).into()),
        }
    }

    fn rows(id: &'static str, title: &'static str, system_image: &'static str, pane: fn(&SettingsFile) -> ScrollPane) -> Self {
        SettingsPane::new(id, title, system_image, move |window, cx| {
            let file = SharedSettingsStore::shared(cx).read(cx).file().clone();
            cx.new(|cx| ScrollPaneView::new(PaneModel::Rows(pane(&file)), RowLayout::Scroll, window, cx))
        })
    }
}

/// What [`SharedSettingsView::open`] needs.
pub struct SettingsWindow {
    /// The window's title (SwiftUI: "<app name> Settings").
    pub title: SharedString,
    /// The app's own panes, shown before the shared ones.
    pub leading: Vec<SettingsPane>,
    /// The app's own panes, shown after the shared ones.
    pub trailing: Vec<SettingsPane>,
    /// UserDefaults key remembering the last pane (per app).
    pub selection_key: String,
    /// Where `selection_key` is kept: `UserDefaults::standard()` in an app.
    pub defaults: UserDefaults,
    /// A pane to show instead of the remembered one (it becomes the
    /// remembered one).
    pub pane: Option<String>,
}

impl SettingsWindow {
    pub fn new(title: impl Into<SharedString>, selection_key: impl Into<String>) -> Self {
        SettingsWindow {
            title: title.into(),
            leading: Vec::new(),
            trailing: Vec::new(),
            selection_key: selection_key.into(),
            defaults: UserDefaults::standard(),
            pane: None,
        }
    }
    pub fn leading(mut self, panes: Vec<SettingsPane>) -> Self {
        self.leading = panes;
        self
    }
    pub fn trailing(mut self, panes: Vec<SettingsPane>) -> Self {
        self.trailing = panes;
        self
    }
    pub fn defaults(mut self, defaults: UserDefaults) -> Self {
        self.defaults = defaults;
        self
    }
    pub fn pane(mut self, id: impl Into<String>) -> Self {
        self.pane = Some(id.into());
        self
    }
}

/// The app's open Settings window.
struct OpenSettingsWindow {
    window: AnyWindowHandle,
    view: WeakEntity<SharedSettingsView>,
}

impl Global for OpenSettingsWindow {}

pub struct SharedSettingsView {
    title: SharedString,
    leading: Vec<SettingsPane>,
    trailing: Vec<SettingsPane>,
    selection_key: String,
    defaults: UserDefaults,
    selection: String,
    store: Entity<SharedSettingsStore>,
    list: Entity<ListState<SharedString>>,
    /// The pane on screen: its id and view.
    content: Option<(String, AnyView)>,
    sidebar_hidden: bool,
}

/// The height of the Settings window's title bar and toolbar together.
pub const SETTINGS_TOOLBAR_HEIGHT: f32 = 88.;
/// The window SwiftUI gives the view: 900 × 560 of content under the toolbar.
pub const SETTINGS_WINDOW_SIZE: (f32, f32) = (900., 560. + SETTINGS_TOOLBAR_HEIGHT);
/// `.frame(minWidth: 760, minHeight: 560)`, plus the toolbar.
pub const SETTINGS_WINDOW_MIN_SIZE: (f32, f32) = (760., 560. + SETTINGS_TOOLBAR_HEIGHT);
/// `.navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 280)`.
pub const SIDEBAR_WIDTH: f32 = 230.;

impl SharedSettingsView {
    pub const THIS_APP: &'static str = "This app";
    pub const SHARED: &'static str = "Shared by ntakker, ntakker-cli and untype studio";
    pub const SHOW_FILE: &'static str = "Show File";

    /// `SharedSettingsView.sharedPanes`.
    pub fn shared_panes() -> Vec<SettingsPane> {
        vec![
            SettingsPane::new("recording", "Recording", "record.circle", |_, cx| {
                let store = SharedSettingsStore::shared(cx);
                cx.new(|cx| RecordingSettingsPane::new(store, cx))
            }),
            SettingsPane::new("transcription", "Transcription", "text.quote", |window, cx| {
                let store = SharedSettingsStore::shared(cx);
                cx.new(|cx| TranscriptionSettingsPane::new(store, window, cx))
            }),
            SettingsPane::new("asking", "Asking (Q&A)", "bubble.left.and.text.bubble.right", |window, cx| {
                let file = SharedSettingsStore::shared(cx).read(cx).file().clone();
                cx.new(|cx| {
                    ScrollPaneView::new(PaneModel::Asking(AskingSettingsView::new(&file)), RowLayout::Scroll, window, cx)
                })
            }),
            SettingsPane::rows("whisperkit", "WhisperKit (on-device)", "cpu", WhisperKitSettingsView::pane),
            SettingsPane::rows("parakeet", "Parakeet (on-device)", "bird", ParakeetSettingsView::pane),
            SettingsPane::rows("gemini", "Gemini", "sparkles", GeminiSettingsView::pane),
            SettingsPane::rows("soniox", "Soniox", "waveform.path", SonioxSettingsView::pane),
            SettingsPane::rows("azure", "Azure OpenAI", "cloud", AzureBatchSettingsView::pane),
            SettingsPane::rows("azureRealtime", "Azure OpenAI Realtime", "cloud.bolt", AzureRealtimeSettingsView::pane),
            SettingsPane::rows("elevenlabs", "ElevenLabs", "mic.badge.plus", ElevenLabsSettingsView::pane),
            SettingsPane::new("studio", "Studio", "waveform", |window, cx| {
                let store = SharedSettingsStore::shared(cx);
                cx.new(|cx| StudioSettingsPane::new(store, window, cx))
            }),
        ]
    }

    /// The ids of the shared panes, in order.
    pub fn shared_pane_ids() -> Vec<String> {
        Self::shared_panes().iter().map(|p| p.id.to_string()).collect()
    }

    /// `current`: the remembered pane when there is such a pane, else the
    /// first one.
    pub fn current_pane(selection: &str, all: &[String]) -> String {
        if all.iter().any(|id| id == selection) {
            selection.to_string()
        } else {
            all.first().cloned().unwrap_or_default()
        }
    }

    /// Opens the app's Settings window, or brings it forward when it is
    /// open (then `leading`, `trailing` and `title` are those of the open
    /// window). With `options.pane` that pane is shown.
    pub fn open(options: SettingsWindow, cx: &mut App) {
        if let Some(pane) = &options.pane {
            options.defaults.set_string(&options.selection_key, pane);
        }
        if let Some(open) = cx.try_global::<OpenSettingsWindow>() {
            let (window, view) = (open.window, open.view.clone());
            let pane = options.pane.clone();
            let shown = window.update(cx, |_, window, cx| {
                window.activate_window();
                if let (Some(pane), Some(view)) = (pane, view.upgrade()) {
                    view.update(cx, |view, cx| view.select(&pane, window, cx));
                }
            });
            if shown.is_ok() {
                return;
            }
        }
        // The window of a SwiftUI `Settings` scene: 900 x 648 here, neither
        // resizable nor miniaturizable (measured on the reference).
        let mut config = WindowConfig::main(options.title.clone())
            .size(SETTINGS_WINDOW_SIZE.0, SETTINGS_WINDOW_SIZE.1)
            .min_size(SETTINGS_WINDOW_MIN_SIZE.0, SETTINGS_WINDOW_MIN_SIZE.1)
            .resizable(false);
        config.minimizable = false;
        shell::open_window(config, cx, move |window, cx| {
            let view = cx.new(|cx| SharedSettingsView::new(options, window, cx));
            cx.set_global(OpenSettingsWindow { window: window.window_handle(), view: view.downgrade() });
            view
        })
        .detach();
    }

    /// The view itself, for a host that has its own window.
    pub fn new(options: SettingsWindow, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = SharedSettingsStore::shared(cx);
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        // `.onAppear { store.reload(); selection = UserDefaults.standard.string(forKey: selectionKey) ?? "" }`
        SharedSettingsStore::reload_in(&store, cx);
        let selection = options.defaults.string(&options.selection_key).unwrap_or_default();
        let list = cx.new(|cx| ListState::new(cx).single_selection());
        let mut this = SharedSettingsView {
            title: options.title,
            leading: options.leading,
            trailing: options.trailing,
            selection_key: options.selection_key,
            defaults: options.defaults,
            selection,
            store,
            list,
            content: None,
            sidebar_hidden: false,
        };
        this.show_current(window, cx);
        // The sidebar list is the window's first responder, as in SwiftUI.
        let focus = this.list.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        this
    }

    fn all(&self) -> Vec<SettingsPane> {
        let mut all = self.leading.clone();
        all.extend(Self::shared_panes());
        all.extend(self.trailing.iter().cloned());
        all
    }

    fn current(&self) -> String {
        let ids: Vec<String> = self.all().iter().map(|p| p.id.to_string()).collect();
        Self::current_pane(&self.selection, &ids)
    }

    /// The id of the pane on screen.
    pub fn current_pane_id(&self) -> String {
        self.current()
    }

    /// `select(_:)`.
    pub fn select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selection = id.to_string();
        self.defaults.set_string(&self.selection_key, id);
        self.show_current(window, cx);
        cx.notify();
    }

    /// Builds the current pane's view unless it is the one on screen.
    fn show_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current();
        let selected: SharedString = current.clone().into();
        self.list.update(cx, |list, cx| {
            if list.selection() != [selected.clone()] {
                list.set_selection([selected], cx);
            }
        });
        if self.content.as_ref().is_some_and(|(id, _)| *id == current) {
            return;
        }
        let pane = self.all().into_iter().find(|p| p.id.as_ref() == current);
        self.content = pane.map(|pane| (current, (pane.content)(window, cx)));
    }

    fn row(pane: &SettingsPane, row: RowState) -> impl IntoElement + use<> {
        let (symbol, label) = if row.emphasized { (Fg::OnSelection, Fg::OnSelection) } else { (Fg::Accent, Fg::Primary) };
        let font = if row.selected { Font::BODY.weight(FontWeight::SEMIBOLD) } else { Font::BODY };
        hstack()
            .gap(px(6.))
            .h(px(24.))
            .child(div().flex_none().w(px(24.)).flex().justify_center().child(sf_symbol(pane.system_image.clone()).font(Font::system(15., FontWeight::NORMAL)).fg(symbol)))
            .child(text(pane.title.clone()).font(font).fg(label).line_limit(1))
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        let mut list = SidebarList::new("settings-panes", &self.list, &native_look::theme::ink(window, cx));
        let section = |mut list: SidebarList<SharedString>, header: &'static str, panes: &[SettingsPane]| {
            // A section header is one line, cut at the tail.
            list = list.header(crate::extras::widgets::truncated_tail(
                header,
                11.,
                FontWeight::BOLD,
                px(SIDEBAR_WIDTH - 28.),
                window,
            ));
            for pane in panes {
                let shown = pane.clone();
                list = list.row(pane.id.clone(), move |row, _, _| Self::row(&shown, row));
            }
            list
        };
        if !self.leading.is_empty() {
            list = section(list, Self::THIS_APP, &self.leading);
        }
        list = section(list, Self::SHARED, &Self::shared_panes());
        if !self.trailing.is_empty() {
            list = section(list, Self::THIS_APP, &self.trailing);
        }
        let list = list.on_selection_change(cx.listener(|this, keys: &Vec<SharedString>, window, cx| {
            match keys.first() {
                Some(id) if id.as_ref() != this.current() => this.select(&id.to_string(), window, cx),
                // The list always has its one selected row.
                _ => this.show_current(window, cx),
            }
            cx.notify();
        }));
        div()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar_background)
            .child(
                div().flex_none().h(px(SETTINGS_TOOLBAR_HEIGHT - 1.)).flex().justify_center().pt(px(42.)).child(Self::toggle(cx)),
            )
            .child(div().flex_1().min_h_0().child(list))
    }

    /// The sidebar toggle of a Settings window: the round glass button of
    /// native-look's `sidebar_toggle`, at the smaller size it has here.
    fn toggle(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = NativeTheme::global(cx);
        let fill: gpui::Hsla = if theme.dark { gpui::rgba(0xffffff2b).into() } else { gpui::rgba(0xffffff4d).into() };
        div()
            .id("settings-sidebar-toggle")
            .relative()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(theme.label)
            .child(native_look::layout::glass_background(fill, px(14.), cx))
            .child(sf_symbol("sidebar.left").font(Font::system(13., FontWeight::MEDIUM)))
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                // (GPUI reports a click of any mouse button.)
                if !event.standard_click() {
                    return;
                }
                this.sidebar_hidden = !this.sidebar_hidden;
                cx.notify();
            }))
            .help("Hide or show the sidebar")
    }
}

impl Render for SharedSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::global(cx).clone();
        let file = self.store.read(cx).file().clone();
        let load_error = self.store.read(cx).load_error().map(str::to_string);
        let title_color = match (window.is_window_active(), theme.dark) {
            (true, false) => gpui::black().opacity(0.62),
            (true, true) => gpui::white().opacity(0.92),
            (false, _) => theme.tertiary_label,
        };
        let detail_background = if theme.dark { gpui::rgb(0x222222).into() } else { theme.text_background };
        let shown_file = file.clone();
        content_root(cx)
            .flex()
            .when(!self.sidebar_hidden, |this| this.child(self.sidebar(window, cx)).child(sidebar_edge(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(detail_background)
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .h(px(SETTINGS_TOOLBAR_HEIGHT))
                            .child(
                                div().h(px(31.)).flex().items_center().justify_center().child(
                                    div()
                                        .native_font(Font::system(13., FontWeight::BOLD))
                                        .text_color(title_color)
                                        .child(self.title.clone()),
                                ),
                            )
                            .when(self.sidebar_hidden, |this| {
                                this.child(div().absolute().left(px(80.)).top(px(42.)).child(Self::toggle(cx)))
                            }),
                    )
                    .when_some(load_error, |this, error| {
                        this.child(
                            div().flex_none().w_full().p(px(8.)).bg(theme.orange.opacity(0.1)).child(
                                text(error).font(Font::CALLOUT).fg(Fg::Orange),
                            ),
                        )
                    })
                    .child(div().flex_1().min_h_0().w_full().when_some(self.content.clone(), |this, (_, view)| this.child(view)))
                    .child(divider(cx))
                    .child(
                        hstack()
                            .flex_none()
                            .w_full()
                            .px(px(12.))
                            .py(px(6.))
                            .child(crate::extras::widgets::selectable_text(
                                "settings-file-path",
                                file.display_path(),
                                Font::CAPTION,
                                Fg::Secondary,
                                cx,
                            ))
                            .child(spacer())
                            .child(Button::new("show-file", Self::SHOW_FILE).control_size(ControlSize::Small).on_click(
                                move |_, _, _| dialogs::show_in_finder(&shown_file.path()),
                            )),
                    ),
            )
    }
}
