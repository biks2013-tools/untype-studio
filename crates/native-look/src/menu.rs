//! Native menus: `.contextMenu`, the menu of a pop-up `Picker` and of a
//! `Menu` button. The menu is the system's, shown by `gpui_lib::kept::menu`.

use std::rc::Rc;

use gpui::{Action, App, Bounds, InteractiveElement, MouseButton, Pixels, Point, SharedString, Window};
use gpui_lib::kept::menu::{Menu, MenuAnchor, MenuItem, show_menu};

/// A menu shown by AppKit.
///
/// ```ignore
/// NativeMenu::new()
///     .item("Rename…", |window, cx| { … })
///     .item_disabled("Rename After Minutes…")
///     .separator()
///     .action("Move to Trash", Box::new(MoveToTrash))                                // dispatches a GPUI action
///     .checked_item("Speaker 1", true, |window, cx| { … })
/// ```
#[derive(Default)]
pub struct NativeMenu(Menu);

impl NativeMenu {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn with(self, item: MenuItem) -> Self {
        NativeMenu(self.0.item(item))
    }
    /// An item that runs `handler` when chosen.
    pub fn item(self, title: impl Into<SharedString>, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.item_enabled(title, true, handler)
    }
    /// An item that is enabled only when `enabled`.
    pub fn item_enabled(self, title: impl Into<SharedString>, enabled: bool, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.with(MenuItem::new(title.into()).disabled(!enabled).on_select(handler))
    }
    pub fn item_disabled(self, title: impl Into<SharedString>) -> Self {
        self.with(MenuItem::new(title.into()).disabled(true))
    }
    /// An item with a check mark (a `Toggle` or the current `Picker` option in a menu).
    pub fn checked_item(self, title: impl Into<SharedString>, checked: bool, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.with(MenuItem::new(title.into()).checked(checked).on_select(handler))
    }
    /// An item with an SF Symbol (`Label(title, systemImage:)`).
    pub fn symbol_item(self, title: impl Into<SharedString>, symbol: impl Into<SharedString>, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.with(MenuItem::new(title.into()).symbol(symbol.into()).on_select(handler))
    }
    /// An item that dispatches a GPUI action on the window, like a main-menu item.
    pub fn action(self, title: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        self.item(title, move |window, cx| window.dispatch_action(action.boxed_clone(), cx))
    }
    /// `Divider()`.
    pub fn separator(self) -> Self {
        self.with(MenuItem::separator())
    }
    /// A `Section("title")` header.
    pub fn header(self, title: impl Into<SharedString>) -> Self {
        self.with(MenuItem::header(title.into()))
    }
    pub fn submenu(self, title: impl Into<SharedString>, menu: NativeMenu) -> Self {
        self.with(MenuItem::submenu(title.into(), menu.0))
    }
    /// The menu font size (pop-ups of small controls use 11).
    pub fn font_size(self, size: f32) -> Self {
        NativeMenu(self.0.font_size(size))
    }

    /// Shows the menu at a point of the window, as a context menu does.
    pub fn show_at(self, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        show_menu(self.0, MenuAnchor::OwnContext(position), window, cx);
    }

    /// Shows the menu as a pop-up button does: item `selected` lies over the
    /// control at `bounds`. With none selected it opens under the control.
    pub fn show_over(self, bounds: Bounds<Pixels>, selected: Option<usize>, window: &mut Window, cx: &mut App) {
        match selected {
            Some(selected) => show_menu(self.0, MenuAnchor::PopUp { bounds, selected }, window, cx),
            None => self.show_below(bounds, window, cx),
        }
    }

    /// Shows the menu under the control at `bounds`, as a `Menu` button does.
    pub fn show_below(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        show_menu(self.0, MenuAnchor::PullDown { bounds }, window, cx);
    }
}

/// `.contextMenu { … }` for any element: a secondary click (or control-click)
/// builds the menu and shows it at the pointer.
///
/// ```ignore
/// row.context_menu(move |_window, _cx| NativeMenu::new().item("Copy Text", move |_, cx| copy(&line, cx)))
/// ```
pub trait ContextMenuExt: InteractiveElement + Sized {
    fn context_menu(self, build: impl Fn(&mut Window, &mut App) -> NativeMenu + 'static) -> Self {
        let build = Rc::new(build);
        let build_control = build.clone();
        self.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            let menu = build(window, cx);
            if !menu.is_empty() {
                cx.stop_propagation();
                menu.show_at(event.position, window, cx);
            }
        })
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            if event.modifiers.control {
                let menu = build_control(window, cx);
                if !menu.is_empty() {
                    cx.stop_propagation();
                    menu.show_at(event.position, window, cx);
                }
            }
        })
    }
}
impl<E: InteractiveElement + Sized> ContextMenuExt for E {}
