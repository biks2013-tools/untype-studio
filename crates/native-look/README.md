# native-look

SwiftUI's names and layout rules over `gpui-lib`, the user's shared library of controls (`~/worktrail/gpui-lib`). This file is the documentation for building screens with it. The crate knows nothing about recordings.

**Since 2026-12-29 every control is drawn by `gpui-lib`** (`gpui_lib::controls`), menus, alerts, the open panel, the toolbar, SF Symbols and the lists come from it too. What this crate still composes itself (text buttons, form layout, the sidebar toggle) is listed in `docs/design/project-design.md`, "What is drawn where". Do not draw a new control here: add it to the library. The pictures in `reference/shots/` and the table of section 3 describe the AppKit-drawn controls of before; they remain as the measurements of SwiftUI's own.

- Build: `CARGO_TARGET_DIR="$HOME/Library/Caches/untype-studio-2-target/ui" cargo build -p native-look`
- Gallery (every element, the usage patterns in one file): `cargo run -p native-look --example gallery -- [--light|--dark]`, source `examples/gallery.rs`
- SwiftUI reference with the same layout: `reference/ReferenceGallery.swift` (build with `swiftc -parse-as-library -O`); comparison images in `reference/shots/`

## 1. Usage guide

Start every view file with `use native_look::prelude::*;` (plus `native_look::shell`, `native_look::dialogs`, `native_look::toolbar` where named below).

### App, windows, toolbar, appearance

```rust
fn main() {
    native_look::shell::run(|cx| {                      // gpui_platform::application() + theme::init
        cx.bind_keys([KeyBinding::new("cmd-r", Rescan, None)]);
        cx.on_action(|_: &OpenSettings, cx| { /* open the Settings window */ });
        cx.set_menus(menus(/* state */));
        shell::open_window(WindowConfig::main("untype studio").size(1180., 732.).min_size(1180., 680.), cx, |window, cx| {
            install_toolbar(window, cx, vec![
                ToolbarItem::new("settings", "Settings", OpenSettings).symbol("gearshape").help("Open Settings"),
            ]);
            cx.new(|cx| ContentView::new(window, cx))
        }).detach();                                     // open_window is async in gpui 0.3
    });
}
```

- **`WindowGroup` window:** `WindowConfig::main(title)` gives a resizable window with content under the title bar. `open_window` wraps your view in gpui-component's `Root`, which text input needs.
- **Window background:** the window is transparent and AppKit's window-background material sits under the GPUI content. Your root is `content_root(cx)` and must not paint a background.
- **Plain `NSWindow` (update window):** `WindowConfig::panel("Update", 480., 420.)`.
- **Settings window:** a second `open_window(WindowConfig::main("Settings").size(760., 560.).min_size(760., 560.), …)`. Lay it out as a split view too (pane list in a 215 pt sidebar with an empty `TOOLBAR_HEIGHT` row above it for the traffic lights, `sidebar_edge`, then `toolbar_title(pane name)` over a scrolling `Form`); `SettingsDemo` in the gallery is the pattern. `toolbar_title` at the window's leading edge would sit under the traffic lights.
- **Toolbar:** `install_toolbar` attaches a real unified `NSToolbar`. Pressing an item dispatches its action on the window. `.icon_only()` gives the icon-only label style.
- **Title and sidebar toggle:** GPUI draws these, because a split view places them in the content columns. Leave `TOOLBAR_HEIGHT` (52) at the top of each column; put `toolbar_title("untype studio", window, cx)` in the detail column and `sidebar_toggle("id", cx, |_, window, cx| …)` at the sidebar's top trailing corner (right padding 7.5).
- **`NavigationSplitView`:** a flex row of a sidebar `div().w(width).bg(NativeTheme::global(cx).sidebar_background)`, then `sidebar_edge(cx)`, then the detail column. Dragging the split to resize is not provided.
- **Appearance:** `NativeTheme::set_appearance(Appearance::System | Light | Dark, cx)` sets `NSApp.appearance`. A watcher (400 ms poll plus the system-colours notification) re-reads AppKit colours on appearance or accent change and repaints. Read colours with `NativeTheme::global(cx).label`, `.accent`, `.red` and so on.

### Main menu and shortcuts

