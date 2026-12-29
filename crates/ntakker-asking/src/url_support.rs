//! The `URL` and `URLComponents` operations the Asking clients use to build
//! their request URLs.
//!
//! How Foundation joins, decodes and re-encodes URL parts is not something
//! to re-derive (a deployment name that already holds `%20` comes out as
//! `%2520`, for one), so every function here calls the Foundation class
//! itself through `objc2`. Each function names the Swift expression it
//! stands for. A URL travels between calls as its `absoluteString`.

use ntakker_core::foundation::Url;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSCharacterSet, NSString, NSURL, NSURLComponents, NSURLQueryItem};

fn ns_url(url: &Url) -> Option<Retained<NSURL>> {
    NSURL::URLWithString(&NSString::from_str(url.absolute_string()))
}

/// `url.host`.
pub fn host(url: &Url) -> Option<String> {
    ns_url(url)?.host().map(|h| h.to_string())
}

/// `url.appendingPathComponent(component).absoluteString`.
///
/// Foundation's own method does the work. It leaves one kind of URL
/// untouched that Swift's `URL` does extend: a URL with a scheme but no
/// `//` (`localhost:4000`, what a base URL typed without `http://` parses
/// to). For those the component is joined to the path by hand, the way
/// the Swift clients were recorded to do it
/// (`tests/fixtures/request.swift.jsonl`, cases `*-endpoint-19` and
/// `*-endpoint-24` to `-30`).
pub fn appending_path_component(url: &Url, component: &str) -> String {
    let original = url.absolute_string().to_string();
    let appended = ns_url(url)
        .and_then(|u| u.URLByAppendingPathComponent(&NSString::from_str(component)))
        .and_then(|u| u.absoluteString())
        .map(|text| text.to_string());
    match appended {
        Some(text) if text != original => text,
        _ => append_by_hand(&original, component),
    }
}

fn append_by_hand(original: &str, component: &str) -> String {
    let cut = original.find(['?', '#']).unwrap_or(original.len());
    let (before, rest) = original.split_at(cut);
    let (scheme, path) = match before.find(':') {
        Some(colon) => before.split_at(colon + 1),
        None => ("", before),
    };
    // Swift writes the path anew: a colon in it comes out escaped
    // (`urn:a:b` gives `urn:a%3Ab/...`), and an empty path gets no slash
    // (`x:` gives `x:chat/completions`).
    let path = path.replace(':', "%3A");
    let separator = if path.is_empty() || path.ends_with('/') { "" } else { "/" };
    format!("{scheme}{path}{separator}{}{rest}", percent_encode_url_path_allowed(component))
}

/// `URL(string: reference, relativeTo: URL(string: base))?.absoluteString`:
/// where a `Location` header leads.
pub fn absolute_string_relative_to(reference: &str, base: &str) -> Option<String> {
    let base = NSURL::URLWithString(&NSString::from_str(base))?;
    let url = NSURL::URLWithString_relativeToURL(&NSString::from_str(reference), Some(&base))?;
    Some(url.absoluteString()?.to_string())
}

/// `s.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? s`.
pub fn percent_encode_url_path_allowed(s: &str) -> String {
    let allowed = NSCharacterSet::URLPathAllowedCharacterSet();
    match NSString::from_str(s).stringByAddingPercentEncodingWithAllowedCharacters(&allowed) {
        Some(encoded) => encoded.to_string(),
        None => s.to_string(),
    }
}

/// A Swift `URLComponents` value.
pub struct UrlComponents {
    inner: Retained<NSURLComponents>,
}

impl UrlComponents {
    /// `URLComponents(url: url, resolvingAgainstBaseURL: false) ?? URLComponents()`.
    pub fn from_url_or_empty(url: &Url) -> UrlComponents {
        let inner = ns_url(url)
            .and_then(|u| NSURLComponents::componentsWithURL_resolvingAgainstBaseURL(&u, false))
            .unwrap_or_else(NSURLComponents::new);
        UrlComponents { inner }
    }

    /// `comps.scheme`.
    pub fn scheme(&self) -> Option<String> {
        self.inner.scheme().map(|s| s.to_string())
    }

    /// `comps.scheme = scheme`.
    pub fn set_scheme(&self, scheme: &str) {
        self.inner.setScheme(Some(&NSString::from_str(scheme)));
    }

    /// `comps.host`.
    pub fn host(&self) -> Option<String> {
        self.inner.host().map(|s| s.to_string())
    }

    /// `comps.host = host`.
    pub fn set_host(&self, host: &str) {
        self.inner.setHost(Some(&NSString::from_str(host)));
    }

    /// `comps.path` (percent-decoded; empty when there is none).
    pub fn path(&self) -> String {
        self.inner.path().map(|s| s.to_string()).unwrap_or_default()
    }

    /// `comps.path = path` (Foundation percent-encodes what it is given).
    pub fn set_path(&self, path: &str) {
        self.inner.setPath(Some(&NSString::from_str(path)));
    }

    /// `comps.queryItems = [URLQueryItem(name:value:), …]`.
    pub fn set_query_items(&self, items: &[(String, Option<String>)]) {
        let items: Vec<Retained<NSURLQueryItem>> = items
            .iter()
            .map(|(name, value)| {
                let value = value.as_deref().map(NSString::from_str);
                NSURLQueryItem::queryItemWithName_value(&NSString::from_str(name), value.as_deref())
            })
            .collect();
        self.inner.setQueryItems(Some(&NSArray::from_retained_slice(&items)));
    }

    /// `comps.queryItems ?? []`.
    pub fn query_items(&self) -> Vec<(String, Option<String>)> {
        match self.inner.queryItems() {
            Some(items) => items
                .iter()
                .map(|item| (item.name().to_string(), item.value().map(|v| v.to_string())))
                .collect(),
            None => Vec::new(),
        }
    }

    /// `comps.url?.absoluteString`.
    pub fn url(&self) -> Option<String> {
        self.inner.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string())
    }
}
