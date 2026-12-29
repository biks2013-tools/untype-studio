//! `AzureLanguageHints.resolve` against `swiftref azure-language-hints`.

use std::collections::BTreeMap;

use ntakker_providers::AzureLanguageHints;
use serde_json::{Value, json};

use crate::support::{expected_results, run_swiftref};

fn cases() -> Vec<(Vec<&'static str>, Option<&'static str>)> {
    vec![
        (vec![], None),
        (vec![], Some("Use the glossary.")),
        (vec!["el-GR"], None),
        (vec!["el-GR"], Some("Names: Νίκος, Maria.")),
        (vec!["en"], Some("")),
        (vec!["el-GR", "en-US"], None),
        (vec!["el-GR", "en-US"], Some("Banking terms.")),
        (vec!["el-GR", "el", "EL_gr"], None),
        (vec!["en-US", "el-GR", "fr-FR", "de"], None),
        (vec!["EN-us", "en-GB"], None),
        (vec!["", "  ", "el"], None),
        (vec!["zh-Hans-CN", "pt_BR"], None),
        (vec!["xx", "en"], None),
        (vec!["qqq", "tlh"], None),
        (vec!["he", "iw", "nb", "no", "fil", "yue"], None),
        (vec!["-GR", "en"], None),
        (vec!["ja", "ko", "ar", "hi", "ru", "tr", "nl", "sv", "pl", "uk"], Some("  spaced  ")),
    ]
}

#[test]
fn resolve_matches_swift() {
    let cases = cases();
    let expected = expected_results("azure_language_hints.json", |bin| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cases.json");
        let json_cases: Vec<Value> =
            cases.iter().map(|(hints, instruction)| json!({"hints": hints, "instruction": instruction})).collect();
        std::fs::write(&path, serde_json::to_vec(&json_cases).unwrap()).unwrap();
        let output = run_swiftref(bin, &["azure-language-hints", path.to_str().unwrap()]);
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines.len(), cases.len());
        let mut results = BTreeMap::new();
        for (index, line) in lines.iter().enumerate() {
            results.insert(format!("{index:02}"), serde_json::from_str(line).unwrap());
        }
        results
    });
    assert_eq!(expected.len(), cases.len());
    for (index, (hints, instruction)) in cases.iter().enumerate() {
        let hints: Vec<String> = hints.iter().map(|h| h.to_string()).collect();
        let (language, prompt) = AzureLanguageHints::resolve(&hints, *instruction);
        let rust = json!({"language": language, "prompt": prompt});
        assert_eq!(rust, expected[&format!("{index:02}")], "case {index}: hints {hints:?}, instruction {instruction:?}");
    }
}