```rust
actions!(studio, [ChooseLibrary, Rescan, MoveToTrash, AppearanceSystem, PlayPause]);
cx.set_menus(vec![
    Menu::new("untype studio").items([MenuItem::action("Check for Updates…", CheckForUpdates), MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services), MenuItem::action("Quit untype studio", Quit)]),
    Menu::new("File").items([MenuItem::action("Choose Library Folder…", ChooseLibrary), MenuItem::action("Rescan Library", Rescan),
        MenuItem::separator(), MenuItem::action("Move to Trash", MoveToTrash).disabled(!has_selection)]),
    Menu::new("View").items([MenuItem::submenu(Menu::new("Appearance").items([
        MenuItem::action("System", AppearanceSystem).checked(appearance == Appearance::System), /* Light, Dark */ ]))]),
    Menu::new("Playback").items([MenuItem::action("Play / Pause", PlayPause)]),
]);
cx.bind_keys([KeyBinding::new("cmd-shift-o", ChooseLibrary, None), KeyBinding::new("cmd-r", Rescan, None),
              KeyBinding::new("cmd-backspace", MoveToTrash, None), KeyBinding::new("alt-space", PlayPause, None),
              KeyBinding::new("alt-left", Back5, None), KeyBinding::new("alt-right", Forward5, None)]);
```

- The first menu is the app menu. Key equivalents shown in the menu come from `bind_keys`.
- Checkmarks and disabled items are static: call `cx.set_menus` again whenever that state changes (the gallery does this for Appearance).
- Handle actions with `cx.on_action` (app-wide) or `.on_action(cx.listener(..))` on a focused view.

### Text

| SwiftUI | Rust |
|---|---|
| `Text("x")` | `text("x")`, or a plain `&str` child |
| `.font(.caption)`, `.callout`, `.headline`, `.title2` … | `.font(Font::CAPTION)`; also `CALLOUT`, `CAPTION2`, `HEADLINE`, `SUBHEADLINE`, `TITLE`, `TITLE2`, `TITLE3`, `LARGE_TITLE`, `BODY` |
| `.bold()`, `.font(.body.bold())` | `.bold()` or `Font::BODY.bold()` |
| `.monospacedDigit()` | `.monospaced_digit()` or `Font::CALLOUT.monospaced_digit()` |
| `.system(size: 11.5, design: .monospaced)` | `Font::system(11.5, FontWeight::NORMAL).monospaced()` |
| `.system(size: 11, weight: .semibold)` | `Font::system(11., FontWeight::SEMIBOLD)` |
| `.foregroundStyle(.secondary)` | `.fg(Fg::Secondary)`; also `Primary`, `Tertiary`, `Accent`, `Red`, `Orange`, `Green`, `Yellow`, `Blue`, `Purple`, `Pink`, `Teal`, `Brown`, `Indigo`, `Mint`, `OnSelection`, `Color(hsla)` |
| `.lineLimit(1)` | `.line_limit(1)` |
| `.truncationMode(.middle)` | `.truncation(Truncation::Middle)` |
| `TruncationTooltip` | `.truncation_tooltip("id")`: tooltip with the full text only while truncated; `.tooltip_otherwise("…")` for the other case |
| `.textSelection(.enabled)` | `.selectable("id")` |
| font or colour on a container | `div().native_font(Font::CAPTION).fg(Fg::Secondary, cx)` (trait `NativeStyled`) |

`Font::line_height()` is the height SwiftUI gives a line (measured: body 16, callout 15, caption 13, title2 21, title3 19). It is the same for every weight and for the monospaced design.

### SF Symbols

```rust
sf_symbol("gobackward.10")                                   // inherits size, weight, colour from the text style
sf_symbol("exclamationmark.triangle.fill").fg(Fg::Orange)
sf_symbol("folder.badge.questionmark").font(Font::system(40., FontWeight::NORMAL)).fg(Fg::Secondary)
```
Any symbol name works; an unknown name renders `questionmark.square.dashed`. `.scale(..)` and `.weight(..)` are available.

### Buttons, toggles, pickers, menu, slider, stepper, progress

