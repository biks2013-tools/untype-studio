//! Port of `Sources/UntypeStudioKit/Update/StudioUpdater.swift` — FR-STU-32.
//!
//! untype studio looks for a newer version among its GitHub releases
//! (biks2013-tools/untype-studio, `releases/latest`) and offers to install
//! it: the release's notarized zip is downloaded, checked (its SHA-256
//! against the release's SHA256SUMS, its signature against the running
//! app's own designated requirement), put in the place of the running app,
//! and the studio starts again. Ported from untype's updater (its plan-079);
//! the studio's versions are `0.9.0`-style, tagged `v0.9.0`.
//!
//! Swift's `async` functions are blocking calls here; `URLSession` is
//! `ureq` (the system's trust store, redirects followed, any status an
//! answer). The code-signature checks call the Security framework's own
//! functions with the flags Swift passes.

use std::cmp::Ordering;
use std::ffi::c_void;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use apple_av::files;
use jiff::Timestamp;
use ntakker_core::foundation::{self as nf, AnyError, Url, Uuid, date as nfdate, parse_int};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{NSBundle, NSDictionary, NSFileManager, NSString, NSURL};
use sha2::{Digest, Sha256};
use unicode_segmentation::UnicodeSegmentation;
use ureq::tls::{RootCerts, TlsConfig};

use crate::calendar::calendar_command::termination_status;
use crate::foundation_ext::{self as fx, JsonValue, Regex};

/// A studio version, `0.9.0` → [0, 9, 0], compared part by part.
#[derive(Debug, Clone)]
pub struct StudioVersion {
    pub parts: Vec<i64>,
}

static VERSION_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(\.\d+)*$"));
static CHANGES_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^## Changes in [^\n]*$"));

impl StudioVersion {
    /// `0.9.0` or `v0.9.0`; nil for anything else.
    ///
    /// This is `StudioVersion(_:)` for a native Swift `String` (a literal,
    /// a tag without its `v`): Swift's own regular expressions decide,
    /// which work on whole `Character`s. See [`StudioVersion::from_bridged`].
    pub fn new(text: &str) -> Option<StudioVersion> {
        let trimmed = if fx::has_prefix(text, "v") { fx::drop_first(text, 1) } else { text };
        if !Self::is_version_text(trimmed) {
            return None;
        }
        Some(Self::parts_of(trimmed))
    }

    /// `StudioVersion(_:)` for a `String` that wraps an `NSString`: the
    /// bundle's version or a property list's. Swift searches such a string
    /// itself when it is ASCII (as it does a native string), and lets
    /// `NSString` search it otherwise — with ICU's regular expressions:
    /// `$` also before a last line break, `\d` decimal digits only, no
    /// regard for combining marks. (Measured with Swift, see
    /// `versions_bridged` in `tests/fixtures/text.json`.) A leading `v`
    /// makes the rest a native string (`String(text.dropFirst())`).
    pub fn from_bridged(text: &str) -> Option<StudioVersion> {
        if fx::has_prefix(text, "v") || text.is_ascii() {
            return Self::new(text);
        }
        VERSION_PATTERN.first_match(text)?;
        Some(Self::parts_of(text))
    }

    /// `trimmed.split(separator: ".").compactMap { Int($0) }`: a part an
    /// `Int` cannot hold is left out.
    fn parts_of(trimmed: &str) -> StudioVersion {
        StudioVersion { parts: nf::split_character(trimmed, ".", true).into_iter().filter_map(parse_int).collect() }
    }

    /// `^\d+(\.\d+)*$` as Swift's regular expressions match it: the whole
    /// text, `Character` by `Character`; `\d` is a `Character` whose first
    /// scalar is a number of any kind (`٤`, `½`, `二`, also with a combining
    /// mark on it).
    fn is_version_text(text: &str) -> bool {
        let mut digits = 0;
        let mut any = false;
        for g in text.graphemes(true) {
            if fx::character_is_number(g) {
                digits += 1;
                any = true;
            } else if g == "." && digits > 0 {
                digits = 0;
            } else {
                return false;
            }
        }
        any && digits > 0
    }

