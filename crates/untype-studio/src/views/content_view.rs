//! Port of `Sources/untype-studio/Views/ContentView.swift` — plan-024 T9.

use std::rc::Rc;

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, IntoElement, MouseButton, MouseMoveEvent, ParentElement, Pixels,
    Render, Styled, Window, div, prelude::*, px,
};
use native_look::prelude::*;
use native_look::shell::content_root;
use ntakker_settings_ui::{SettingsPane, SettingsWindow, SharedSettingsView, UserDefaults};
use untype_studio_kit::retranscribe::OnDeviceModelKind;

use crate::widgets::sidebar_look::SidebarLook;
use crate::model::library_store::LibraryStore;
use crate::model::studio_appearance::{AppearanceChanged, StudioAppearancePicker};
use crate::model::studio_update_model::{StudioUpdateModel, StudioUpdateSettingsSection};
use crate::model::player_controller::PlayerKeys;
use crate::untype_studio_app::{PlaybackKeyTarget, PlaybackKeys, ToggleSidebar};
use crate::foundation_bridge as fb;
use crate::views::on_device_settings::OnDeviceSettingsPane;
use crate::views::join_view::JoinView;
use crate::views::library_sidebar::LibrarySidebar;
use crate::views::recording_detail_view::RecordingDetailView;

/// The main window's content: `NavigationSplitView` of the library sidebar
/// and the detail.
pub struct ContentView {
    library: Entity<LibraryStore>,
    sidebar: Entity<LibrarySidebar>,
    /// `.searchable(text: $library.query, placement: .sidebar, prompt:)`.
    search: Entity<InputState>,
    focus: FocusHandle,
    sidebar_visible: bool,
    sidebar_width: Pixels,
    resizing: bool,
    /// The open recording's detail view, with the workspace and the
    /// recording id it was made for.
    recording_detail: Option<(gpui::EntityId, String, Entity<RecordingDetailView>)>,
}

impl ContentView {
    /// `.navigationSplitViewColumnWidth(min: 240, ideal: 300, max: 420)`.
    pub const SIDEBAR_MIN_WIDTH: f32 = 240.;
    pub const SIDEBAR_IDEAL_WIDTH: f32 = 300.;
    pub const SIDEBAR_MAX_WIDTH: f32 = 420.;
    pub const SEARCH_PROMPT: &'static str = "Search recordings and transcripts";

