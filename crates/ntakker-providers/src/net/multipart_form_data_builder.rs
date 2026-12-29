//! Port of `Sources/NtakkerCore/Transcription/Net/MultipartFormDataBuilder.swift`
//! — plan-007 Phase 0 / Task 0.5.
//!
//! Foundation-only multipart/form-data body builder shared between the
//! Azure OpenAI batch provider (Phase A1) and the ElevenLabs provider
//! (Phase B). Vendor SDKs would buy nothing here — both endpoints accept a
//! vanilla multipart POST returning JSON.
//!
//! Design (plan-007 §3.2): a value type. The few interesting differences
//! between providers (URL template, auth header, field set, response
//! decode, error envelope) all live in each provider's own type; this
//! helper only owns the body bytes.

use ntakker_core::Uuid;

/// Accumulates `multipart/form-data` parts and emits the final
/// `(content_type, body)` pair. Used by `AzureOpenAITranscriptionProvider`
/// and `ElevenLabsTranscriptionProvider`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartFormDataBuilder {
    /// The boundary marker used to delimit parts. Defaults to a
    /// UUID-suffixed value so distinct request bodies never collide (the
    /// constant prefix `NtakkerBoundary-` is intentional — it makes
    /// assertions on recorded requests easier to grep for).
    pub boundary: String,

    /// Accumulated body bytes. Mutated by `append_*`; finalised (with the
    /// closing boundary line) by `build()`.
    body: Vec<u8>,
}

impl Default for MultipartFormDataBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MultipartFormDataBuilder {
    /// `MultipartFormDataBuilder()`: the boundary
    /// `NtakkerBoundary-<UUID().uuidString>`.
    pub fn new() -> Self {
        Self::with_boundary(format!("NtakkerBoundary-{}", Uuid::new().uuid_string()))
    }

    /// `MultipartFormDataBuilder(boundary:)`.
    pub fn with_boundary(boundary: impl Into<String>) -> Self {
        MultipartFormDataBuilder { boundary: boundary.into(), body: Vec::new() }
    }

    // MARK: - Appending parts

    /// Append a text field. Escapes nothing — callers MUST pass values
    /// that are valid in a `multipart/form-data` text part (the underlying
    /// RFC 7578 only forbids embedded `\r\n--{boundary}`, which would never
    /// appear in a sane field value).
    pub fn append_field(&mut self, name: &str, value: &str) {
        self.body.extend_from_slice(&self.boundary_delimiter());
        self.body.extend_from_slice(&header_line(&format!("Content-Disposition: form-data; name=\"{name}\"")));
        self.body.extend_from_slice(CRLF);
        self.body.extend_from_slice(value.as_bytes());
        self.body.extend_from_slice(CRLF);
    }

    /// Append a file field carrying binary data with an explicit MIME type
    /// and a server-visible filename (only used for diagnostics on the
    /// vendor side).
    pub fn append_file(&mut self, name: &str, file_named: &str, mime_type: &str, data: &[u8]) {
        self.body.extend_from_slice(&self.boundary_delimiter());
        self.body.extend_from_slice(&header_line(&format!(
            "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_named}\""
        )));
        self.body.extend_from_slice(&header_line(&format!("Content-Type: {mime_type}")));
        self.body.extend_from_slice(CRLF);
        self.body.extend_from_slice(data);
        self.body.extend_from_slice(CRLF);
    }

    // MARK: - Finalising

    /// Returns the final `Content-Type` header value (including the
    /// boundary) and the request body. Calling `build()` does not
    /// invalidate the builder — repeated calls produce the same bytes
    /// (idempotent).
    pub fn build(&self) -> (String, Vec<u8>) {
        let mut finished = self.body.clone();
        finished.extend_from_slice(&self.closing_boundary());
        (format!("multipart/form-data; boundary={}", self.boundary), finished)
    }

    // MARK: - Internals

    fn boundary_delimiter(&self) -> Vec<u8> {
        format!("--{}\r\n", self.boundary).into_bytes()
    }

    fn closing_boundary(&self) -> Vec<u8> {
        format!("--{}--\r\n", self.boundary).into_bytes()
    }
}

const CRLF: &[u8] = b"\r\n";

fn header_line(value: &str) -> Vec<u8> {
    format!("{value}\r\n").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_boundary_shape() {
        let builder = MultipartFormDataBuilder::new();
        let uuid = builder.boundary.strip_prefix("NtakkerBoundary-").expect("prefix");
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid, uuid.to_uppercase());
        assert!(Uuid::from_uuid_string(uuid).is_some());
        assert_ne!(builder.boundary, MultipartFormDataBuilder::new().boundary);
    }

    #[test]
    fn body_bytes() {
        let mut multipart = MultipartFormDataBuilder::with_boundary("B");
        multipart.append_field("model", "scribe_v2");
        multipart.append_file("file", "audio.wav", "audio/wav", &[1, 2, 3]);
        let (content_type, body) = multipart.build();
        assert_eq!(content_type, "multipart/form-data; boundary=B");
        let mut expected = Vec::new();
        expected.extend_from_slice(b"--B\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nscribe_v2\r\n");
        expected.extend_from_slice(
            b"--B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
        );
        expected.extend_from_slice(&[1, 2, 3]);
        expected.extend_from_slice(b"\r\n--B--\r\n");
        assert_eq!(body, expected);
        // build() is idempotent.
        assert_eq!(multipart.build().1, expected);
    }

    #[test]
    fn empty_builder_is_only_the_closing_boundary() {
        let (_, body) = MultipartFormDataBuilder::with_boundary("X").build();
        assert_eq!(body, b"--X--\r\n");
    }
}
