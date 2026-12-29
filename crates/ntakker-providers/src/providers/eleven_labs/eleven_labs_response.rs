//! Port of `Sources/NtakkerCore/Transcription/Providers/ElevenLabs/ElevenLabsResponse.swift`
//! — plan-007 Phase B §B.5.

use serde_json::Value;

use crate::providers::json_decoding::{self as json, Decoded};

/// `SpeechToTextChunkResponseModel` per research §6.1. The provider only
/// requires `text` to satisfy the `TranscriptionProvider::transcribe`
/// contract, but the optional `words[]` payload is decoded so the
/// diarization-aware output can pivot off the same struct.
///
/// Multi-channel (`MultichannelSpeechToTextResponseModel`) and webhook
/// (`SpeechToTextWebhookResponseModel`) variants are NOT decoded here;
/// `use_multi_channel` and `webhook` are not requested in v1.
#[derive(Debug, Clone, PartialEq)]
pub struct ElevenLabsResponse {
    pub language_code: Option<String>,
    pub language_probability: Option<f64>,
    pub text: String,
    pub words: Option<Vec<Word>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// "word" | "spacing" | "audio_event"
    pub r#type: String,
    /// present when diarize=true
    pub speaker_id: Option<String>,
}

impl ElevenLabsResponse {
    /// `try JSONDecoder().decode(ElevenLabsResponse.self, from: data)`.
    pub fn decode(data: &[u8]) -> Decoded<ElevenLabsResponse> {
        let value = json::parse(data)?;
        let map = json::keyed(&value)?;
        Ok(ElevenLabsResponse {
            language_code: json::decode_string_if_present(map, "language_code")?,
            language_probability: json::decode_double_if_present(map, "language_probability")?,
            text: json::decode_string(map, "text")?,
            words: json::decode_array_if_present(map, "words", decode_word)?,
        })
    }
}

fn decode_word(value: &Value) -> Decoded<Word> {
    let map = json::keyed(value)?;
    Ok(Word {
        text: json::decode_string(map, "text")?,
        start: json::decode_double(map, "start")?,
        end: json::decode_double(map, "end")?,
        r#type: json::decode_string(map, "type")?,
        speaker_id: json::decode_string_if_present(map, "speaker_id")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::json_decoding::DecodingError;

    #[test]
    fn decodes_words() {
        let response = ElevenLabsResponse::decode(
            br#"{"language_code":"el","language_probability":0.98,"text":"Hi.","words":[{"text":"Hi.","start":0,"end":0.4,"type":"word","speaker_id":"speaker_0","logprob":-0.1}]}"#,
        )
        .unwrap();
        assert_eq!(response.language_code.as_deref(), Some("el"));
        assert_eq!(response.language_probability, Some(0.98));
        let words = response.words.unwrap();
        assert_eq!(words[0].start, 0.0);
        assert_eq!(words[0].speaker_id.as_deref(), Some("speaker_0"));
    }

    #[test]
    fn failures() {
        assert_eq!(ElevenLabsResponse::decode(b"{}").unwrap_err(), DecodingError::KeyNotFound);
        assert_eq!(ElevenLabsResponse::decode(br#"{"text":null}"#).unwrap_err(), DecodingError::ValueNotFound);
        assert_eq!(
            ElevenLabsResponse::decode(br#"{"text":"t","words":[{"text":"a","start":0,"type":"word"}]}"#).unwrap_err(),
            DecodingError::KeyNotFound
        );
        assert_eq!(
            ElevenLabsResponse::decode(br#"{"language_code":1,"text":"t"}"#).unwrap_err(),
            DecodingError::TypeMismatch
        );
        assert!(ElevenLabsResponse::decode(br#"{"text":"t","words":null}"#).unwrap().words.is_none());
    }
}
