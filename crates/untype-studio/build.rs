//! Embeds the app's Info.plist into the executable (`__TEXT,__info_plist`),
//! as the Swift package does (`Package.swift`, the `untype-studio` target's
//! linker settings), so the bare binary has the bundle identifier
//! `com.giorgosmarinos.untype-studio` — and with it the app's defaults
//! domain — also when it is not inside an `.app`.
//!
//! The plist is `resources/UntypeStudio-Info.plist` (a copy of the Swift
//! project's `Resources/UntypeStudio-Info.plist`) with both version strings
//! replaced by the workspace version.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=resources/UntypeStudio-Info.plist");
    println!("cargo:rerun-if-changed=build.rs");
    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let source = std::fs::read_to_string("resources/UntypeStudio-Info.plist").expect("resources/UntypeStudio-Info.plist");
    let mut out = String::new();
    let mut version_follows = false;
    for line in source.split_inclusive('\n') {
        if version_follows && line.trim_start().starts_with("<string>") {
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            out.push_str(&format!("{indent}<string>{version}</string>\n"));
        } else {
            out.push_str(line);
        }
        version_follows =
            line.contains("<key>CFBundleShortVersionString</key>") || line.contains("<key>CFBundleVersion</key>");
    }
    let path = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("UntypeStudio-Info.plist");
    std::fs::write(&path, out).expect("the plist in OUT_DIR");
    // The executable only: test binaries keep their own (throwaway) identity.
    println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}", path.display());
    println!("cargo:rustc-env=UNTYPE_STUDIO_INFO_PLIST={}", path.display());
}