    pub fn new(library: Entity<LibraryStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(Self::SEARCH_PROMPT));
        cx.subscribe_in(&search, window, |this, state, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = state.read(cx).value().to_string();
                this.library.update(cx, |library, cx| {
                    if library.query() != value {
                        library.set_query(value, cx);
                    }
                });
            }
        })
        .detach();
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        let sidebar = cx.new(|cx| LibrarySidebar::new(library.clone(), window, cx));
        // `.onAppear { PlaybackKeys.player = { library.workspace?.player } }`
        {
            let library = library.clone();
            PlaybackKeys::set_player(
                Some(Rc::new(move |cx: &App| {
                    let player = library.read(cx).workspace()?.read(cx).player().clone();
                    Some(Rc::new(PlayerKeys(player)) as Rc<dyn PlaybackKeyTarget>)
                })),
                cx,
            );
        }
        ContentView {
            library,
            sidebar,
            search,
            focus: cx.focus_handle(),
            sidebar_visible: true,
            sidebar_width: px(Self::SIDEBAR_IDEAL_WIDTH),
            resizing: false,
            recording_detail: None,
        }
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        cx.notify();
    }

    /// The detail column's content.
    ///
    /// Swift (ContentView.swift:17–30) shows, in this order: no root →
    /// `ChooseLibraryView`; two or more selected → `JoinView()`; a workspace
    /// → `RecordingDetailView(workspace:)` (a new one per recording id);
    /// else the "No recording selected" view.
    ///
    /// Keeps one `RecordingDetailView` per open recording: a new one when
    /// the workspace or the recording's id changes (`.id(ws.recording.id)`),
    /// none while no single recording is open.
    fn sync_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.library.read(cx);
        let open = match library.workspace() {
            Some(ws) if library.root().is_some() && library.selection().len() < 2 => {
                Some((ws.entity_id(), ws.read(cx).recording().id(), ws.clone()))
            }
            _ => None,
        };
        let Some((entity, id, workspace)) = open else {
            self.recording_detail = None;
            return;
        };
        if matches!(&self.recording_detail, Some((e, i, _)) if *e == entity && *i == id) {
            return;
        }
        let library = self.library.clone();
        let view = cx.new(|cx| RecordingDetailView::new(workspace, library, window, cx));
        self.recording_detail = Some((entity, id, view));
    }

    fn detail(&self, cx: &App) -> gpui::AnyElement {
        let library = self.library.read(cx);
        if library.root().is_none() {
            return Self::unavailable(ChooseLibraryView::element(&self.library));
        }
        if library.selection().len() >= 2 {
            return JoinView::new(self.library.clone()).into_any_element();
        }
        if library.workspace().is_some() {
            // `RecordingDetailView(workspace: ws).id(ws.recording.id)`: made in `sync_detail`.
            if let Some((_, _, view)) = &self.recording_detail {
                return view.clone().into_any_element();
            }
        }
        // (This one's lines break as the Swift app's with `native_look`'s own width.)
        content_unavailable(
            "waveform",
            "No recording selected",
            "Pick a recording on the left, or search inside every transcript. Select several (⌘-click or ⇧-click) to join them into one.",
        )
        .into_any_element()
    }

    /// The choose-folder `ContentUnavailableView`. Measured on the Swift
    /// app, its text wraps at about 359 pt (a 357 pt line fits, a 360 pt one does
    /// not); `native_look`'s allows 372, so it gets a 407 pt column here.
    fn unavailable(view: ContentUnavailable) -> gpui::AnyElement {
        div().size_full().flex().justify_center().child(div().w(px(407.)).h_full().child(view)).into_any_element()
    }

}

impl Render for ContentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_detail(window, cx);
        let look = if self.library.read(cx).rename_request.is_some() {
            SidebarLook::UnderSheet
        } else if window.is_window_active() {
            SidebarLook::Key
        } else {
            SidebarLook::NotKey
        };
        cx.set_global(look);
        let theme = NativeTheme::global(cx).clone();
        let toggle = |id: &'static str, cx: &App| {
            sidebar_toggle(id, cx, |_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx))
        };
        let mut root = content_root(cx)
            .flex()
            .flex_row()
            .key_context(crate::untype_studio_app::MAIN_WINDOW_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if !this.resizing {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    this.resizing = false;
                    return;
                }
                let width = event.position.x.clamp(px(Self::SIDEBAR_MIN_WIDTH), px(Self::SIDEBAR_MAX_WIDTH));
                if width != this.sidebar_width {
                    this.sidebar_width = width;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.resizing = false;
                }),
            )
            // A click on something that takes no focus leaves the focus where
            // it is, as in AppKit (the list keeps its blue selection, a field
            // its ring): this child, under everything else, stops the root
            // from taking the focus on every press.
            .child(div().absolute().inset_0().on_any_mouse_down(|_, window, _| window.prevent_default()));
        // With nothing focused the window's own keys would be dead.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        if self.sidebar_visible {
            root = root
                .child(
                    div()
                        .flex_none()
                        .w(self.sidebar_width)
                        .h_full()
                        .flex()
                        .flex_col()
                        .bg(look.background(cx))
                        .relative()
                        .child(sidebar_hairline(cx))
                        .child(
                            div()
                                .flex_none()
                                .h(px(TOOLBAR_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_end()
                                .pr(px(7.5))
                                .child(toggle("sidebar-toggle", cx)),
                        )
                        .child(div().flex_none().px(px(9.5)).pt(px(9.)).pb(px(9.)).child(SearchField::new(&self.search)))
                        .child(div().flex_1().min_h_0().child(self.sidebar.clone())),
                )
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .h_full()
                        // The split's drag area.
                        .child(
                            div()
                                .id("sidebar-resize")
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(-4.))
                                .w(px(8.))
                                .cursor_col_resize()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.resizing = true;
                                        cx.stop_propagation();
                                    }),
                                ),
                        ),
                );
        }
        let mut title_row = div().flex_none().h(px(TOOLBAR_HEIGHT)).flex().flex_row().items_center();
        if !self.sidebar_visible {
            // The collapsed sidebar's toggle sits after the traffic lights (96 pt in, measured).
            title_row = title_row.child(div().pl(px(95.5)).pr(px(0.5)).child(toggle("sidebar-toggle-collapsed", cx)));
        }
        let title_row = title_row
            // In dark the toolbar is a shade lighter than the content (measured).
            .when(theme.dark, |row| row.bg(gpui::rgb(0x2b2a2a)))
            .child(window_title("untype studio", window, cx));
        root.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(title_row)
                .child(toolbar_hairline(cx))
                .child(div().flex_1().min_h_0().child(self.detail(cx))),
        )
    }
}

