//! Port of `Sources/NtakkerCore/Transcription/Providers/Azure/AzureOpenAIResponse.swift`
//! — plan-007 Phase A1 §A.5.
//!
//! `gpt-4o-mini-transcribe` only supports `response_format=json` and
//! `response_format=text` (research §4). v1 always requests `json` so the
//! response shape is the small `{ "text": "..." }` envelope.
//! `verbose_json`, `srt`, and `vtt` are rejected by the model with HTTP 400
//! and are NEVER requested.

use crate::providers::json_decoding::{self as json, Decoded};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AzureOpenAIResponse {
    pub text: String,
}

impl AzureOpenAIResponse {
    /// `try JSONDecoder().decode(AzureOpenAIResponse.self, from: data)`.
    pub fn decode(data: &[u8]) -> Decoded<AzureOpenAIResponse> {
        let value = json::parse(data)?;
        let map = json::keyed(&value)?;
        Ok(AzureOpenAIResponse { text: json::decode_string(map, "text")? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_text_envelope() {
        assert_eq!(AzureOpenAIResponse::decode(br#"{"text":" hi ","usage":{}}"#).unwrap().text, " hi ");
        assert!(AzureOpenAIResponse::decode(b"{}").is_err());
        assert!(AzureOpenAIResponse::decode(br#"{"text":null}"#).is_err());
        assert!(AzureOpenAIResponse::decode(br#"{"text":1}"#).is_err());
        assert!(AzureOpenAIResponse::decode(b"hi").is_err());
    }
}
