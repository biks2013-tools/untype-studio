//! App and window shell: start-up, windows with a `Root`, the content root
//! with the base text style.

use gpui::{
    AnyView, App, AppContext, Bounds, Context, Div, Entity, IntoElement, Pixels, Render, SharedString,
    Size, Styled, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div, px,
};
use gpui_component::Root;

use crate::theme::NativeTheme;
use crate::typography::{Fg, Font, NativeStyled};

/// Starts the GPUI application with the native theme installed, then runs
/// `setup` (open windows, set menus, bind keys there).
///
/// ```ignore
/// fn main() {
///     native_look::shell::run(|cx| {
///         cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
///         cx.on_action(|_: &Quit, cx| cx.quit());
///         native_look::shell::open_window(WindowConfig::main("untype studio").min_size(1180., 732.), cx, |window, cx| {
///             cx.new(|cx| ContentView::new(window, cx))
///         }).detach();
///     });
/// }
/// ```
pub fn run(setup: impl FnOnce(&mut App) + 'static) {
    run_reopening(setup, |_| {});
}

/// [`run`], with `reopen` called when the running app is opened again while
/// it has no visible window (a click on its Dock icon:
/// `applicationShouldHandleReopen(_:hasVisibleWindows: false)`). AppKit
/// itself brings back a minimized window afterwards.
pub fn run_reopening(setup: impl FnOnce(&mut App) + 'static, reopen: impl FnMut(&mut App) + 'static) {
    let application = gpui_platform::application();
    application.on_reopen(reopen);
    application.run(move |cx: &mut App| {
        crate::theme::init(cx);
        setup(cx);
        cx.activate(true);
    });
}

/// How a window is opened.
#[derive(Clone, Debug)]
pub struct WindowConfig {
    pub title: SharedString,
    pub size: Size<Pixels>,
    pub min_size: Option<Size<Pixels>>,
    pub resizable: bool,
    pub minimizable: bool,
    /// Content extends under a transparent title bar (a window with a unified
    /// toolbar, as `WindowGroup` + `.toolbar` gives). `false` gives the plain
    /// titled window of a panel or an `NSWindow` created by hand.
    pub full_size_content: bool,
    /// The window itself is transparent and AppKit's window-background
    /// material is placed under the GPUI content with [`Backdrop::install`],
    /// so the background is the system's own (wallpaper tinting included).
    pub native_backdrop: bool,
    /// `NSWindow.frameAutosaveName`: the window's frame is restored from
    /// and saved to the app's preferences under `NSWindow Frame <name>`.
    /// A name another open window already holds is refused by AppKit, and
    /// the window then opens at its configured size.
    pub frame_autosave_name: Option<SharedString>,
}

impl WindowConfig {
    /// A `WindowGroup` window: resizable, content under the unified toolbar.
    pub fn main(title: impl Into<SharedString>) -> Self {
        WindowConfig {
            title: title.into(),
            size: Size { width: px(1180.), height: px(732.) },
            min_size: None,
            resizable: true,
            minimizable: true,
            full_size_content: true,
            native_backdrop: true,
            frame_autosave_name: None,
        }
    }
    /// A plain titled window (`NSWindow` with `[.titled, .closable]`), like
    /// the update window.
    pub fn panel(title: impl Into<SharedString>, width: f32, height: f32) -> Self {
        WindowConfig {
            title: title.into(),
            size: Size { width: px(width), height: px(height) },
            min_size: None,
            resizable: false,
            minimizable: false,
            full_size_content: false,
            native_backdrop: true,
            frame_autosave_name: None,
        }
    }
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = Size { width: px(width), height: px(height) };
        self
    }
    /// `.frame(minWidth:minHeight:)` on the window content.
    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some(Size { width: px(width), height: px(height) });
        self
    }
    /// See [`WindowConfig::frame_autosave_name`].
    pub fn frame_autosave_name(mut self, name: impl Into<SharedString>) -> Self {
        self.frame_autosave_name = Some(name.into());
        self
    }
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
}

/// Repaints the window when it becomes or stops being the key window (AppKit
/// controls draw differently then) and when the system appearance changes.
struct Shell {
    view: AnyView,
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Backdrop::layout(window);
        self.view.clone()
    }
}

