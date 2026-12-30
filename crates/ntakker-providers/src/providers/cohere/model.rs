//! The model on this Mac as Settings shows it: whether it is there, its
//! download ahead of the first use, and its removal.

use std::path::{Path, PathBuf};

use ntakker_core::CancelFlag;

use super::cohere_transcribe_provider::{self, CohereTranscribeProvider, LANGUAGES};
use super::model_files::{self, ALL};

/// What of the model is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CohereModelStatus {
    pub bytes: u64,
    pub total: u64,
}

impl CohereModelStatus {
    pub fn is_installed(self) -> bool {
        self.bytes == self.total
    }

    /// 0…1.
    pub fn fraction(self) -> f64 {
        self.bytes as f64 / self.total as f64
    }
}

/// The three files of Cohere Transcribe 2, in one folder.
#[derive(Debug, Clone)]
pub struct CohereModel {
    folder: PathBuf,
}

impl CohereModel {
    /// The languages the model knows.
    pub const LANGUAGES: [&'static str; 14] = LANGUAGES;

    /// The one the provider uses.
    pub fn of_this_mac() -> Result<Self, String> {
        Ok(Self::in_folder(model_files::folder()?))
    }

    pub fn in_folder(folder: PathBuf) -> Self {
        CohereModel { folder }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn status(&self) -> CohereModelStatus {
        CohereModelStatus {
            bytes: ALL.iter().map(|file| file.bytes_in(&self.folder)).sum(),
            total: ALL.iter().map(|file| file.size).sum(),
        }
    }

    /// Downloads what is missing; an interrupted download goes on.
    pub fn download(&self, cancel: &CancelFlag, report: &mut dyn FnMut(&str)) -> Result<(), String> {
        for file in ALL {
            file.ensure(&self.folder, Some(cancel), report)?;
        }
        Ok(())
    }

    /// Removes the files. A transcription that runs keeps the model it has loaded.
    pub fn remove(&self) -> Result<(), String> {
        model_files::remove(&ALL, &self.folder)?;
        cohere_transcribe_provider::unload();
        Ok(())
    }

    /// Why the model cannot transcribe these languages, if it cannot.
    pub fn languages_error(languages: &[String]) -> Option<String> {
        CohereTranscribeProvider::known_languages(languages).err().map(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_folder_has_nothing_of_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let status = CohereModel::in_folder(dir.path().join("Models")).status();
        assert_eq!((status.bytes, status.is_installed(), status.fraction()), (0, false, 0.0));
        assert_eq!(status.total, 2_380_296_544);
    }
}
