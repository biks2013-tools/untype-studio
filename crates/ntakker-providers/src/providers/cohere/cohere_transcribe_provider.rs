//! `TranscriptionProvider` over Cohere Transcribe 2 (2B parameters, 14
//! languages), on this Mac. The first use downloads 2.4 GB.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ntakker_core::{
    AnyError, CancelFlag, ChunkPolicy, NtakkerError, SourceTag, StreamingTranscriptionSession, TranscriptionMode,
    TranscriptionOptions, TranscriptionProvider,
};

use super::engine::CohereEngine;
use super::{language_runs, model_files};
use crate::providers::on_device_model_cache::{CachedInferenceEngine, OnDeviceModelCache};
use crate::providers::swift_strings::strip_bcp47_region;

/// The languages of the model.
pub const LANGUAGES: [&str; 14] = ["el", "en", "de", "fr", "it", "es", "pt", "nl", "pl", "ar", "zh", "ja", "ko", "vi"];

type Cache = OnDeviceModelCache<Mutex<CohereEngine>, String>;

/// One engine per process, dropped after ten minutes without use.
fn cache() -> &'static Cache {
    static SHARED: OnceLock<Cache> = OnceLock::new();
    SHARED.get_or_init(|| Cache::new(Cache::DEFAULT_IDLE_EVICTION))
}

/// Lets go of the engine; it is unloaded once nobody uses it.
pub(super) fn unload() {
    cache().clear();
}

pub struct CohereTranscribeProvider {
    /// The languages expected, the main one first; empty when not said.
    languages: Vec<String>,
    folder: PathBuf,
    cancel: Option<CancelFlag>,
}

impl CohereTranscribeProvider {
    pub const ID: &'static str = "cohere";
    pub const DISPLAY_NAME: &'static str = "Cohere Transcribe 2";

    /// Lines of about 12 s; the model hears at most 35 s at once.
    pub const CHUNKING: ChunkPolicy = ChunkPolicy::SilenceCut { target_seconds: 12.0, max_seconds: 28.0 };

    /// `languages`: `el`, `en-US`, …, the main one first. Fails for one the
    /// model does not know.
    pub fn new(languages: &[String], cancel: Option<CancelFlag>) -> Result<Self, NtakkerError> {
        let folder = model_files::folder().map_err(unavailable)?;
        Ok(CohereTranscribeProvider { languages: Self::known_languages(languages)?, folder, cancel })
    }

    pub(super) fn known_languages(hints: &[String]) -> Result<Vec<String>, NtakkerError> {
        let mut known: Vec<String> = Vec::new();
        for hint in hints {
            let Some(code) = strip_bcp47_region(hint) else { continue };
            if !LANGUAGES.contains(&code.as_str()) {
                return Err(NtakkerError::TranscriptionConfigConflict {
                    reason: format!("{} does not know the language '{hint}' (it knows: {})", Self::DISPLAY_NAME, LANGUAGES.join(", ")),
                });
            }
            if !known.contains(&code) {
                known.push(code);
            }
        }
        Ok(known)
    }

    fn engine(&self, report: &mut dyn FnMut(&str)) -> Result<Arc<CachedInferenceEngine<Mutex<CohereEngine>>>, NtakkerError> {
        cache()
            .engine(Self::ID, || CohereEngine::load(&self.folder, self.cancel.as_ref(), report).map(Mutex::new))
            .map_err(unavailable)
    }
}

fn unavailable(why: String) -> NtakkerError {
    NtakkerError::TranscriptionProviderUnavailable { reason: format!("{}: {why}", CohereTranscribeProvider::DISPLAY_NAME) }
}

impl TranscriptionProvider for CohereTranscribeProvider {
    fn id(&self) -> &str {
        Self::ID
    }

    fn display_name(&self) -> &str {
        Self::DISPLAY_NAME
    }

    fn supported_modes(&self) -> HashSet<TranscriptionMode> {
        HashSet::from([TranscriptionMode::Batch])
    }

    /// The languages are those the provider was made with. A chunk takes a
    /// fraction of a second, so a cancelled run stops between chunks.
    fn transcribe(&self, samples: &[f32], _source: SourceTag, _options: &TranscriptionOptions) -> Result<String, AnyError> {
        let loaded = self.engine(&mut |_| {})?;
        let _turn = loaded.gate.acquire();
        let mut engine = loaded.engine.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(language_runs::transcribe(&mut *engine, samples, &self.languages).map_err(unavailable)?)
    }

    fn open_streaming_session(
        &self,
        _source: SourceTag,
        _options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Err(Box::new(NtakkerError::TranscriptionConfigConflict {
            reason: format!("{} transcribes recordings only", Self::DISPLAY_NAME),
        }))
    }

    fn prepare(&self) -> Result<(), AnyError> {
        self.prepare_reporting(&mut |_| {})
    }

    fn prepare_reporting(&self, report: &mut dyn FnMut(&str)) -> Result<(), AnyError> {
        self.engine(report)?;
        Ok(())
    }

    fn chunk_policy(&self) -> ChunkPolicy {
        Self::CHUNKING
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_lose_their_region_and_keep_their_order() {
        let known = |list: &[&str]| {
            CohereTranscribeProvider::known_languages(&list.iter().map(|l| l.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(known(&["el-GR", " EN_us", "en", ""]).unwrap(), ["el", "en"]);
        assert!(known(&[]).unwrap().is_empty());
        let error = known(&["el", "tr"]).unwrap_err().to_string();
        assert!(error.contains("does not know the language 'tr' (it knows: el, en, "), "{error}");
    }
}
