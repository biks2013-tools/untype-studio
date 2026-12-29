//! The file helpers: creation dates, the Trash, atomic replacement, the
//! item-replacement folder.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use apple_av::error::{NS_COCOA_ERROR_DOMAIN, NS_FILE_NO_SUCH_FILE_ERROR};
use apple_av::files::{self, FileDate};

/// The clock goes in steps of a microsecond, so two tests that start
/// together may read the same time: the number tells them apart.
fn unique(prefix: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("{prefix}-{}-{nanos}-{number}", std::process::id())
}

#[test]
fn creation_date_set_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dated.m4a");
    std::fs::write(&path, "x").unwrap();
    let first = files::creation_date(&path).expect("a new file has a creation date");
    assert!(first.unix_seconds() > 1.7e9);

    // 2023-03-08 10:13:20.25 UTC: a value a Double holds exactly.
    let date = FileDate::from_reference_date(700_000_000.25);
    files::set_creation_date(&path, date).unwrap();
    assert_eq!(files::creation_date(&path), Some(date));
    assert_eq!(date.unix_seconds(), 1_678_307_200.25);
    assert_eq!(FileDate::from_unix_seconds(1_678_307_200.25), date);
    assert_eq!(FileDate::from_unix_seconds_nanos(1_678_307_200, 250_000_000), date);

    // The modification date is not touched by setting the creation date
    // to an earlier time, and is read as `ensureNotRecording` reads it.
    let modified = files::modification_date(&path).unwrap();
    assert!(modified.unix_seconds() > 1.7e9);

    // Copying a date from one file to another, as writeSilence does.
    let other = dir.path().join("other.m4a");
    std::fs::write(&other, "y").unwrap();
    files::set_creation_date(&other, files::creation_date(&path).unwrap()).unwrap();
    assert_eq!(files::creation_date(&other), files::creation_date(&path));

    assert_eq!(files::creation_date(dir.path().join("nope")), None);
    assert_eq!(files::modification_date(dir.path().join("nope")), None);
    let error = files::set_creation_date(dir.path().join("nope"), date).unwrap_err();
    assert!(error.is(NS_COCOA_ERROR_DOMAIN, NS_FILE_NO_SUCH_FILE_ERROR), "{error:?}");
}

/// A folder on the user's volume (the Trash of a temporary volume is not
/// the user's Trash).
fn home_scratch() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(unique("apple-av-files"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn trash_item_moves_to_the_trash_and_says_where() {
    let dir = home_scratch();
    let name = format!("{}.tmp", unique("apple-av-test"));
    let path = dir.join(&name);
    std::fs::write(&path, "apple-av test file, safe to delete").unwrap();

    let trash = files::trash_directory(&path, false).expect("trash folder");
    let resulting = files::trash_item(&path).expect("trashItem").expect("resultingItemURL");
    assert!(!path.exists(), "the item is gone from where it was");
    assert!(files::file_exists(&resulting), "the item is at {}", resulting.display());
    assert_eq!(
        files::resolving_symlinks_in_path(resulting.parent().unwrap()),
        files::resolving_symlinks_in_path(&trash),
        "the item went to the Trash folder of its volume"
    );
    assert_eq!(resulting.file_name().unwrap().to_string_lossy(), name);

    // Do not leave it in the user's Trash.
    files::remove_item(&resulting).expect("remove the test file from the Trash");
    assert!(!files::file_exists(&resulting));

    // A missing item: the error Trash.swift lets through (not a permission refusal).
    let error = files::trash_item(&path).unwrap_err();
    assert!(error.is(NS_COCOA_ERROR_DOMAIN, NS_FILE_NO_SUCH_FILE_ERROR), "{error:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replace_item_at_swaps_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("t.transcript.jsonl");
    let temp = dir.path().join(".t.transcript.jsonl.tmp");
    std::fs::write(&original, "old").unwrap();
    std::fs::write(&temp, "new").unwrap();

    let resulting = files::replace_item_at(&original, &temp).unwrap().expect("resulting URL");
    assert_eq!(files::resolving_symlinks_in_path(&resulting), files::resolving_symlinks_in_path(&original));
    assert_eq!(std::fs::read_to_string(&original).unwrap(), "new");
    assert!(!temp.exists());
    // Nothing else is left behind (no backup item).
    assert_eq!(files::contents_of_directory_names(dir.path()).unwrap(), ["t.transcript.jsonl"]);

    // With nothing at the destination the new item is moved there
    // (observed, the same from Swift: see reference/expected.txt).
    let absent = dir.path().join("absent.jsonl");
    std::fs::write(&temp, "newer").unwrap();
    files::replace_item_at(&absent, &temp).unwrap();
    assert_eq!(std::fs::read_to_string(&absent).unwrap(), "newer");
    assert!(!temp.exists());

    // With no new item: an error, and the original stays.
    let error = files::replace_item_at(&original, &temp).unwrap_err();
    assert_eq!(error.domain(), Some(NS_COCOA_ERROR_DOMAIN));
    assert_eq!(std::fs::read_to_string(&original).unwrap(), "new");
}

#[test]
fn item_replacement_directory_is_a_new_empty_folder_each_time() {
    let dir = home_scratch();
    let a = files::item_replacement_directory(&dir, true).unwrap();
    let b = files::item_replacement_directory(&dir, true).unwrap();
    assert_ne!(a, b);
    for work in [&a, &b] {
        assert!(work.is_dir());
        assert!(files::contents_of_directory_names(work).unwrap().is_empty());
        assert!(!work.starts_with(&dir), "outside the folder it is for: {}", work.display());
        // A file moves from it into the folder (same volume).
        std::fs::write(work.join("staged"), "x").unwrap();
        let target = dir.join(format!("moved-{}", work.file_name().unwrap().to_string_lossy().len()));
        let _ = files::remove_item(&target);
        files::move_item(work.join("staged"), &target).unwrap();
        files::remove_item(work).unwrap();
        assert!(!work.exists());
    }
    eprintln!("item replacement folder for {}: {}", dir.display(), a.display());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn move_copy_remove_and_their_errors() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b, c) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("sub/deep/c"));
    std::fs::write(&a, "a").unwrap();
    files::copy_item(&a, &b).unwrap();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "a");

    let error = files::move_item(&a, &b).unwrap_err();
    assert!(error.is(NS_COCOA_ERROR_DOMAIN, apple_av::error::NS_FILE_WRITE_FILE_EXISTS_ERROR), "{error:?}");
    // The text the app shows, from the system.
    assert!(error.localized_description().contains("a"), "{error}");

    files::create_directory(c.parent().unwrap(), true).unwrap();
    files::create_directory(c.parent().unwrap(), true).unwrap(); // existing: fine with intermediates
    assert!(files::create_directory(c.parent().unwrap(), false).is_err());
    files::move_item(&a, &c).unwrap();
    assert!(!files::file_exists(&a) && files::file_exists(&c));

    files::remove_item(dir.path().join("sub")).unwrap();
    assert!(!files::file_exists(&c));
    let error = files::remove_item(dir.path().join("sub")).unwrap_err();
    assert!(error.is(NS_COCOA_ERROR_DOMAIN, NS_FILE_NO_SUCH_FILE_ERROR), "{error:?}");
}
