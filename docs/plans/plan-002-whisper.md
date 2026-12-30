# Plan 002 — Whisper Large v3 Turbo for re-transcription on this Mac

2026-12-30. Status: built; the user's trial is open.

## Why

Request: the Whisper Large v3 that the user runs with whisper.cpp, as a second model on this Mac beside Cohere Transcribe 2, in untype and here.

## What

- Provider id `whisper`, of this app only, second in the Re-transcribe tab, with its own pane in Settings. `cohere` stays the default. Languages: 100; the field is the same for both models.
- The model is whisper.cpp's own file, `ggml-large-v3-turbo.bin` (OpenAI, MIT; 1.6 GB), read by transcribe.cpp directly: no server. Address and SHA-256 are fixed in `model_files.rs`. A file that is in `~/whisper-models` is copied (a clone, no room taken on one volume) and checked, not downloaded.
- The two models share the files that find speech and its language; they stay until the last model is removed.
- `providers/cohere` became `providers/on_device`; the kind of model is `OnDeviceModelKind`.

## Whisper's defects and what is done about them

1. For silence it writes the credits of subtitles ("Υπότιτλοι AUTHORWAVE"): it is not given audio without speech.
2. It leaves out sentences around a pause, and writes the same credits in place of speech. So it is asked for the times of its sentences, and speech without words is heard again, as for Cohere.
3. Audio that begins within a word can give one made-up sentence ("Σας ευχαριστώ.") for the whole of it. Its time ends long after the audio (0–30 s); in 70 good answers of the test none did. Such an answer, or the credits, is thrown away and the audio is given again with 0.5, 0.3 or 1 s of silence in front.

Errors, % of words (`test_scripts/cohere-benchmark`):

| | Greek | English | en→el | no pause | ±12 dB | 4 changes | terms (50) |
|---|---|---|---|---|---|---|---|
| Whisper, plain | 11.7 | 5.9 | 10.6 | 16.6 | 17.6 | 22.1 | 2.1 |
| Whisper as built | 11.8 | 6.3 | 10.3 | 14.6 | 15.6 | 20.6 | 2.1 |
| Cohere as built (plan 001) | 2.7 | 4.8 | 3.6 | 8.7 | 9.5 | 8.2 | 5.1 |

These are the unseen clips. The way was chosen on 12 recordings made of clips with pauses of 0.8 to 2.5 s, cut every 12.4 s (79 pieces): plain 22.3 % with 1,620 of 1,783 words written, as built 15.8 % with 1,778, Cohere 6.8 %. "Plain" already has the language runs of plan 001.

So Cohere is the better choice for Greek; Whisper is for the languages Cohere does not know.