```rust
Button::new("stop", "Stop").on_click(cx.listener(|this, _, _, cx| this.stop(cx))).help("Stop playback")
Button::new("join", "Join").style(ButtonStyle::BorderedProminent).disabled(!ready)
Button::new("show", "Show File").control_size(ControlSize::Small)        // Mini, Small (drawn alike), Regular
Button::new("parts", "Join the 3 Parts…").symbol("rectangle.stack.badge.plus")   // Label(title, systemImage:)
Button::icon("rescan", "arrow.clockwise").style(ButtonStyle::Borderless)
Button::new("t", "00:12").style(ButtonStyle::Borderless).font(Font::CALLOUT.monospaced_digit())
Button::new("q", "What was decided?").style(ButtonStyle::Link)           // also ButtonStyle::Plain
Button::new("rename", "Rename").default_action()                         // .keyboardShortcut(.defaultAction) look

Toggle::new("skip", "Skip cuts", self.skip).on_toggle(cx.listener(|this, on: &bool, _, cx| { this.skip = *on; cx.notify(); }))
Toggle::new("auto", "", self.auto).style(ToggleStyle::Switch).control_size(ControlSize::Mini)   // the small switch of a grouped Form
Toggle::new("follow", "Follow", self.follow).symbol("scope").style(ToggleStyle::Button)

Picker::new("speed", ["0.75×", "1×", "1.25×", "2×"], self.speed).width(px(70.))
    .on_change(cx.listener(|this, ix: &usize, _, cx| { this.speed = *ix; cx.notify(); }))
Picker::new("scope", ["Everyone", "Mic", "System"], self.scope).style(PickerStyle::Segmented)
Picker::symbols("pane", ["bubble.left.and.text.bubble.right", "list.bullet.clipboard"], self.pane).segment_help(["Ask", "Minutes"])

MenuButton::new("speakers", "Speakers").symbol("person.2").menu(|_, _| NativeMenu::new()
    .item("Show everyone", |_, _| {}).separator().checked_item("Speaker 1", true, |_, _| {}))

Slider::new("echo", self.strength, 0.0..=1.0).step(0.05).on_change(cx.listener(|this, v: &f64, _, cx| { this.strength = *v; cx.notify(); }))
Stepper::new("offset").on_step(cx.listener(|this, dir: &i32, _, cx| { this.offset += 0.25 * *dir as f64; cx.notify(); }))

ProgressView::linear(Some(0.4))      // wrap in div().w_full().max_w(px(180.)) for .frame(maxWidth:)
ProgressView::linear(None)           // indeterminate bar
ProgressView::spinner().control_size(ControlSize::Small)
ProgressView::circular(0.6).control_size(ControlSize::Small)
// ProgressView("Loading…"): vstack().items_center().gap(px(4.)).child(ProgressView::spinner()).child(text("Loading…").fg(Fg::Secondary))
```

- Borderless, plain and link buttons have no hover state, as in SwiftUI on macOS 27 (checked on the reference); pressed, a borderless button's label turns primary.
- All controls are stateless: you pass the current value and update your own state in the handler.
- A picker's options are indices into your list. A menu picker without `.width(..)` is as wide as its widest option needs, like `NSPopUpButton`, so it does not change width with the selection; its menu opens with the selected item over the button. A segmented picker is hug-width with equal segments, like SwiftUI; centre it yourself where SwiftUI centres it in a wider frame.
- `Button(role: .destructive)` in a view is an ordinary button (SwiftUI on macOS does not colour it). The red look exists only in alerts.
- Handler closures built with `cx.listener` need the argument type written out (`on: &bool`, `ix: &usize`, `v: &f64`, `dir: &i32`).

### Text fields

```rust
// once, in the view's constructor:
let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name").default_value("Weekly sync"));
cx.subscribe_in(&name, window, |this, state, event: &InputEvent, window, cx| match event {
    InputEvent::Change => this.name_changed(state.read(cx).value(), cx),
    InputEvent::PressEnter { .. } => this.submit(window, cx),          // .onSubmit
    _ => {}
}).detach();
// render:
TextField::new(&self.name)                                              // .roundedBorder; fills the given width
TextField::new(&self.key).style(TextFieldStyle::Plain).font(Font::system(11.5, FontWeight::NORMAL).monospaced())
// SecureField: InputState::new(window, cx).masked(true)
// TextField(axis: .vertical).lineLimit(1...4):
let ask = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 4).placeholder("Ask about this recording"));
TextArea::new(&self.ask)
SearchField::new(&self.search)                                          // .searchable(placement: .sidebar): 28 pt capsule
// All three draw 13 pt body text at the regular size (TextField follows .font(..) when given).
// focus:    self.name.update(cx, |s, cx| s.focus(window, cx));
// set text: self.name.update(cx, |s, cx| s.set_value("…", window, cx));
```

### Layout containers

