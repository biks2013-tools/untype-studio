//! Port of `Tests/UntypeStudioTests/RecordingFileOpsTests.swift` (the
//! `writeSilence` test is in `channel_copy_tests`, as in Swift).
//!
//! Renaming recordings and moving them to the Trash from the library
//! (2026-10-27).

use std::path::Path;

use jiff::Timestamp;
use ntakker_core::foundation::{AnyError, date as nfdate};

use super::{file_names, names, plus};
use crate::foundation_ext as fx;
use crate::library::recording::Recording;
use crate::library::recording_file_ops::{RecordingFileOps, RecordingFileOpsError, RenameTarget};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;

/// Well after the files were written, so they don't look in use.
fn later() -> Timestamp {
    plus(nfdate::now(), 3_600.0)
}

fn rec(root: &Path, stem: &str) -> Recording {
    RecordingLibraryScanner::scan(root).into_iter().find(|r| r.stem == stem).expect("the recording")
}

fn refused<T: std::fmt::Debug>(result: Result<T, AnyError>) -> RecordingFileOpsError {
    *result.expect_err("refused").downcast::<RecordingFileOpsError>().expect("a RecordingFileOpsError")
}

/// a recording's files: everything named after its stem, not a longer stem's
#[test]
fn files_of_recording() {
    let root = StudioFixtures::temp_dir("ops-files");
    for n in [
        "eee.mic.m4a",
        "eee.system.m4a",
        "eee.transcript.jsonl",
        "eee.transcript.jsonl.orig",
        "eee.m4a.questions.jsonl",
        "eee.studio.json",
        "eee.minutes.md",
        "eee4.mic.m4a",
        "eee4.transcript.jsonl",
        "x.m4a",
        "x.part01.m4a",
        "x.part01.transcript.jsonl",
    ] {
        StudioFixtures::touch(&root.join(n), "");
    }
    assert_eq!(
        file_names(&RecordingFileOps::files(&rec(&root, "eee"))),
        [
            "eee.m4a.questions.jsonl",
            "eee.mic.m4a",
            "eee.minutes.md",
            "eee.studio.json",
            "eee.system.m4a",
            "eee.transcript.jsonl",
            "eee.transcript.jsonl.orig",
        ]
    );
    assert_eq!(file_names(&RecordingFileOps::files(&rec(&root, "x"))), ["x.m4a"]);
}

/// a recording with its own folder: rename renames the folder
#[test]
fn rename_folder() {
    let root = StudioFixtures::temp_dir("ops-folder");
    let s = root.join("meeting-2026-10-16");
    for n in ["rec.mic.m4a", "rec.system.m4a", "rec.transcript.jsonl", "transcript.md"] {
        StudioFixtures::touch(&s.join(n), "");
    }
    let r = rec(&root, "rec");
    assert_eq!(RecordingFileOps::current_name(&r, &root), "meeting-2026-10-16");
    let (folder, stem) = RecordingFileOps::rename(&r, "  Budget review ", &root, later()).unwrap();
    assert!(fx::last_path_component(&folder) == "Budget review" && stem == "rec");
    assert_eq!(names(&root), ["Budget review"]);
    assert_eq!(names(&folder), ["rec.mic.m4a", "rec.system.m4a", "rec.transcript.jsonl", "transcript.md"]);
    assert_eq!(
        RecordingLibraryScanner::scan(&root).iter().map(Recording::display_name).collect::<Vec<_>>(),
        ["Budget review"]
    );
}

/// loose recordings in the library folder: rename renames their files
#[test]
fn rename_files() {
    let root = StudioFixtures::temp_dir("ops-loose");
    for n in [
        "eee.mic.m4a",
        "eee.system.m4a",
        "eee.transcript.jsonl",
        "eee.m4a.questions.jsonl",
        "eee2.mic.m4a",
        "eee2.transcript.jsonl",
    ] {
        StudioFixtures::touch(&root.join(n), "");
    }
    let r = rec(&root, "eee");
    assert_eq!(RecordingFileOps::rename_target(&r, &root), RenameTarget::Files);
    let (_, stem) = RecordingFileOps::rename(&r, "standup", &root, later()).unwrap();
    assert_eq!(stem, "standup");
    assert_eq!(
        names(&root),
        [
            "eee2.mic.m4a",
            "eee2.transcript.jsonl",
            "standup.m4a.questions.jsonl",
            "standup.mic.m4a",
            "standup.system.m4a",
            "standup.transcript.jsonl"
        ]
    );
    let renamed = rec(&root, "standup");
    assert!(renamed.tracks.len() == 2 && renamed.transcripts.len() == 1);
}

