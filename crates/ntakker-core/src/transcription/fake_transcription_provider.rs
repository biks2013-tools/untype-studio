//! Port of `Sources/NtakkerCore/Transcription/FakeTranscriptionProvider.swift`.
//!
//! Deterministic test-only provider, living in production code so that
//! every test target can use it.
//!
//! The fake walks a script of canned strings: each call to `transcribe`
//! returns the next item from `script` (round-robin once exhausted). The
//! Swift type is an actor; here the state sits behind a mutex.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::errors::ntakker_error::NtakkerError;
use crate::foundation::AnyError;
use crate::transcription::source_tag::SourceTag;
use crate::transcription::streaming_transcription_session::{StreamingTranscriptionSession, TranscriptionMode};
use crate::transcription::transcription_options::TranscriptionOptions;
use crate::transcription::transcription_provider::TranscriptionProvider;

struct State {
    script: Vec<String>,
    cursor: usize,
    received_call_count: i64,
    last_samples: Vec<f32>,
    last_source: SourceTag,
}

/// In-process fake for tests. Returns canned text: a deterministic
/// round-robin pulled from `script` (one item per call).
pub struct FakeTranscriptionProvider {
    state: Mutex<State>,
}

impl Default for FakeTranscriptionProvider {
    /// `FakeTranscriptionProvider()`: the script `["hello world"]`.
    fn default() -> Self {
        Self::new(vec!["hello world".to_string()])
    }
}

impl FakeTranscriptionProvider {
    pub fn new(script: Vec<String>) -> Self {
        FakeTranscriptionProvider {
            state: Mutex::new(State {
                script,
                cursor: 0,
                received_call_count: 0,
                last_samples: Vec::new(),
                last_source: SourceTag::Microphone,
            }),
        }
    }

    pub fn received_call_count(&self) -> i64 {
        self.state.lock().expect("fake provider state").received_call_count
    }

    pub fn last_samples(&self) -> Vec<f32> {
        self.state.lock().expect("fake provider state").last_samples.clone()
    }

    pub fn last_source(&self) -> SourceTag {
        self.state.lock().expect("fake provider state").last_source
    }

    pub fn set_script(&self, script: Vec<String>) {
        let mut state = self.state.lock().expect("fake provider state");
        state.script = script;
        state.cursor = 0;
    }
}

impl TranscriptionProvider for FakeTranscriptionProvider {
    fn id(&self) -> &str {
        "fake"
    }

    fn display_name(&self) -> &str {
        "Fake"
    }

    fn supported_modes(&self) -> HashSet<TranscriptionMode> {
        HashSet::from([TranscriptionMode::Batch])
    }

    fn transcribe(&self, samples: &[f32], source: SourceTag, _options: &TranscriptionOptions) -> Result<String, AnyError> {
        let mut state = self.state.lock().expect("fake provider state");
        state.received_call_count += 1;
        state.last_samples = samples.to_vec();
        state.last_source = source;
        if state.script.is_empty() {
            return Ok(String::new());
        }
        let text = state.script[state.cursor % state.script.len()].clone();
        state.cursor += 1;
        Ok(text)
    }

    /// `FakeTranscriptionProvider` is batch-only. Any attempt to open a
    /// streaming session here surfaces a configuration-conflict error so
    /// the misconfiguration is loud.
    fn open_streaming_session(
        &self,
        _source: SourceTag,
        _options: &TranscriptionOptions,
    ) -> Result<Box<dyn StreamingTranscriptionSession>, AnyError> {
        Err(Box::new(NtakkerError::TranscriptionConfigConflict {
            reason: "FakeTranscriptionProvider does not support streaming mode".to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcription::source_buffer::ChunkPolicy;

    fn options() -> TranscriptionOptions {
        TranscriptionOptions::new("fake", None, None, Vec::new(), None, None)
    }

    #[test]
    fn round_robin_script() {
        let fake = FakeTranscriptionProvider::new(vec!["a".into(), "b".into()]);
        let texts: Vec<String> =
            (0..5).map(|_| fake.transcribe(&[0.5, -0.5], SourceTag::System, &options()).unwrap()).collect();
        assert_eq!(texts, ["a", "b", "a", "b", "a"]);
        assert_eq!(fake.received_call_count(), 5);
        assert_eq!(fake.last_samples(), vec![0.5, -0.5]);
        assert_eq!(fake.last_source(), SourceTag::System);
        fake.set_script(vec!["z".into()]);
        assert_eq!(fake.transcribe(&[], SourceTag::Microphone, &options()).unwrap(), "z");
        fake.set_script(Vec::new());
        assert_eq!(fake.transcribe(&[], SourceTag::Microphone, &options()).unwrap(), "");
        assert_eq!(fake.received_call_count(), 7);
    }

    #[test]
    fn defaults() {
        let fake = FakeTranscriptionProvider::default();
        assert_eq!(fake.id(), "fake");
        assert_eq!(fake.display_name(), "Fake");
        assert_eq!(fake.supported_modes(), HashSet::from([TranscriptionMode::Batch]));
        assert_eq!(fake.last_source(), SourceTag::Microphone);
        assert_eq!(fake.chunk_policy(), ChunkPolicy::DrainAll);
        fake.prepare().unwrap();
        assert_eq!(fake.transcribe(&[], SourceTag::System, &options()).unwrap(), "hello world");
        let err = fake.open_streaming_session(SourceTag::System, &options()).err().unwrap();
        assert_eq!(
            err.to_string(),
            "transcription configuration conflict: FakeTranscriptionProvider does not support streaming mode"
        );
    }
}
