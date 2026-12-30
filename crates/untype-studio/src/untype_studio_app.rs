//! Port of `Sources/untype-studio/UntypeStudioApp.swift` — plan-024 T9.
//!
//! The recordings explorer that sits next to ntakker: browse the library,
//! study transcripts against the audio, cut, ask, write minutes,
//! re-transcribe. A normal Dock app (bundle id com.giorgosmarinos.untype-studio).
//!
//! At launch it loads `~/.tool-agents/untype-studio/.env` into the process, so
//! Ask / minutes and re-transcription use the same settings as ntakker.
//!
//! How the SwiftUI scene maps:
//!   * `WindowGroup("untype studio", id: "main")` → `open_main_window`
//!     (File ▸ New Window opens another one on the same library);
//!   * `.commands { … }` → `menus` + `bind_keys` + the action handlers;
//!     menu items' enabled states and checkmarks are static in GPUI, so the
//!     menu bar is rebuilt whenever `MenuState` changes;
//!   * `Settings { StudioSettingsView() }` → `StudioSettingsView::open`;
//!   * `StudioAppDelegate` → `UntypeStudioApp::run`'s setup, in the same
//!     order, and `applicationShouldTerminate:` added to GPUI's delegate.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AppContext, Entity, Global, KeyBinding, Menu, MenuItem, OsAction, QuitMode, Subscription, SystemMenuType,
    WindowHandle, actions,
};
use gpui_component::Root;
use gpui_component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use native_look::prelude::*;
use native_look::shell::{self, WindowConfig};
use ntakker_core::EnvFileStore;
use ntakker_core::logging::logger_factory::{Logger, LoggerFactory};
use ntakker_settings_ui::UserDefaults;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;

use crate::foundation_bridge as fb;
use crate::model::library_store::{LibraryStore, RenameSource};
use crate::model::studio_appearance::{AppearanceChanged, StudioAppearance};
use crate::model::studio_update_model::StudioUpdateModel;
use crate::views::content_view::{ContentView, StudioSettingsView};

actions!(
    untype_studio,
    [
        About,
        CheckForUpdates,
        OpenSettings,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        NewWindow,
        ChooseLibraryFolder,
        RescanLibrary,
        RenameRecording,
        RenameAfterMinutes,
        RenameAfterLinkedMeeting,
        RemoveEchoIntoCopy,
        MoveToTrash,
        CloseWindow,
        AppearanceSystem,
        AppearanceLight,
        AppearanceDark,
        ToggleSidebar,
        Delete,
        BringAllToFront,
        Help,
        PlayPause,
        Back5Seconds,
        Forward5Seconds,
        Minimize,
        Zoom,
    ]
);

/// What the menu bar's enabled states and checkmarks are computed from
/// (`.disabled(…)` of the commands, the Appearance picker's selection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuState {
    /// `library.selection.count == 1`.
    pub one_selected: bool,
    /// `library.canRename(from: .minutes)`.
    pub can_rename_after_minutes: bool,
    /// `library.canRename(from: .meeting)`.
    pub can_rename_after_meeting: bool,
    /// `library.canRemoveEcho()`.
    pub can_remove_echo: bool,
    /// `!library.selection.isEmpty`.
    pub any_selected: bool,
    pub appearance: StudioAppearance,
}

impl MenuState {
    pub fn of(library: &LibraryStore, appearance: StudioAppearance) -> Self {
        MenuState {
            one_selected: library.selection().len() == 1,
            can_rename_after_minutes: library.can_rename(None, RenameSource::Minutes),
            can_rename_after_meeting: library.can_rename(None, RenameSource::Meeting),
            can_remove_echo: library.can_remove_echo(None),
            any_selected: !library.selection().is_empty(),
            appearance,
        }
    }
}

/// The app's state outside the entities.
struct AppState {
    library: Entity<LibraryStore>,
    main_windows: Vec<WindowHandle<Root>>,
    /// The `(library.revision, appearance)` the menu bar was built for.
    menu_key: Option<(u64, StudioAppearance)>,
    menu_state: Option<MenuState>,
    _subscriptions: Vec<Subscription>,
}

impl Global for AppState {}

/// The app; started by `StudioMain` (studio_command_line.rs) when no
/// command is given.
pub struct UntypeStudioApp;

