//! Port of `Tests/UntypeStudioTests/StudioUpdaterTests.swift`, and tests of
//! the parts the Swift suite leaves to the running app: the request sent
//! to GitHub, the download and its checks.
//!
//! FR-STU-32: the studio's own updater (releases, versions, checksums, policy).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

use ntakker_core::foundation::{Url, date as nfdate};

use super::plus;
use crate::foundation_ext as fx;
use crate::test_support::StudioFixtures;
use crate::update::studio_updater::{
    SecRequirement, StudioRelease, StudioUpdateError, StudioUpdateInstaller, StudioUpdatePolicy, StudioVersion,
};

fn latest_with(tag: &str, draft: bool, assets: &[&str], body: &str) -> Vec<u8> {
    let object = serde_json::json!({
        "tag_name": tag, "draft": draft, "prerelease": false,
        "html_url": format!("https://github.com/biks2013-tools/untype-studio/releases/tag/{tag}"),
        "body": body,
        "assets": assets.iter().map(|a| serde_json::json!({
            "name": a,
            "browser_download_url": format!("https://github.com/biks2013-tools/untype-studio/releases/download/{tag}/{a}"),
        })).collect::<Vec<_>>(),
    });
    serde_json::to_vec(&object).unwrap()
}

const ASSETS: [&str; 3] = ["untype-studio-0.9.1.dmg", "untype-studio-0.9.1.zip", "SHA256SUMS"];
const BODY: &str = "Intro\n\n## Changes in 0.9.1\n\n- **Auto update.** It looks.\n\n## Older\n\nx";

fn latest() -> Vec<u8> {
    latest_with("v0.9.1", false, &ASSETS, BODY)
}

fn last(url: &Url) -> String {
    fx::url_parts(url).unwrap().last_path_component
}

/// versions compare part by part
#[test]
fn versions() {
    let v = |s: &str| StudioVersion::new(s).unwrap();
    assert!(v("0.9.1") > v("0.9.0"));
    assert!(v("0.10.0") > v("0.9.9"));
    assert!(v("v1.0") == v("1.0.0"));
    assert!(StudioVersion::new("0.9.0-beta").is_none());
    assert!(StudioVersion::new("").is_none());
}

/// a release is read from GitHub's latest-release answer
#[test]
fn parse() {
    let r = StudioRelease::parse(&latest()).unwrap();
    assert_eq!(r.version.to_string(), "0.9.1");
    assert_eq!(r.archive_name, "untype-studio-0.9.1.zip");
    assert_eq!(last(&r.archive), "untype-studio-0.9.1.zip");
    assert_eq!(last(&r.checksums), "SHA256SUMS");
    assert_eq!(r.changes(), "- **Auto update.** It looks.");
}

/// drafts, other tags and releases without the zip or the checksums are not offered
#[test]
fn not_releases() {
    assert!(StudioRelease::parse(&latest_with("v0.9.1", true, &ASSETS, BODY)).is_none());
    assert!(StudioRelease::parse(&latest_with("nightly", false, &ASSETS, BODY)).is_none());
    assert!(
        StudioRelease::parse(&latest_with("v0.9.1", false, &["untype-studio-0.9.1.dmg", "SHA256SUMS"], BODY)).is_none()
    );
    assert!(StudioRelease::parse(&latest_with("v0.9.1", false, &["untype-studio-0.9.1.zip"], BODY)).is_none());
}

/// the checksum of the zip is found in SHA256SUMS
#[test]
fn checksum() {
    let (a, b) = ("a".repeat(64), "B".repeat(64));
    let sums = format!("{a}  untype-studio-0.9.1.zip\n{b}  untype-studio-0.9.1.dmg\n");
    assert_eq!(StudioRelease::checksum("untype-studio-0.9.1.zip", &sums), Some(a));
    assert_eq!(StudioRelease::checksum("untype-studio-0.9.1.dmg", &sums), Some(b.to_lowercase()));
    assert_eq!(StudioRelease::checksum("other.zip", &sums), None);
}

