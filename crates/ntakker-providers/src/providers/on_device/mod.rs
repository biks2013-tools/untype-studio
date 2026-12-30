//! Cohere Transcribe 2 and Whisper Large v3 Turbo on this Mac, through
//! transcribe.cpp. No Swift file is behind this module: ntakker does not have
//! the providers (added on 2026-12-30, `docs/plans/plan-001-cohere-transcribe.md`,
//! `docs/plans/plan-002-whisper.md`).

pub mod on_device_transcribe_provider;
pub(crate) mod engine;
pub(crate) mod language_runs;
pub mod model;
pub(crate) mod model_files;
