//! Port of `Sources/UntypeStudioKit/Ask/TimecodeLinks.swift`.
//!
//! Turns the `[mm:ss]` / `[hh:mm:ss]` citations in an Ask answer or in
//! minutes into Markdown links the app opens as "seek the player".

use std::sync::LazyLock;

use ntakker_core::foundation::{self as nf, Url, parse_double, parse_int};

use crate::foundation_ext::{self as fx, Regex};

pub struct TimecodeLinks;

static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[((?:\d{1,2}:)?\d{1,3}:\d{2})\](?!\()"));

impl TimecodeLinks {
    pub const SCHEME: &'static str = "untype-studio";

    /// Seconds for `mm:ss` or `hh:mm:ss` (no brackets).
    ///
    /// Where the sum does not fit an `Int`, Swift stops the program; here
    /// the code is not a time (`None`).
    pub fn seconds_from_code(code: &str) -> Option<f64> {
        let parts: Vec<Option<i64>> = nf::split_character(code, ":", true).into_iter().map(parse_int).collect();
        if !(parts.len() == 2 || parts.len() == 3) {
            return None;
        }
        let n: Vec<i64> = parts.into_iter().collect::<Option<_>>()?;
        if !n.iter().skip(1).all(|v| *v < 60) {
            return None;
        }
        let total = if n.len() == 3 {
            n[0].checked_mul(3600)?.checked_add(n[1].checked_mul(60)?)?.checked_add(n[2])?
        } else {
            n[0].checked_mul(60)?.checked_add(n[1])?
        };
        Some(total as f64)
    }

    /// The seek URL for a time.
    pub fn url(seconds: f64) -> Url {
        // Int(seconds): toward zero (Swift stops the program for a value an Int cannot hold).
        Url::from_string(&format!("{}://seek?t={}", Self::SCHEME, seconds as i64)).expect("a seek URL is a URL")
    }

    /// The time a seek URL points at.
    pub fn seconds_from_url(url: &Url) -> Option<f64> {
        let parts = fx::url_parts(url)?;
        if parts.scheme.as_deref() != Some(Self::SCHEME) || parts.host.as_deref() != Some("seek") {
            return None;
        }
        let t = parts.query_items?.into_iter().find(|(name, _)| name == "t")?.1?;
        parse_double(&t)
    }

    /// Replace each bracketed timecode with a Markdown link. Timecodes
    /// that are already links are left alone; codes that are not valid
    /// times (`[12:75]`) are left as text.
    pub fn linkify(markdown: &str) -> String {
        let mut out = String::new();
        let mut cursor = 0;
        for m in PATTERN.matches(markdown) {
            let Some((code_start, code_end)) = m.groups.get(1).copied().flatten() else { continue };
            let code = &markdown[code_start..code_end];
            let Some(s) = Self::seconds_from_code(code) else { continue };
            let (start, end) = m.range();
            out.push_str(&markdown[cursor..start]);
            out.push_str(&format!("[{code}]({})", Self::url(s).absolute_string()));
            cursor = end;
        }
        out.push_str(&markdown[cursor..]);
        out
    }
}