```rust
hstack()  // HStack(spacing: 8), centred      vstack()  // VStack(alignment: .leading, spacing: 8)     spacer()
divider(cx)   vertical_divider(cx)
GroupBox::new().title("Selection").child(…)                             // .title optional
labeled_content("Updates", Button::new("check", "Check Now"))
Form::new()                                                              // .formStyle(.grouped); put it in a scrolling div
    .child(Section::new().header("Appearance").footer("optional")
        .row(FormRow::new("Theme").control(Picker::new(…).style(PickerStyle::Segmented)))
        .row(FormRow::new("Install updates automatically").control(Toggle::new(…).style(ToggleStyle::Switch).control_size(ControlSize::Mini)))
        .row(FormRow::custom(text("A note.").font(Font::CAPTION).fg(Fg::Secondary))))
// ContentUnavailableView: fills its parent and centres itself in it
content_unavailable("waveform", "No recording selected", "Pick a recording on the left.")
ContentUnavailable::search(&query)                                       // ContentUnavailableView.search(text:)
ContentUnavailable::new("Choose your recordings folder").symbol("folder.badge.questionmark")
    .description("untype studio shows the recordings in one folder.")
    .action(Button::new("choose", "Choose Folder…").style(ButtonStyle::BorderedProminent))
// ScrollView: div().id("scroll").overflow_y_scroll()
// decoration fills: div().rounded(px(8.)).bg(theme.orange.opacity(0.12));
//   `.quaternary.opacity(0.35)` = theme.quaternary_label.opacity(theme.quaternary_label.a * 0.35)
// hairline_background(fill, Some(outline), radius): rounded fill with a 0.5 pt stroke (the custom SecureField box), as first child of a relative() div
```

- A `FormRow` whose control does not fit beside the label puts the control on a second line at the trailing edge, as SwiftUI's grouped form does (a segmented picker in a narrow form).
- `ContentUnavailable`: 36 pt symbol in the tertiary colour, title 15 pt bold and description 15 pt (20 pt line pitch) in the secondary colour, 24 pt side padding. SwiftUI leaves the symbol out when the view is too low for it (about 190 pt with a two-line description); this element always shows the symbol you give it, so leave `.symbol(..)` out in a low pane.

### Sidebar list and scroll-to-row

```rust
// state, once: multi-selection by default; .single_selection() for the Settings list
let list = cx.new(|cx| ListState::<String>::new(cx));
// render:
SidebarList::new("library", &self.list, &native_look::theme::ink(window, cx))
    .header("December 2026")
    .row(id.clone(), move |row: RowState, _, cx| recording_row(&rec, row, cx))   // row.selected, row.emphasized
    .on_selection_change(cx.listener(|this, keys: &Vec<String>, _, cx| this.selection_changed(keys, cx)))
    .context_menu(|key: &String, at, window, cx| NativeMenu::new().item("Rename…", |_, _| {}).show_at(at, window, cx))
    .on_delete(cx.listener(|this, _, window, cx| this.ask_to_trash(window, cx)))  // .onDeleteCommand
    .on_activate(|key, window, cx| { /* double click */ })
// read or set: self.list.read(cx).selection(); list.update(cx, |s, cx| s.set_selection([id], cx)); s.scroll_to(&id)
```

- Give the list `flex_1().min_h_0()` in its column.
- Handled: click, ⌘-click, ⇧-click, ↑/↓, ⇧↑/↓, ⌘A, ⌫. A secondary click on an unselected row selects it first. ⇧-click adds the range from the last clicked row to what was selected before, as `NSTableView` does. Adjacent selected rows are drawn as one rounded block.
- In a row with `row.emphasized`, the title turns white by itself; colour secondary text with `Fg::OnSelection` at 0.8 opacity (see `Gallery::row` in the example).
- Transcript rows and other scroll containers: `let handle = ScrollHandle::new(); div().id("t").track_scroll(&handle).overflow_y_scroll().children(rows)`. Then `scroll_to_item(&handle, index, ScrollAnchor::Center)`, `scroll_to_item_animated(&handle, index, ScrollAnchor::Center, Duration::from_millis(250), window, cx)` (ease-in-out), or `handle.scroll_to_bottom()`. Rows must be direct children, and all of them are built on every render: use this for short columns (the Ask conversation) and `lazy_list` below for transcripts.

### Long lists: `ScrollViewReader` + `LazyVStack`

