//! Port of `Sources/NtakkerCore/Transcription/Persistence/RewritableSegmentFile.swift`.
//!
//! A file of per-segment entries where an entry can be rewritten in place.
//! The writer remembers the byte range of every entry it wrote. An update
//! that still fits overwrites that range and pads the slack with spaces; an
//! update that grew writes a tombstone over the old range and appends the
//! new entry. Either way the cost is the size of one entry, where the
//! writers used to re-read and re-write the whole file on every update —
//! O(n²) over a long session.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use objc2_foundation::{NSFileHandle, NSString, NSURL};

use crate::foundation::{self, AnyError, FoundationError, Uuid};

pub struct RewritableSegmentFile {
    url: PathBuf,
    /// `None` once closed.
    handle: Option<File>,
    index: HashMap<Uuid, Range<u64>>,
}

impl RewritableSegmentFile {
    /// Creates (or truncates) the file at `url` and opens it for updating.
    pub fn new(url: &Path) -> Result<Self, AnyError> {
        // `FileManager.createFile(atPath:contents: nil)`; its result is not
        // looked at — a failure shows when the file is opened.
        foundation::create_file(url, None, None);
        let mut handle = match File::options().read(true).write(true).open(url) {
            Ok(handle) => handle,
            Err(error) => return Err(Box::new(open_error(url, &error))),
        };
        handle.seek(SeekFrom::End(0)).map_err(|e| write_error(url, &e))?;
        Ok(RewritableSegmentFile { url: url.to_path_buf(), handle: Some(handle), index: HashMap::new() })
    }

    pub fn url(&self) -> &Path {
        &self.url
    }

    fn handle(&mut self) -> Result<&mut File, AnyError> {
        match self.handle.as_mut() {
            Some(handle) => Ok(handle),
            // FileHandle raises on use after `close()`; here it is an error.
            None => Err(Box::new(FoundationError::cocoa(512, Some(&foundation::path_string(&self.url))))),
        }
    }

    /// Bytes that are not an entry: a file header, a separator.
    pub fn write_unindexed(&mut self, bytes: &[u8]) -> Result<(), AnyError> {
        let url = self.url.clone();
        self.handle()?.write_all(bytes).map_err(|e| write_error(&url, &e))?;
        Ok(())
    }

    pub fn append(&mut self, bytes: &[u8], id: Uuid) -> Result<(), AnyError> {
        let url = self.url.clone();
        let handle = self.handle()?;
        let start = handle.stream_position().map_err(|e| write_error(&url, &e))?;
        handle.write_all(bytes).map_err(|e| write_error(&url, &e))?;
        let end = handle.stream_position().map_err(|e| write_error(&url, &e))?;
        self.index.insert(id, start..end);
        Ok(())
    }

    /// Replaces the entry for `id` with `bytes`. `Ok(false)` when this
    /// writer never wrote that id.
    ///
    /// `bytes` and the result of `tombstone` both end with `terminator`.
    /// When `bytes` is shorter than the old entry, spaces go in before the
    /// terminator. `tombstone(length)` returns exactly `length` bytes that a
    /// reader of the format skips.
    pub fn rewrite(
        &mut self,
        bytes: &[u8],
        id: Uuid,
        terminator: &[u8],
        tombstone: impl FnOnce(usize) -> Vec<u8>,
    ) -> Result<bool, AnyError> {
        let Some(range) = self.index.get(&id).cloned() else { return Ok(false) };
        let url = self.url.clone();
        let old_length = (range.end - range.start) as usize;
        if bytes.len() <= old_length {
            let body = &bytes[..bytes.len() - terminator.len()];
            let handle = self.handle()?;
            handle.seek(SeekFrom::Start(range.start)).map_err(|e| write_error(&url, &e))?;
            handle
                .write_all(&Self::pad(body, old_length, terminator))
                .map_err(|e| write_error(&url, &e))?;
            handle.seek(SeekFrom::End(0)).map_err(|e| write_error(&url, &e))?;
        } else {
            let handle = self.handle()?;
            handle.seek(SeekFrom::Start(range.start)).map_err(|e| write_error(&url, &e))?;
            handle.write_all(&tombstone(old_length)).map_err(|e| write_error(&url, &e))?;
            handle.seek(SeekFrom::End(0)).map_err(|e| write_error(&url, &e))?;
            self.append(bytes, id)?;
        }
        Ok(true)
    }

