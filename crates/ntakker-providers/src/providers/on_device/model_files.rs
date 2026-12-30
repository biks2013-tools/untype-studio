//! The model files: downloaded once, checked, then used from disk.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use ntakker_core::CancelFlag;
use sha2::{Digest, Sha256};

use super::model::OnDeviceModelKind;

/// A file at a fixed revision.
pub(crate) struct ModelFile {
    pub(crate) name: &'static str,
    pub(crate) url: &'static str,
    pub(crate) size: u64,
    pub(crate) sha256: &'static str,
}

/// Cohere Transcribe 2, 8 bit (Apache 2.0).
pub(crate) const TRANSCRIBE: ModelFile = ModelFile {
    name: "cohere-transcribe-2.0-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/c5ee570b152bafdede71a08da15a10526d889209/cohere-transcribe-2.0-Q8_0.gguf",
    size: 2_352_361_856,
    sha256: "5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca",
};
/// Silero VAD 6.2 (MIT): finds speech.
pub(crate) const SPEECH: ModelFile = ModelFile {
    name: "silero-vad-v6.2-F32.gguf",
    url: "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf",
    size: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
};
/// VoxLingua107 ECAPA-TDNN (Apache 2.0): recognises the language.
pub(crate) const LANGUAGE: ModelFile = ModelFile {
    name: "lang-id-voxlingua107-ecapa-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/lang-id-voxlingua107-ecapa-gguf/resolve/e59f0f3847e77723b7d58447ef9456fa0c7e9436/lang-id-voxlingua107-ecapa-Q8_0.gguf",
    size: 26_693_632,
    sha256: "063e6cb0af3d53085fc7d68356dfde5ecee2ffa7bc79855f7e4ff930081bfe3a",
};

/// Whisper Large v3 Turbo (OpenAI; MIT), whisper.cpp's file of it.
pub(crate) const WHISPER: ModelFile = ModelFile {
    name: "ggml-large-v3-turbo.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo.bin",
    size: 1_624_555_275,
    sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
};

/// What finds the speech and its language, for every model.
const HELPERS: [&ModelFile; 2] = [&SPEECH, &LANGUAGE];
/// The models that write.
const WRITERS: [&ModelFile; 2] = [&TRANSCRIBE, &WHISPER];

/// What a model needs, the large file last.
pub(crate) fn files(model: OnDeviceModelKind) -> [&'static ModelFile; 3] {
    [HELPERS[0], HELPERS[1], writer(model)]
}

/// The file that writes.
pub(crate) fn writer(model: OnDeviceModelKind) -> &'static ModelFile {
    match model {
        OnDeviceModelKind::Cohere => &TRANSCRIBE,
        OnDeviceModelKind::Whisper => &WHISPER,
    }
}

/// Removes a model; what the others need too stays while one of them is there
/// or on its way.
pub(crate) fn remove_model(model: OnDeviceModelKind, folder: &Path) -> Result<(), String> {
    remove(&[writer(model)], folder)?;
    if WRITERS.iter().any(|file| file.is_in(folder) || file.partial(folder).exists()) { Ok(()) } else { remove(&HELPERS, folder) }
}

/// `~/whisper-models`, where whisper.cpp's own tools are often given their
/// models: a file that is there is not downloaded again. On one volume the
/// copy takes no room.
fn elsewhere() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| Path::new(&home).join("whisper-models"))
}

/// Held while a file is downloaded or removed: Settings and a
/// re-transcription may ask for the same one at once.
static CHANGING: Mutex<()> = Mutex::new(());

