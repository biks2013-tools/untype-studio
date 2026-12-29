//! Port of `Sources/UntypeStudioKit/Library/Trash.swift`.
//!
//! Moving a file or folder to the Trash, also when the library lives in
//! iCloud Drive.
//!
//! `FileManager.trashItem` refuses an item in iCloud Drive that this app
//! did not put where it is — a recording written by the recorder — with
//! "couldn't be moved to the trash because you don't have permission to
//! access it" (NSFileWriteNoPermissionError), although the app may rename,
//! rewrite, move and delete the same item. Observed on macOS 27 with the
//! recordings folder linked into iCloud Drive; items the app itself wrote
//! or renamed are accepted.
//!
//! So, when the system refuses for lack of permission:
//!   1. the item is renamed away and back, which makes it one this app
//!      placed, and `trashItem` is asked again (Finder's Put Back works);
//!   2. if that is refused as well, the item is moved into the Trash
//!      folder that belongs to its location (no Put Back).
//! Any other failure, and a failure of both, is thrown as the system
//! reported it first; what each step answered goes to the log
//! (subsystem com.giorgosmarinos.untype-studio, category trash).
//!
//! Logging. Swift writes to `os.Logger(subsystem:category:)`; here the
//! same lines go to the `log` crate with the target [`Trash::LOG_TARGET`]
//! (`notice` → `info`, `error` → `error`), so the app can route them to
//! the unified log under that subsystem and category.
//!
//! The `fileManager:` parameter is not ported (every call site passes the
//! default one); the system calls go through a private trait so that the
//! chain of fallbacks can be tested with a refusal that a test folder
//! never produces.

use std::path::{Path, PathBuf};

use apple_av::error::{NS_COCOA_ERROR_DOMAIN, NS_FILE_READ_NO_PERMISSION_ERROR, NS_FILE_WRITE_NO_PERMISSION_ERROR};
use apple_av::files;
use ntakker_core::foundation::{self as nf, Uuid};

use crate::foundation_ext as fx;

pub struct Trash;

/// The system calls `Trash` makes (`FileManager`).
pub(crate) trait TrashSystem {
    /// `fm.trashItem(at:resultingItemURL:)`.
    fn trash_item(&self, url: &Path) -> apple_av::Result<Option<PathBuf>>;
    /// `fm.moveItem(at:to:)`.
    fn move_item(&self, from: &Path, to: &Path) -> apple_av::Result<()>;
    /// `fm.url(for: .trashDirectory, in: .userDomainMask, appropriateFor: url, create: false)`.
    fn trash_directory(&self, appropriate_for: &Path) -> apple_av::Result<PathBuf>;
    /// `fm.fileExists(atPath:)`.
    fn file_exists(&self, path: &Path) -> bool;
}

pub(crate) struct DefaultFileManager;

impl TrashSystem for DefaultFileManager {
    fn trash_item(&self, url: &Path) -> apple_av::Result<Option<PathBuf>> {
        files::trash_item(url)
    }
    fn move_item(&self, from: &Path, to: &Path) -> apple_av::Result<()> {
        files::move_item(from, to)
    }
    fn trash_directory(&self, appropriate_for: &Path) -> apple_av::Result<PathBuf> {
        files::trash_directory(appropriate_for, false)
    }
    fn file_exists(&self, path: &Path) -> bool {
        files::file_exists(path)
    }
}

/// `String(describing: error)` for an error of Foundation.
fn describing(error: &apple_av::Error) -> String {
    match error.ns_error() {
        Some(ns) => ns.description.clone(),
        None => error.to_string(),
    }
}

impl Trash {
    /// The logger's subsystem.
    pub const LOG_SUBSYSTEM: &'static str = "com.giorgosmarinos.untype-studio";
    /// The logger's category.
    pub const LOG_CATEGORY: &'static str = "trash";
    /// The `log` target of this module's lines: `<subsystem>.<category>`.
    pub const LOG_TARGET: &'static str = "com.giorgosmarinos.untype-studio.trash";

    /// Move `url` to the Trash. Returns where it went.
    /// (Swift: `Trash.move(_:)`; `move` is a keyword in Rust.)
    pub fn move_(url: &Path) -> apple_av::Result<PathBuf> {
        Self::move_with(url, &DefaultFileManager)
    }

    pub(crate) fn move_with(url: &Path, fm: &dyn TrashSystem) -> apple_av::Result<PathBuf> {
        let error = match Self::system(url, fm) {
            Ok(out) => return Ok(out),
            Err(error) if Self::is_permission_refusal(&error) => error,
            Err(error) => return Err(error),
        };
        let name = fx::last_path_component(url);
        log::info!(target: Self::LOG_TARGET, "trash refused {name}: {}", describing(&error));
        match Self::after_placing(url, fm) {
            Ok(placed) => {
                log::info!(target: Self::LOG_TARGET, "trash accepted {name} after renaming it away and back");
                return Ok(placed);
            }
            Err(second) => {
                log::error!(target: Self::LOG_TARGET, "trash after rename failed {name}: {}", describing(&second));
            }
        }
        match Self::into_trash_folder(url, fm) {
            Ok(moved) => {
                log::info!(target: Self::LOG_TARGET, "moved {name} into the Trash folder directly");
                return Ok(moved);
            }
            Err(third) => {
                log::error!(target: Self::LOG_TARGET, "move into the Trash folder failed {name}: {}", describing(&third));
            }
        }
        Err(error)
    }

    /// The system refused for lack of permission (not: missing item,
    /// no Trash on the volume, …).
    pub(crate) fn is_permission_refusal(error: &apple_av::Error) -> bool {
        if error.domain() != Some(NS_COCOA_ERROR_DOMAIN) {
            return false;
        }
        error.code() == Some(NS_FILE_WRITE_NO_PERMISSION_ERROR) || error.code() == Some(NS_FILE_READ_NO_PERMISSION_ERROR)
    }

    fn system(url: &Path, fm: &dyn TrashSystem) -> apple_av::Result<PathBuf> {
        Ok(fm.trash_item(url)?.unwrap_or_else(|| url.to_path_buf()))
    }

    /// Rename `url` away and back, then ask the system again.
    fn after_placing(url: &Path, fm: &dyn TrashSystem) -> apple_av::Result<PathBuf> {
        let away = fx::appending_path_component(
            &nf::deleting_last_path_component(url),
            &format!(".trashing-{}-{}", Uuid::new().uuid_string(), fx::last_path_component(url)),
        );
        fm.move_item(url, &away)?;
        if let Err(error) = fm.move_item(&away, url) {
            // Never leave the item under the hidden name.
            let _ = fm.move_item(&away, url);
            return Err(error);
        }
        Self::system(url, fm)
    }

    /// Move `url` into the Trash folder of its location, under a name
    /// that is free there.
    pub(crate) fn into_trash_folder(url: &Path, fm: &dyn TrashSystem) -> apple_av::Result<PathBuf> {
        let trash = fm.trash_directory(url)?;
        let ext = fx::path_extension(url);
        let base = fx::last_path_component_deleting_extension(url);
        let mut dest = fx::appending_path_component(&trash, &fx::last_path_component(url));
        let mut n = 2;
        while fm.file_exists(&dest) {
            dest = fx::appending_path_component(
                &trash,
                &if ext.is_empty() { format!("{base} {n}") } else { format!("{base} {n}.{ext}") },
            );
            n += 1;
        }
        fm.move_item(url, &dest)?;
        Ok(dest)
    }
}