/// The window title at the leading edge of the detail column. As
/// `native_look::toolbar_title`, with the weight and colours measured on
/// the Swift app's main window: semibold, black at 70 % (light) or white at
/// 90 % (dark) in the key window.
fn window_title(title: &'static str, window: &Window, cx: &App) -> gpui::Div {
    let theme = NativeTheme::global(cx);
    let color = match (window.is_window_active(), theme.dark) {
        (true, false) => gpui::black().opacity(0.70),
        (true, true) => gpui::white().opacity(0.90),
        (false, _) => theme.tertiary_label,
    };
    div()
        .h(px(TOOLBAR_HEIGHT))
        .flex()
        .items_center()
        .pl(px(20.))
        .native_font(Font::system(15., gpui::FontWeight::SEMIBOLD))
        .text_color(color)
        .child(title)
}

/// The line between the sidebar and the detail column: the last device
/// pixel of the sidebar's width (measured: black at 10 % in light, white at
/// 12 % in dark, over the sidebar's fill).
fn sidebar_hairline(cx: &App) -> impl IntoElement + use<> {
    let color: gpui::Hsla =
        if NativeTheme::global(cx).dark { gpui::rgba(0xffffff1f).into() } else { gpui::rgba(0x0000001a).into() };
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let hair = px(1.) / window.scale_factor();
            let origin = gpui::point(bounds.origin.x + bounds.size.width - hair, bounds.origin.y);
            window.paint_quad(gpui::fill(gpui::Bounds::new(origin, gpui::size(hair, bounds.size.height)), color));
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .bottom_0()
    .w(px(1.))
}

/// The line under the unified toolbar, over the detail column: one device
/// pixel (measured on the Swift app: #e5e5e5 in light, #323131 in dark).
fn toolbar_hairline(cx: &App) -> impl IntoElement + use<> {
    let color: gpui::Hsla = if NativeTheme::global(cx).dark { gpui::rgb(0x323131).into() } else { gpui::rgb(0xe5e5e5).into() };
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let hair = px(1.) / window.scale_factor();
            window.paint_quad(gpui::fill(gpui::Bounds::new(bounds.origin, gpui::size(bounds.size.width, hair)), color));
        },
    )
    .flex_none()
    .w_full()
    .h(px(0.))
}

/// `ChooseLibraryView`.
pub struct ChooseLibraryView;

impl ChooseLibraryView {
    pub const TITLE: &'static str = "Choose your recordings folder";
    pub const DESCRIPTION: &'static str =
        "untype studio shows the recordings in one folder. Pick the folder that holds them (usually ~/Recordings).";

    pub fn element(library: &Entity<LibraryStore>) -> ContentUnavailable {
        let library = library.clone();
        ContentUnavailable::new(Self::TITLE).symbol("folder.badge.questionmark").description(Self::DESCRIPTION).action(
            Button::new("choose-library", "Choose Folder…")
                .style(ButtonStyle::BorderedProminent)
                .on_click(move |_, window, cx| library.update(cx, |l, cx| l.choose_folder(window, cx))),
        )
    }
}

/// The studio's Settings window: the studio's own General pane, then the
/// shared settings (plan-025).
pub struct StudioSettingsView;

impl StudioSettingsView {
    pub const SELECTION_KEY: &'static str = "studio.settings.selectedPane";