impl UntypeStudioApp {
    /// `UntypeStudioApp.main()`.
    pub fn main() {
        LoggerFactory::install_standard_error_handler();
        shell::run_reopening(Self::launch, Self::reopen);
    }

    /// The scene and `StudioAppDelegate`, in the order AppKit calls them.
    pub fn launch(cx: &mut App) {
        // The Info.plist (the bundle's, or the one linked into a bare
        // binary by build.rs) gives the preferences their domain.
        match fb::main_bundle_identifier() {
            Some(identifier) => log::info!(target: StudioAppDelegate::LOGGER_LABEL, "bundle identifier {identifier}"),
            None => log::error!(
                target: StudioAppDelegate::LOGGER_LABEL,
                "no bundle identifier: preferences are kept under the executable's name"
            ),
        }
        // `@State private var library = LibraryStore()`
        let library = LibraryStore::new_current(cx);

        // applicationWillFinishLaunching
        StudioAppDelegate::application_will_finish_launching(cx);
        // applicationDidFinishLaunching
        StudioAppDelegate::application_did_finish_launching(cx);

        Self::bind_keys(cx);
        Self::register_actions(cx);
        let subscriptions = vec![
            cx.observe(&library, |library, cx| {
                StudioAppDelegate::set_minutes_being_written(library.read(cx).running_minutes(cx));
                Self::refresh_menus(cx);
            }),
            cx.observe_global::<AppearanceChanged>(Self::refresh_menus),
        ];
        cx.set_global(AppState {
            library: library.clone(),
            main_windows: Vec::new(),
            menu_key: None,
            menu_state: None,
            _subscriptions: subscriptions,
        });
        Self::refresh_menus(cx);
        Self::open_main_window(cx);
        // `.task { await library.rescan() }`
        library.update(cx, |library, cx| library.rescan(cx).detach());
    }

    /// A click on the Dock icon while no window is visible: SwiftUI's
    /// `WindowGroup` opens a new main window when none is left (a
    /// minimized one is brought back by AppKit instead).
    fn reopen(cx: &mut App) {
        let Some(state) = cx.try_global::<AppState>() else { return };
        let open = cx.windows();
        if !state.main_windows.iter().any(|w| open.contains(&(*w).into())) {
            Self::open_main_window(cx);
        }
    }

    /// The size of the main window that SwiftUI gives it when no frame is
    /// saved, and the smallest it lets it become: the content's
    /// `.frame(minWidth: 1180, minHeight: 680)` plus the 52 pt of the
    /// unified title bar and toolbar (measured on the Swift app: 1180 × 732).
    pub const MAIN_WINDOW_SIZE: (f32, f32) = (1180., 732.);

    /// SwiftUI's frame autosave name of the n-th open window of
    /// `WindowGroup(id: "main")` (preference `NSWindow Frame main-AppWindow-1`).
    fn main_window_autosave_name(index: usize) -> String {
        format!("main-AppWindow-{index}")
    }

