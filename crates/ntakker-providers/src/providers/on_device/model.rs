//! The model on this Mac as Settings shows it: whether it is there, its
//! download ahead of the first use, and its removal.

use std::path::{Path, PathBuf};

use ntakker_core::CancelFlag;

use super::on_device_transcribe_provider::{self, OnDeviceTranscribeProvider};
use super::model_files;

/// The models that transcribe on this Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OnDeviceModelKind {
    Cohere,
    Whisper,
}

impl OnDeviceModelKind {
    pub const ALL: [Self; 2] = [Self::Cohere, Self::Whisper];

    /// The provider's id.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Cohere => "cohere",
            Self::Whisper => "whisper",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|model| model.id() == id)
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Cohere => "Cohere Transcribe 2",
            Self::Whisper => "Whisper Large v3 Turbo",
        }
    }

    /// The languages it knows.
    pub const fn languages(self) -> &'static [&'static str] {
        match self {
            Self::Cohere => &["el", "en", "de", "fr", "it", "es", "pt", "nl", "pl", "ar", "zh", "ja", "ko", "vi"],
            Self::Whisper => &WHISPER_LANGUAGES,
        }
    }
}

const WHISPER_LANGUAGES: [&str; 100] = [
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it", "id", "hi",
    "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la",
    "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn", "et", "mk", "br", "eu", "is", "hy",
    "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be",
    "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo", "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl",
    "mg", "as", "tt", "haw", "ln", "ha", "ba", "jw", "su", "yue",
];

/// What of the model is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnDeviceModelStatus {
    pub bytes: u64,
    pub total: u64,
}

impl OnDeviceModelStatus {
    pub fn is_installed(self) -> bool {
        self.bytes == self.total
    }

    /// 0…1.
    pub fn fraction(self) -> f64 {
        self.bytes as f64 / self.total as f64
    }
}

/// The three files of a model, in one folder.
#[derive(Debug, Clone)]
pub struct OnDeviceModel {
    kind: OnDeviceModelKind,
    folder: PathBuf,
}

impl OnDeviceModel {
    /// The one the provider uses.
    pub fn of_this_mac(kind: OnDeviceModelKind) -> Result<Self, String> {
        Ok(Self::in_folder(kind, model_files::folder()?))
    }

    pub fn in_folder(kind: OnDeviceModelKind, folder: PathBuf) -> Self {
        OnDeviceModel { kind, folder }
    }

    pub fn kind(&self) -> OnDeviceModelKind {
        self.kind
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn status(&self) -> OnDeviceModelStatus {
        OnDeviceModelStatus {
            bytes: model_files::files(self.kind).iter().map(|file| file.bytes_in(&self.folder)).sum(),
            total: model_files::files(self.kind).iter().map(|file| file.size).sum(),
        }
    }

    /// Downloads what is missing; an interrupted download goes on.
    pub fn download(&self, cancel: &CancelFlag, report: &mut dyn FnMut(&str)) -> Result<(), String> {
        for file in model_files::files(self.kind) {
            file.ensure(&self.folder, Some(cancel), report)?;
        }
        Ok(())
    }

    /// Removes the files. A transcription that runs keeps the model it has loaded.
    pub fn remove(&self) -> Result<(), String> {
        model_files::remove_model(self.kind, &self.folder)?;
        on_device_transcribe_provider::unload();
        Ok(())
    }

    /// Why the model cannot transcribe these languages, if it cannot.
    pub fn languages_error(kind: OnDeviceModelKind, languages: &[String]) -> Option<String> {
        OnDeviceTranscribeProvider::known_languages(kind, languages).err().map(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_folder_has_nothing_of_the_model() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, total) in [(OnDeviceModelKind::Cohere, 2_380_296_544), (OnDeviceModelKind::Whisper, 1_652_489_963)] {
            let status = OnDeviceModel::in_folder(kind, dir.path().join("Models")).status();
            assert_eq!((status.bytes, status.is_installed(), status.fraction()), (0, false, 0.0));
            assert_eq!(status.total, total);
        }
    }

    #[test]
    fn what_both_models_need_stays_until_the_last_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let model = |kind| OnDeviceModel::in_folder(kind, dir.path().to_path_buf());
        for file in OnDeviceModelKind::ALL.into_iter().flat_map(model_files::files) {
            std::fs::File::create(dir.path().join(file.name)).unwrap().set_len(file.size).unwrap();
        }
        // Another test may be downloading: one of the two at a time.
        let remove = |kind| {
            while let Err(why) = model(kind).remove() {
                assert_eq!(why, "the model is being downloaded");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        remove(OnDeviceModelKind::Cohere);
        assert!(!model(OnDeviceModelKind::Cohere).status().is_installed());
        assert!(model(OnDeviceModelKind::Whisper).status().is_installed());
        remove(OnDeviceModelKind::Whisper);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
