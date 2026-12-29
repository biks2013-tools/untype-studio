//! The `untype-studio` executable: the app, or one of its commands.
//! Everything is in the library (`untype_studio`), entered through
//! `StudioMain::main` (Swift: `@main enum StudioMain`).

fn main() {
    untype_studio::studio_command_line::StudioMain::main();
}