/// offered once per version, not when skipped, not while busy
#[test]
fn policy() {
    let r = StudioRelease::parse(&latest()).unwrap();
    let (old, same) = (StudioVersion::new("0.9.0"), StudioVersion::new("0.9.1"));
    let fresh = StudioUpdatePolicy::default();
    assert!(fresh.should_offer(&r, old.as_ref(), false));
    assert!(!fresh.should_offer(&r, same.as_ref(), false));
    assert!(!fresh.should_offer(&r, old.as_ref(), true));
    assert!(!StudioUpdatePolicy::new(None, Some("0.9.1".into()), None).should_offer(&r, old.as_ref(), false));
    assert!(!StudioUpdatePolicy::new(None, None, Some("0.9.1".into())).should_offer(&r, old.as_ref(), false));
    assert!(!fresh.should_offer(&r, None, false));
    let now = nfdate::now();
    assert!(fresh.is_check_due(now));
    assert!(!StudioUpdatePolicy::new(Some(plus(now, -60.0)), None, None).is_check_due(now));
    assert!(StudioUpdatePolicy::new(Some(plus(now, -7.0 * 3600.0)), None, None).is_check_due(now));
}

/// the swap script waits, swaps, puts the old app back on failure and reopens
#[test]
fn swap_script() {
    let s = StudioUpdateInstaller::swap_script(
        42,
        Path::new("/tmp/w/unpacked/untype-studio.app"),
        Path::new("/Applications/untype-studio.app"),
        Path::new("/tmp/w/previous.app"),
        Path::new("/tmp/update.log"),
    );
    assert!(s.contains("kill -0 42"));
    assert!(s.contains("mv '/Applications/untype-studio.app' '/tmp/w/previous.app'"));
    assert!(s.contains("mv '/tmp/w/previous.app' '/Applications/untype-studio.app'"));
    assert!(s.contains("/usr/bin/open '/Applications/untype-studio.app'"));
}

// MARK: - Not in the Swift suite

/// One answer of the local server: status line, body.
type Answer = (&'static str, Vec<u8>);

/// A local HTTP server that answers by path and records each request's head.
fn serve(answers: Vec<(&'static str, Answer)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            record.lock().unwrap().push(head);
            let (status, body) = answers
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, a)| a.clone())
                .unwrap_or(("404 Not Found", b"no".to_vec()));
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(&body);
        }
    });
    (base, seen)
}

/// the request to GitHub: the generic client name, GitHub's media type, and what the answer becomes
#[test]
fn latest_release_request() {
    assert_eq!(
        StudioUpdateInstaller::LATEST_RELEASE_URL,
        "https://api.github.com/repos/biks2013-tools/untype-studio/releases/latest"
    );
    let (base, seen) = serve(vec![
        ("/latest", ("200 OK", latest())),
        ("/other", ("200 OK", b"{}".to_vec())),
        ("/limited", ("403 Forbidden", b"rate limit".to_vec())),
    ]);
    let r = StudioUpdateInstaller::latest_release_at(&format!("{base}/latest")).unwrap().unwrap();
    assert_eq!(r.tag, "v0.9.1");
    let head = seen.lock().unwrap()[0].to_lowercase();
    assert!(head.starts_with("get /latest http/1.1\r\n"), "{head}");
    assert!(head.contains("\r\nuser-agent: untype-studio-updater\r\n"), "{head}");
    assert!(head.contains("\r\naccept: application/vnd.github+json\r\n"), "{head}");

    assert!(StudioUpdateInstaller::latest_release_at(&format!("{base}/other")).unwrap().is_none());
    let error = StudioUpdateInstaller::latest_release_at(&format!("{base}/limited")).unwrap_err();
    assert_eq!(
        error.downcast_ref::<StudioUpdateError>(),
        Some(&StudioUpdateError::Network("GitHub answered 403".into()))
    );
    assert_eq!(error.to_string(), "The download failed: GitHub answered 403");
}

