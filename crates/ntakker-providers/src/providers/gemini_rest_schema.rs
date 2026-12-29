//! Port of `Sources/NtakkerCore/Transcription/Providers/GeminiRESTSchema.swift`.
//!
//! The request is written as `JSONEncoder` writes it (default options): no
//! white space, `/` escaped as `\/`, the temperature `0.0` as `0`. Swift's
//! encoder orders the members of each object by a per-process hash seed, so
//! their order differs from run to run; here it is always the order of the
//! Swift declarations.

use serde_json::Value;

use crate::providers::json_decoding::{self as json, Decoded};

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub contents: Vec<Content>,
    pub generation_config: GenerationConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    InlineAudio { mime_type: String, base64_data: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GenerationConfig {
    pub temperature: f64,
    pub candidate_count: i64,
}

impl Request {
    /// `try JSONEncoder().encode(request)`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        out.push_str("{\"contents\":[");
        for (i, content) in self.contents.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"parts\":[");
            for (j, part) in content.parts.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                match part {
                    Part::Text(text) => {
                        out.push_str("{\"text\":");
                        push_json_string(&mut out, text);
                        out.push('}');
                    }
                    Part::InlineAudio { mime_type, base64_data } => {
                        out.push_str("{\"inlineData\":{\"mimeType\":");
                        push_json_string(&mut out, mime_type);
                        out.push_str(",\"data\":");
                        push_json_string(&mut out, base64_data);
                        out.push_str("}}");
                    }
                }
            }
            out.push_str("]}");
        }
        out.push_str("],\"generationConfig\":{\"temperature\":");
        out.push_str(&json_encoder_double(self.generation_config.temperature));
        out.push_str(",\"candidateCount\":");
        out.push_str(&self.generation_config.candidate_count.to_string());
        out.push_str("}}");
        out.into_bytes()
    }
}

/// A string as `JSONEncoder` writes it: `"`, `\` and `/` escaped with a
/// backslash, the control characters as `\b \f \n \r \t` or `\u00XX`,
/// everything else as it is.
fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A `Double` as `JSONEncoder` writes it: Swift's description, without a
/// trailing `.0`.
fn json_encoder_double(value: f64) -> String {
    let text = ntakker_core::foundation::double_description(value);
    match text.strip_suffix(".0") {
        Some(whole) => whole.to_string(),
        None => text,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub candidates: Option<Vec<Candidate>>,
    pub error: Option<ErrorDetail>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub content: Option<ResponseContent>,
}

/// Swift `GeminiREST.Response.Content`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponseContent {
    pub parts: Option<Vec<ResponsePart>>,
}

/// Swift `GeminiREST.Response.Part`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponsePart {
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ErrorDetail {
    pub code: Option<i64>,
    pub message: Option<String>,
    pub status: Option<String>,
}

impl Response {
    /// `try JSONDecoder().decode(GeminiREST.Response.self, from: data)`.
    pub fn decode(data: &[u8]) -> Decoded<Response> {
        let value = json::parse(data)?;
        let map = json::keyed(&value)?;
        Ok(Response {
            candidates: json::decode_array_if_present(map, "candidates", decode_candidate)?,
            error: json::decode_nested_if_present(map, "error", decode_error_detail)?,
        })
    }
}

fn decode_candidate(value: &Value) -> Decoded<Candidate> {
    let map = json::keyed(value)?;
    Ok(Candidate { content: json::decode_nested_if_present(map, "content", decode_content)? })
}

fn decode_content(value: &Value) -> Decoded<ResponseContent> {
    let map = json::keyed(value)?;
    Ok(ResponseContent { parts: json::decode_array_if_present(map, "parts", decode_part)? })
}

fn decode_part(value: &Value) -> Decoded<ResponsePart> {
    let map = json::keyed(value)?;
    Ok(ResponsePart { text: json::decode_string_if_present(map, "text")? })
}

fn decode_error_detail(value: &Value) -> Decoded<ErrorDetail> {
    let map = json::keyed(value)?;
    Ok(ErrorDetail {
        code: json::decode_int_if_present(map, "code")?,
        message: json::decode_string_if_present(map, "message")?,
        status: json::decode_string_if_present(map, "status")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::json_decoding::DecodingError;

    #[test]
    fn request_bytes() {
        let request = Request {
            contents: vec![Content {
                parts: vec![
                    Part::Text("say \"hi\"\n/now\\".to_string()),
                    Part::InlineAudio { mime_type: "audio/wav".to_string(), base64_data: "UklG/+A=".to_string() },
                ],
            }],
            generation_config: GenerationConfig { temperature: 0.0, candidate_count: 1 },
        };
        assert_eq!(
            String::from_utf8(request.encode()).unwrap(),
            r#"{"contents":[{"parts":[{"text":"say \"hi\"\n\/now\\"},{"inlineData":{"mimeType":"audio\/wav","data":"UklG\/+A="}}]}],"generationConfig":{"temperature":0,"candidateCount":1}}"#
        );
    }

    #[test]
    fn doubles_as_json_encoder_writes_them() {
        assert_eq!(json_encoder_double(0.0), "0");
        assert_eq!(json_encoder_double(1.0), "1");
        assert_eq!(json_encoder_double(0.25), "0.25");
    }

    #[test]
    fn response_with_text() {
        let response =
            Response::decode(br#"{"candidates":[{"content":{"parts":[{"text":"hello"}],"role":"model"}}]}"#).unwrap();
        let text = response.candidates.unwrap()[0].content.as_ref().unwrap().parts.as_ref().unwrap()[0].text.clone();
        assert_eq!(text.as_deref(), Some("hello"));
    }

    #[test]
    fn response_shapes() {
        assert_eq!(Response::decode(b"{}").unwrap(), Response { candidates: None, error: None });
        assert_eq!(Response::decode(b"[]").unwrap_err(), DecodingError::TypeMismatch);
        assert_eq!(Response::decode(b"nope").unwrap_err(), DecodingError::DataCorrupted);
        assert_eq!(Response::decode(br#"{"candidates":{}}"#).unwrap_err(), DecodingError::TypeMismatch);
        assert_eq!(Response::decode(br#"{"candidates":[null]}"#).unwrap_err(), DecodingError::ValueNotFound);
        let error = Response::decode(br#"{"error":{"code":404,"message":"m","status":"NOT_FOUND"}}"#).unwrap();
        assert_eq!(
            error.error,
            Some(ErrorDetail { code: Some(404), message: Some("m".into()), status: Some("NOT_FOUND".into()) })
        );
        assert_eq!(Response::decode(br#"{"error":{"code":"404"}}"#).unwrap_err(), DecodingError::TypeMismatch);
    }
}
