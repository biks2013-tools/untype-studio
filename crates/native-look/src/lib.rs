//! native-look: SwiftUI's names and layout rules over `gpui-lib`, the shared
//! library of controls. Every control is drawn by the library; here are the
//! builders the views call, the text styles, the forms and the window shell.
//! `examples/gallery.rs` shows every widget in every state.

pub mod appkit;
pub mod controls;
pub mod dialogs;
pub mod keys;
pub mod layout;
pub mod lazy_list;
pub mod list;
pub mod menu;
pub mod overlay;
pub mod shell;
pub mod symbols;
pub mod text_field;
pub mod theme;
pub mod toolbar;
pub mod typography;

pub use theme::{Appearance, NativeTheme};

/// Everything a view file needs: `use native_look::prelude::*;`.
pub mod prelude {
    pub use crate::controls::{Button, ButtonStyle, ControlSize, MenuButton, Picker, PickerStyle, ProgressView, Slider, Stepper, Toggle, ToggleStyle};
    pub use crate::dialogs::{Alert, AlertStyle, ButtonRole, OpenPanel};
    pub use crate::layout::{ContentUnavailable, Form, FormRow, GroupBox, Section, content_unavailable, divider, hstack, labeled_content, sidebar_edge, spacer, vertical_divider, vstack};
    pub use crate::lazy_list::{LazyListState, lazy_list};
    pub use crate::list::{ListState, RowState, ScrollAnchor, SidebarList, scroll_to_item, scroll_to_item_animated};
    pub use crate::menu::{ContextMenuExt, NativeMenu};
    pub use crate::keys::text_input_focused;
    pub use crate::overlay::{Help, popover, sheet};
    pub use crate::symbols::sf_symbol;
    pub use crate::text_field::{InputEvent, InputState, SearchField, TextArea, TextField, TextFieldStyle, TextareaState};
    pub use crate::theme::{Appearance, NativeTheme};
    pub use crate::toolbar::{TOOLBAR_HEIGHT, ToolbarItem, install_toolbar, sidebar_toggle, toolbar_title};
    pub use crate::typography::{Fg, Font, NativeStyled, TextStyle, Truncation, text};
}
