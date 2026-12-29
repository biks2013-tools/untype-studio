/*
 * untype_ondevice.h — C ABI of libUntypeOnDevice.dylib (bridge version 1.x).
 *
 * The library wraps the ORIGINAL Swift on-device transcription providers of
 * untype studio (WhisperKitTranscriptionProvider, ParakeetTranscriptionProvider),
 * built by the original TranscriptionProviderFactory.
 *
 * Strings
 *   Every `char *` a function returns (and `*error_json_out`) is a malloc'ed,
 *   NUL-terminated UTF-8 string owned by the caller: free it with
 *   untype_ondevice_string_free. Strings passed in are UTF-8 and stay the
 *   caller's.
 *
 * Threads
 *   Every function may be called from any thread, and several calls may run
 *   on one handle at the same time (the Swift providers are actors). The
 *   blocking functions (prepare, transcribe, open_streaming_session) block
 *   the calling thread until the Swift `async` call ends; do not call them on
 *   the main thread.
 *
 * Result envelope (prepare, transcribe, open_streaming_session)
 *   {"ok":true, "cancelled":<bool>,"value":<see each function>}
 *   {"ok":false,"cancelled":<bool>,"error":<error object>}
 *   `cancelled` is `Task.isCancelled` of the Swift task when the call ended
 *   (true after untype_ondevice_provider_cancel reached it). A cancelled call
 *   still returns whatever the Swift method returned or threw.
 *
 * Error object — "type" is one of:
 *   "NtakkerError"      {"type","case":"<Swift case name>","values":{…},
 *                        "description","localizedDescription","remediation",
 *                        "exitCode":<int>}
 *                       `values` holds the case's associated values under
 *                       their Swift labels ("_0" for an unlabelled one):
 *                       String, Int, [String] as JSON values; URL as
 *                       {"absoluteString","path"}; Date as
 *                       {"unixSeconds":<double>,"iso8601"}; an `underlying`
 *                       Error as {"swiftType","description",
 *                       "localizedDescription"}.
 *                       `description` is NtakkerError.description, verbatim.
 *   "CancellationError" {"type","description","localizedDescription"}
 *   "BridgeError"       {"type","code","description","localizedDescription"}
 *                       — the bridge refused its input; code is
 *                       "invalidArgument", "invalidJSON", "unsupported" or
 *                       "encoding".
 *   "Other"             {"type","swiftType","description",
 *                        "localizedDescription"} — any other Swift Error.
 */
#ifndef UNTYPE_ONDEVICE_H
#define UNTYPE_ONDEVICE_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* An opaque provider handle. */
typedef void *untype_ondevice_provider_t;

/* The bridge's version, "MAJOR.MINOR.PATCH". */
char *untype_ondevice_version(void);

/* Frees a string returned by this library. NULL is allowed. */
void untype_ondevice_string_free(char *string);

/*
 * Constants of the Swift sources:
 *   {"bridgeVersion":"1.0.0",
 *    "whisperKitDefaultModelName":"openai_whisper-large-v3-v20240930_626MB",
 *    "parakeetDefaultModelName":"parakeet-tdt-0.6b-v3",
 *    "onDeviceChunkPolicy":{"kind":"silenceCut","targetSeconds":10,"maxSeconds":14},
 *    "modelCacheIdleEvictionSeconds":600}
 */
char *untype_ondevice_defaults(void);

/*
 * Builds a provider with TranscriptionProviderFactory.build.
 *
 *   kind         "whisperkit" or "parakeet" (the factory's providerId).
 *   config_json  the TranscriptionProviderFactoryInput fields the two
 *                on-device arms of the factory read:
 *     {"loggerLabel":"untype-studio.retranscribe.provider",  required
 *      "languageHints":["el-GR"],                            required (may be [])
 *      "modelId":<string|null>,
 *      "whisperKitModel":<string|null>,
 *      "whisperKitLanguage":<string|null>,
 *      "whisperKitTask":<string|null>,
 *      "whisperKitTemperature":<number|null>,
 *      "whisperKitWordTimestamps":<bool|null>,
 *      "parakeetModel":<string|null>,
 *      "parakeetLanguage":<string|null>}
 *                A nullable key may be left out (Swift `nil`); any other key
 *                is refused. Defaults (the model name) are applied by the
 *                Swift factory.
 *
 * Returns the handle, or NULL with *error_json_out set to an error object.
 * error_json_out may be NULL. Creating a provider loads no model.
 */
untype_ondevice_provider_t untype_ondevice_provider_create(
    const char *kind, const char *config_json, char **error_json_out);

/*
 * The provider's properties (no model is loaded):
 *   {"kind":"whisperkit",
 *    "id":"whisperkit",                                   provider.id
 *    "displayName":"WhisperKit (openai_whisper-large-v3)", provider.displayName
 *    "supportedModes":["batch"],                          provider.supportedModes
 *    "chunkPolicy":{"kind":"silenceCut","targetSeconds":10,"maxSeconds":14}
 *                  or {"kind":"drainAll"},                provider.chunkPolicy
 *    "modelName":"openai_whisper-large-v3-v20240930_626MB"|null,
 *                  the provider's private `modelName`, read by reflection
 *    "minimumSamples":6400}
 *                  below this many samples `transcribe` returns "" without
 *                  running the model (6400 WhisperKit, 16000 Parakeet)
 * Returns NULL only for a NULL handle.
 */
char *untype_ondevice_provider_properties(untype_ondevice_provider_t provider);

/*
 * provider.prepare(): loads the model (downloading it the first time).
 * Blocks. Returns a result envelope; `value` is null.
 */
char *untype_ondevice_provider_prepare(untype_ondevice_provider_t provider);

/*
 * provider.transcribe(samples:source:options:). Blocks.
 *
 *   samples       16 kHz mono Float32 in [-1, 1]; copied before the call runs.
 *   sample_count  number of samples (0 allowed, samples may then be NULL).
 *   request_json  {"source":"system"|"microphone",
 *                  "options":{"providerId":"whisperkit",       required
 *                             "languageHints":["el-GR"],       required (may be [])
 *                             "apiKey":<string|null>,
 *                             "modelId":<string|null>,
 *                             "customSystemInstruction":<string|null>,
 *                             "keyExpiresAt":<seconds since 1970|null>}}
 *                 — the fields of the Swift TranscriptionOptions.
 *
 * Returns a result envelope; `value` is {"text":"<the returned String>"}.
 */
char *untype_ondevice_provider_transcribe(
    untype_ondevice_provider_t provider,
    const float *samples, ptrdiff_t sample_count,
    const char *request_json);

/*
 * provider.openStreamingSession(source:options:), with the request_json of
 * transcribe. Both on-device providers throw transcriptionConfigConflict;
 * the envelope carries that error.
 */
char *untype_ondevice_provider_open_streaming_session(
    untype_ondevice_provider_t provider, const char *request_json);

/*
 * Cancels the Swift task of every call currently running on this handle
 * (Task.cancel()). Cancellation is cooperative: the calls return when the
 * Swift code notices it. Calls started afterwards are not affected.
 */
void untype_ondevice_provider_cancel(untype_ondevice_provider_t provider);

/*
 * Releases the handle. No call may be running on it. A loaded model stays in
 * the process-wide OnDeviceModelCache until it has been idle for 600 s, as in
 * the Swift app. NULL is allowed.
 */
void untype_ondevice_provider_release(untype_ondevice_provider_t provider);

#ifdef __cplusplus
}
#endif

#endif /* UNTYPE_ONDEVICE_H */
