//! Port of `Tests/UntypeStudioTests/TrashTests.swift`, and a test of the
//! chain of fallbacks with a refusal the system does not give in a test
//! folder.
//!
//! Moving items to the Trash (2026-12-15). The refusal the helper works
//! around — an item in iCloud Drive that another app wrote — needs an
//! app's own identity and iCloud Drive, so it is checked by hand
//! (`Issues - Pending Items.md`); here: the ordinary path and the parts.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};

use apple_av::NsError;
use apple_av::error::{NS_COCOA_ERROR_DOMAIN, NS_FILE_READ_NO_PERMISSION_ERROR, NS_FILE_WRITE_NO_PERMISSION_ERROR};
use apple_av::files;
use ntakker_core::foundation::Uuid;

use crate::foundation_ext as fx;
use crate::library::trash::{DefaultFileManager, Trash, TrashSystem};
use crate::test_support::StudioFixtures;

fn error(domain: &str, code: isize) -> apple_av::Error {
    NsError {
        domain: domain.to_string(),
        code,
        localized_description: format!("{domain} {code}"),
        description: format!("Error Domain={domain} Code={code} \"(null)\""),
    }
    .into()
}

/// an item goes to the Trash and the place it went is returned
#[test]
fn moves() {
    let dir = StudioFixtures::temp_dir("trash-move");
    let file = dir.join("a.txt");
    StudioFixtures::touch(&file, "x");
    let trashed = Trash::move_(&file).unwrap();
    assert!(!files::file_exists(&file));
    assert!(files::file_exists(&trashed));
    let left = files::contents_of_directory_names(&dir).unwrap();
    let _ = files::remove_item(&trashed);
    assert!(left.is_empty(), "no hidden leftovers");
}

/// only a lack of permission counts as a refusal; a missing item is thrown as it is
#[test]
fn refusal() {
    assert!(Trash::is_permission_refusal(&error(NS_COCOA_ERROR_DOMAIN, NS_FILE_WRITE_NO_PERMISSION_ERROR)));
    assert!(Trash::is_permission_refusal(&error(NS_COCOA_ERROR_DOMAIN, NS_FILE_READ_NO_PERMISSION_ERROR)));
    // CocoaError(.fileNoSuchFile)
    assert!(!Trash::is_permission_refusal(&error(NS_COCOA_ERROR_DOMAIN, 4)));
    // POSIXError(.EPERM)
    assert!(!Trash::is_permission_refusal(&error("NSPOSIXErrorDomain", 1)));
    let missing = StudioFixtures::temp_dir("trash-missing").join("nope.txt");
    assert!(Trash::move_(&missing).is_err());
}

/// moved into the Trash folder directly, two items of one name both stay
#[test]
fn direct() {
    let dir = StudioFixtures::temp_dir("trash-direct");
    let name = format!("untype-trash-test-{}.txt", Uuid::new().uuid_string());
    let file = dir.join(&name);
    StudioFixtures::touch(&file, "one");
    let first = Trash::into_trash_folder(&file, &DefaultFileManager).unwrap();
    StudioFixtures::touch(&file, "two");
    let second = Trash::into_trash_folder(&file, &DefaultFileManager).unwrap();
    let texts = (std::fs::read_to_string(&first), std::fs::read_to_string(&second));
    for u in [&first, &second] {
        let _ = files::remove_item(u);
    }
    assert_eq!(fx::last_path_component(&first), name);
    assert_eq!(fx::last_path_component(&second), name.replace(".txt", " 2.txt"));
    assert_eq!(texts.0.unwrap(), "one");
    assert_eq!(texts.1.unwrap(), "two");
}

// MARK: - The chain of fallbacks (not in the Swift tests: there it is checked by hand)

thread_local! {
    static LINES: RefCell<Vec<(log::Level, String)>> = const { RefCell::new(Vec::new()) };
}

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        if record.target() == Trash::LOG_TARGET {
            LINES.with(|l| l.borrow_mut().push((record.level(), record.args().to_string())));
        }
    }
    fn flush(&self) {}
}

/// The trash lines logged on this thread while `body` runs.
fn logged<T>(body: impl FnOnce() -> T) -> (T, Vec<(log::Level, String)>) {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        log::set_logger(&Capture).expect("no other logger in this test binary");
        log::set_max_level(log::LevelFilter::Trace);
    });
    LINES.with(|l| l.borrow_mut().clear());
    let out = body();
    (out, LINES.with(|l| l.borrow_mut().drain(..).collect()))
}

/// A file manager that refuses `trashItem` a number of times, keeps its
/// "Trash" in a test folder, and records what it was asked.
struct Refusing {
    trash: PathBuf,
    refusals: Mutex<usize>,
    /// Refuse the move into the Trash folder as well.
    trash_folder_fails: bool,
    calls: Mutex<Vec<String>>,
}

impl Refusing {
    fn new(trash: PathBuf, refusals: usize, trash_folder_fails: bool) -> Self {
        Refusing { trash, refusals: Mutex::new(refusals), trash_folder_fails, calls: Mutex::new(Vec::new()) }
    }

