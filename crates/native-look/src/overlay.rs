//! `.help()` tooltips and `.popover`.

use gpui::{
    AnyElement, App, Bounds, IntoElement, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled,
    Window, anchored, deferred, div, point, prelude::*, px,
};

use crate::typography::{Font, NativeStyled};

/// `.help(_:)` for any element with an id.
pub trait Help: StatefulInteractiveElement + Sized {
    fn help(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        if text.is_empty() {
            return self;
        }
        gpui_lib::hint::hint(self, text)
    }
}
impl<E: StatefulInteractiveElement + Sized> Help for E {}

/// `.popover(isPresented:arrowEdge:)` content, anchored to a control.
///
/// Render it as a child of the view while the popover is open; `anchor` is the
/// bounds of the control it points at (window coordinates), `on_dismiss` runs
/// on a click outside or Escape.
///
/// ```ignore
/// .when(self.speed_open, |this| this.child(
///     popover(self.speed_button_bounds, cx.listener(|this, _, _, cx| { this.speed_open = false; cx.notify(); }))
///         .child(content)))
/// ```
pub fn popover(
    anchor: Bounds<Pixels>,
    on_dismiss: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Popover {
    Popover { anchor, on_dismiss: std::rc::Rc::new(on_dismiss), children: Vec::new(), above: false }
}

#[derive(IntoElement)]
pub struct Popover {
    anchor: Bounds<Pixels>,
    on_dismiss: std::rc::Rc<dyn Fn(&(), &mut Window, &mut App)>,
    children: Vec<AnyElement>,
    above: bool,
}

impl Popover {
    /// `arrowEdge: .bottom` (the popover sits above the control). The default
    /// is below it.
    pub fn above(mut self) -> Self {
        self.above = true;
        self
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = crate::theme::ink(window, cx);
        let dismiss = self.on_dismiss.clone();
        let dismiss_key = self.on_dismiss.clone();
        let card = gpui_lib::controls::popover_card("native-look-popover", &ink)
            .native_font(Font::BODY)
            .on_mouse_down_out(move |_, window, cx| dismiss(&(), window, cx))
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    dismiss_key(&(), window, cx);
                }
            })
            .children(self.children);
        gpui_lib::controls::popover_over(self.anchor, self.above, card, &ink)
    }
}

/// `.sheet(isPresented:)` content: a modal card over the dimmed window.
///
/// Render it as the last child of the window's root view while the sheet is
/// open. `on_cancel` runs on Escape (`.keyboardShortcut(.cancelAction)`);
/// wire Return through the text field's `InputEvent::PressEnter` or the
/// content's own `on_key_down`. Focus the sheet's first field when opening it.
///
/// ```ignore
/// .when(self.renaming, |this| this.child(
///     sheet(cx.listener(|this, _, _, cx| { this.renaming = false; cx.notify(); }))
///         .child(vstack().p(px(20.)).gap(px(12.)).min_w(px(400.))
///             .child(text("Rename Recording").font(Font::HEADLINE))
///             .child(TextField::new(&self.rename_field))
///             .child(hstack().child(spacer())
///                 .child(Button::new("cancel", "Cancel").on_click(…))
///                 .child(Button::new("rename", "Rename").default_action().on_click(…))))))
/// ```
pub fn sheet(on_cancel: impl Fn(&(), &mut Window, &mut App) + 'static) -> Sheet {
    Sheet { on_cancel: std::rc::Rc::new(on_cancel), children: Vec::new() }
}

#[derive(IntoElement)]
pub struct Sheet {
    on_cancel: std::rc::Rc<dyn Fn(&(), &mut Window, &mut App)>,
    children: Vec<AnyElement>,
}

impl ParentElement for Sheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Sheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = crate::theme::ink(window, cx);
        let cancel = self.on_cancel.clone();
        let viewport = window.viewport_size();
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div().relative().w(viewport.width).h(viewport.height).child(
                    gpui_lib::controls::shade("native-look-sheet", &ink)
                        .on_key_down(move |event, window, cx| {
                            if event.keystroke.key == "escape" {
                                cancel(&(), window, cx);
                                cx.stop_propagation();
                            }
                        })
                        .child(gpui_lib::controls::card_shell(0., &ink).w_auto().native_font(Font::BODY).children(self.children)),
                ),
            ),
        )
        .with_priority(1)
    }
}