    /// `WindowGroup("untype studio", id: "main") { ContentView()… .frame(minWidth: 1180, minHeight: 680) }`.
    pub fn open_main_window(cx: &mut App) {
        let library = cx.global::<AppState>().library.clone();
        let open = cx.windows();
        cx.global_mut::<AppState>().main_windows.retain(|w| open.contains(&(*w).into()));
        let index = cx.global::<AppState>().main_windows.len() + 1;
        let (width, height) = Self::MAIN_WINDOW_SIZE;
        let opening = shell::open_window(
            WindowConfig::main("untype studio")
                .size(width, height)
                .min_size(width, height)
                .frame_autosave_name(Self::main_window_autosave_name(index)),
            cx,
            move |window, cx| {
                // Settings in plain sight (also untype studio > Settings…, ⌘,).
                install_toolbar(
                    window,
                    cx,
                    vec![ToolbarItem::new("settings", "Settings", OpenSettings).symbol("gearshape").help(
                        "Settings: recordings folder, Ask and minutes provider, transcription, echo filter, calendar (⌘,)",
                    )],
                );
                cx.new(|cx| ContentView::new(library, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            if let Ok(handle) = opening.await {
                cx.update(|cx| cx.global_mut::<AppState>().main_windows.push(handle));
            }
        })
        .detach();
    }

    fn bind_keys(cx: &mut App) {
        crate::views::inspector_pane::AskPanel::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-n", NewWindow, None),
            KeyBinding::new("cmd-shift-o", ChooseLibraryFolder, None),
            KeyBinding::new("cmd-r", RescanLibrary, None),
            KeyBinding::new("cmd-backspace", MoveToTrash, Some(NOT_IN_TEXT)),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("alt-space", PlayPause, Some(NOT_IN_TEXT)),
            KeyBinding::new("alt-left", Back5Seconds, Some(NOT_IN_TEXT)),
            KeyBinding::new("alt-right", Forward5Seconds, Some(NOT_IN_TEXT)),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
    }

    fn register_actions(cx: &mut App) {
        fn library(cx: &App) -> Entity<LibraryStore> {
            cx.global::<AppState>().library.clone()
        }
        cx.on_action(|_: &About, _| about_panel());
        cx.on_action(|_: &CheckForUpdates, cx| StudioUpdateModel::shared(cx).update(cx, |m, cx| m.check(true, cx)));
        cx.on_action(|_: &OpenSettings, cx| StudioSettingsView::open(cx));
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &NewWindow, cx| Self::open_main_window(cx));
        cx.on_action(|_: &ChooseLibraryFolder, cx| {
            let library = library(cx);
            Self::with_front_window(cx, move |window, cx| library.update(cx, |l, cx| l.choose_folder(window, cx)));
        });
        cx.on_action(|_: &RescanLibrary, cx| library(cx).update(cx, |l, cx| l.rescan(cx).detach()));
        cx.on_action(|_: &RenameRecording, cx| library(cx).update(cx, |l, cx| l.request_rename(None, cx)));
        cx.on_action(|_: &RenameAfterMinutes, cx| {
            library(cx).update(cx, |l, cx| l.request_rename_from(None, RenameSource::Minutes, cx))
        });
        cx.on_action(|_: &RenameAfterLinkedMeeting, cx| {
            library(cx).update(cx, |l, cx| l.request_rename_from(None, RenameSource::Meeting, cx))
        });
        cx.on_action(|_: &RemoveEchoIntoCopy, cx| library(cx).update(cx, |l, cx| l.remove_echo_into_copy(None, cx)));
        cx.on_action(|_: &MoveToTrash, cx| {
            let library = library(cx);
            // `.disabled(library.selection.isEmpty)`: the key does nothing then.
            if !library.read(cx).selection().is_empty() {
                library.update(cx, |l, cx| l.request_trash(None, cx));
            }
        });
        cx.on_action(|_: &CloseWindow, cx| Self::with_front_window(cx, |window, _| window.remove_window()));
        cx.on_action(|_: &Minimize, cx| Self::with_front_window(cx, |window, _| window.minimize_window()));
        cx.on_action(|_: &Zoom, cx| Self::with_front_window(cx, |window, _| window.zoom_window()));
        cx.on_action(|_: &BringAllToFront, _| send_to_app(sel!(arrangeInFront:)));
        cx.on_action(|_: &Help, _| send_to_app(sel!(showHelp:)));
        cx.on_action(|_: &AppearanceSystem, cx| StudioAppearance::System.choose(cx));
        cx.on_action(|_: &AppearanceLight, cx| StudioAppearance::Light.choose(cx));
        cx.on_action(|_: &AppearanceDark, cx| StudioAppearance::Dark.choose(cx));
        cx.on_action(|_: &PlayPause, cx| {
            if let Some(player) = PlaybackKeys::player(cx) {
                player.toggle_play(cx);
            }
        });
        cx.on_action(|_: &Back5Seconds, cx| {
            if let Some(player) = PlaybackKeys::player(cx) {
                player.skip(-5.0, cx);
            }
        });
        cx.on_action(|_: &Forward5Seconds, cx| {
            if let Some(player) = PlaybackKeys::player(cx) {
                player.skip(5.0, cx);
            }
        });
    }

    fn with_front_window(cx: &mut App, f: impl FnOnce(&mut gpui::Window, &mut App) + 'static) {
        let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else { return };
        // Deferred: an action handler may run while the window is being updated.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| f(window, cx));
        });
    }

    /// Rebuilds the menu bar when what it shows has changed.
    pub fn refresh_menus(cx: &mut App) {
        let appearance = StudioAppearance::current(cx);
        let Some(state) = cx.try_global::<AppState>() else { return };
        let library = state.library.clone();
        let key = (library.read(cx).revision(), appearance);
        if state.menu_key == Some(key) {
            return;
        }
        let menu_state = MenuState::of(library.read(cx), appearance);
        let changed = cx.global::<AppState>().menu_state.as_ref() != Some(&menu_state);
        let state = cx.global_mut::<AppState>();
        state.menu_key = Some(key);
        if changed {
            state.menu_state = Some(menu_state.clone());
            cx.set_menus(Self::menus(&menu_state));
            fix_up_native_menus();
        }
    }

    /// The menu bar: SwiftUI's standard menus with the app's commands in
    /// the places `.commands { … }` puts them.
    pub fn menus(state: &MenuState) -> Vec<Menu> {
        vec![
            Menu::new("untype studio").items([
                MenuItem::action("About untype studio", About),
                // CommandGroup(after: .appInfo)
                MenuItem::action("Check for Updates…", CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Hide untype studio", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action("Quit untype studio", Quit),
            ]),
            Menu::new("File").items([
                MenuItem::action("New untype studio Window", NewWindow),
                // CommandGroup(after: .newItem)
                MenuItem::action("Choose Library Folder…", ChooseLibraryFolder),
                MenuItem::action("Rescan Library", RescanLibrary),
                MenuItem::separator(),
                MenuItem::action("Rename Recording…", RenameRecording).disabled(!state.one_selected),
                MenuItem::action("Rename After Minutes…", RenameAfterMinutes).disabled(!state.can_rename_after_minutes),
                MenuItem::action("Rename After Linked Meeting…", RenameAfterLinkedMeeting)
                    .disabled(!state.can_rename_after_meeting),
                MenuItem::action("Remove Echo into a Copy", RemoveEchoIntoCopy).disabled(!state.can_remove_echo),
                MenuItem::action("Move to Trash", MoveToTrash).disabled(!state.any_selected),
                MenuItem::separator(),
                MenuItem::action("Close", CloseWindow),
            ]),
            Menu::new("Edit").items([
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                // `.onDeleteCommand` of the sidebar list.
                MenuItem::action("Delete", Delete),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ]),
            Menu::new("View").items([
                // CommandGroup(after: .toolbar): `StudioAppearancePicker()`,
                // a Picker in a menu is a submenu with a checkmark.
                MenuItem::submenu(Menu::new("Appearance").items([
                    MenuItem::action("System", AppearanceSystem).checked(state.appearance == StudioAppearance::System),
                    MenuItem::action("Light", AppearanceLight).checked(state.appearance == StudioAppearance::Light),
                    MenuItem::action("Dark", AppearanceDark).checked(state.appearance == StudioAppearance::Dark),
                ])),
                // "Enter Full Screen" is added by AppKit, as in the Swift app.
            ]),
            Menu::new("Playback").items([
                MenuItem::action("Play / Pause", PlayPause),
                MenuItem::action("Back 5 Seconds", Back5Seconds),
                MenuItem::action("Forward 5 Seconds", Forward5Seconds),
            ]),
            Menu::new("Window").items([
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", Zoom),
                MenuItem::separator(),
                MenuItem::action("Bring All to Front", BringAllToFront),
            ]),
            Menu::new("Help").items([MenuItem::action("untype studio Help", Help)]),
        ]
    }
}