/// SHA-256 of a file, in pieces of 1 MiB
#[test]
fn sha256() {
    let dir = StudioFixtures::temp_dir("updater-sha");
    let file = dir.join("abc");
    std::fs::write(&file, "abc").unwrap();
    assert_eq!(
        StudioUpdateInstaller::sha256(&file).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let big = dir.join("big");
    std::fs::write(&big, vec![b'a'; (1 << 20) + 5]).unwrap();
    let whole = {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        hasher.update(vec![b'a'; (1 << 20) + 5]);
        hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    assert_eq!(StudioUpdateInstaller::sha256(&big).unwrap(), whole);
    assert_eq!(
        StudioUpdateInstaller::sha256(&dir.join("no-such-file")).unwrap_err().to_string(),
        "The file “no-such-file” doesn’t exist."
    );
}

/// a folder that is not a signed app does not pass, and says why
#[test]
fn verify_refuses() {
    let requirement = SecRequirement::from_string("identifier \"com.example.none\"").unwrap();
    assert_eq!(requirement.string().as_deref(), Some("identifier \"com.example.none\""));
    let dir = StudioFixtures::temp_dir("updater-verify");
    assert_eq!(
        StudioUpdateInstaller::verify(&dir.join("missing.app"), &requirement),
        Err(StudioUpdateError::Signature("it cannot be read as an app".into()))
    );
    let unsigned = dir.join("unsigned.app");
    StudioFixtures::touch(&unsigned.join("Contents/Info.plist"), "<plist version=\"1.0\"><dict/></plist>");
    assert!(matches!(
        StudioUpdateInstaller::verify(&unsigned, &requirement),
        Err(StudioUpdateError::Signature(reason)) if !reason.is_empty() && reason != "it cannot be read as an app"
    ));
    // A system app satisfies a requirement that names it, and not another one.
    let own = SecRequirement::from_string("identifier \"com.apple.calculator\" and anchor apple").unwrap();
    assert_eq!(StudioUpdateInstaller::verify(Path::new("/System/Applications/Calculator.app"), &own), Ok(()));
    assert!(StudioUpdateInstaller::verify(Path::new("/System/Applications/Calculator.app"), &requirement).is_err());
}

/// tools are run with their output and error output together
#[test]
fn runs_tools() {
    let (status, output) = StudioUpdateInstaller::run("/bin/sh", &["-c", "echo out; echo err >&2; exit 3"]).unwrap();
    assert_eq!((status, output.as_str()), (3, "out\nerr\n"));
    assert!(StudioUpdateInstaller::run("/nonexistent/tool", &[]).is_err());
}

fn release(base: &str) -> StudioRelease {
    let json = serde_json::json!({
        "tag_name": "v0.9.1", "html_url": format!("{base}/page"), "body": "",
        "assets": [
            {"name": "untype-studio-0.9.1.zip", "browser_download_url": format!("{base}/zip")},
            {"name": "SHA256SUMS", "browser_download_url": format!("{base}/sums")},
        ],
    });
    StudioRelease::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

/// A zip made by `ditto`, as the release's is, of a folder holding `name`.
fn zip_holding(name: &str) -> Vec<u8> {
    let dir = StudioFixtures::temp_dir("updater-zip");
    StudioFixtures::touch(&dir.join("in").join(name).join("Contents/Info.plist"), "x");
    let zip = dir.join("a.zip");
    let (status, output) = StudioUpdateInstaller::run(
        "/usr/bin/ditto",
        &["-c", "-k", &dir.join("in").to_string_lossy(), &zip.to_string_lossy()],
    )
    .unwrap();
    assert_eq!(status, 0, "{output}");
    let mut bytes = Vec::new();
    std::fs::File::open(zip).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

fn prepare_error(release: &StudioRelease, installed: &Path, steps: &Arc<Mutex<Vec<String>>>) -> StudioUpdateError {
    let steps = Arc::clone(steps);
    let requirement = SecRequirement::from_string("identifier \"com.example.none\"").unwrap();
    let error = StudioUpdateInstaller::prepare(
        release,
        installed,
        &StudioVersion::new("0.9.0").unwrap(),
        Some(requirement),
        &move |step: &str| steps.lock().unwrap().push(step.to_string()),
    )
    .unwrap_err();
    *error.downcast::<StudioUpdateError>().expect("a StudioUpdateError")
}

/// the download is refused step by step: not an app, the server's answer, the checksum, the archive, the signature
#[test]
fn prepare_refuses() {
    let dir = StudioFixtures::temp_dir("updater-prepare");
    let installed = dir.join("untype-studio.app");
    std::fs::create_dir_all(&installed).unwrap();
    let steps = Arc::new(Mutex::new(Vec::new()));

    let other = zip_holding("other.app");
    let app = zip_holding("untype-studio.app");
    let sum = |bytes: &[u8]| {
        use sha2::Digest;
        sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let sums = |bytes: &[u8]| format!("{}  untype-studio-0.9.1.zip\n", sum(bytes).to_uppercase()).into_bytes();

    // Not an app.
    let (base, _) = serve(vec![]);
    assert_eq!(prepare_error(&release(&base), &dir.join("tool"), &steps), StudioUpdateError::NotAnApp);
    assert!(steps.lock().unwrap().is_empty());
    // The archive is not there.
    assert_eq!(
        prepare_error(&release(&base), &installed, &steps),
        StudioUpdateError::Network("the server answered 404".into())
    );
    assert_eq!(*steps.lock().unwrap(), ["Downloading 0.9.1…"]);
    // The checksums are not there.
    let (base, _) = serve(vec![("/zip", ("200 OK", other.clone()))]);
    assert_eq!(
        prepare_error(&release(&base), &installed, &steps),
        StudioUpdateError::Network("the checksums could not be read".into())
    );
    // The checksum is another file's.
    let (base, seen) = serve(vec![("/zip", ("200 OK", other.clone())), ("/sums", ("200 OK", sums(b"else")))]);
    steps.lock().unwrap().clear();
    assert_eq!(prepare_error(&release(&base), &installed, &steps), StudioUpdateError::Checksum);
    assert_eq!(*steps.lock().unwrap(), ["Downloading 0.9.1…", "Checking the download…"]);
    for head in seen.lock().unwrap().iter() {
        let head = head.to_lowercase();
        assert!(head.contains("\r\nuser-agent: untype-studio-updater\r\n"), "{head}");
        assert!(!head.contains("vnd.github"), "{head}");
    }
    // Not a zip.
    let (base, _) = serve(vec![("/zip", ("200 OK", b"not a zip".to_vec())), ("/sums", ("200 OK", sums(b"not a zip")))]);
    assert!(matches!(prepare_error(&release(&base), &installed, &steps), StudioUpdateError::Unpack(m) if !m.is_empty()));
    // A zip without the app.
    let (base, _) = serve(vec![("/zip", ("200 OK", other.clone())), ("/sums", ("200 OK", sums(&other)))]);
    assert_eq!(
        prepare_error(&release(&base), &installed, &steps),
        StudioUpdateError::Unpack("it does not hold untype-studio.app".into())
    );
    // The app, not signed.
    let (base, _) = serve(vec![("/zip", ("200 OK", app.clone())), ("/sums", ("200 OK", sums(&app)))]);
    assert!(matches!(prepare_error(&release(&base), &installed, &steps), StudioUpdateError::Signature(_)));
    // Nothing was put in the place of the installed app.
    assert_eq!(super::names(&dir), ["untype-studio.app"]);
}
