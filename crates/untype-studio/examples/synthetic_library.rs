//! Builds the synthetic library both apps are compared on, inside a
//! temporary HOME:
//!
//!   cargo run -p untype-studio --example synthetic_library -- <home>
//!
//! Writes `<home>/Recordings` (meetings and videos over several months, a
//! `.partNN` session, split and mixed recordings, a folder shared by two
//! recordings, transcripts with searchable text, Greek included, minutes
//! and a linked meeting) and `<home>/.tool-agents/untype-studio/.env` with
//! `UNTYPE_STUDIO_RECORDINGS_DIR` and a scripted `UNTYPE_STUDIO_CALENDAR_COMMAND`
//! (`<home>/calendar.sh`). Refuses the account's real home. Run the apps
//! with `CFFIXED_USER_HOME=<home>`.
//!
//! The dates are fixed (local time), so both apps list the same months.

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let Some(home) = std::env::args().nth(1) else {
        eprintln!("usage: synthetic_library <home>");
        std::process::exit(64);
    };
    let library = common::build(std::path::Path::new(&home));
    println!("{}", library.display());
}
