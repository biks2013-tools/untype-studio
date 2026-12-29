//! Comparisons with the Swift reference (`test_scripts/swift-reference`,
//! `swiftref kit-*`).
//!
//! Each test reads a file of results the Swift code produced for a file of
//! cases — both in `tests/fixtures/`, see the README there — runs the same
//! cases through this crate and requires the same results, bit for bit
//! where they are numbers. With `SWIFTREF_BIN` set to the `swiftref`
//! executable the results are produced afresh by running it, instead of
//! being read from the committed file.

use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::Timestamp;
use ntakker_core::foundation::date as nfdate;
use serde_json::Value;

use crate::test_support::StudioFixtures;

mod calendar;
mod kit2a_dsp;
mod kit2b;
mod kit2a_ops;
mod library;
mod metadata;
mod naming;
mod search;
mod text;
mod transcript;
mod updater;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// How a `kit-*` subcommand is given its work folder.
#[derive(Clone, Copy)]
enum Work {
    None,
    Dir,
    Root,
}

/// The Swift results for `<name>.cases.json`: the committed `<golden>.json`,
/// or, with `SWIFTREF_BIN`, what `swiftref <command>` writes now.
fn reference(command: &str, cases: &str, golden: &str, work: Work, env: &[(&str, &str)]) -> Value {
    let cases_path = fixtures().join(format!("{cases}.cases.json"));
    let path = match std::env::var_os("SWIFTREF_BIN") {
        None => fixtures().join(format!("{golden}.json")),
        Some(bin) => {
            // By its real path (`/var` is a link), so that both sides name the files alike.
            let dir = std::fs::canonicalize(StudioFixtures::temp_dir(&format!("swiftref-{golden}"))).expect("temporary folder");
            let out = dir.join("out.json");
            let mut run = Command::new(bin);
            run.arg(command);
            match work {
                Work::None => {}
                Work::Dir => {
                    run.arg("--dir").arg(dir.join("work"));
                }
                Work::Root => {
                    run.arg("--root").arg(dir.join("work"));
                }
            }
            run.arg(&cases_path).arg(&out).envs(env.iter().copied());
            let done = run.output().expect("swiftref runs");
            assert!(done.status.success(), "swiftref {command}: {}", String::from_utf8_lossy(&done.stderr));
            out
        }
    };
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    // The one text that differs on purpose: the example of a calendar command names fixer, which
    // took the place of m365mail.
    let text = text.replace("/full/path/m365mail ", "/full/path/fixer ");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Collects the differences of one test, so that a failure shows all of them (up to a limit).
#[derive(Default)]
struct Diff {
    checked: usize,
    failures: Vec<String>,
}

impl Diff {
    fn eq<T: PartialEq + std::fmt::Debug>(&mut self, what: impl FnOnce() -> String, rust: T, swift: T) {
        self.checked += 1;
        if rust != swift && self.failures.len() < 40 {
            self.failures.push(format!("{}\n    rust:  {rust:?}\n    swift: {swift:?}", what()));
        } else if rust != swift {
            self.failures.push(String::new());
        }
    }

    /// Requires that something was compared and nothing differed.
    fn finish(self, at_least: usize) {
        let shown: Vec<&String> = self.failures.iter().filter(|f| !f.is_empty()).collect();
        assert!(
            self.failures.is_empty(),
            "{} of {} comparisons differ from Swift:\n{}",
            self.failures.len(),
            self.checked,
            shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
        );
        assert!(self.checked >= at_least, "only {} comparisons were made (expected at least {at_least})", self.checked);
    }
}

fn bits(d: f64) -> String {
    format!("{:x}", d.to_bits())
}

fn bits32(f: f32) -> String {
    format!("{:x}", f.to_bits())
}

fn date_bits(d: Timestamp) -> String {
    bits(nfdate::time_interval_since_reference_date(d))
}

fn from_bits(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v.as_str().expect("bits"), 16).expect("hexadecimal bits"))
}

fn date_from_bits(v: &Value) -> Timestamp {
    nfdate::from_time_interval_since_reference_date(from_bits(v))
}

fn opt_bits(d: Option<f64>) -> Value {
    d.map(|d| Value::String(bits(d))).unwrap_or(Value::Null)
}

fn opt_str(s: Option<impl Into<String>>) -> Value {
    s.map(|s| Value::String(s.into())).unwrap_or(Value::Null)
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("expected a string: {v}"))
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_else(|| panic!("expected an array: {v}"))
}

fn strings(v: &Value) -> Vec<String> {
    arr(v).iter().map(|x| s(x).to_string()).collect()
}

/// Where two JSON values differ (`path: rust ≠ swift`), a few places at most.
fn differences(rust: &Value, swift: &Value, path: &str, out: &mut Vec<String>) {
    if out.len() >= 6 || rust == swift {
        return;
    }
    match (rust, swift) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys {
                differences(a.get(k).unwrap_or(&Value::Null), b.get(k).unwrap_or(&Value::Null), &format!("{path}.{k}"), out);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                differences(x, y, &format!("{path}[{i}]"), out);
            }
        }
        _ => out.push(format!("{path}: {rust} ≠ {swift}")),
    }
}

impl Diff {
    /// `eq` for large JSON values: a failure names the places that differ.
    fn eq_json(&mut self, what: impl FnOnce() -> String, rust: Value, swift: Value) {
        self.checked += 1;
        if rust != swift {
            let mut places = Vec::new();
            differences(&rust, &swift, "", &mut places);
            if self.failures.len() < 40 {
                self.failures.push(format!("{}\n    {}", what(), places.join("\n    ")));
            } else {
                self.failures.push(String::new());
            }
        }
    }
}
