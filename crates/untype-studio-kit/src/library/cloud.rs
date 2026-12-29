//! Files of a library in iCloud Drive that are not on this Mac (no Swift
//! file: the Swift app opens them on its main thread and stops answering
//! until they have come).
//!
//! macOS keeps such a file's name and size but not its content ("dataless").
//! The first read of it waits, for as long as the download takes. So nothing
//! reads one on the main thread: it is asked for on another thread first
//! ([`Cloud::fetch`]) and read when it is there.

use std::io;
use std::path::Path;
use std::sync::Arc;

/// `SF_DATALESS` of `<sys/stat.h>`.
const SF_DATALESS: u32 = 0x4000_0000;

/// How the app asks about such files; tests give their own.
#[derive(Clone)]
pub struct Cloud {
    /// Whether the file is known but its content is not on this Mac. Asks
    /// for the file's attributes only, which never waits for a download.
    pub is_missing: Arc<dyn Fn(&Path) -> bool + Send + Sync>,
    /// Waits until the content is here. Never on the main thread.
    pub fetch: Arc<dyn Fn(&Path) -> io::Result<()> + Send + Sync>,
}

impl Cloud {
    pub fn system() -> Self {
        Cloud { is_missing: Arc::new(is_dataless), fetch: Arc::new(read_a_byte) }
    }

    pub fn is_missing(&self, path: &Path) -> bool {
        (self.is_missing)(path)
    }

    /// [`fetch`](Self::fetch) for a file that is missing; at once for any other.
    pub fn bring(&self, path: &Path) -> io::Result<()> {
        if self.is_missing(path) { (self.fetch)(path) } else { Ok(()) }
    }
}

impl std::fmt::Debug for Cloud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cloud")
    }
}

fn is_dataless(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
}

/// The system brings the whole file for the first byte that is read.
fn read_a_byte(path: &Path) -> io::Result<()> {
    use std::io::Read;
    std::fs::File::open(path)?.read(&mut [0u8]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_file_is_not_missing_and_is_there_at_once() {
        let dir = std::env::temp_dir().join(format!("untype-studio-cloud-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let cloud = Cloud::system();
        assert!(!cloud.is_missing(&file));
        cloud.bring(&file).unwrap();
        // A file that does not exist is not in iCloud either: who reads it says so.
        assert!(!cloud.is_missing(&dir.join("none")));
        assert!((cloud.fetch)(&dir.join("none")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