```rust
// state, once (a cheap handle; keep it in the view). The second argument is the height assumed for rows not laid out yet.
let lines = LazyListState::new(transcript.len(), px(44.));
// render: only the rows near the viewport are built; rows may have any height
lazy_list(&self.lines, cx.processor(|this, index: usize, _window, cx| this.line_row(index, cx).into_any_element()))
    .flex_1().min_h_0()                                   // it is a Div: give it a size, as a ScrollView has one
// withAnimation(.easeInOut(duration: 0.25)) { proxy.scrollTo(id, anchor: .center) }
self.lines.scroll_to_item(index, ScrollAnchor::Center, Some(Duration::from_millis(250)), window, cx);
// proxy.scrollTo(id, anchor: .top) without animation
self.lines.scroll_to_item(index, ScrollAnchor::Top, None, window, cx);
// content changes
self.lines.reset(new_count);                  // other recording or filter: back to the top
self.lines.splice(3..4, 2);                   // rows 3..4 replaced by 2 rows, position kept
self.lines.remeasure_items(index..index + 1); // a row's text changed and its height may have
self.lines.first_visible_item();  self.lines.is_item_visible(index);  self.lines.gpui_state()
```

- The row closure is `FnMut(usize, &mut Window, &mut App) -> AnyElement`; `cx.processor` gives it access to the view. Rows should be `w_full()`.
- Call `cx.notify()` on the view when what a row shows changes without its height changing (the playing line); call `remeasure_items` when the height may change.
- A new `scroll_to_item` call cancels a running animation. The anchors are the non-lazy helper's (`Top`, `Center`, `Bottom`); at the ends of the list the row stays as close to the anchor as the list allows.
- A target further away than about one and a half viewports is not scrolled to over the whole distance: the list jumps next to it and animates the last viewport's height.
- The overlay scroller appears while scrolling. Its size and position are estimates (unmeasured rows count with the estimated height) and get exact as rows are shown.
- The wheel does not move a scroll view around the list.
- Shown in the gallery with 5,000 rows of one to five lines (column 4).

### Overlays, dialogs, panels

```rust
any_element_with_id.help("Rescan the library")                         // .help(): the library's hint, after 450 ms
row.context_menu(move |_window, _cx| NativeMenu::new()                  // .contextMenu, real NSMenu; right click and ctrl-click
    .item("Copy Text", move |_, _| native_look::dialogs::copy_to_pasteboard(&line))
    .item_disabled("Unavailable").checked_item("Muted", muted, |_, _| {}).symbol_item("Trash", "trash", |_, _| {})
    .separator().submenu("Speaker", NativeMenu::new().item("Speaker 1", |_, _| {})).action("Rescan", Box::new(Rescan)))

// .alert / .confirmationDialog / NSAlert: a real NSAlert sheet
Alert::new("Move “Standup” to the Trash?").message("You can put it back from the Trash.")
    .button("Move to Trash", ButtonRole::Destructive).button("Cancel", ButtonRole::Cancel)
    .show(window, cx, |index, window, cx| if index == 0 { /* … */ });
let choice = Alert::new("Work is in progress").button("Keep Running", ButtonRole::Normal).button("Quit Anyway", ButtonRole::Destructive).run_modal();

OpenPanel::folders().prompt("Use as library").message("Choose the folder that holds your recordings.")
    .directory(current).can_create_directories(true)
    .show(window, cx, |paths, window, cx| { /* empty when cancelled */ });
native_look::dialogs::show_in_finder(&path);  native_look::dialogs::open_path(&path);

// .sheet: last child of the root while open
.when(self.renaming, |this| this.child(sheet(cx.listener(|this, _: &(), _, cx| { this.renaming = false; cx.notify(); }))
    .child(vstack().p(px(20.)).gap(px(12.)).w(px(400.)).child(text("Rename Recording").font(Font::HEADLINE))
        .child(TextField::new(&self.rename_field))
        .child(hstack().w_full().child(spacer()).child(Button::new("c", "Cancel").on_click(…)).child(Button::new("r", "Rename").default_action().on_click(…))))))

// .popover(arrowEdge: .bottom): anchor is the control's bounds in window coordinates
.when_some(self.popover_anchor, |this, anchor| this.child(popover(anchor, cx.listener(|this, _: &(), _, cx| { this.popover_anchor = None; cx.notify(); }))
    .above().child(div().w(px(340.)).p(px(16.)).child(content))))
```