/// The key context of the shortcuts a focused text field keeps for itself
/// (⌘⌫, ⌥←, ⌥→, ⌥Space edit the text in the Swift app; checked there).
/// The main window's root carries `MAIN_WINDOW_CONTEXT`, so the stack is
/// never empty there.
const NOT_IN_TEXT: &str = "!Input";
pub const MAIN_WINDOW_CONTEXT: &str = "UntypeStudioWindow";

/// `NSApp.perform(selector, with: nil)`: the standard commands AppKit implements.
fn send_to_app(selector: Sel) {
    // SAFETY: main thread (an action handler); these selectors take an optional sender.
    unsafe {
        let app = native_look::appkit::ns_app();
        let _: () = objc2::msg_send![&*app, performSelector: selector, withObject: std::ptr::null::<AnyObject>()];
    }
}

/// What GPUI's menu items cannot say, set on the `NSMenu`s it built.
///
/// GPUI enables a menu item when its action has a handler, whatever
/// `MenuItem::disabled` says (AppKit asks `validateMenuItem:`). The File
/// menu's items follow the selection, so that menu takes its items'
/// own enabled state.
fn fix_up_native_menus() {
    // SAFETY: main thread; `mainMenu` and its items are AppKit's own objects.
    unsafe {
        let app = native_look::appkit::ns_app();
        let main: *mut AnyObject = objc2::msg_send![&*app, mainMenu];
        if main.is_null() {
            return;
        }
        let count: isize = objc2::msg_send![main, numberOfItems];
        for index in 0..count {
            let item: *mut AnyObject = objc2::msg_send![main, itemAtIndex: index];
            let submenu: *mut AnyObject = objc2::msg_send![item, submenu];
            if submenu.is_null() {
                continue;
            }
            let title: *mut objc2_foundation::NSString = objc2::msg_send![submenu, title];
            if !title.is_null() && (*title).to_string() == "File" {
                let _: () = objc2::msg_send![submenu, setAutoenablesItems: false];
            }
        }
    }
}

