//! Small AppKit helpers shared by the rest of the crate: main-thread marker,
//! the `NSWindow`/`NSView` behind a GPUI window, strings and colours.

use gpui::{Hsla, Rgba, Window};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{NSAppearance, NSApplication, NSColor, NSColorSpace, NSView, NSWindow};
use objc2_foundation::{NSArray, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// GPUI runs its app on the main thread; every AppKit call in this crate is
/// made from GPUI callbacks, so the marker is always available there.
pub fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("native-look must be used on the main thread")
}

pub fn ns_string(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// The GPUI content view (`NSView`) of a window.
pub fn ns_view(window: &Window) -> Option<Retained<NSView>> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(handle) => {
            let ptr = handle.ns_view.as_ptr() as *mut NSView;
            // SAFETY: the handle is the live content view of this window.
            unsafe { Retained::retain(ptr) }
        }
        _ => None,
    }
}

/// The `NSWindow` behind a GPUI window.
pub fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
    ns_view(window)?.window()
}

pub fn ns_app() -> Retained<NSApplication> {
    NSApplication::sharedApplication(mtm())
}

pub const AQUA: &str = "NSAppearanceNameAqua";
pub const DARK_AQUA: &str = "NSAppearanceNameDarkAqua";

pub fn named_appearance(dark: bool) -> Retained<NSAppearance> {
    let name = ns_string(if dark { DARK_AQUA } else { AQUA });
    NSAppearance::appearanceNamed(&name).expect("aqua appearances always exist")
}

/// Whether an appearance resolves to dark.
pub fn appearance_is_dark(appearance: &NSAppearance) -> bool {
    let names = NSArray::from_retained_slice(&[ns_string(AQUA), ns_string(DARK_AQUA)]);
    appearance
        .bestMatchFromAppearancesWithNames(&names)
        .map(|name| name.to_string() == DARK_AQUA)
        .unwrap_or(false)
}

/// Whether the application as a whole currently draws dark.
pub fn app_is_dark() -> bool {
    appearance_is_dark(&ns_app().effectiveAppearance())
}

/// Runs `f` with `dark`/light as the current drawing appearance, so dynamic
/// `NSColor`s resolve for it.
pub fn with_appearance<R>(dark: bool, f: impl FnOnce() -> R) -> R {
    let appearance = named_appearance(dark);
    let mut f = Some(f);
    let mut out = None;
    {
        let out_ref = &mut out;
        let cell = std::cell::RefCell::new((&mut f, out_ref));
        let block = block2::RcBlock::new(|| {
            let mut guard = cell.borrow_mut();
            if let Some(f) = guard.0.take() {
                *guard.1 = Some(f());
            }
        });
        appearance.performAsCurrentDrawingAppearance(&block);
    }
    out.expect("performAsCurrentDrawingAppearance runs its block synchronously")
}

/// Converts an `NSColor` to sRGB components. Must run under the drawing
/// appearance the colour is wanted for (see [`with_appearance`]).
pub fn color_to_rgba(color: &NSColor) -> Rgba {
    let space = NSColorSpace::sRGBColorSpace();
    let Some(color) = color.colorUsingColorSpace(&space) else {
        return Rgba { r: 0., g: 0., b: 0., a: 0. };
    };
    Rgba {
        r: color.redComponent() as f32,
        g: color.greenComponent() as f32,
        b: color.blueComponent() as f32,
        a: color.alphaComponent() as f32,
    }
}

pub fn color_to_hsla(color: &NSColor) -> Hsla {
    color_to_rgba(color).into()
}

pub fn hsla_to_ns_color(color: Hsla) -> Retained<NSColor> {
    let rgba: Rgba = color.into();
    NSColor::colorWithSRGBRed_green_blue_alpha(rgba.r as f64, rgba.g as f64, rgba.b as f64, rgba.a as f64)
}

/// A named `NSColor` class property (`labelColor`, `systemFillColor`, …).
pub fn named_color(selector_name: &str) -> Option<Retained<NSColor>> {
    let sel = objc2::runtime::Sel::register(&std::ffi::CString::new(selector_name).ok()?);
    let class = objc2::class!(NSColor);
    let responds: bool = unsafe { msg_send![class, respondsToSelector: sel] };
    if !responds {
        return None;
    }
    // SAFETY: every selector passed here is a class property returning NSColor.
    let color: *mut AnyObject = unsafe { msg_send![class, performSelector: sel] };
    unsafe { Retained::retain(color as *mut NSColor) }
}