    /// The running app's version (`CFBundleShortVersionString`).
    pub fn current() -> Option<StudioVersion> {
        autoreleasepool(|_| {
            let value = NSBundle::mainBundle().objectForInfoDictionaryKey(&fx::ns("CFBundleShortVersionString"))?;
            let text = value.downcast::<NSString>().ok()?.to_string();
            StudioVersion::from_bridged(&text)
        })
    }

    fn less(a: &StudioVersion, b: &StudioVersion) -> bool {
        for i in 0..a.parts.len().max(b.parts.len()) {
            let x = a.parts.get(i).copied().unwrap_or(0);
            let y = b.parts.get(i).copied().unwrap_or(0);
            if x != y {
                return x < y;
            }
        }
        false
    }
}

impl fmt::Display for StudioVersion {
    /// `description`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self.parts.iter().map(i64::to_string).collect();
        write!(f, "{}", parts.join("."))
    }
}

impl PartialEq for StudioVersion {
    fn eq(&self, other: &Self) -> bool {
        !Self::less(self, other) && !Self::less(other, self)
    }
}

impl Eq for StudioVersion {}

impl PartialOrd for StudioVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for StudioVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        if Self::less(self, other) {
            Ordering::Less
        } else if Self::less(other, self) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

/// A release of the studio on GitHub.
#[derive(Debug, Clone)]
pub struct StudioRelease {
    pub tag: String,
    pub version: StudioVersion,
    /// The release's notes (Markdown).
    pub notes: String,
    pub page: Url,
    /// The notarized zip of the app, and the file of checksums.
    pub archive: Url,
    pub archive_name: String,
    pub checksums: Url,
}

impl PartialEq for StudioRelease {
    fn eq(&self, other: &Self) -> bool {
        nf::string_equal(&self.tag, &other.tag) && self.archive == other.archive
    }
}

impl StudioRelease {
    /// The release in GitHub's answer to `releases/latest` (nil when it is
    /// not a release of the app: another tag, a draft, no zip of the app).
    pub fn parse(latest_release: &[u8]) -> Option<StudioRelease> {
        let root = JsonValue::parse(latest_release).ok()?;
        let object = root.as_object()?;
        let tag = object.get("tag_name")?.as_string()?;
        // With its `v` the tag is searched as a native string (`String(text.dropFirst())`).
        if !fx::has_prefix(tag, "v") {
            return None;
        }
        let version = StudioVersion::new(tag)?;
        if object.get("draft").and_then(JsonValue::as_bool) == Some(true) {
            return None;
        }
        if object.get("prerelease").and_then(JsonValue::as_bool) == Some(true) {
            return None;
        }
        let page = object.get("html_url").and_then(JsonValue::as_string).and_then(Url::from_string)?;
        // `as? [[String: Any]]`: every element has to be an object.
        let assets = object.get("assets")?.as_array()?;
        if !assets.iter().all(|a| a.as_object().is_some()) {
            return None;
        }
        let asset = |name: &str| -> Option<Url> {
            for asset in assets {
                let asset = asset.as_object()?;
                if asset.get("name").and_then(JsonValue::as_string).is_some_and(|n| nf::string_equal(n, name)) {
                    return asset.get("browser_download_url").and_then(JsonValue::as_string).and_then(Url::from_string);
                }
            }
            None
        };
        // scripts/release.sh: the zip is made again after the ticket is stapled.
        let archive_name = format!("untype-studio-{version}.zip");
        let archive = asset(&archive_name)?;
        let checksums = asset("SHA256SUMS")?;
        Some(StudioRelease {
            tag: tag.to_string(),
            version,
            notes: object.get("body").and_then(JsonValue::as_string).unwrap_or("").to_string(),
            page,
            archive,
            archive_name,
            checksums,
        })
    }

    /// What changed, for the offer: the "Changes in <version>" part of the
    /// notes (everything when they have none).
    ///
    /// The notes are a JSON value: an `NSString` inside the `String`, which
    /// `NSString` searches for the heading, with ICU's regular expressions
    /// (a `\r\n` ends the heading's line). What follows the heading is a
    /// new, native `String`, in which Swift's own regular expressions look
    /// for the next heading.
    pub fn changes(&self) -> String {
        let mut text: &str = &self.notes;
        if let Some((_, upper)) = CHANGES_PATTERN.first_match(&self.notes) {
            text = &self.notes[upper..];
            if let Some(lower) = Self::next_heading(text) {
                text = &text[..lower];
            }
        }
        nf::trimming_whitespaces_and_newlines(text).to_string()
    }