/// Opens a window whose root is `build`'s view, wrapped in gpui-component's
/// `Root` (needed by text inputs and selectable text). In gpui 0.3 opening a
/// window is asynchronous: `.detach()` the task, or await it for the handle.
pub fn open_window<V: Render + 'static>(
    config: WindowConfig,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> gpui::Task<gpui::Result<WindowHandle<Root>>> {
    // Whole points: AppKit rounds a frame at half a point outward, which
    // makes the window a point higher than asked. Rounded up, the main
    // window opens where the Swift app's does (measured: 690, 258 on a
    // 2560 x 1307 pt screen).
    let mut bounds = Bounds::centered(None, config.size, cx);
    bounds.origin.x = bounds.origin.x.floor();
    bounds.origin.y = bounds.origin.y.ceil();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(config.title.clone()),
            appears_transparent: config.full_size_content,
            traffic_light_position: None,
        }),
        window_min_size: config.min_size,
        is_resizable: config.resizable,
        is_minimizable: config.minimizable,
        window_background: if config.native_backdrop {
            gpui::WindowBackgroundAppearance::Transparent
        } else {
            gpui::WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    let native_backdrop = config.native_backdrop;
    let frame_autosave_name = config.frame_autosave_name.clone();
    cx.open_window(options, move |window, cx| {
        if let Some(name) = &frame_autosave_name
            && let Some(ns_window) = crate::appkit::ns_window(window)
        {
            // `setFrameAutosaveName:` restores the saved frame when there is
            // one and saves every later change; it answers NO for a name in use.
            let name = objc2_foundation::NSString::from_str(name);
            let _ = ns_window.setFrameAutosaveName(&name);
        }
        if native_backdrop {
            Backdrop::install(window);
        }
        let view = build(window, cx);
        let shell = cx.new(|cx| {
            cx.observe_window_activation(window, |_, window, _| window.refresh()).detach();
            cx.observe_window_appearance(window, |_, _, cx| NativeTheme::refresh(cx)).detach();
            Shell { view: view.into() }
        });
        cx.new(|cx| Root::new(shell, window, cx))
    })
}

/// The root element of a window's content: fills the window and sets the
/// body font and label colour for everything inside. It paints no background:
/// the window background is the AppKit material under the content (see
/// [`Backdrop`]). For a window opened without `native_backdrop`, add
/// `.bg(NativeTheme::global(cx).window_background)`.
pub fn content_root(cx: &App) -> Div {
    div().size_full().native_font(Font::BODY).fg(Fg::Primary, cx)
}

/// The AppKit window-background material under the (transparent) GPUI
/// content. It is what gives the window the exact system background,
/// wallpaper tinting included, in both appearances.
pub struct Backdrop;

const BACKDROP_ID: &str = "native-look.backdrop";

impl Backdrop {
    /// Called by [`open_window`] for a `native_backdrop` window.
    pub fn install(window: &mut Window) {
        use objc2::msg_send;
        use objc2::rc::{Allocated, Retained};
        use objc2_app_kit::NSView;
        let Some(content) = crate::appkit::ns_view(window) else { return };
        let Some(parent) = (unsafe { content.superview() }) else { return };
        unsafe {
            let view: Allocated<NSView> = msg_send![objc2::class!(NSVisualEffectView), alloc];
            let view: Retained<NSView> = msg_send![view, initWithFrame: content.frame()];
            let _: () = msg_send![&*view, setMaterial: 12isize]; // NSVisualEffectMaterialWindowBackground
            let _: () = msg_send![&*view, setBlendingMode: 0isize]; // behind window
            let _: () = msg_send![&*view, setState: 0isize]; // follows the window's active state
            let _: () = msg_send![&*view, setAutoresizingMask: 18usize]; // width and height sizable
            let _: () = msg_send![&*view, setIdentifier: &*crate::appkit::ns_string(BACKDROP_ID)];
            // NSWindowBelow = -1: under GPUI's Metal view
            let _: () = msg_send![&*parent, addSubview: &*view, positioned: -1isize, relativeTo: &*content];
        }
    }

    /// Keeps the material at the size of the content view.
    fn layout(window: &mut Window) {
        use objc2::msg_send;
        use objc2::rc::Retained;
        use objc2_app_kit::NSView;
        use objc2_foundation::{NSArray, NSString};
        let Some(content) = crate::appkit::ns_view(window) else { return };
        let Some(parent) = (unsafe { content.superview() }) else { return };
        let frame = content.frame();
        unsafe {
            let subviews: Retained<NSArray<NSView>> = msg_send![&*parent, subviews];
            for view in subviews.iter() {
                let identifier: Option<Retained<NSString>> = msg_send![&*view, identifier];
                if identifier.map(|i| i.to_string() == BACKDROP_ID).unwrap_or(false) && view.frame() != frame {
                    view.setFrame(frame);
                }
            }
        }
    }
}
