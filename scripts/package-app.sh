#!/usr/bin/env bash
# scripts/package-app.sh
#
# Builds `dist/untype-studio.app` (bundle id `com.giorgosmarinos.untype-studio`)
# from `cargo build --release -p untype-studio` and the Swift on-device
# bridge (`bridge/ondevice-bridge`). It is the Rust counterpart of the Swift
# project's `scripts/package-untype-studio-app.sh` and assembles the same
# bundle: the same Info.plist, icon, PkgInfo, executable name and signing.
# What the Rust bundle has in addition is the bridge:
#
#   Contents/Frameworks/libUntypeOnDevice.dylib      (Parakeet / WhisperKit)
#   Contents/Resources/swift-transformers_Hub.bundle (read by the dylib)
#   Contents/Resources/swift-crypto_Crypto.bundle
#
# The Info.plist source is `crates/untype-studio/resources/UntypeStudio-Info.plist`
# (a copy of the Swift project's `Resources/UntypeStudio-Info.plist`); the
# icon is `crates/untype-studio/resources/StudioAppIcon.icns` (a copy of the
# Swift project's `Resources/StudioAppIcon.icns`).
#
# Required environment (no defaults; the project is on a shared volume and
# build products must stay off it):
#   CARGO_TARGET_DIR           cargo's target directory
#   ONDEVICE_BRIDGE_BUILD_DIR  SwiftPM scratch path of the bridge
#
# Usage:
#   CARGO_TARGET_DIR=… ONDEVICE_BRIDGE_BUILD_DIR=… bash scripts/package-app.sh
#   CODESIGN_IDENTITY="Developer ID Application: …" … bash scripts/package-app.sh

set -euo pipefail

# Resolve repo root regardless of where the script was invoked from.
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." &> /dev/null && pwd)"
cd "${REPO_ROOT}"

APP_NAME="untype-studio"
BUNDLE_ID="com.giorgosmarinos.untype-studio"
DIST_DIR="${REPO_ROOT}/dist"
APP_BUNDLE="${DIST_DIR}/${APP_NAME}.app"
RESOURCES_SRC="${REPO_ROOT}/crates/untype-studio/resources"
PLIST_SRC="${RESOURCES_SRC}/UntypeStudio-Info.plist"
ICON_SRC="${RESOURCES_SRC}/StudioAppIcon.icns"
BRIDGE_PACKAGE="${REPO_ROOT}/bridge/ondevice-bridge"
DYLIB_NAME="libUntypeOnDevice.dylib"
RESOURCE_BUNDLES=("swift-transformers_Hub.bundle" "swift-crypto_Crypto.bundle")

fail() {
  echo "error: $*" >&2
  exit 1
}

[[ -n "${CARGO_TARGET_DIR:-}" ]] || fail "CARGO_TARGET_DIR is not set (cargo's target directory, off the shared volume)"
[[ -n "${ONDEVICE_BRIDGE_BUILD_DIR:-}" ]] || fail "ONDEVICE_BRIDGE_BUILD_DIR is not set (SwiftPM scratch path of bridge/ondevice-bridge)"
[[ -f "${PLIST_SRC}" ]] || fail "Info.plist source not found at ${PLIST_SRC}"
[[ -f "${ICON_SRC}" ]] || fail "icon not found at ${ICON_SRC}"
[[ -f "${BRIDGE_PACKAGE}/Package.swift" ]] || fail "bridge package not found at ${BRIDGE_PACKAGE}"
for tool in cargo swift codesign /usr/libexec/PlistBuddy; do
  command -v "${tool}" > /dev/null || fail "${tool} not found"
done

# The bundle's version is the Info.plist's, and the executable carries the
# workspace's (it embeds a copy of the plist with that version): they must agree.
PLIST_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "${PLIST_SRC}")"
PLIST_BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "${PLIST_SRC}")"
PLIST_EXECUTABLE="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "${PLIST_SRC}")"
CRATE_VERSION="$(cargo pkgid -p "${APP_NAME}" | sed 's/.*[#@]//')"
[[ "${PLIST_VERSION}" == "${CRATE_VERSION}" ]] || fail "Info.plist version ${PLIST_VERSION} is not the workspace version ${CRATE_VERSION}"
[[ "${PLIST_BUNDLE_ID}" == "${BUNDLE_ID}" ]] || fail "Info.plist bundle id is ${PLIST_BUNDLE_ID}, expected ${BUNDLE_ID}"
[[ "${PLIST_EXECUTABLE}" == "${APP_NAME}" ]] || fail "Info.plist executable is ${PLIST_EXECUTABLE}, expected ${APP_NAME}"

# Source paths compiled into the binaries (panic locations, #file,
# assertions) are written relative to the repository and the home folder, so
# the packaged app does not carry the builder's home path.
# (CARGO_ENCODED_RUSTFLAGS: flags separated by 0x1f, because the paths may
# hold spaces. Flags already given in RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS
# are kept in front of these.)
SEP=$'\x1f'
RUST_FLAGS="--remap-path-prefix=${REPO_ROOT}=.${SEP}--remap-path-prefix=${HOME}=~"
if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
  RUST_FLAGS="${CARGO_ENCODED_RUSTFLAGS}${SEP}${RUST_FLAGS}"
elif [[ -n "${RUSTFLAGS:-}" ]]; then
  RUST_FLAGS="$(tr -s ' ' "${SEP}" <<< "${RUSTFLAGS}")${SEP}${RUST_FLAGS}"
