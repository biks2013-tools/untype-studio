//! `TranscriptionProviderFactory.build` against `swiftref provider-factory`:
//! every provider id and alias, with and without the settings it needs,
//! through `ConfigResolver` (the path `Retranscriber.makeProvider` takes)
//! and with the factory input given directly.

use std::collections::BTreeMap;

use ntakker_core::NtakkerError;
use ntakker_providers::TranscriptionProviderFactory;
use serde_json::{Value, json};

use crate::support::{describe_ntakker_error, describe_provider, expected_results, resolve_case, run_swiftref};

const ENDPOINT: &str = "https://my-resource.openai.azure.com";

fn cases() -> Vec<Value> {
    let mut cases = vec![
        // -- through ConfigResolver --
        json!({"name": "env-unset", "env": {}}),
        json!({"name": "env-none", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "none"}}),
        json!({"name": "env-empty", "env": {"UNTYPE_STUDIO_TRANSCRIBE": ""}}),
        json!({"name": "env-bogus", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "bogus"}}),
        json!({"name": "env-uppercase", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "Gemini", "GOOGLE_API_KEY": "K"}}),
        json!({"name": "env-gemini", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini", "GOOGLE_API_KEY": "K"}}),
        json!({"name": "env-gemini-no-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini"}}),
        json!({"name": "env-gemini-empty-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini", "GOOGLE_API_KEY": ""}}),
        json!({"name": "env-gemini-model", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini", "GOOGLE_API_KEY": "K", "UNTYPE_STUDIO_TRANSCRIBE_MODEL": "gemini-2.5-flash", "UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE": "el-GR,en-US"}}),
        json!({"name": "env-gemini-unknown-model", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini", "GOOGLE_API_KEY": "K", "UNTYPE_STUDIO_TRANSCRIBE_MODEL": "my-model"}}),
        json!({"name": "env-gemini-live", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini-live", "GOOGLE_API_KEY": "K"}}),
        json!({"name": "env-gemini-live-no-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini-live"}}),
        json!({"name": "env-gemini-override", "env": {"GOOGLE_API_KEY": "K"}, "overrides": {"UNTYPE_STUDIO_TRANSCRIBE": "gemini"}}),
        json!({"name": "env-apple", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "apple"}}),
        json!({"name": "env-apple-cloud", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "apple-cloud"}}),
        json!({"name": "env-whisperkit", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "whisperkit"}}),
        json!({"name": "env-whisperkit-tuned", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "whisperkit", "UNTYPE_STUDIO_WHISPERKIT_MODEL": "openai_whisper-small", "UNTYPE_STUDIO_WHISPERKIT_LANGUAGE": "el", "UNTYPE_STUDIO_WHISPERKIT_TASK": "translate", "UNTYPE_STUDIO_WHISPERKIT_TEMPERATURE": "0.2", "UNTYPE_STUDIO_WHISPERKIT_WORD_TIMESTAMPS": "true"}}),
        json!({"name": "env-whisperkit-shared-model", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "whisperkit", "UNTYPE_STUDIO_TRANSCRIBE_MODEL": "openai_whisper-base"}}),
        json!({"name": "env-parakeet", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "parakeet"}}),
        json!({"name": "env-parakeet-tuned", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "parakeet", "UNTYPE_STUDIO_PARAKEET_MODEL": "parakeet-custom", "UNTYPE_STUDIO_PARAKEET_LANGUAGE": "el"}}),
        json!({"name": "env-soniox", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "soniox", "SONIOX_API_KEY": "K"}}),
        json!({"name": "env-soniox-no-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "soniox"}}),
        json!({"name": "env-azure", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_ENDPOINT": ENDPOINT, "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-azure-version", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_ENDPOINT": ENDPOINT, "AZURE_OPENAI_DEPLOYMENT": "dep", "AZURE_OPENAI_API_VERSION": "2024-06-01"}}),
        json!({"name": "env-azure-no-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure", "AZURE_OPENAI_ENDPOINT": ENDPOINT, "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-azure-no-endpoint", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-azure-no-deployment", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_ENDPOINT": ENDPOINT}}),
        json!({"name": "env-azure-http-endpoint", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_ENDPOINT": "http://my-resource.openai.azure.com", "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-azure-realtime", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure-openai-realtime", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_ENDPOINT": ENDPOINT, "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-azure-realtime-no-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure-openai-realtime", "AZURE_OPENAI_ENDPOINT": ENDPOINT, "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-azure-realtime-no-endpoint", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "azure-openai-realtime", "AZURE_OPENAI_API_KEY": "K", "AZURE_OPENAI_DEPLOYMENT": "dep"}}),
        json!({"name": "env-elevenlabs", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "elevenlabs", "ELEVENLABS_API_KEY": "K"}}),
        json!({"name": "env-elevenlabs-no-key", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "elevenlabs"}}),
        json!({"name": "env-elevenlabs-tuned", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "elevenlabs", "ELEVENLABS_API_KEY": "K", "ELEVENLABS_MODEL_ID": "scribe_v1", "ELEVENLABS_LANGUAGE_CODE": "el", "ELEVENLABS_DIARIZE": "false", "ELEVENLABS_NUM_SPEAKERS": "3", "ELEVENLABS_KEYTERMS": "alpha, beta"}}),
        json!({"name": "env-elevenlabs-long-keyterm", "env": {"UNTYPE_STUDIO_TRANSCRIBE": "elevenlabs", "ELEVENLABS_API_KEY": "K", "ELEVENLABS_KEYTERMS": "abcdefghijklmnopqrstuvwxyz"}}),
        // -- the factory input given directly --
        json!({"name": "in-none", "input": {"providerId": "none"}}),
        json!({"name": "in-empty", "input": {"providerId": ""}}),
        json!({"name": "in-bogus", "input": {"providerId": "bogus"}}),
        json!({"name": "in-uppercase", "input": {"providerId": "GEMINI", "apiKey": "K"}}),
        json!({"name": "in-gemini", "input": {"providerId": "gemini", "apiKey": "K"}}),
        json!({"name": "in-gemini-no-key", "input": {"providerId": "gemini"}}),
        json!({"name": "in-gemini-empty-key", "input": {"providerId": "gemini", "apiKey": ""}}),
        json!({"name": "in-gemini-live", "input": {"providerId": "gemini-live", "apiKey": "K", "modelId": "gemini-2.5-pro"}}),
        json!({"name": "in-gemini-live-no-key", "input": {"providerId": "gemini-live"}}),
        json!({"name": "in-apple", "input": {"providerId": "apple"}}),
        json!({"name": "in-apple-cloud", "input": {"providerId": "apple-cloud", "languageHints": ["el-GR"]}}),
        json!({"name": "in-whisperkit", "input": {"providerId": "whisperkit"}}),
        json!({"name": "in-whisperkit-model", "input": {"providerId": "whisperkit", "modelId": "shared-model", "whisperKitModel": "openai_whisper-tiny"}}),
        json!({"name": "in-whisperkit-shared-model", "input": {"providerId": "whisperkit", "modelId": "openai_whisper-large-v3-v20240930_turbo"}}),
        json!({"name": "in-parakeet", "input": {"providerId": "parakeet"}}),
        json!({"name": "in-parakeet-model", "input": {"providerId": "parakeet", "modelId": "shared-model", "parakeetModel": "own-model", "parakeetLanguage": "el"}}),
        json!({"name": "in-parakeet-shared-model", "input": {"providerId": "parakeet", "modelId": "shared-model"}}),
        json!({"name": "in-soniox", "input": {"providerId": "soniox", "apiKey": "K", "sonioxDiarize": true}}),
        json!({"name": "in-soniox-no-key", "input": {"providerId": "soniox"}}),
        json!({"name": "in-soniox-empty-key", "input": {"providerId": "soniox", "apiKey": ""}}),
        json!({"name": "in-azure", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-no-key", "input": {"providerId": "azure", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-empty-key", "input": {"providerId": "azure", "apiKey": "", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-no-endpoint", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-no-deployment", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT}}),
        json!({"name": "in-azure-empty-deployment", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": ""}}),
        json!({"name": "in-azure-blank-deployment", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "   "}}),
        json!({"name": "in-azure-http-endpoint", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": "http://my-resource.openai.azure.com", "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-uppercase-scheme", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": "HTTPS://my-resource.openai.azure.com", "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-no-scheme", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": "my-resource.openai.azure.com", "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-blank-version", "input": {"providerId": "azure", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep", "azureOpenAIApiVersion": "  "}}),
        json!({"name": "in-azure-blank-key", "input": {"providerId": "azure", "apiKey": "  ", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-realtime", "input": {"providerId": "azure-openai-realtime", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-realtime-no-key", "input": {"providerId": "azure-openai-realtime", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-realtime-no-endpoint", "input": {"providerId": "azure-openai-realtime", "apiKey": "K", "azureOpenAIDeployment": "dep"}}),
        json!({"name": "in-azure-realtime-no-deployment", "input": {"providerId": "azure-openai-realtime", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT}}),
        json!({"name": "in-azure-realtime-empty-deployment", "input": {"providerId": "azure-openai-realtime", "apiKey": "K", "azureOpenAIEndpoint": ENDPOINT, "azureOpenAIDeployment": ""}}),
        json!({"name": "in-elevenlabs", "input": {"providerId": "elevenlabs", "apiKey": "K"}}),
        json!({"name": "in-elevenlabs-no-key", "input": {"providerId": "elevenlabs"}}),
        json!({"name": "in-elevenlabs-empty-key", "input": {"providerId": "elevenlabs", "apiKey": ""}}),
        json!({"name": "in-elevenlabs-blank-key", "input": {"providerId": "elevenlabs", "apiKey": "  "}}),
        json!({"name": "in-elevenlabs-blank-model", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsModelId": " "}}),
        json!({"name": "in-elevenlabs-speakers-0", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsNumSpeakers": 0}}),
        json!({"name": "in-elevenlabs-speakers-33", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsNumSpeakers": 33}}),
        json!({"name": "in-elevenlabs-speakers-32", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsNumSpeakers": 32}}),
        json!({"name": "in-elevenlabs-bad-format", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsFileFormat": "mp3"}}),
        json!({"name": "in-elevenlabs-bad-entity", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsEntityDetection": "everything"}}),
        json!({"name": "in-elevenlabs-long-keyterm", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsKeyterms": ["ok", "abcdefghijklmnopqrstuvwxyz"]}}),
        json!({"name": "in-elevenlabs-greek-keyterm-20", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsKeyterms": ["αβγδεζηθικλμνξοπρστυ"]}}),
        json!({"name": "in-elevenlabs-empty-keyterm", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsKeyterms": ["a", " "]}}),
    ];
    // 51 keyterms: one over the limit.
    let many: Vec<String> = (0..51).map(|i| format!("term{i}")).collect();
    cases.push(json!({"name": "in-elevenlabs-51-keyterms", "input": {"providerId": "elevenlabs", "apiKey": "K", "elevenLabsKeyterms": many}}));
    cases
}

/// Ids of the streaming providers, which this port refuses where Swift
/// builds a provider.
const STREAMING_IDS: [&str; 4] = ["apple", "apple-cloud", "soniox", "azure-openai-realtime"];

#[test]
fn build_matches_swift() {
    let cases = cases();
    let expected = expected_results("provider_factory.json", |bin| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cases.json");
        std::fs::write(&path, serde_json::to_vec(&cases).unwrap()).unwrap();
        let output = run_swiftref(bin, &["provider-factory", path.to_str().unwrap()]);
        let mut results = BTreeMap::new();
        for line in output.lines() {
            let mut object: Value = serde_json::from_str(line).unwrap();
            let name = object.as_object_mut().unwrap().remove("name").unwrap();
            results.insert(name.as_str().unwrap().to_string(), object);
        }
        results
    });
    assert_eq!(expected.len(), cases.len(), "one Swift result per case");

    let mut refused = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let swift = &expected[name];
        let rust = match resolve_case(case) {
            Err(error) => with_stage(describe_ntakker_error(&error), "resolve"),
            Ok(resolved) => match TranscriptionProviderFactory::build(&resolved.input) {
                Ok(provider) => describe_provider(provider.as_ref()),
                Err(error) => {
                    // The documented differences from Swift.
                    if swift["result"] == "ok" && STREAMING_IDS.contains(&swift["id"].as_str().unwrap()) {
                        assert_eq!(
                            error,
                            NtakkerError::TranscriptionProviderUnavailable {
                                reason: TranscriptionProviderFactory::not_part_of_studio_reason(swift["id"].as_str().unwrap())
                            },
                            "case {name}"
                        );
                        assert!(
                            error.description().contains("is not part of untype studio"),
                            "case {name}: {}",
                            error.description()
                        );
                        refused.push(name.to_string());
                        continue;
                    }
                    let id = swift["id"].as_str().unwrap_or_default();
                    if swift["result"] == "ok" && ["whisperkit", "parakeet"].contains(&id) {
                        let reason = TranscriptionProviderFactory::replaced_reason(id);
                        assert_eq!(error, NtakkerError::TranscriptionProviderUnavailable { reason }, "case {name}");
                        continue;
                    }
                    with_stage(describe_ntakker_error(&error), "build")
                }
            },
        };
        let mut swift = swift.clone();
        swift.as_object_mut().unwrap().remove("swiftType");
        assert_eq!(rust, swift, "case {name}");
    }
    // Every case whose Swift result is a streaming provider was refused.
    let streaming_cases: Vec<String> = cases
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .filter(|name| expected[name]["result"] == "ok" && STREAMING_IDS.contains(&expected[name]["id"].as_str().unwrap()))
        .collect();
    assert_eq!(refused, streaming_cases);
    assert!(refused.len() >= 4, "{refused:?}");
}

fn with_stage(mut value: Value, stage: &str) -> Value {
    value["stage"] = json!(stage);
    value
}
