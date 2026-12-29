//! The sidebar's list and scrolling to a row: `gpui_lib::source_list` and
//! `gpui_lib::long_list`.

pub use gpui_lib::long_list::{ScrollAnchor, offset_for_item, scroll_to_item, scroll_to_item_animated};
pub use gpui_lib::source_list::{ListState, RowState, SidebarList, selected_row};