    pub fn close(&mut self) -> Result<(), AnyError> {
        // Closing twice is harmless, as with `FileHandle.close()`.
        self.handle = None;
        Ok(())
    }

    /// `head`, then spaces, then `terminator`, `length` bytes in all.
    pub fn pad(head: &[u8], length: usize, terminator: &[u8]) -> Vec<u8> {
        let mut out = head.to_vec();
        let spaces = length as i64 - head.len() as i64 - terminator.len() as i64;
        if spaces > 0 {
            out.resize(out.len() + spaces as usize, 0x20);
        }
        out.extend_from_slice(terminator);
        out
    }
}

/// The error `FileHandle(forUpdating: url)` raises for this file: asked
/// from Foundation itself, so the text is the same.
fn open_error(url: &Path, error: &std::io::Error) -> FoundationError {
    let path = foundation::path_string(url);
    let ns_url = NSURL::fileURLWithPath(&NSString::from_str(&path));
    match NSFileHandle::fileHandleForUpdatingURL_error(&ns_url) {
        Err(ns_error) => FoundationError::from_ns_error(&ns_error),
        // Foundation could open it after all (the file appeared meanwhile).
        Ok(_) => write_error(url, error),
    }
}

/// The `CocoaError` for a failed write or seek on the open file.
fn write_error(url: &Path, error: &std::io::Error) -> FoundationError {
    const ENOSPC: i32 = 28;
    const EDQUOT: i32 = 69;
    const EROFS: i32 = 30;
    let code = match error.raw_os_error() {
        Some(ENOSPC) | Some(EDQUOT) => 640,
        Some(EROFS) => 642,
        _ => 512,
    };
    FoundationError::cocoa(code, Some(&foundation::path_string(url)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_fills_with_spaces_before_the_terminator() {
        assert_eq!(RewritableSegmentFile::pad(b"ab", 6, b"\n"), b"ab   \n");
        assert_eq!(RewritableSegmentFile::pad(b"ab", 3, b"\n"), b"ab\n");
        assert_eq!(RewritableSegmentFile::pad(b"abcdef", 3, b"\n"), b"abcdef\n");
        assert_eq!(RewritableSegmentFile::pad(b"", 4, b"\r\n"), b"  \r\n");
    }

    #[test]
    fn append_rewrite_in_place_and_tombstone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, "old content").unwrap();
        let mut file = RewritableSegmentFile::new(&path).unwrap();
        let (a, b) = (Uuid::new(), Uuid::new());
        file.write_unindexed(b"HEAD\n").unwrap();
        file.append(b"aaaaaa\n", a).unwrap();
        file.append(b"bbb\n", b).unwrap();
        // Shorter: padded in place.
        assert!(file.rewrite(b"xy\n", a, b"\n", |_| unreachable!()).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"HEAD\nxy    \nbbb\n");
        // Longer: tombstone over the old range, new entry at the end.
        assert!(file.rewrite(b"BBBBBB\n", b, b"\n", |n| RewritableSegmentFile::pad(b"#", n, b"\n")).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"HEAD\nxy    \n#  \nBBBBBB\n");
        // The index follows the entry to its new place.
        assert!(file.rewrite(b"C\n", b, b"\n", |_| unreachable!()).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"HEAD\nxy    \n#  \nC     \n");
        assert!(!file.rewrite(b"z\n", Uuid::new(), b"\n", |_| unreachable!()).unwrap());
        file.close().unwrap();
        file.close().unwrap();
        assert!(file.append(b"x", a).is_err());
    }

    #[test]
    fn a_missing_folder_is_foundations_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = RewritableSegmentFile::new(&dir.path().join("nodir/x.jsonl")).err().unwrap();
        assert_eq!(err.to_string(), "The file “x.jsonl” doesn’t exist.");
    }
}