/// `NSApp.orderFrontStandardAboutPanel(nil)`.
fn about_panel() {
    // SAFETY: called on the main thread (an action handler); the selector
    // takes an optional sender.
    unsafe {
        let app = native_look::appkit::ns_app();
        let _: () = objc2::msg_send![&*app, orderFrontStandardAboutPanel: std::ptr::null::<AnyObject>()];
    }
}

thread_local! {
    /// `LibraryStore.current?.minutesJobs.running.map(\.recordingName)`, kept
    /// here because AppKit asks `applicationShouldTerminate:` outside GPUI.
    static MINUTES_BEING_WRITTEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub struct StudioAppDelegate;

impl StudioAppDelegate {
    pub const LOGGER_LABEL: &'static str = "untype-studio.app";

    /// `applicationWillFinishLaunching(_:)`.
    pub fn application_will_finish_launching(cx: &mut App) {
        let logger = Logger::new(Self::LOGGER_LABEL);
        // Before any window opens, so a dark choice never flashes light.
        StudioAppearance::install_defaults(UserDefaults::standard(), cx);
        StudioAppearance::apply(StudioAppearance::current(cx).raw_value(), cx);
        match EnvFileStore::load_into_process("untype-studio") {
            Ok(loaded) => {
                log::info!(target: logger.label(), "loaded {} settings from ~/.tool-agents/untype-studio/.env", loaded.len())
            }
            Err(error) => log::error!(target: logger.label(), "could not load ~/.tool-agents/untype-studio/.env: {error:?}"),
        }
    }

    /// `applicationDidFinishLaunching(_:)`. (The activation policy and
    /// `NSApp.activate()` are GPUI's and `shell::run`'s.)
    pub fn application_did_finish_launching(cx: &mut App) {
        Self::install_should_terminate();
        // applicationShouldTerminateAfterLastWindowClosed → true
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        PlaybackKeys::install(cx);
        // FR-STU-32: look for a newer release; nothing is installed while
        // minutes are written or a copy is made.
        let updates = StudioUpdateModel::shared(cx);
        updates.update(cx, |updates, cx| {
            updates.busy_reason = Box::new(Self::busy_reason);
            updates.start(cx);
        });
    }

    /// `updates.busyReason`.
    pub fn busy_reason(cx: &App) -> Option<String> {
        let library = LibraryStore::current(cx)?;
        let library = library.read(cx);
        if !library.running_minutes(cx).is_empty() {
            return Some("Minutes are being written.".to_string());
        }
        if library.is_busy_with_files() {
            return Some("A recording is being copied, cut or joined.".to_string());
        }
        None
    }

    /// The recordings whose minutes are being written, for the quit
    /// question. The app keeps it up to date from the library (every
    /// `cx.notify()` of the store).
    pub fn set_minutes_being_written(names: Vec<String>) {
        MINUTES_BEING_WRITTEN.with(|running| *running.borrow_mut() = names);
    }

    /// The alert's text for `running` (`alert.messageText`).
    pub fn terminate_message(running: &[String]) -> String {
        if running.len() == 1 {
            format!("The minutes of “{}” are still being written.", running[0])
        } else {
            format!("The minutes of {} recordings are still being written.", running.len())
        }
    }

    pub const TERMINATE_INFORMATIVE_TEXT: &'static str =
        "Quitting now stops them; nothing is saved for them, and minutes written earlier stay as they are.";

    /// Quitting (also by closing the window) would drop minutes that are
    /// still being written: ask first. (2026-11-26) `true` = terminate now.
    pub fn application_should_terminate() -> bool {
        let running = MINUTES_BEING_WRITTEN.with(|running| running.borrow().clone());
        if running.is_empty() {
            return true;
        }
        let answer = Alert::new(Self::terminate_message(&running))
            .message(Self::TERMINATE_INFORMATIVE_TEXT)
            .button("Keep Running", ButtonRole::Normal)
            .button("Quit Anyway", ButtonRole::Normal)
            .run_modal();
        answer == 1
    }

    /// GPUI's application delegate has no `applicationShouldTerminate:`;
    /// it is added to its class, so every way of quitting (⌘Q, the Dock,
    /// the last window closed, log-out) asks as the Swift app does.
    fn install_should_terminate() {
        extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
            // NSApplication.TerminateReply: terminateCancel = 0, terminateNow = 1.
            if StudioAppDelegate::application_should_terminate() { 1 } else { 0 }
        }
        let Some(class) = AnyClass::get(c"GPUIApplicationDelegate") else {
            log::error!(target: Self::LOGGER_LABEL, "the application delegate class was not found; quitting will not ask");
            return;
        };
        // SAFETY: the function has the signature the type encoding states
        // (`NSUInteger (id, SEL, id)`); the class is GPUI's registered delegate.
        unsafe {
            let imp: Imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize, Imp>(
                should_terminate,
            );
            objc2::ffi::class_addMethod(
                class as *const AnyClass as *mut AnyClass,
                sel!(applicationShouldTerminate:),
                imp,
                c"Q@:@".as_ptr(),
            );
        }
    }
}