    /// Where `(?m)^## ` first matches in a native `String`: `## ` at the
    /// start of the text or after a newline `Character`.
    fn next_heading(text: &str) -> Option<usize> {
        let graphemes: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
        let mut line_start = true;
        for (i, (at, g)) in graphemes.iter().enumerate() {
            if line_start
                && *g == "#"
                && graphemes.get(i + 1).map(|x| x.1) == Some("#")
                && graphemes.get(i + 2).map(|x| x.1) == Some(" ")
            {
                return Some(*at);
            }
            line_start = fx::character_is_newline(g);
        }
        None
    }

    /// The checksum of `name` in a `shasum -a 256` file.
    pub fn checksum(name: &str, sums: &str) -> Option<String> {
        for line in fx::split_where(sums, fx::character_is_newline) {
            let parts = nf::split_character(line, " ", true);
            if parts.len() == 2
                && nf::string_equal(parts[1].trim_matches('*'), name)
                && nf::character_count(parts[0]) == 64
            {
                return Some(fx::lowercased(parts[0]));
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioUpdateError {
    NotAnApp,
    NotWritable(String),
    Network(String),
    Checksum,
    Unpack(String),
    Signature(String),
    NotNewer,
    Busy(String),
}

impl fmt::Display for StudioUpdateError {
    /// `errorDescription`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnApp => {
                write!(f, "This copy of untype studio is not an installed app, so it cannot update itself.")
            }
            Self::NotWritable(folder) => write!(
                f,
                "untype studio cannot write in {folder}. Download the new version from the release page and replace the app by hand."
            ),
            Self::Network(message) => write!(f, "The download failed: {message}"),
            Self::Checksum => write!(
                f,
                "The downloaded file does not match the checksum published with the release. Nothing was installed."
            ),
            Self::Unpack(message) => write!(f, "The downloaded file could not be opened: {message}"),
            Self::Signature(message) => write!(
                f,
                "The downloaded app is not signed as this untype studio is ({message}). Nothing was installed. Install it from the release page once."
            ),
            Self::NotNewer => {
                write!(f, "The downloaded app is not newer than the one running. Nothing was installed.")
            }
            Self::Busy(what) => write!(f, "{what} Install the update afterwards."),
        }
    }
}

impl std::error::Error for StudioUpdateError {}

// MARK: - Security framework

type CFTypeRef = *const c_void;
type OSStatus = i32;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFErrorCopyDescription(error: CFTypeRef) -> CFTypeRef;
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCopyStaticCode(code: CFTypeRef, flags: u32, static_code: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCopyDesignatedRequirement(code: CFTypeRef, flags: u32, requirement: *mut CFTypeRef) -> OSStatus;
    fn SecRequirementCopyString(requirement: CFTypeRef, flags: u32, text: *mut CFTypeRef) -> OSStatus;
    fn SecRequirementCreateWithString(text: CFTypeRef, flags: u32, requirement: *mut CFTypeRef) -> OSStatus;
    fn SecStaticCodeCreateWithPath(path: CFTypeRef, flags: u32, static_code: *mut CFTypeRef) -> OSStatus;
    fn SecStaticCodeCheckValidityWithErrors(
        static_code: CFTypeRef,
        flags: u32,
        requirement: CFTypeRef,
        errors: *mut CFTypeRef,
    ) -> OSStatus;
}

const ERR_SEC_SUCCESS: OSStatus = 0;
const K_SEC_CS_CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
const K_SEC_CS_CHECK_NESTED_CODE: u32 = 1 << 3;
const K_SEC_CS_STRICT_VALIDATE: u32 = 1 << 4;

/// An owned Core Foundation object.
struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a Copy/Create function and is released once.
            unsafe { CFRelease(self.0) };
        }
    }
}

