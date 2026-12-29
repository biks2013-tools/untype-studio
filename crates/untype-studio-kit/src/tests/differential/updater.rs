//! `swiftref kit-updater`: release documents, what changed, the update
//! policy, the swap script, SHA-256 of files and signature checks.

use ntakker_core::foundation as nf;
use serde_json::{Value, json};

use super::{Diff, Work, arr, date_from_bits, reference, s};
use crate::foundation_ext as fx;
use crate::test_support::StudioFixtures;
use crate::update::studio_updater::{SecRequirement, StudioRelease, StudioUpdateInstaller, StudioUpdatePolicy, StudioVersion};

fn dump(release: Option<&StudioRelease>) -> Value {
    let Some(r) = release else { return Value::Null };
    json!({
        "tag": r.tag, "version": r.version.to_string(), "notes": r.notes, "page": r.page.absolute_string(),
        "archive": r.archive.absolute_string(), "archive_name": r.archive_name, "checksums": r.checksums.absolute_string(),
        "changes": r.changes(),
        "archive_last_path_component": fx::url_parts(&r.archive).map(|p| p.last_path_component).unwrap_or_default(),
    })
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

#[test]
fn updater() {
    let swift = reference("kit-updater", "updater", "updater", Work::Dir, &[]);
    let dir = StudioFixtures::temp_dir("differential-updater");
    let mut d = Diff::default();

    let releases: Vec<Option<StudioRelease>> =
        arr(&swift["releases"]).iter().map(|c| StudioRelease::parse(s(&c["in"]).as_bytes())).collect();
    for (c, release) in arr(&swift["releases"]).iter().zip(&releases) {
        d.eq(|| format!("release {}", c["in"]), dump(release.as_ref()), c["out"].clone());
    }

    for c in arr(&swift["changes"]) {
        // `JSONSerialization.data(withJSONObject:)` of the same object.
        let document = json!({
            "tag_name": "v1.0", "html_url": "https://example.com/r", "body": c["notes"],
            "assets": [
                {"name": "untype-studio-1.0.zip", "browser_download_url": "https://example.com/a.zip"},
                {"name": "SHA256SUMS", "browser_download_url": "https://example.com/SHA256SUMS"},
            ],
        });
        let release = StudioRelease::parse(document.to_string().as_bytes());
        d.eq(|| format!("changes of {}", c["notes"]), json!(release.map(|r| r.changes())), c["out"].clone());
    }

    for (i, c) in arr(&swift["policy"]).iter().enumerate() {
        let last_check = (!c["last_check"].is_null()).then(|| date_from_bits(&c["last_check"]));
        let now = date_from_bits(&c["now"]);
        let policy = StudioUpdatePolicy::new(last_check, opt(&c["skipped"]), opt(&c["offered"]));
        let current = c["current"].as_str().and_then(StudioVersion::new);
        let release = releases[c["release"].as_u64().unwrap() as usize].as_ref().expect("a release");
        d.eq(|| format!("policy {i} is_check_due"), json!(policy.is_check_due(now)), c["is_check_due"].clone());
        d.eq(|| format!("policy {i} is_newer"), json!(StudioUpdatePolicy::is_newer(release, current.as_ref())), c["is_newer"].clone());
        d.eq(
            || format!("policy {i} should_offer"),
            json!(policy.should_offer(release, current.as_ref(), c["busy"].as_bool().unwrap())),
            c["should_offer"].clone(),
        );
    }

    for (i, c) in arr(&swift["swap_scripts"]).iter().enumerate() {
        // `URL(fileURLWithPath:)`: the path as the file system spells it.
        let path = |k: &str| nf::file_url_with_path(&fx::file_system_representation(s(&c[k])));
        let script = StudioUpdateInstaller::swap_script(
            c["pid"].as_i64().unwrap() as i32,
            &path("new"),
            &path("installed"),
            &path("backup"),
            &path("log"),
        );
        d.eq(|| format!("swap script {i}"), json!(script), c["out"].clone());
    }

    for (i, c) in arr(&swift["sha256"]).iter().enumerate() {
        let url = dir.join(format!("sha-{i}.bin"));
        std::fs::write(&url, s(&c["text"]).repeat(c["repeat"].as_u64().unwrap() as usize)).unwrap();
        d.eq(|| format!("sha256 {i}"), json!(StudioUpdateInstaller::sha256(&url).unwrap()), c["out"].clone());
    }
    let missing = match StudioUpdateInstaller::sha256(&dir.join("no-such-file")) {
        Ok(_) => "no error".to_string(),
        Err(error) => error.to_string().replace(&nf::path_string(&dir), "{dir}"),
    };
    d.eq(|| "sha256 of a missing file".to_string(), json!(missing), swift["sha256_missing"].clone());

    for c in arr(&swift["verify"]) {
        let requirement = SecRequirement::from_string(s(&c["requirement"])).expect("a requirement");
        let out = match StudioUpdateInstaller::verify(&nf::file_url_with_path(s(&c["app"])), &requirement) {
            Ok(()) => json!({"app": c["app"], "requirement": c["requirement"], "out": "ok"}),
            Err(error) => json!({"app": c["app"], "requirement": c["requirement"], "error": error.to_string()}),
        };
        d.eq(|| format!("verify {} {}", c["app"], c["requirement"]), out, c.clone());
    }
    d.finish(60);
}