    /// What the window is made of.
    pub fn window() -> SettingsWindow {
        SettingsWindow::new("untype studio Settings", Self::SELECTION_KEY).leading(vec![
            SettingsPane::new("general", "General", "gearshape", |_, cx| cx.new(StudioGeneralSettingsPane::new)),
            SettingsPane::new(OnDeviceModelKind::Cohere.id(), OnDeviceModelKind::Cohere.display_name(), "cpu", |window, cx| {
                cx.new(|cx| OnDeviceSettingsPane::new(OnDeviceModelKind::Cohere, UserDefaults::standard(), window, cx))
            }),
            SettingsPane::new(OnDeviceModelKind::Whisper.id(), OnDeviceModelKind::Whisper.display_name(), "cpu", |window, cx| {
                cx.new(|cx| OnDeviceSettingsPane::new(OnDeviceModelKind::Whisper, UserDefaults::standard(), window, cx))
            }),
        ])
    }

    /// Opens the Settings window, or brings it forward (`SettingsLink`,
    /// untype studio ▸ Settings…, ⌘,).
    pub fn open(cx: &mut App) {
        SharedSettingsView::open(Self::window(), cx);
    }
}

/// Settings ▸ General: the studio's own preferences (kept in its own
/// preferences, not in the shared file).
pub struct StudioGeneralSettingsPane {
    updates: Entity<StudioUpdateModel>,
}

impl StudioGeneralSettingsPane {
    pub const APPEARANCE_NOTE: &'static str =
        "Dark or light for every studio window. System follows your macOS appearance.";

    /// Shown for the version of a program that is not the app (a test).
    pub const NO_BUNDLE: &'static str = "development build";

    pub fn new(cx: &mut Context<Self>) -> Self {
        let updates = StudioUpdateModel::shared(cx);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<AppearanceChanged>(|_, cx| cx.notify()).detach();
        StudioGeneralSettingsPane { updates }
    }
}

impl StudioGeneralSettingsPane {
    pub(crate) fn section(header: &'static str, rows: Section) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(div().px(px(10.)).pb(px(10.)).native_font(Font::HEADLINE).child(header))
            .child(rows)
    }

    /// `Form { … }.formStyle(.grouped)` with the measures of the Swift app's
    /// General pane: 30 pt between sections and 10 pt under a header
    /// (`native_look`'s `Form` has 20 and 9). Scrolls.
    pub(crate) fn form(id: &'static str, cx: &App) -> SettingsForm {
        SettingsForm {
            id,
            column: div().flex().flex_col().w_full().p(px(20.)).gap(px(30.)).native_font(Font::BODY).fg(Fg::Primary, cx),
        }
    }

    /// The version and the build of this copy, to be selected and copied.
    fn version_section() -> Section {
        let value = |id: &'static str, value: Option<String>| {
            text(value.unwrap_or_else(|| Self::NO_BUNDLE.to_string())).fg(Fg::Secondary).selectable(id)
        };
        Section::new()
            .row(FormRow::new("Version").control(value("studio-version", fb::bundle_info("CFBundleShortVersionString"))))
            .row(FormRow::new("Build").control(value("studio-build", fb::bundle_info("CFBundleVersion"))))
    }
}

/// See [`StudioGeneralSettingsPane::form`].
#[derive(IntoElement)]
pub(crate) struct SettingsForm {
    id: &'static str,
    column: gpui::Div,
}

impl ParentElement for SettingsForm {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.column.extend(elements);
    }
}

impl gpui::RenderOnce for SettingsForm {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().id(self.id).size_full().overflow_y_scroll().child(self.column)
    }
}

impl Render for StudioGeneralSettingsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Self::form("studio-general-settings", cx)
            .child(Self::section("untype studio", Self::version_section()))
            .child(Self::section(
                "Appearance",
                Section::new()
                    .row(StudioAppearancePicker::segmented_row("Theme", cx))
                    .row(FormRow::custom(text(Self::APPEARANCE_NOTE).font(Font::CAPTION).fg(Fg::Secondary))),
            ))
            .child(Self::section(
                StudioUpdateSettingsSection::HEADER,
                StudioUpdateSettingsSection::section(&self.updates, cx),
            ))
    }
}