/// What Space and ←/→ (and the Playback menu) act on: the open
/// recording's player (`model::player_controller::PlayerKeys`).
pub trait PlaybackKeyTarget {
    /// `togglePlay()`.
    fn toggle_play(&self, cx: &mut App);
    /// `skip(by:)`, seconds.
    fn skip(&self, by: f64, cx: &mut App);
}

type PlayerSource = Rc<dyn Fn(&App) -> Option<Rc<dyn PlaybackKeyTarget>>>;

#[derive(Default)]
struct PlaybackKeysState {
    player: Option<PlayerSource>,
    monitor: Option<Subscription>,
}

impl Global for PlaybackKeysState {}

/// What `PlaybackKeys::decide` says to do with a key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackKey {
    /// Not ours: the key goes on as usual.
    Pass,
    TogglePlay,
    Skip(f64),
}

/// Space plays / pauses and ←/→ skip 5 s, unless a text field has focus;
/// in a text field the system's editing keys keep their meaning.
pub struct PlaybackKeys;

impl PlaybackKeys {
    /// `PlaybackKeys.player = { … }`: called by `ContentView` with a closure
    /// that gives the open workspace's player.
    pub fn set_player(source: Option<PlayerSource>, cx: &mut App) {
        cx.default_global::<PlaybackKeysState>().player = source;
    }

    /// `player?()`.
    pub fn player(cx: &App) -> Option<Rc<dyn PlaybackKeyTarget>> {
        let source = cx.try_global::<PlaybackKeysState>()?.player.clone()?;
        source(cx)
    }

    /// What the key does (`key` as GPUI names it; `modified` = Command,
    /// Control or Option is down).
    pub fn decide(key: &str, modified: bool, text_has_focus: bool, has_player: bool) -> PlaybackKey {
        if modified || text_has_focus || !has_player {
            return PlaybackKey::Pass;
        }
        match key {
            "space" => PlaybackKey::TogglePlay, // key code 49
            "left" => PlaybackKey::Skip(-5.0),  // 123
            "right" => PlaybackKey::Skip(5.0),  // 124
            _ => PlaybackKey::Pass,
        }
    }

