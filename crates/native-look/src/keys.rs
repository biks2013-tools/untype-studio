//! Keyboard handling that depends on whether a text field has the focus.
//!
//! The Swift app handles Space and the arrow keys in a local `NSEvent`
//! monitor that steps aside while the first responder is an `NSText`. In GPUI
//! a key binding on an outer view would take those keys away from a focused
//! text field (bindings are matched before text input), so they are handled
//! in `on_key_down` with this check:
//!
//! ```ignore
//! div()
//!     .track_focus(&self.focus_handle)          // the view must be in the focus path
//!     .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
//!         if text_input_focused(window) || event.keystroke.modifiers.modified() {
//!             return;                            // the text field (or a menu shortcut) gets it
//!         }
//!         match event.keystroke.key.as_str() {
//!             "space" => this.toggle_playback(cx),
//!             "left" => this.skip(-5.0, cx),
//!             "right" => this.skip(5.0, cx),
//!             _ => return,
//!         }
//!         cx.stop_propagation();
//!     }))
//! ```
//!
//! Shortcuts with modifiers (⌥Space, ⌘R, ⇧⌘O, ⌘⌫) are ordinary
//! `KeyBinding`s to actions and also appear in the main menu.

use gpui::Window;

/// `true` while a text field (`TextField`, `TextArea`, `SearchField`) has the
/// keyboard focus in this window.
pub fn text_input_focused(window: &Window) -> bool {
    window.context_stack().iter().any(|context| context.contains("Input"))
}
