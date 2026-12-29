//! `swiftref kit-library`: `RecordingLibraryScanner` and `RecordingFileOps`
//! on folder trees built from the description the Swift side built its own
//! from — what a scan finds, what every recording says about itself, and
//! what renames and the refusals leave on disk.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use apple_av::files::{self, FileDate};
use jiff::Timestamp;
use ntakker_core::foundation as nf;
use serde_json::{Value, json};

use super::{Diff, Work, arr, bits, date_bits, reference, s};
use crate::ask::minutes_scope::MinutesScope;
use crate::foundation_ext as fx;
use crate::library::recording::{AudioTrackRole, Recording};
use crate::library::recording_file_ops::{RecordingFileOps, RenameTarget};
use crate::library::recording_library_scanner::RecordingLibraryScanner;
use crate::test_support::StudioFixtures;

/// `kit1BuildTree` of the Swift side.
fn build_tree(entries: &[Value], dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let mut dated: Vec<(PathBuf, &Value)> = Vec::new();
    for e in entries {
        // `dir.appendingPathComponent(path)`: the name as the file system spells it.
        let url = fx::appending_path_component(dir, s(&e["path"]));
        std::fs::create_dir_all(url.parent().unwrap()).unwrap();
        match s(&e["kind"]) {
            "file" => std::fs::write(&url, vec![0x61u8; e["size"].as_u64().unwrap_or(0) as usize]).unwrap(),
            "dir" => std::fs::create_dir_all(&url).unwrap(),
            "link" => {
                let target = s(&e["target"]);
                if e["relative"].as_bool() == Some(true) {
                    std::os::unix::fs::symlink(target, &url).unwrap();
                } else {
                    std::os::unix::fs::symlink(fx::appending_path_component(dir, target), &url).unwrap();
                }
            }
            other => panic!("tree kind {other}"),
        }
        dated.push((url, e));
    }
    for (url, e) in &dated {
        if let Some(m) = e["modified"].as_f64() {
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(m);
            std::fs::File::open(url).unwrap().set_modified(time).unwrap();
        }
    }
    for (url, e) in &dated {
        if let Some(c) = e["created"].as_f64() {
            files::set_creation_date(url, FileDate::from_unix_seconds(c)).unwrap();
        }
    }
}

struct LibraryCase {
    dir: PathBuf,
    scan_root: PathBuf,
    library_root: PathBuf,
    /// The creation dates the tree sets, as bits; any other is the time
    /// the file was made, which no two runs share.
    set_dates: HashSet<String>,
}

impl LibraryCase {
    fn relative(&self, path: &str) -> String {
        let base = nf::path_string(&self.dir);
        if path == base {
            String::new()
        } else if let Some(rest) = path.strip_prefix(&format!("{base}/")) {
            rest.to_string()
        } else {
            format!("ABS:{path}")
        }
    }

    fn rel(&self, path: &Path) -> String {
        self.relative(&nf::path_string(path))
    }

    fn text(&self, text: &str) -> String {
        text.replace(&nf::path_string(&self.dir), "{root}")
    }

