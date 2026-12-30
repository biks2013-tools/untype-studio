//! The provider that is not in Swift, from the retranscriber's side.

use std::collections::HashMap;
use std::path::Path;

use ntakker_core::foundation::date as nfdate;
use ntakker_core::{CancelFlag, ConfigResolver};

use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::retranscribe::retranscriber::Retranscriber;

fn make(id: &str, env: &[(&str, &str)], languages: &[&str]) -> Result<Vec<String>, String> {
    let env: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let resolver = ConfigResolver::with_env("untype-studio", HashMap::new(), env, HashMap::new());
    let languages: Vec<String> = languages.iter().map(|l| l.to_string()).collect();
    let (provider, options) =
        Retranscriber::make_provider_with(&resolver, id, &languages, &CancelFlag::new()).map_err(|e| e.to_string())?;
    assert_eq!((provider.id(), options.provider_id.as_str()), (id, id));
    Ok(options.language_hints)
}

/// ntakker's own provider setting has no part in it; its languages do, when
/// none are given.
#[test]
fn the_models_on_this_mac_need_nothing_from_the_settings() {
    for id in ["cohere", "whisper"] {
        assert_eq!(make(id, &[], &[]).unwrap(), Vec::<String>::new());
        assert_eq!(make(id, &[("UNTYPE_STUDIO_TRANSCRIBE", "gemini")], &["el", "en"]).unwrap(), ["el", "en"]);
        assert_eq!(make(id, &[("UNTYPE_STUDIO_TRANSCRIBE_LANGUAGE", "el-GR,en-US")], &[]).unwrap(), ["el-GR", "en-US"]);
        assert!(make(id, &[], &["xx"]).unwrap_err().contains("does not know the language 'xx'"));
    }
    assert!(make("cohere", &[], &["tr"]).unwrap_err().contains("does not know the language 'tr'"));
    assert_eq!(make("whisper", &[], &["tr"]).unwrap(), ["tr"]);
}

/// Runs the real model on the recordings of a folder and prints where the
/// transcripts are. It writes next to the audio: give it a copy.
///
/// `UNTYPE_COHERE_FOLDER=<folder> [UNTYPE_COHERE_LANGUAGES=el,en] [UNTYPE_COHERE_PROVIDER=whisper] cargo test
/// -p untype-studio-kit cohere_on_a_folder -- --ignored --nocapture`
#[test]
#[ignore = "needs the model (2.4 GB) and a folder of recordings"]
fn cohere_on_a_folder() {
    let folder = std::env::var("UNTYPE_COHERE_FOLDER").expect("UNTYPE_COHERE_FOLDER names a folder with recordings");
    let model = std::env::var("UNTYPE_COHERE_PROVIDER").unwrap_or_else(|_| "cohere".to_string());
    let languages = std::env::var("UNTYPE_COHERE_LANGUAGES").unwrap_or_else(|_| "el,en".to_string());
    let languages: Vec<String> = languages.split(',').map(str::to_string).collect();
    let resolver = ConfigResolver::with_env("untype-studio", HashMap::new(), HashMap::new(), HashMap::new());
    let cancel = CancelFlag::new();
    let (provider, options) = Retranscriber::make_provider_with(&resolver, &model, &languages, &cancel).unwrap();
    let recordings = RecordingLibraryScanner::scan(Path::new(&folder));
    assert!(!recordings.is_empty(), "no recordings in {folder}");
    for recording in recordings {
        let started = std::time::Instant::now();
        let mut said = 0;
        let now = nfdate::now();
        let result = Retranscriber::run(&recording, provider.as_ref(), &options, now, now, &cancel, &mut |p| {
            if p.segments_so_far == 0 && said < 5 {
                said += 1;
                println!("{:?}", p.last_text);
            }
        })
        .unwrap();
        println!("{} lines in {:.1} s: {:?}", result.segment_count, started.elapsed().as_secs_f64(), result.files);
    }
}