fi
SWIFT_PATH_MAP=(-Xswiftc -file-prefix-map -Xswiftc "${REPO_ROOT}=." -Xswiftc -file-prefix-map -Xswiftc "${HOME}=~")

echo "==> cargo build --release -p ${APP_NAME} (this may take several minutes)"
CARGO_ENCODED_RUSTFLAGS="${RUST_FLAGS}" cargo build --release -p "${APP_NAME}"

BIN_PATH="${CARGO_TARGET_DIR}/release/${APP_NAME}"
[[ -x "${BIN_PATH}" ]] || fail "built binary not found at ${BIN_PATH}"

echo "==> swift build -c release (on-device bridge)"
swift build -c release --package-path "${BRIDGE_PACKAGE}" --scratch-path "${ONDEVICE_BRIDGE_BUILD_DIR}" "${SWIFT_PATH_MAP[@]}"

BRIDGE_BIN_DIR="$(swift build -c release --package-path "${BRIDGE_PACKAGE}" --scratch-path "${ONDEVICE_BRIDGE_BUILD_DIR}" --show-bin-path "${SWIFT_PATH_MAP[@]}")"
DYLIB_PATH="${BRIDGE_BIN_DIR}/${DYLIB_NAME}"
[[ -f "${DYLIB_PATH}" ]] || fail "bridge library not found at ${DYLIB_PATH}"
for bundle in "${RESOURCE_BUNDLES[@]}"; do
  [[ -d "${BRIDGE_BIN_DIR}/${bundle}" ]] || fail "resource bundle not found at ${BRIDGE_BIN_DIR}/${bundle}"
done
# The executable opens the library by path and the library must need nothing
# but the system: anything else would be missing on another machine.
OTHER_LIBRARIES="$(otool -L "${DYLIB_PATH}" | tail -n +2 | awk '{print $1}' \
  | grep -v -e '^/usr/lib/' -e '^/System/Library/' -e "^@rpath/${DYLIB_NAME}\$" || true)"
[[ -z "${OTHER_LIBRARIES}" ]] || fail "${DYLIB_NAME} links libraries that are not the system's: ${OTHER_LIBRARIES}"

echo "==> assembling ${APP_BUNDLE}"
# Tear down any prior bundle so stale Info.plist / signature don't leak.
rm -rf "${APP_BUNDLE}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS"
mkdir -p "${APP_BUNDLE}/Contents/Resources"
mkdir -p "${APP_BUNDLE}/Contents/Frameworks"

# Copy the executable.
cp "${BIN_PATH}" "${APP_BUNDLE}/Contents/MacOS/${APP_NAME}"
chmod +x "${APP_BUNDLE}/Contents/MacOS/${APP_NAME}"

# Copy the Info.plist verbatim — single source of truth.
cp "${PLIST_SRC}" "${APP_BUNDLE}/Contents/Info.plist"

# The studio's own icon ("Listen & Read"), installed as AppIcon.icns, the
# name the Info.plist's CFBundleIconFile gives.
cp "${ICON_SRC}" "${APP_BUNDLE}/Contents/Resources/AppIcon.icns"

# The on-device bridge and the resource bundles its Swift packages read
# through `Bundle.module` (looked up in `Bundle.main.resourceURL`).
cp "${DYLIB_PATH}" "${APP_BUNDLE}/Contents/Frameworks/${DYLIB_NAME}"
for bundle in "${RESOURCE_BUNDLES[@]}"; do
  cp -R "${BRIDGE_BIN_DIR}/${bundle}" "${APP_BUNDLE}/Contents/Resources/${bundle}"
done

# The linker writes the full paths of the object files into the debug symbols,
# which the path mapping above does not reach. Without them the packaged app
# carries no path of the builder's home.
for binary in "MacOS/${APP_NAME}" "Frameworks/${DYLIB_NAME}"; do
  strip -S "${APP_BUNDLE}/Contents/${binary}"
  if LC_ALL=C grep -a -q -F "${HOME}/" "${APP_BUNDLE}/Contents/${binary}"; then
    fail "${binary} holds paths of ${HOME}"
  fi
done

# PkgInfo is conventional but not strictly required.
printf 'APPL????' > "${APP_BUNDLE}/Contents/PkgInfo"

# Sign. Default = ad-hoc (local builds). With a real identity (a release:
# CODESIGN_IDENTITY = Developer ID Application SHA-1) the hardened runtime
# and a secure timestamp are added, which notarization requires. The bridge
# library is nested code: without `--deep` it is signed first, with the same
# identity, or the hardened runtime would refuse to load it.
IDENTITY="${CODESIGN_IDENTITY:--}"
if [[ "${IDENTITY}" == "-" ]]; then
  echo "==> codesign --force --deep --sign - (ad-hoc)"
  codesign --force --deep --sign - "${APP_BUNDLE}"
else
  echo "==> codesign --force --options runtime --timestamp --sign <identity>"
  codesign --force --options runtime --timestamp --sign "${IDENTITY}" "${APP_BUNDLE}/Contents/Frameworks/${DYLIB_NAME}"
  codesign --force --options runtime --timestamp --sign "${IDENTITY}" "${APP_BUNDLE}"
fi

echo "==> verifying signature"
codesign --verify --strict "${APP_BUNDLE}"
codesign --verify --strict "${APP_BUNDLE}/Contents/Frameworks/${DYLIB_NAME}"
codesign -dv "${APP_BUNDLE}" 2>&1 | head -10

echo
echo "Done. Launch with:"
echo "  open '${APP_BUNDLE}'"
echo