    fn note(&self, what: String) {
        self.calls.lock().unwrap().push(what);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

/// `.trashing-<UUID>-name` → `.trashing-*-name`.
fn masked(path: &Path) -> String {
    let name = fx::last_path_component(path);
    match name.strip_prefix(".trashing-") {
        Some(rest) if rest.len() > 37 => format!(".trashing-*{}", &rest[36..]),
        _ => name,
    }
}

impl TrashSystem for Refusing {
    fn trash_item(&self, url: &Path) -> apple_av::Result<Option<PathBuf>> {
        self.note(format!("trash {}", masked(url)));
        let mut left = self.refusals.lock().unwrap();
        if *left > 0 {
            *left -= 1;
            return Err(error(NS_COCOA_ERROR_DOMAIN, NS_FILE_WRITE_NO_PERMISSION_ERROR));
        }
        let dest = self.trash.join(format!("put-back-{}", fx::last_path_component(url)));
        files::move_item(url, &dest)?;
        Ok(Some(dest))
    }

    fn move_item(&self, from: &Path, to: &Path) -> apple_av::Result<()> {
        self.note(format!("move {} -> {}", masked(from), masked(to)));
        if self.trash_folder_fails && to.starts_with(&self.trash) {
            return Err(error("NSPOSIXErrorDomain", 1));
        }
        files::move_item(from, to)
    }

    fn trash_directory(&self, _: &Path) -> apple_av::Result<PathBuf> {
        self.note("trash directory".to_string());
        Ok(self.trash.clone())
    }

    fn file_exists(&self, path: &Path) -> bool {
        files::file_exists(path)
    }
}

const REFUSED: &str = "Error Domain=NSCocoaErrorDomain Code=513 \"(null)\"";

fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = StudioFixtures::temp_dir(name);
    let trash = dir.join("Trash");
    std::fs::create_dir_all(&trash).unwrap();
    let file = dir.join("rec.m4a");
    StudioFixtures::touch(&file, "x");
    (dir, trash, file)
}

/// refused once: renamed away and back, then the system accepts
#[test]
fn accepted_after_placing() {
    let (_, trash, file) = setup("trash-chain-1");
    let fm = Refusing::new(trash.clone(), 1, false);
    let (out, lines) = logged(|| Trash::move_with(&file, &fm));
    assert_eq!(out.unwrap(), trash.join("put-back-rec.m4a"));
    assert_eq!(
        fm.calls(),
        ["trash rec.m4a", "move rec.m4a -> .trashing-*-rec.m4a", "move .trashing-*-rec.m4a -> rec.m4a", "trash rec.m4a"]
    );
    assert_eq!(
        lines,
        [
            (log::Level::Info, format!("trash refused rec.m4a: {REFUSED}")),
            (log::Level::Info, "trash accepted rec.m4a after renaming it away and back".to_string()),
        ]
    );
}

/// refused twice: moved into the Trash folder directly
#[test]
fn into_the_trash_folder() {
    let (_, trash, file) = setup("trash-chain-2");
    StudioFixtures::touch(&trash.join("rec.m4a"), "older");
    let fm = Refusing::new(trash.clone(), 2, false);
    let (out, lines) = logged(|| Trash::move_with(&file, &fm));
    assert_eq!(out.unwrap(), trash.join("rec 2.m4a"));
    assert!(!files::file_exists(&file));
    assert_eq!(
        fm.calls(),
        [
            "trash rec.m4a",
            "move rec.m4a -> .trashing-*-rec.m4a",
            "move .trashing-*-rec.m4a -> rec.m4a",
            "trash rec.m4a",
            "trash directory",
            "move rec.m4a -> rec 2.m4a",
        ]
    );
    assert_eq!(
        lines,
        [
            (log::Level::Info, format!("trash refused rec.m4a: {REFUSED}")),
            (log::Level::Error, format!("trash after rename failed rec.m4a: {REFUSED}")),
            (log::Level::Info, "moved rec.m4a into the Trash folder directly".to_string()),
        ]
    );
}

/// everything refused: the first error is thrown and the item stays
#[test]
fn all_refused() {
    let (dir, trash, file) = setup("trash-chain-3");
    let fm = Refusing::new(trash, 2, true);
    let (out, lines) = logged(|| Trash::move_with(&file, &fm));
    let thrown = out.unwrap_err();
    assert!(thrown.is(NS_COCOA_ERROR_DOMAIN, NS_FILE_WRITE_NO_PERMISSION_ERROR));
    assert!(files::file_exists(&file));
    assert_eq!(super::names(&dir), ["Trash", "rec.m4a"]);
    assert_eq!(
        lines,
        [
            (log::Level::Info, format!("trash refused rec.m4a: {REFUSED}")),
            (log::Level::Error, format!("trash after rename failed rec.m4a: {REFUSED}")),
            (
                log::Level::Error,
                "move into the Trash folder failed rec.m4a: Error Domain=NSPOSIXErrorDomain Code=1 \"(null)\"".to_string()
            ),
        ]
    );
}

/// another failure than a refusal is thrown at once, with nothing logged
#[test]
fn other_failures_are_not_worked_around() {
    let (_, trash, _) = setup("trash-chain-4");
    let fm = Refusing::new(trash.clone(), 0, false);
    let missing = trash.join("nope.m4a");
    let (out, lines) = logged(|| Trash::move_with(&missing, &fm));
    assert!(out.is_err());
    assert_eq!(fm.calls(), ["trash nope.m4a"]);
    assert!(lines.is_empty());
}