    fn rels(&self, paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|p| self.rel(p)).collect()
    }

    fn dump(&self, r: &Recording) -> Value {
        let mut track_items = serde_json::Map::new();
        for role in AudioTrackRole::ALL_CASES {
            track_items.insert(role.raw_value().to_string(), json!(self.rels(&RecordingFileOps::track_items(role, r))));
        }
        let target = match RecordingFileOps::rename_target(r, &self.library_root) {
            RenameTarget::Folder(url) => format!("folder:{}", self.rel(&url)),
            RenameTarget::Files => "files".to_string(),
        };
        json!({
            "id": self.relative(&r.id()),
            "folder": self.rel(&r.folder),
            "stem": r.stem,
            "display_name": r.display_name(),
            "part_number": r.part_number(),
            "tracks": r.tracks.iter().map(|t| json!({"path": self.rel(&t.url), "role": t.role.raw_value()})).collect::<Vec<_>>(),
            "transcripts": r.transcripts.iter()
                .map(|t| json!({"path": self.rel(&t.url), "label": t.label, "display_name": t.display_name()}))
                .collect::<Vec<_>>(),
            "attachments": self.rels(&r.attachments),
            "created_at": date_bits(r.created_at),
            "byte_size": r.byte_size,
            "shares_folder": r.shares_folder,
            "kind": r.kind.raw_value(),
            "metadata_url": self.rel(&r.metadata_url()),
            "minutes_url": self.rel(&r.minutes_url()),
            "studio_qa_url": self.rel(&r.studio_qa_url()),
            "transcript_url_empty": self.rel(&r.transcript_url("")),
            "transcript_url_label": self.rel(&r.transcript_url("parakeet-1")),
            "minutes_scope_urls": MinutesScope::ALL_CASES.iter().map(|scope| self.rel(&scope.url(r))).collect::<Vec<_>>(),
            "files": self.rels(&RecordingFileOps::files(r)),
            "trash_items": self.rels(&RecordingFileOps::trash_items(r, &self.library_root)),
            "track_items": track_items,
            "rename_target": target,
            "current_name": RecordingFileOps::current_name(r, &self.library_root),
            "is_inside": RecordingFileOps::is_inside(&r.folder, &self.library_root),
        })
    }

    fn dump_sorted(&self, recordings: Vec<Recording>) -> Vec<Value> {
        fx::swift_sorted_by(recordings, |a, b| fx::string_less(&a.id(), &b.id())).iter().map(|r| self.dump(r)).collect()
    }

    fn scan(&self) -> Value {
        let recordings = RecordingLibraryScanner::scan(&self.scan_root);
        json!({
            "order": recordings.iter().map(|r| self.relative(&r.id())).collect::<Vec<_>>(),
            "recordings": self.dump_sorted(recordings),
        })
    }

    /// `FileManager.subpathsOfDirectory(atPath:)`, sorted.
    fn listing(&self) -> Vec<String> {
        fn walk(folder: &Path, prefix: &str, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), &format!("{name}/"), out);
                }
                out.push(name);
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, "", &mut out);
        fx::swift_sorted_by(out, |a, b| fx::string_less(a, b))
    }

    /// A scan as it is compared: the creation dates that are the time of
    /// the run are not; the order is, when the case says it is one.
    fn comparable(&self, scan: &Value, ordered: bool) -> Value {
        let mut scan = scan.clone();
        if !ordered {
            let mut order: Vec<String> = arr(&scan["order"]).iter().map(|v| s(v).to_string()).collect();
            order.sort();
            scan["order"] = json!(order);
        }
        self.without_run_dates(&mut scan["recordings"]);
        scan
    }

    fn without_run_dates(&self, recordings: &mut Value) {
        for r in recordings.as_array_mut().unwrap() {
            if !self.set_dates.contains(s(&r["created_at"])) {
                r["created_at"] = json!("the time of the run");
            }
        }
    }
}

