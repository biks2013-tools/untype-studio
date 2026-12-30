//! The Settings window on a TEMPORARY settings folder, to compare with the
//! SwiftUI reference (`reference/Sources/settingsref`):
//!
//!   cargo run -p ntakker-settings-ui --example settings -- [--light|--dark] [--pane <id>] [--home <folder>] [--seed <file>]
//!
//! The settings file is `<home>/.tool-agents/untype-studio/.env`; without `--home`
//! a fresh temporary folder is made. `--seed` copies a file there first.
//! The user's real `~/.tool-agents` is never used: the program refuses a
//! home that is the account's. The selected pane is kept in a throwaway
//! UserDefaults suite. Prints `window=<number>` for `screencapture -l`.

use std::path::PathBuf;

use gpui::{AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*};
use native_look::prelude::*;
use native_look::shell;
use ntakker_core::foundation;
use ntakker_settings_ui::{SettingsFile, SettingsPane, SettingsWindow, SharedSettingsStore, SharedSettingsView, UserDefaults};

/// Stands in for the studio's own General pane, as in the reference.
struct GeneralStandIn;

impl Render for GeneralStandIn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("general").size_full().overflow_y_scroll().child(
            Form::new().child(Section::new().header("Appearance").row(FormRow::custom("The studio's General pane."))),
        )
    }
}

fn argument(name: &str) -> Option<String> {
    let arguments: Vec<String> = std::env::args().collect();
    let index = arguments.iter().position(|a| a == name)?;
    arguments.get(index + 1).cloned()
}

fn main() {
    let home = match argument("--home") {
        Some(home) => PathBuf::from(home),
        None => std::env::temp_dir().join(format!("ntakker-settings-ui-example-{}", std::process::id())),
    };
    std::fs::create_dir_all(&home).expect("the temporary home");
    let home = home.canonicalize().expect("the temporary home");
    let real_home = foundation::home_directory_for_current_user();
    let real_home = real_home.canonicalize().unwrap_or(real_home);
    if home == real_home || real_home.starts_with(&home) {
        eprintln!("settings example: refusing to use the account's home ({})", home.display());
        std::process::exit(2);
    }
    let file = SettingsFile::in_home(&home);
    if let Some(seed) = argument("--seed") {
        std::fs::create_dir_all(file.folder()).expect("the settings folder");
        std::fs::copy(&seed, file.path()).expect("the seed file");
    }
    let dark = std::env::args().any(|a| a == "--dark");
    let light = std::env::args().any(|a| a == "--light");
    let pane = argument("--pane");

    shell::run(move |cx| {
        if dark {
            NativeTheme::set_appearance(Appearance::Dark, cx);
        } else if light {
            NativeTheme::set_appearance(Appearance::Light, cx);
        }
        SharedSettingsStore::install(file, cx);
        // In memory: a named suite always leaves a file in `~/Library/Preferences`.
        let defaults = UserDefaults::in_memory();
        let mut options = SettingsWindow::new("settingsref Settings", "settingsref.selectedPane")
            .defaults(defaults)
            .leading(vec![SettingsPane::new("general", "General", "gearshape", |_, cx| cx.new(|_| GeneralStandIn))]);
        if let Some(pane) = pane {
            options = options.pane(pane);
        }
        SharedSettingsView::open(options, cx);
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
            cx.update(|cx| {
                if let Some(window) = cx.windows().first() {
                    let _ = window.update(cx, |_, window, _| {
                        if let Some(ns_window) = native_look::appkit::ns_window(window) {
                            let number: isize = unsafe { objc2::msg_send![&*ns_window, windowNumber] };
                            println!("window={number}");
                        }
                    });
                }
            });
        })
        .detach();
    });
}
