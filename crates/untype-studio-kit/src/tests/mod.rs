//! The crate's tests: the Swift suites of `Tests/UntypeStudioTests` that
//! belong to part 1, one module per Swift file, and the comparisons with
//! the Swift reference (`differential`).

use std::path::Path;

use jiff::Timestamp;
use ntakker_core::foundation::date as nfdate;

mod ask_search_retranscribe_tests;
mod calendar_match_tests;
mod channel_copy_tests;
mod channel_silence_tests;
mod cohere_retranscription_tests;
mod cut_in_place_tests;
mod differential;
mod echo_clean_copy_tests;
mod echo_processor_tests;
mod minutes_jobs_tests;
mod minutes_scope_tests;
mod recording_file_ops_tests;
mod recording_join_tests;
mod recording_library_scanner_tests;
mod recording_naming_tests;
mod studio_ask_retranscriber_tests;
mod studio_updater_tests;
mod transcript_and_cut_tests;
mod trash_tests;

/// `Date(timeIntervalSince1970: 1_800_000_000)`.
fn t0() -> Timestamp {
    nfdate::from_time_interval_since_1970(1_800_000_000.0)
}

/// `date.addingTimeInterval(seconds)`.
fn plus(date: Timestamp, seconds: f64) -> Timestamp {
    nfdate::adding_time_interval(date, seconds)
}

/// The names in `folder`, sorted (`contentsOfDirectory(atPath:).sorted()`).
fn names(folder: &Path) -> Vec<String> {
    let mut names = apple_av::files::contents_of_directory_names(folder).unwrap_or_default();
    names.sort_by(|a, b| crate::foundation_ext::string_compare(a, b));
    names
}

fn file_names(urls: &[std::path::PathBuf]) -> Vec<String> {
    urls.iter().map(|u| crate::foundation_ext::last_path_component(u)).collect()
}
