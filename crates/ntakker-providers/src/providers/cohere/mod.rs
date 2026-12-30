//! Cohere Transcribe 2 on this Mac, through transcribe.cpp. No Swift file is
//! behind this module: ntakker does not have the provider (added on
//! 2026-12-30, `docs/plans/plan-001-cohere-transcribe.md`).

pub mod cohere_transcribe_provider;
pub(crate) mod engine;
pub(crate) mod language_runs;
pub mod model;
pub(crate) mod model_files;
