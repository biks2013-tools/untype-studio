# Plan 001 — Cohere Transcribe 2 for re-transcription on this Mac

2026-12-30. Status: done.

## Why

Request: the best current model that understands Greek and English together, running locally, in place of Whisper and Parakeet. Cohere Transcribe 2 (2B parameters, 14 languages, Apache 2.0, released in December 2026) was measured on this Mac (M5 Max) against what the app has.

Errors, % of words (accents, case and punctuation ignored; numbers written differently count as errors):

| | Greek | English terms in Greek | Speed |
|---|---|---|---|
| Cohere Transcribe 2, 8 bit | 4.8 | 1.6 | ~100× |
| WhisperKit large-v3 626 MB, hint `el` | 15.2 | 7.8 | ~10× |
| Qwen3-ASR 1.7B, 8 bit | 30.7 | 41.4 | ~16× |
| Parakeet v3 | 35.7 | 68.0 | ~185× |

Greek: 100 clips of FLEURS (read speech). Terms: 12 sentences spoken by macOS's Greek voice.

## The defect and what is done about it

After a Greek sentence, a whole English one in the same piece of audio is often left out without a sign (28 of 40 clips). `crates/ntakker-providers/src/providers/cohere/language_runs.rs`:

1. Silero VAD finds the speech, on a copy of the audio with even loudness (quiet speakers were missed otherwise).
2. VoxLingua107 recognises the language of each stretch, among the languages given; the audio is cut where it changes. Another language than the first given needs a probability of 0.97.
3. Each run is transcribed in its language.
4. Speech for which no word came back (from the word times) is transcribed again, alone.

The values were chosen on 152 clips, then checked once on 219 unseen ones:

| | Greek | English | en→el | no pause | ±12 dB | 4 changes | terms (50) |
|---|---|---|---|---|---|---|---|
| WhisperKit, hint `el` | 13.5 | 82.1 | 60.3 | 51.8 | 50.0 | 52.2 | 2.9 |
| Cohere alone, `el` | 2.7 | 5.4 | 45.4 | 44.7 | 37.8 | 46.0 | 5.1 |
| Cohere as built | 2.7 | 4.8 | 3.6 | 8.7 | 9.5 | 8.2 | 5.1 |

No Greek clip was taken for English. A recording of 38 minutes made of the same clips (without the English-only ones), through `Retranscriber::run`: 7.9 %, in 35 s.

The programs are in `test_scripts/cohere-benchmark`.

## Decisions

- **transcribe.cpp**, through its Rust crate `transcribe-cpp`: no Swift, and the two helper models run in it too.
- **Provider id `cohere`, of this app only.** The core's enum of providers and the settings file are not touched: `UNTYPE_STUDIO_TRANSCRIBE` is for live transcription. The retranscriber makes the provider itself.
- **No options.** (From 0.12.0 Settings has a pane that shows, downloads and removes the model.) The model, its revision and its SHA-256 are fixed in `model_files.rs`. It is downloaded the first time to `~/Library/Application Support/untype-studio/Models` (2.4 GB), as WhisperKit and Parakeet do.
- **Languages** come from the Re-transcribe tab, else from `UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE`; the first is the main one. None: all 14 are looked for, a little less exact.
- **Unloading at the end of the process**: the library aborts when a model is still loaded then (`engine.rs`).

## After the trial (2026-12-30)

The user tried it on real meetings and was satisfied. WhisperKit, Parakeet and `bridge/ondevice-bridge`, the last Swift of the app, were removed; released as 0.11.0. The numbers above can only be measured again with a version before that.