    /// `PlaybackKeys.install()`.
    ///
    /// The first half of the Swift monitor — while text is edited, the
    /// arrows and Delete with Command or Option go to the text before the
    /// menu's shortcuts — needs no code here: a focused text field's own
    /// key bindings (context `Input`) win over the app-wide ones.
    pub fn install(cx: &mut App) {
        if cx.default_global::<PlaybackKeysState>().monitor.is_some() {
            return;
        }
        let monitor = cx.intercept_keystrokes(|event, window, cx| {
            let modifiers = event.keystroke.modifiers;
            let modified = modifiers.platform || modifiers.control || modifiers.alt;
            let player = Self::player(cx);
            match Self::decide(&event.keystroke.key, modified, text_input_focused(window), player.is_some()) {
                PlaybackKey::Pass => {}
                PlaybackKey::TogglePlay => {
                    if let Some(player) = player {
                        player.toggle_play(cx);
                        cx.stop_propagation();
                    }
                }
                PlaybackKey::Skip(by) => {
                    if let Some(player) = player {
                        player.skip(by, cx);
                        cx.stop_propagation();
                    }
                }
            }
        });
        cx.global_mut::<PlaybackKeysState>().monitor = Some(monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_keys_only_without_modifiers_and_outside_text() {
        assert_eq!(PlaybackKeys::decide("space", false, false, true), PlaybackKey::TogglePlay);
        assert_eq!(PlaybackKeys::decide("left", false, false, true), PlaybackKey::Skip(-5.0));
        assert_eq!(PlaybackKeys::decide("right", false, false, true), PlaybackKey::Skip(5.0));
        assert_eq!(PlaybackKeys::decide("space", false, true, true), PlaybackKey::Pass);
        assert_eq!(PlaybackKeys::decide("left", true, false, true), PlaybackKey::Pass);
        assert_eq!(PlaybackKeys::decide("space", false, false, false), PlaybackKey::Pass);
        assert_eq!(PlaybackKeys::decide("up", false, false, true), PlaybackKey::Pass);
    }

    #[test]
    fn terminate_messages() {
        assert_eq!(
            StudioAppDelegate::terminate_message(&["Weekly sync".to_string()]),
            "The minutes of “Weekly sync” are still being written."
        );
        assert_eq!(
            StudioAppDelegate::terminate_message(&["a".to_string(), "b".to_string()]),
            "The minutes of 2 recordings are still being written."
        );
        StudioAppDelegate::set_minutes_being_written(Vec::new());
        assert!(StudioAppDelegate::application_should_terminate());
    }

    #[test]
    fn menu_titles_and_enabled_rules() {
        let state = MenuState {
            one_selected: false,
            can_rename_after_minutes: false,
            can_rename_after_meeting: false,
            can_remove_echo: false,
            any_selected: false,
            appearance: StudioAppearance::Dark,
        };
        let menus = UntypeStudioApp::menus(&state);
        let names: Vec<String> = menus.iter().map(|m| m.name.to_string()).collect();
        assert_eq!(names, ["untype studio", "File", "Edit", "View", "Playback", "Window", "Help"]);
        let items = |menu: &Menu| -> Vec<(String, bool, bool)> {
            menu.items
                .iter()
                .filter_map(|item| match item {
                    MenuItem::Action { name, disabled, checked, .. } => Some((name.to_string(), *disabled, *checked)),
                    _ => None,
                })
                .collect()
        };
        let file = items(&menus[1]);
        let disabled = |title: &str| file.iter().find(|(name, _, _)| name == title).map(|(_, d, _)| *d);
        assert_eq!(disabled("New untype studio Window"), Some(false));
        assert_eq!(disabled("Choose Library Folder…"), Some(false));
        assert_eq!(disabled("Rescan Library"), Some(false));
        assert_eq!(disabled("Rename Recording…"), Some(true));
        assert_eq!(disabled("Rename After Minutes…"), Some(true));
        assert_eq!(disabled("Rename After Linked Meeting…"), Some(true));
        assert_eq!(disabled("Remove Echo into a Copy"), Some(true));
        assert_eq!(disabled("Move to Trash"), Some(true));
        // `.disabled(!library.canRemoveEcho())`
        let with_echo = UntypeStudioApp::menus(&MenuState { can_remove_echo: true, ..state.clone() });
        let echo = items(&with_echo[1]).into_iter().find(|(name, _, _)| name == "Remove Echo into a Copy");
        assert_eq!(echo.map(|(_, disabled, _)| disabled), Some(false));
        let playback: Vec<String> = items(&menus[4]).into_iter().map(|(name, _, _)| name).collect();
        assert_eq!(playback, ["Play / Pause", "Back 5 Seconds", "Forward 5 Seconds"]);
        assert_eq!(menus[3].items.len(), 1, "View holds the Appearance picker only; AppKit adds Enter Full Screen");
        let MenuItem::Submenu(appearance) = &menus[3].items[0] else { panic!("the Appearance submenu") };
        assert_eq!(
            items(appearance),
            [("System".to_string(), false, false), ("Light".to_string(), false, false), ("Dark".to_string(), false, true)]
        );
    }
}