- Escape cancels the sheet. Return is wired through the field's `PressEnter`.
- The popover is centred under (or above) the anchor, kept 8 pt inside the window, and closes on a click outside or Escape. Its arrow points at the anchor.

### Focus and Space / arrow keys

Never bind bare `space`, `left` or `right` as `KeyBinding`s: bindings are matched before text input and would steal the keys from a focused field. Use this pattern instead (demonstrated in the gallery):

```rust
content_root(cx).track_focus(&self.focus_handle)
    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
        if text_input_focused(window) || event.keystroke.modifiers.modified() { return; }
        match event.keystroke.key.as_str() { "space" => this.toggle_play(cx), "left" => this.skip(-5., cx), "right" => this.skip(5., cx), _ => return }
        cx.stop_propagation();
    }))
```

## 2. GPUI 0.3 / gpui-component 1.1 facts that differ from older versions

- **App start:** the app is created by a separate crate, `gpui_platform::application().run(|cx: &mut App| …)`, which needs feature `font-kit`.
- **Signatures:** `Render::render(&mut self, window: &mut Window, cx: &mut Context<Self>)`; `RenderOnce::render(self, window, cx: &mut App)`. There is no `WindowContext` or `ViewContext`.
- **`cx.open_window` is async:** it returns `Task<Result<WindowHandle<V>>>`. `AsyncApp::update(|cx| …)` returns the value directly, not a `Result`.
- **Edition 2024 borrow trap:** a function returning `impl IntoElement` that takes `cx: &App` keeps `cx` borrowed. Return a concrete type (`Div`, `Stateful<Div>`) or `impl IntoElement + use<>`.
- **`Root` fills the window with `theme.tokens.background`**, not `colors.background`, and sets the rem size to `theme.font_size`. native-look sets that token transparent and the font size to 13.
- **Window view hierarchy:** the window's contentView is an AccessKit wrapper; GPUI's Metal view (the raw-window-handle `NSView`) is its child. `WindowBackgroundAppearance::Transparent` makes the layer genuinely see-through, so AppKit views placed below it show.
- **Per-element state without an entity field:** `window.use_keyed_state(ElementId, cx, |window, cx| init) -> Entity<S>`; `ElementId::NamedChild(Arc<ElementId>, name)` composes keys.
- **Positioning:** `anchored().anchor(Anchor::TopCenter)`; the type is `Anchor`, not `Corner`.
- **Tooltips:** `.tooltip(|window, cx| AnyView)` and `.tooltip_show_delay(Duration)`.
- **Text:** `truncate`, `text_ellipsis_middle`, `text_ellipsis_start`, `line_clamp(n)`, `font_features(..)`. There is no letter-spacing.
- **Key predicates:** `!Input` in a binding's context is evaluated only up to the node where the binding matches, so it cannot protect a focused child field. Text fields carry key context `"Input"`; `window.context_stack()` returns the focused path.
- **Menus:** `MenuItem::action(..).checked(bool).disabled(bool)`, `MenuItem::submenu`, `MenuItem::os_submenu("Services", SystemMenuType::Services)`. They are static until `cx.set_menus` is called again.
- **`window.prompt`** is an NSAlert but has no destructive role; **`cx.prompt_for_paths`** has no message, start folder or create-folder option. Use `Alert` and `OpenPanel` instead.
- **Text input API:** `InputState::new(window, cx).placeholder(..).masked(..).default_value(..)`; `TextareaState::new(window, cx).auto_grow(min, max)`; `value()`, `set_value(v, window, cx)`, `focus(window, cx)`; events `InputEvent::{Change, PressEnter { secondary, shift }, Focus, Blur}`; elements `Input::new(&state).appearance(false).bordered(false)` and `Textarea::new(&state)`.
- **gpui-component 1.1 is split** into `gpui-base`, `gpui-component` and `gpui-kit`. `gpui_component::init(cx)` is required; `theme::init` calls it.
- **`gpui::list` forgets every row height when its width changes, and on its first layout**, the `with_uniform_item_height` estimates included; unmeasured rows then count as 0 pt high, so `scroll_by` across them and the scroller are wrong. `lazy_list` watches the width and puts the estimates back on the next frame. `ListState::splice` also creates rows without an estimate.
- **`ListState::bounds_for_item`** answers only for rows that are laid out and not above the top row; `scroll_to(ListOffset { item_ix, offset_in_item })` is the only position that needs no heights.
- **`window.on_next_frame(|window, cx| …)`** runs before the next frame is drawn, after the previous frame's layout: use it for frame-synchronous animation and for reading layout results.
- **Scrollbars:** `gpui_component::scroll::Scrollbar::vertical(&handle)` works with `ScrollHandle`, `UniformListScrollHandle` and `gpui::ListState`, as the last child of a `relative()` container. With a `ListState`, `.viewport_from_layout()` painted nothing. The thumb colour comes from `theme.tokens.scrollbar_thumb` (not `theme.colors.scrollbar_thumb`); native-look sets it to the secondary label colour.
- **Input text size:** `Input`/`Textarea` draw text at 0.875 of `Size::Size(px)` (and `text_sm` for the named sizes); native-look passes `Size::Size(13 / 0.875)` to get 13 pt.
- **`on_scroll_wheel` is deprecated**, renamed `on_scroll`.
- **Building while another workspace crate's manifest is broken:** cargo refuses the whole workspace. A scratch workspace (a copy of the root `Cargo.toml` with `members = ["crates/native-look"]`, the same `Cargo.lock`, and a symlink to the crate) builds this crate alone with the same target directory.