/// The turn to change the files; `None` while somebody else has it.
fn try_turn() -> Option<MutexGuard<'static, ()>> {
    match CHANGING.try_lock() {
        Ok(turn) => Some(turn),
        Err(TryLockError::Poisoned(turn)) => Some(turn.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Removes `files`, whole and partial, from `folder`.
fn remove(files: &[&ModelFile], folder: &Path) -> Result<(), String> {
    let _turn = try_turn().ok_or("the model is being downloaded")?;
    for file in files {
        for path in [folder.join(file.name), file.partial(folder)] {
            match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("could not remove {}: {e}", file.name));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// `~/Library/Application Support/untype-studio/Models`.
pub(crate) fn folder() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set, so the folder of the models is unknown")?;
    Ok(Path::new(&home).join("Library/Application Support/untype-studio/Models"))
}

impl ModelFile {
    pub(crate) fn is_in(&self, folder: &Path) -> bool {
        fs::metadata(folder.join(self.name)).is_ok_and(|m| m.len() == self.size)
    }

    fn partial(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{}.partial", self.name))
    }

    /// The bytes that are on disk, of a whole file or of a partial one.
    pub(crate) fn bytes_in(&self, folder: &Path) -> u64 {
        if self.is_in(folder) {
            return self.size;
        }
        fs::metadata(self.partial(folder)).map_or(0, |m| m.len().min(self.size))
    }

    /// Where the file is, downloading it when it is not there. A download
    /// that was interrupted goes on from where it stopped. The name appears
    /// only once the content is checked, so a file with it is whole.
    pub(crate) fn ensure(
        &self,
        folder: &Path,
        cancel: Option<&CancelFlag>,
        report: &mut dyn FnMut(&str),
    ) -> Result<PathBuf, String> {
        let path = folder.join(self.name);
        if self.is_in(folder) {
            return Ok(path);
        }
        let cannot = |what: &str, why: &dyn std::fmt::Display| format!("could not {what} {}: {why}", self.name);
        let _turn = loop {
            if let Some(turn) = try_turn() {
                break turn;
            }
            if cancel.is_some_and(CancelFlag::is_cancelled) {
                return Err(cannot("download", &"cancelled"));
            }
            report("Waiting for the download that is running…");
            std::thread::sleep(Duration::from_millis(200));
        };
        // Whoever had the turn may have brought it.
        if self.is_in(folder) {
            return Ok(path);
        }
        fs::create_dir_all(folder).map_err(|e| cannot("make the folder of", &e))?;
        let partial = self.partial(folder);
        if let Some(there) = elsewhere().filter(|elsewhere| self.is_in(elsewhere)) {
            // Then it is checked like a download.
            report("Copying the model…");
            fs::copy(there.join(self.name), &partial).map_err(|e| cannot("copy", &e))?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&partial)
            .map_err(|e| cannot("write", &e))?;
        let mut done = file.metadata().map_err(|e| cannot("read", &e))?.len();
        if done > self.size {
            done = 0;
        }
        if done < self.size {
            self.download(&mut file, done, cancel, report)?;
        }
        report(&format!("Checking {}…", self.name));
        let found = sha256(&mut file).map_err(|e| cannot("read", &e))?;
        drop(file);
        if found != self.sha256 {
            fs::remove_file(&partial).map_err(|e| cannot("remove", &e))?;
            return Err(cannot("use", &"the download is damaged; try again"));
        }
        fs::rename(&partial, &path).map_err(|e| cannot("put in place", &e))?;
        Ok(path)
    }

    fn download(
        &self,
        file: &mut File,
        mut done: u64,
        cancel: Option<&CancelFlag>,
        report: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let cannot = |why: &dyn std::fmt::Display| format!("could not download {}: {why}", self.name);
        let mut request = ureq::get(self.url);
        if done > 0 {
            request = request.header("Range", format!("bytes={done}-"));
        }
        let response = request.call().map_err(|e| cannot(&e))?;
        if response.status().as_u16() != 206 {
            // From the beginning, whatever was asked.
            done = 0;
        }
        file.set_len(done).and_then(|()| file.seek(SeekFrom::Start(done))).map_err(|e| cannot(&e))?;
        let mut body = response.into_body().into_reader();
        let mut buffer = vec![0u8; 1 << 20];
        let mut said = None;
        loop {
            if cancel.is_some_and(CancelFlag::is_cancelled) {
                return Err(cannot(&"cancelled"));
            }
            let percent = done * 100 / self.size;
            if said != Some(percent) {
                said = Some(percent);
                report(&format!(
                    "Downloading the model, once: {percent}% of {:.1} GB ({})",
                    self.size as f64 / 1e9,
                    self.name
                ));
            }
            let read = body.read(&mut buffer).map_err(|e| cannot(&e))?;
            if read == 0 {
                break;
            }
            done += read as u64;
            if done > self.size {
                return Err(cannot(&"more came than expected"));
            }
            file.write_all(&buffer[..read]).map_err(|e| cannot(&e))?;
        }
        if done < self.size {
            return Err(cannot(&"the connection ended early; try again to go on from there"));
        }
        Ok(())
    }
}

fn sha256(file: &mut File) -> std::io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    const CONTENT: &[u8] = b"hello";
    const HASH: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    /// Serves `body` once and gives back the request's lines.
    fn serve(status: &'static str, body: &'static [u8]) -> (&'static str, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/m", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let lines: Vec<String> =
                BufReader::new(stream.try_clone().unwrap()).lines().map(Result::unwrap).take_while(|l| !l.is_empty()).collect();
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(body).unwrap();
            lines
        });
        (Box::leak(url.into_boxed_str()), server)
    }

    fn file(url: &'static str) -> ModelFile {
        ModelFile { name: "m.gguf", url, size: CONTENT.len() as u64, sha256: HASH }
    }

    #[test]
    fn a_download_is_checked_and_used_again() {
        let dir = tempfile::tempdir().unwrap();
        let (url, server) = serve("200 OK", CONTENT);
        let mut said = Vec::new();
        let path = file(url).ensure(dir.path(), None, &mut |s| said.push(s.to_string())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), CONTENT);
        server.join().unwrap();
        // (Another test may have the turn at first.)
        said.retain(|s| !s.starts_with("Waiting"));
        assert!(said[0].starts_with("Downloading the model, once: 0%"), "{said:?}");
        // The server is gone.
        assert_eq!(file(url).ensure(dir.path(), None, &mut |_| panic!("nothing to say")).unwrap(), path);
    }

    #[test]
    fn an_interrupted_download_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.gguf.partial"), b"he").unwrap();
        let (url, server) = serve("206 Partial Content", b"llo");
        let path = file(url).ensure(dir.path(), None, &mut |_| {}).unwrap();
        assert_eq!(fs::read(path).unwrap(), CONTENT);
        assert!(server.join().unwrap().iter().any(|l| l.eq_ignore_ascii_case("range: bytes=2-")));
    }

    /// (Other tests may hold the turn for a moment.)
    fn remove_soon(file: &ModelFile, folder: &Path) {
        while let Err(why) = remove(&[file], folder) {
            assert!(why.contains("being downloaded"), "{why}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn what_is_on_disk_is_counted_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let file = file("");
        assert_eq!((file.is_in(dir.path()), file.bytes_in(dir.path())), (false, 0));
        remove_soon(&file, dir.path());
        fs::write(dir.path().join("m.gguf.partial"), b"he").unwrap();
        assert_eq!((file.is_in(dir.path()), file.bytes_in(dir.path())), (false, 2));
        fs::write(dir.path().join("m.gguf"), CONTENT).unwrap();
        assert_eq!((file.is_in(dir.path()), file.bytes_in(dir.path())), (true, 5));
        fs::write(dir.path().join("other"), b"x").unwrap();
        remove_soon(&file, dir.path());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "only the model goes");
    }

    #[test]
    fn two_downloads_of_one_file_take_turns() {
        let dir = tempfile::tempdir().unwrap();
        // The server answers once: the second one must find the first one's file.
        let (url, server) = serve("200 OK", CONTENT);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| file(url).ensure(dir.path(), None, &mut |_| {}).unwrap());
            }
        });
        server.join().unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_damaged_download_is_thrown_away() {
        let dir = tempfile::tempdir().unwrap();
        let (url, _server) = serve("200 OK", b"HELLO");
        let error = file(url).ensure(dir.path(), None, &mut |_| {}).unwrap_err();
        assert!(error.contains("damaged"), "{error}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_short_or_cancelled_download_leaves_no_model() {
        let dir = tempfile::tempdir().unwrap();
        let (url, _server) = serve("200 OK", b"hel");
        assert!(file(url).ensure(dir.path(), None, &mut |_| {}).unwrap_err().contains("ended early"));
        assert!(!dir.path().join("m.gguf").exists());
        let (url, _server) = serve("206 Partial Content", b"lo");
        let flag = CancelFlag::new();
        flag.cancel();
        assert!(file(url).ensure(dir.path(), Some(&flag), &mut |_| {}).unwrap_err().contains("cancelled"));
        assert!(!dir.path().join("m.gguf").exists());
    }
}