/// A `CFString` the caller owns, as a `String`.
fn take_string(cf: CFTypeRef) -> Option<String> {
    // SAFETY: `CFString` is toll-free bridged to `NSString`; the +1 reference is taken over.
    let text: Retained<NSString> = unsafe { Retained::from_raw(cf as *mut NSString) }?;
    Some(text.to_string())
}

/// A code requirement (`SecRequirement`).
pub struct SecRequirement(Owned);

impl SecRequirement {
    /// `SecRequirementCreateWithString(text, [], …)`: a requirement from
    /// its text (e.g. `identifier "com.example.app"`).
    pub fn from_string(text: &str) -> Option<SecRequirement> {
        let text = fx::ns(text);
        let mut out: CFTypeRef = std::ptr::null();
        // SAFETY: a valid CFString (toll-free bridged) and an out pointer.
        let status = unsafe { SecRequirementCreateWithString(Retained::as_ptr(&text).cast(), 0, &mut out) };
        if status == ERR_SEC_SUCCESS && !out.is_null() { Some(SecRequirement(Owned(out))) } else { None }
    }

    /// `SecRequirementCopyString`.
    pub fn string(&self) -> Option<String> {
        let mut text: CFTypeRef = std::ptr::null();
        // SAFETY: a valid requirement and an out pointer.
        let status = unsafe { SecRequirementCopyString(self.0.0, 0, &mut text) };
        if status != ERR_SEC_SUCCESS || text.is_null() {
            return None;
        }
        take_string(text)
    }
}

/// The steps of installing a release that do not need the user interface.
pub struct StudioUpdateInstaller;

impl StudioUpdateInstaller {
    pub const LATEST_RELEASE_URL: &'static str =
        "https://api.github.com/repos/biks2013-tools/untype-studio/releases/latest";

    /// A generic client name: nothing about the user or the Mac.
    pub(crate) const USER_AGENT: &'static str = "untype-studio-updater";
    /// `request.timeoutInterval`.
    pub(crate) const TIMEOUT_SECONDS: u64 = 60;

    fn agent() -> ureq::Agent {
        let wait = Some(Duration::from_secs(Self::TIMEOUT_SECONDS));
        ureq::Agent::config_builder()
            // Any status is an answer, as with URLSession.
            .http_status_as_error(false)
            .user_agent(Self::USER_AGENT)
            // URLRequest's timeout is the longest wait for the next piece of the
            // answer, not for all of it; each phase up to the body gets it here.
            .timeout_resolve(wait)
            .timeout_connect(wait)
            .timeout_send_request(wait)
            .timeout_recv_response(wait)
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build()
            .into()
    }

    /// `session.data(for:)`: the status and the body.
    fn data(url: &str, accept: Option<&str>) -> Result<(u16, Vec<u8>), ureq::Error> {
        let mut request = Self::agent().get(url);
        if let Some(accept) = accept {
            request = request.header("Accept", accept);
        }
        let mut response = request.call()?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        response.body_mut().as_reader().read_to_end(&mut body)?;
        Ok((status, body))
    }

    pub fn latest_release() -> Result<Option<StudioRelease>, AnyError> {
        Self::latest_release_at(Self::LATEST_RELEASE_URL)
    }

    /// `latestRelease` asked of `url` (Swift's tests pass a `URLSession`; here the address is the seam).
    pub fn latest_release_at(url: &str) -> Result<Option<StudioRelease>, AnyError> {
        let (status, data) = Self::data(url, Some("application/vnd.github+json"))?;
        if status != 200 {
            return Err(StudioUpdateError::Network(format!("GitHub answered {status}")).into());
        }
        Ok(StudioRelease::parse(&data))
    }

