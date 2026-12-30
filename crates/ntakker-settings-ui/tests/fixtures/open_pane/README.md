# What merely opening a Settings pane writes

Recorded from the ORIGINAL SwiftUI panes (`Sources/NtakkerSettingsUI`), built
as `reference/Sources/settingsref` and run by `reference/open-panes.sh`:
for every seed and every pane, a fresh temporary home (`CFFIXED_USER_HOME`)
gets `seeds/<seed>.env` as `.tool-agents/untype-studio/.env` (seed `missing`: no
folder at all), the Settings window is opened on that pane, left alone for
4 seconds (longer than the rows' 600 ms debounce) and closed; the settings
file is then copied to `<seed>/<pane>.env`.

`tests/open_pane.rs` does the same with the Rust pane models and expects the
same bytes. All values in the seeds are made up.