## 3. Per control, until 2026-12-29: how it was drawn and how close it was

Compared: the Rust gallery against `reference/ReferenceGallery.swift` (same layout, four columns), at 2x, light and dark, by pixel sampling and row-position measurement. SwiftUI's own layout sizes were also measured through `NSHostingView.fittingSize`.

| Piece | How | Match and remaining differences |
|---|---|---|
| Text | GPUI/CoreText with `.SystemUIFont` and the system monospaced family | Glyphs looked identical in a zoomed side-by-side crop. Row positions within 0.5–1 pt over 13 stacked styles. Tail and middle truncation cut at slightly different characters. No tracking. |
| SF Symbols | Real `NSImage` symbol, tinted, rasterised by AppKit at window scale, cached | Same shapes; laid out by alignment rect like SwiftUI. Widths can differ by 1 pt on some symbols (folder is 18 against 19). |
| Bordered / prominent / default buttons, all sizes, disabled, pressed | AppKit `NSButton` drawn off-screen into a cached bitmap | Same bezel and sizes (24 regular, 28 large capsule). Disabled prominent: text is paler than SwiftUI's. |
| Buttons with symbol + title, icon-only bordered | AppKit bezel, label laid out by GPUI to SwiftUI's rule | Height 26 or 22 as SwiftUI; width within about 2 pt. Mini and small sizes use the plain `NSButton` layout (not compared). |
| Borderless / plain / link buttons | Custom (text and symbol) | Colours and sizes match at rest. SwiftUI shows no hover state for borderless buttons on macOS 27 (checked on the reference by moving the pointer over them), so there is none here; pressed, the label turns primary in both. |
| Checkbox, switch, toggle-button | AppKit bitmaps | Match, including the inactive-window grey. The grouped-form switch is the Mini size, laid out at its drawn 36 x 15 like SwiftUI's (AppKit reports 54 x 24 for every size); the Small switch was not compared. The switch does not animate. |
| Pop-up picker, Menu button | AppKit bitmap plus a real `NSMenu` | Button identical, and as wide as its widest option needs, like `NSPopUpButton`. The menu is native and opens where AppKit's does: selected item over the button, its highlight 7.5 pt left of the bezel and level with it (measured on both, within 0.5 pt). |
| Segmented picker | AppKit bitmap, GPUI hit-testing per segment | Matches (text and symbols). No sliding animation of the selection. |
| Slider, Stepper | AppKit bitmap, GPUI drag and click | Matches, tick marks included. No pressed look on the stepper halves. |
| Determinate bar, circular progress | AppKit bitmap | Matches. |
| Indeterminate bar, spinner | Custom animated | Spinner: 8 spokes, same size. The bar's sweep is an approximation of AppKit's animation. |
| Text field (rounded), SecureField, vertical field | AppKit bezel bitmap, gpui-component editing, custom focus ring | Bezel and 24 pt height match. Focus ring is 3 pt in the focus colour but flatter than AppKit's glow. Secure dots are smaller. Text is 13 pt in all of them. The multi-line field leaves about 10 pt more room at the trailing edge, so a line can wrap one word earlier than SwiftUI's. |
| Search field (sidebar) | Custom glass capsule, 28 pt | Fill, rim and metrics measured from the reference. |
| Divider, GroupBox, LabeledContent, Form / Section | Custom | Fill colours and radius 10 measured. A form row that does not fit (label plus a wide segmented control) puts the control on a second line, as SwiftUI does; inside that row positions differ by up to 2 pt. In a SwiftUI `Form` a menu `Picker` is drawn without bezel and a `TextField` right-aligned without bezel; here they are the ordinary bordered controls. |
| Sidebar list | Custom | Row pitch, header, insets and unfocused selection colour measured. Focused selection is the accent colour (a little darker in light mode), measured on the reference in both modes; `selectedContentBackgroundColor` is not what macOS 27 draws. Adjacent selected rows merge into one rounded block as in SwiftUI. Click, ⌘-click, ⇧-click, arrows, ⇧-arrow and ⌘A gave the same selections as the reference. |
| Tooltip | Custom | 11 pt, appears after AppKit's delay (1.5 s assumed when the user default is unset). Checked by eye only. |
| Context menu, pop-up menus | Real `NSMenu` | Native. |
| Alert / confirmation dialog | Real `NSAlert` sheet | Native; destructive button is red. |
| Open panel | Real `NSOpenPanel`, app-modal | Native. Opened and cancelled once; nothing else was exercised. |
| Popover, sheet | Custom | Rounded card; the popover has no arrow, neither animates. Both were opened and closed by clicking; not compared with SwiftUI's. |
| `ContentUnavailable` | Custom | Symbol size, text sizes, colours and positions within 0.5 pt of `ContentUnavailableView` in three variants (plain, search, with action button), light and dark. SwiftUI avoids a last line of one word ("…or try a / new search."); GPUI breaks greedily, so that description wraps differently. The symbol is not dropped automatically in a low view. |
| `lazy_list` | `gpui::list` with gpui-component's overlay scroller | No SwiftUI counterpart was built. Checked with 5,000 rows: jump and animated scroll to row 2500 (centred), stepping to the next and previous row, last row at the bottom, back to the top, wheel scrolling. |
| Toolbar, window chrome | Real `NSToolbar`; title and sidebar toggle custom | Settings item is the system glass capsule; traffic lights and corner radius as in the SwiftUI window. Title colour measured. |
| Window and sidebar background | AppKit window-background material under transparent GPUI; sidebar is a measured tint | Detail background sampled identical in both modes, wallpaper tint included. The sidebar tint was measured on this machine's wallpaper; it is not a live material. |