    pub fn sha256(file: &Path) -> Result<String, AnyError> {
        // `FileHandle(forReadingFrom:)` reports a missing file as NSFileNoSuchFileError.
        let mut handle = std::fs::File::open(file).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                nf::FoundationError::cocoa(4, Some(&nf::path_string(file)))
            } else {
                nf::cocoa_read_error(&e, file)
            }
        })?;
        let mut hasher = Sha256::new();
        let mut chunk = vec![0u8; 1 << 20];
        loop {
            let n = handle.read(&mut chunk).map_err(|e| nf::cocoa_read_error(&e, file))?;
            if n == 0 {
                break;
            }
            hasher.update(&chunk[..n]);
        }
        Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }

    /// The running app's own designated requirement. A Developer ID build
    /// names its team and bundle id, so a later release satisfies it; an
    /// ad-hoc build names only its own code, so nothing else does.
    pub fn own_requirement() -> Result<SecRequirement, StudioUpdateError> {
        let failed = || StudioUpdateError::Signature("this copy has no signature to compare with".to_string());
        let mut code: CFTypeRef = std::ptr::null();
        // SAFETY: out pointers to null; each object made is owned and released.
        unsafe {
            if SecCodeCopySelf(0, &mut code) != ERR_SEC_SUCCESS || code.is_null() {
                return Err(failed());
            }
            let code = Owned(code);
            let mut static_code: CFTypeRef = std::ptr::null();
            if SecCodeCopyStaticCode(code.0, 0, &mut static_code) != ERR_SEC_SUCCESS || static_code.is_null() {
                return Err(failed());
            }
            let static_code = Owned(static_code);
            let mut requirement: CFTypeRef = std::ptr::null();
            if SecCodeCopyDesignatedRequirement(static_code.0, 0, &mut requirement) != ERR_SEC_SUCCESS
                || requirement.is_null()
            {
                return Err(failed());
            }
            Ok(SecRequirement(Owned(requirement)))
        }
    }

    /// Whether the running app is signed with a Developer ID (an ad-hoc
    /// build cannot take a release: no release satisfies its requirement).
    pub fn is_developer_id_signed() -> bool {
        let Ok(requirement) = Self::own_requirement() else { return false };
        let Some(text) = requirement.string() else { return false };
        fx::contains(&text, "certificate leaf[subject.OU]")
    }

    /// Checks that `app` is whole, signed, and signed as `requirement` says.
    pub fn verify(app: &Path, requirement: &SecRequirement) -> Result<(), StudioUpdateError> {
        autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&fx::ns(&nf::path_string(app)));
            let mut static_code: CFTypeRef = std::ptr::null();
            // SAFETY: `NSURL` is toll-free bridged to `CFURL`; out pointers start null.
            let made = unsafe { SecStaticCodeCreateWithPath(Retained::as_ptr(&url).cast(), 0, &mut static_code) };
            if made != ERR_SEC_SUCCESS || static_code.is_null() {
                return Err(StudioUpdateError::Signature("it cannot be read as an app".to_string()));
            }
            let static_code = Owned(static_code);
            let flags = K_SEC_CS_CHECK_ALL_ARCHITECTURES | K_SEC_CS_CHECK_NESTED_CODE | K_SEC_CS_STRICT_VALIDATE;
            let mut error: CFTypeRef = std::ptr::null();
            // SAFETY: valid objects; the error, when set, is owned by the caller.
            let status =
                unsafe { SecStaticCodeCheckValidityWithErrors(static_code.0, flags, requirement.0.0, &mut error) };
            let error = Owned(error);
            if status != ERR_SEC_SUCCESS {
                let reason = if error.0.is_null() {
                    None
                } else {
                    // SAFETY: a valid CFError; the description is owned by the caller.
                    take_string(unsafe { CFErrorCopyDescription(error.0) })
                };
                return Err(StudioUpdateError::Signature(reason.unwrap_or_else(|| format!("status {status}"))));
            }
            Ok(())
        })
    }

    /// Run `tool`; its exit status and what it printed (output and error
    /// output together, in the order written).
    pub(crate) fn run(tool: &str, arguments: &[&str]) -> Result<(i32, String), AnyError> {
        let (mut reader, writer) = std::io::pipe()?;
        // `Process` hands its arguments over as the file system spells them.
        let mut child = Command::new(tool)
            .args(arguments.iter().map(|a| fx::file_system_representation(a)))
            .stdout(writer.try_clone()?)
            .stderr(writer)
            .spawn()
            .map_err(|e| nf::cocoa_read_error(&e, Path::new(tool)))?;
        let mut data = Vec::new();
        let _ = reader.read_to_end(&mut data);
        let status = child.wait()?;
        Ok((termination_status(status), String::from_utf8_lossy(&data).into_owned()))
    }

    /// Downloads, checks and unpacks `release` next to `installed` (same
    /// volume). Returns the new app, ready to take its place.
    pub fn prepare(
        release: &StudioRelease,
        installed: &Path,
        current: &StudioVersion,
        requirement: Option<SecRequirement>,
        progress: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<PathBuf, AnyError> {
        if fx::path_extension(installed) != "app" {
            return Err(StudioUpdateError::NotAnApp.into());
        }
        let parent = nf::deleting_last_path_component(installed);
        let writable = |path: &Path| -> bool {
            autoreleasepool(|_| NSFileManager::defaultManager().isWritableFileAtPath(&fx::ns(&nf::path_string(path))))
        };
        if !(writable(&parent) && writable(installed)) {
            return Err(StudioUpdateError::NotWritable(nf::path_string(&parent)).into());
        }
        let requirement = match requirement {
            Some(r) => r,
            None => Self::own_requirement()?,
        };
        let work = files::item_replacement_directory(installed, true)?;

        progress(&format!("Downloading {}…", release.version));
        let archive = fx::appending_path_component(&work, &release.archive_name);
        let downloaded = (|| -> Result<(), AnyError> {
            let mut response = Self::agent().get(release.archive.absolute_string()).call()?;
            // As URLSession does, the answer's body goes to a temporary file first, whatever the status.
            let temporary = std::env::temp_dir().join(format!("CFNetworkDownload_{}.tmp", Uuid::new().uuid_string()));
            let copied = std::fs::File::create(&temporary)
                .and_then(|mut file| std::io::copy(&mut response.body_mut().as_reader(), &mut file));
            if let Err(error) = copied {
                let _ = std::fs::remove_file(&temporary);
                return Err(error.into());
            }
            let status = response.status().as_u16();
            if status != 200 {
                let _ = std::fs::remove_file(&temporary);
                return Err(StudioUpdateError::Network(format!("the server answered {status}")).into());
            }
            if let Err(error) = files::move_item(&temporary, &archive) {
                let _ = std::fs::remove_file(&temporary);
                return Err(error.into());
            }
            let (sums_status, sums) = Self::data(release.checksums.absolute_string(), None)?;
            if sums_status != 200 {
                return Err(StudioUpdateError::Network("the checksums could not be read".to_string()).into());
            }
            progress("Checking the download…");
            let expected = StudioRelease::checksum(&release.archive_name, &String::from_utf8_lossy(&sums));
            match expected {
                Some(expected) if Self::sha256(&archive)? == expected => Ok(()),
                _ => Err(StudioUpdateError::Checksum.into()),
            }
        })();
        if let Err(error) = downloaded {
            return Err(match error.downcast::<StudioUpdateError>() {
                Ok(own) => (*own).into(),
                Err(other) => StudioUpdateError::Network(other.to_string()).into(),
            });
        }

        let unpacked = fx::appending_path_component(&work, "unpacked");
        let (status, output) =
            Self::run("/usr/bin/ditto", &["-x", "-k", &nf::path_string(&archive), &nf::path_string(&unpacked)])?;
        if status != 0 {
            return Err(StudioUpdateError::Unpack(nf::trimming_whitespaces_and_newlines(&output).to_string()).into());
        }
        let name = fx::last_path_component(installed);
        let app = fx::appending_path_component(&unpacked, &name);
        if !files::file_exists(&app) {
            return Err(StudioUpdateError::Unpack(format!("it does not hold {name}")).into());
        }
        Self::verify(&app, &requirement)?;
        let version = Self::bundle_version(&app);
        match version {
            Some(version) if version > *current && version == release.version => Ok(app),
            _ => Err(StudioUpdateError::NotNewer.into()),
        }
    }

    /// `CFBundleShortVersionString` of the app at `app`, read from its `Contents/Info.plist`.
    fn bundle_version(app: &Path) -> Option<StudioVersion> {
        autoreleasepool(|_| {
            let plist = fx::appending_path_component(app, "Contents/Info.plist");
            let url = NSURL::fileURLWithPath(&fx::ns(&nf::path_string(&plist)));
            // SAFETY: a property list holds only property-list objects, read through `AnyObject`.
            #[allow(deprecated)]
            let info: Retained<NSDictionary<NSString, AnyObject>> =
                unsafe { NSDictionary::dictionaryWithContentsOfURL(&url) }?;
            let value = info.objectForKey(&fx::ns("CFBundleShortVersionString"))?;
            let text = value.downcast::<NSString>().ok()?.to_string();
            StudioVersion::from_bridged(&text)
        })
    }

    /// The script that takes over when the studio quits: it waits for the
    /// process to end, puts the new app in the place of the old one (which
    /// comes back if that fails) and opens it.
    pub fn swap_script(pid: i32, new: &Path, installed: &Path, backup: &Path, log: &Path) -> String {
        let quoted = |url: &Path| -> String { format!("'{}'", nf::replacing_occurrences(&nf::path_string(url), "'", "'\\''")) };
        let (log, installed, backup, new) = (quoted(log), quoted(installed), quoted(backup), quoted(new));
        format!(
            r#"#!/bin/sh
exec >> {log} 2>&1
echo "$(date -u +%FT%TZ) update: waiting for untype studio ({pid}) to quit"
n=0
while kill -0 {pid} 2>/dev/null; do
  n=$((n + 1))
  if [ "$n" -gt 300 ]; then echo "update: untype studio did not quit; nothing was changed"; exit 1; fi
  sleep 0.2
done
if mv {installed} {backup}; then
  if mv {new} {installed}; then
    echo "$(date -u +%FT%TZ) update: installed"
    rm -rf {backup}
  else
    echo "update: the new app could not be put in place; the previous one is back"
    mv {backup} {installed}
  fi
else
  echo "update: the installed app could not be moved; nothing was changed"
fi
/usr/bin/open {installed}"#
        )
    }

    /// Starts the swap script, which outlives the studio.
    pub fn start_swap(new: &Path, installed: &Path, log: &Path) -> Result<(), AnyError> {
        let work = nf::deleting_last_path_component(&nf::deleting_last_path_component(new));
        let script = fx::appending_path_component(&work, "swap.sh");
        let backup = fx::appending_path_component(&work, "previous.app");
        files::create_directory(nf::deleting_last_path_component(log), true)?;
        let text = Self::swap_script(std::process::id() as i32, new, installed, &backup, log);
        nf::write_string_atomically(&text, &script)?;
        Command::new("/bin/sh")
            .arg(fx::file_system_representation(&nf::path_string(&script)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| nf::cocoa_read_error(&e, Path::new("/bin/sh")))?;
        Ok(())
    }
}

/// When to look for a release and when to offer it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StudioUpdatePolicy {
    pub last_check: Option<Timestamp>,
    /// The version the user said to skip.
    pub skipped: Option<String>,
    /// The version already offered since the studio started.
    pub offered: Option<String>,
}

impl StudioUpdatePolicy {
    /// Between two looks at GitHub.
    pub const CHECK_INTERVAL: f64 = 6.0 * 3600.0;

    pub fn new(last_check: Option<Timestamp>, skipped: Option<String>, offered: Option<String>) -> Self {
        StudioUpdatePolicy { last_check, skipped, offered }
    }

    pub fn is_check_due(&self, now: Timestamp) -> bool {
        let Some(last_check) = self.last_check else { return true };
        nfdate::time_interval_since(now, last_check) >= Self::CHECK_INTERVAL
    }

    pub fn is_newer(release: &StudioRelease, current: Option<&StudioVersion>) -> bool {
        let Some(current) = current else { return false };
        release.version > *current
    }

    /// Whether to put the offer in front of the user now: once per version
    /// and start, not a skipped version, and not while minutes are being
    /// written or a copy is being made.
    pub fn should_offer(&self, release: &StudioRelease, current: Option<&StudioVersion>, busy: bool) -> bool {
        let version = release.version.to_string();
        Self::is_newer(release, current)
            && self.skipped.as_deref() != Some(version.as_str())
            && self.offered.as_deref() != Some(version.as_str())
            && !busy
    }
}