#[test]
fn library() {
    let swift = reference("kit-library", "library", "library", Work::Root, &[]);
    // The folder by its real path, as the Swift side was given it.
    let base = std::fs::canonicalize(StudioFixtures::temp_dir("lib")).unwrap();
    let mut d = Diff::default();

    for c in arr(&swift) {
        let name = s(&c["name"]);
        // A case folder with a path as long as the Swift side's (a link
        // with an absolute target is as many bytes as that path).
        let length = c["dir_length"].as_u64().unwrap() as usize;
        let taken = nf::path_string(&base).len() + 2 + name.len();
        assert!(length > taken, "the temporary folder's path is too long to rebuild case {name} ({length} bytes)");
        let dir = base.join("p".repeat(length - taken)).join(name);
        assert_eq!(nf::path_string(&dir).len(), length);
        build_tree(arr(&c["tree"]), &dir);

        let sub = |key: &str| match s(&c[key]) {
            "" => dir.clone(),
            rel => fx::appending_path_component(&dir, rel),
        };
        let set_dates: HashSet<String> = arr(&c["tree"])
            .iter()
            .filter_map(|e| e["created"].as_f64())
            .map(|t| bits(nf::date::time_interval_since_reference_date(nf::date::from_time_interval_since_1970(t))))
            .collect();
        let lc = LibraryCase { dir: dir.clone(), scan_root: sub("scan_root"), library_root: sub("library_root"), set_dates };
        let ordered = c["ordered"].as_bool().unwrap();

        d.eq_json(|| format!("{name}: scan"), lc.comparable(&lc.scan(), ordered), lc.comparable(&c["scan"], ordered));

        for f in arr(&c["folders"]) {
            let rel = s(&f["folder"]);
            let folder = if rel.is_empty() { dir.clone() } else { fx::appending_path_component(&dir, rel) };
            let mut rust = json!(lc.dump_sorted(RecordingLibraryScanner::recordings_in_folder(&folder)));
            let mut expected = f["recordings"].clone();
            lc.without_run_dates(&mut rust);
            lc.without_run_dates(&mut expected);
            d.eq_json(|| format!("{name}: recordings(inFolder: {rel:?})"), rust, expected);
        }

        for p in arr(&c["inside"]) {
            let (path, root) = (s(&p["path"]), s(&p["root"]));
            d.eq(
                || format!("{name}: isInside({path:?}, {root:?})"),
                json!(RecordingFileOps::is_inside(&fx::appending_path_component(&dir, path), &fx::appending_path_component(&dir, root))),
                p["out"].clone(),
            );
        }

        for (n, step) in arr(&c["ops"]).iter().enumerate() {
            let op = &step["op"];
            let op_name = s(&op["op"]);
            // "later": well after the files were written; "now": the time of the call.
            let now = if op["now"].as_str() == Some("now") {
                Timestamp::now()
            } else {
                nf::date::adding_time_interval(Timestamp::now(), 3_600.0)
            };
            let recording = || {
                RecordingLibraryScanner::scan(&lc.scan_root).into_iter().find(|r| nf::string_equal(&lc.relative(&r.id()), s(&op["id"])))
            };
            let mut result = json!({"op": op});
            match recording() {
                None => result["missing"] = json!(true),
                Some(rec) => match op_name {
                    "rename" => match RecordingFileOps::rename(&rec, s(&op["to"]), &lc.library_root, now) {
                        Ok((folder, stem)) => {
                            result["folder"] = json!(lc.rel(&folder));
                            result["stem"] = json!(stem);
                        }
                        Err(error) => result["error"] = json!(lc.text(&error.to_string())),
                    },
                    "ensure" => match RecordingFileOps::ensure_not_recording(&rec, now) {
                        Ok(()) => result["ok"] = json!(true),
                        Err(error) => result["error"] = json!(lc.text(&error.to_string())),
                    },
                    "trash-refused" => {
                        // The refusals of moveToTrash / removeTrack that move nothing.
                        let outcome = match op["role"].as_str().and_then(AudioTrackRole::from_raw_value) {
                            Some(role) => RecordingFileOps::remove_track(role, &rec, &lc.library_root, now),
                            None => RecordingFileOps::move_to_trash(&rec, &lc.library_root, now),
                        };
                        match outcome {
                            Ok(moved) => panic!("{name} step {n}: the call moved {moved:?}"),
                            Err(error) => result["error"] = json!(lc.text(&error.to_string())),
                        }
                    }
                    other => panic!("op {other}"),
                },
            }
            result["listing"] = json!(lc.listing());
            result["scan"] = lc.comparable(&lc.scan(), ordered);
            let mut expected = step.clone();
            expected["scan"] = lc.comparable(&step["scan"], ordered);
            d.eq_json(|| format!("{name}: step {n} {op}"), result, expected);
        }
    }
    d.finish(100);
}