Bitmaps are cached per control state, appearance, key-window state and scale, and dropped when colours change. Run-time appearance switching through the gallery's View > Appearance menu re-renders everything, bitmaps included.

## 6. Open problems

- No letter-spacing in GPUI: the `.tracking(0.66)` label renders untracked.
- No draggable split between sidebar and detail, and no collapse animation; the screens must implement width state themselves.
- Menu checkmarks and enabled state need a `cx.set_menus` call on every change; there is no validation callback.
- Custom overlays (sheet, popover) and the switch and segmented controls do not animate.
- The sidebar tint and the glass rims were measured with this machine's wallpaper and accent; other wallpapers shift SwiftUI's sidebar slightly while ours stays put.
- Tooltip delay when the user has not set `NSInitialToolTipDelay` is assumed to be 1.5 s; not measured.
- `OpenPanel` runs app-modally (as the Swift app's `runModal` does), not as a sheet.
- `Alert::show` picks up the answer with a 30 ms poll.
- Text wrapping is greedy: SwiftUI's rule against a one-word last line is not reproduced (visible in `ContentUnavailable::search`), and truncation cuts at slightly different characters.
- `ContentUnavailable` does not leave its symbol out by itself in a low view.
- `lazy_list`: an animated scroll to a far row jumps and animates only the last viewport's height, where SwiftUI animates the whole way; the scroller is an estimate until rows are measured; rows added by `splice` and rows after a width change are measured again as they come on screen.
- A menu picker in a `Form` is `PickerStyle::Row`; a text field there keeps its frame, where SwiftUI draws none.
- The multi-line field wraps about 10 pt before the trailing edge SwiftUI uses; secure-field dots are smaller; a disabled prominent button's text is paler.
- The Small switch's layout size was not compared (Regular and Mini were).
- The sidebar list, plain scroll columns and the detail scroll view show no scroller; only `lazy_list` has one.