/// the only recording in the library folder never renames the library folder
#[test]
fn never_renames_the_root() {
    let root = StudioFixtures::temp_dir("ops-root");
    StudioFixtures::touch(&root.join("solo.m4a"), "");
    let r = rec(&root, "solo");
    assert_eq!(RecordingFileOps::rename_target(&r, &root), RenameTarget::Files);
    RecordingFileOps::rename(&r, "solo2", &root, later()).unwrap();
    assert_eq!(names(&root), ["solo2.m4a"]);
}

/// bad names, clashes and a recording still being written are refused, and nothing moves
#[test]
fn refusals() {
    let root = StudioFixtures::temp_dir("ops-refuse");
    for n in ["a.m4a", "a.transcript.jsonl", "b.transcript.jsonl", "b.m4a"] {
        StudioFixtures::touch(&root.join(n), "");
    }
    StudioFixtures::touch(&root.join("taken/x.m4a"), "");
    StudioFixtures::touch(&root.join("mine/y.m4a"), "");
    let a = rec(&root, "a");
    let before = names(&root);
    let later = later();
    assert_eq!(refused(RecordingFileOps::rename(&a, "  ", &root, later)), RecordingFileOpsError::EmptyName);
    assert_eq!(
        refused(RecordingFileOps::rename(&a, "x/y", &root, later)),
        RecordingFileOpsError::InvalidName("x/y".into())
    );
    assert_eq!(
        refused(RecordingFileOps::rename(&a, ".hidden", &root, later)),
        RecordingFileOpsError::InvalidName(".hidden".into())
    );
    assert_eq!(
        refused(RecordingFileOps::rename(&a, "b", &root, later)),
        RecordingFileOpsError::AlreadyExists("b.m4a".into())
    );
    assert_eq!(
        refused(RecordingFileOps::rename(&rec(&root, "y"), "taken", &root, later)),
        RecordingFileOpsError::AlreadyExists("taken".into())
    );
    // Swift's default `now: Date()`.
    assert_eq!(
        refused(RecordingFileOps::rename(&a, "c", &root, nfdate::now())),
        RecordingFileOpsError::StillRecording("a".into())
    );
    assert_eq!(
        refused(RecordingFileOps::move_to_trash(&a, &root, nfdate::now())),
        RecordingFileOpsError::StillRecording("a".into())
    );
    assert_eq!(names(&root), before);
}

/// Move to Trash: the session folder when nothing else is in it, otherwise only the recording's files
#[test]
fn trash_items() {
    let root = StudioFixtures::temp_dir("ops-trash");
    let s = root.join("session");
    for n in ["rec.m4a", "rec.transcript.jsonl", "qa.md"] {
        StudioFixtures::touch(&s.join(n), "");
    }
    let p = root.join("parts");
    for n in ["rec.part01.m4a", "rec.part01.transcript.jsonl", "rec.part02.m4a", "transcript.md"] {
        StudioFixtures::touch(&p.join(n), "");
    }
    for n in ["eee.m4a", "eee.transcript.jsonl", "eee2.m4a"] {
        StudioFixtures::touch(&root.join(n), "");
    }

    let resolved = |u: &Path| apple_av::files::resolving_symlinks_in_path(u);
    assert_eq!(
        RecordingFileOps::trash_items(&rec(&root, "rec"), &root).iter().map(|u| resolved(u)).collect::<Vec<_>>(),
        [resolved(&s)]
    );
    assert_eq!(
        file_names(&RecordingFileOps::trash_items(&rec(&root, "rec.part01"), &root)),
        ["rec.part01.m4a", "rec.part01.transcript.jsonl"]
    );
    assert_eq!(
        file_names(&RecordingFileOps::trash_items(&rec(&root, "eee"), &root)),
        ["eee.m4a", "eee.transcript.jsonl"],
        "never the library folder itself"
    );
}

/// Move to Trash moves the files out of the library
#[test]
fn move_to_trash() {
    let root = StudioFixtures::temp_dir("ops-trash-real");
    for n in ["gone.m4a", "gone.transcript.jsonl", "kept.m4a"] {
        StudioFixtures::touch(&root.join(n), "");
    }
    let trashed = RecordingFileOps::move_to_trash(&rec(&root, "gone"), &root, later()).unwrap();
    assert_eq!(names(&root), ["kept.m4a"]);
    assert_eq!(trashed.len(), 2);
    for url in trashed {
        let _ = apple_av::files::remove_item(&url);
    }
}
