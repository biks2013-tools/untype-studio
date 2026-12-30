#!/usr/bin/env bash
# scripts/release.sh — build, sign, notarize and package untype studio for a
# GitHub release, and write its Homebrew cask. The counterpart of the Swift
# project's scripts/release.sh: same archives, names, repository and cask, so
# that an installed Swift copy updates itself to the Rust one (the updater of
# both takes a release newer than its own version, signed by the same identity).
#
#   bash scripts/release.sh
#
# Required environment (no defaults — a release is always Developer ID
# signed and notarized):
#   UNTYPE_STUDIO_SIGN_IDENTITY  Developer ID Application identity, by SHA-1
#                                (two identities share the name). List them:
#                                security find-identity -v -p codesigning
#   NOTARY_PROFILE               notarytool keychain profile
#                                (xcrun notarytool store-credentials <name>).
#
#   CARGO_TARGET_DIR             cargo's target directory (scripts/package-app.sh)
#
# Output in dist/release/: untype-studio-<version>.zip, a stapled .dmg and
# SHA256SUMS; and homebrew-tap/Casks/untype-studio.rb. Publishing (tag,
# GitHub release, tap) is described in docs/tools/untype-studio.md, "Releasing".
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
PRODUCT="untype-studio"
PLIST="crates/untype-studio/resources/UntypeStudio-Info.plist"
REPO="biks2013-tools/untype-studio"
TAP_NAME="biks2013-tools/untype"

[[ -n "${UNTYPE_STUDIO_SIGN_IDENTITY:-}" ]] || { echo "error: UNTYPE_STUDIO_SIGN_IDENTITY is not set (Developer ID Application SHA-1)" >&2; exit 1; }
[[ -n "${NOTARY_PROFILE:-}" ]] || { echo "error: NOTARY_PROFILE is not set (a release must be notarized)" >&2; exit 1; }
[[ -n "${CARGO_TARGET_DIR:-}" ]] || { echo "error: CARGO_TARGET_DIR is not set" >&2; exit 1; }

VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$PLIST")"
BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$PLIST")"
OUT="$ROOT/dist/release"
ZIP="$OUT/$PRODUCT-$VERSION.zip"
DMG="$OUT/$PRODUCT-$VERSION.dmg"
CASK="$ROOT/homebrew-tap/Casks/$PRODUCT.rb"
TAG="v$VERSION"
BUILD="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$PLIST")"
echo "=== Releasing $PRODUCT $VERSION build $BUILD ($BUNDLE_ID) ==="

CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[[ "$CARGO_VERSION" == "$VERSION" ]] || { echo "error: Cargo.toml says $CARGO_VERSION, $PLIST says $VERSION" >&2; exit 1; }

# The build number goes up with every release: compared with the last one's
# (tags of the public repository; before 0.12.0 it was the version itself).
LAST="$(gh release view -R "$REPO" --json tagName -q .tagName)"
LAST_BUILD="$(gh api -H 'Accept: application/vnd.github.raw' "repos/$REPO/contents/$PLIST?ref=$LAST" \
  | plutil -extract CFBundleVersion raw -)"
if [[ "$LAST_BUILD" =~ ^[0-9]+$ ]] && (( BUILD <= LAST_BUILD )); then
  echo "error: build $BUILD is not above $LAST_BUILD, the build of $LAST" >&2; exit 1
fi

# 1. Tests. Any failure stops the release.
cargo test --workspace --no-fail-fast

rm -rf "$OUT"; mkdir -p "$OUT"
notarize() { xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait | tee /dev/stderr | grep "status: Accepted" >/dev/null; }

APP="$ROOT/dist/$PRODUCT.app"
# 2. Release build, hardened runtime, Developer ID.
CODESIGN_IDENTITY="$UNTYPE_STUDIO_SIGN_IDENTITY" bash scripts/package-app.sh
codesign --verify --deep --strict --verbose=2 "$APP"
SIG="$(codesign -dvv "$APP" 2>&1)"
[[ "$SIG" == *"Authority=Developer ID Application"* ]] || { echo "error: $APP is not Developer ID signed" >&2; exit 1; }
[[ "$SIG" =~ flags=0x[0-9a-f]+\(runtime\) ]] || { echo "error: $APP lacks the hardened runtime" >&2; exit 1; }
# 3. Zip → notarize → staple → zip again.
make_zip() { rm -f "$ZIP"; ditto -c -k --norsrc --keepParent "$APP" "$ZIP"; }
make_zip; notarize "$ZIP"
xcrun stapler staple "$APP"; xcrun stapler validate "$APP"
make_zip
spctl --assess --type execute --verbose=2 "$APP"
# 4. Drag-to-Applications disk image, signed, notarized, stapled.
STAGE="$ROOT/dist/dmg-root"; rm -rf "$STAGE"; mkdir -p "$STAGE"
ditto "$APP" "$STAGE/$PRODUCT.app"
ln -s /Applications "$STAGE/Applications"
cp "packaging/$PRODUCT/INSTALL.txt" "$STAGE/INSTALL.txt"
hdiutil create -volname "$PRODUCT $VERSION" -srcfolder "$STAGE" -ov -format UDZO -quiet "$DMG"
rm -rf "$STAGE"
codesign --force --timestamp --sign "$UNTYPE_STUDIO_SIGN_IDENTITY" "$DMG"
notarize "$DMG"
xcrun stapler staple "$DMG"; xcrun stapler validate "$DMG"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"
(cd "$OUT" && shasum -a 256 "$(basename "$ZIP")" "$(basename "$DMG")" > SHA256SUMS)
SHA="$(shasum -a 256 "$ZIP" | awk '{print $1}')"

# 5. Homebrew cask for this version.
mkdir -p "$(dirname "$CASK")"
cat > "$CASK" <<CASKEOF
cask "untype-studio" do
  version "$VERSION"
  sha256 "$SHA"

  url "https://github.com/$REPO/releases/download/v#{version}/$PRODUCT-#{version}.zip"
  name "untype studio"
  desc "Explore recordings: transcripts, playback, cuts, Q&A and minutes"
  homepage "https://github.com/$REPO"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: :tahoe

  app "untype-studio.app"

  uninstall quit: "$BUNDLE_ID"

  zap trash: [
    "~/Library/Preferences/$BUNDLE_ID.plist",
    "~/Library/Saved Application State/$BUNDLE_ID.savedState",
  ]

  caveats <<~EOS
    untype studio opens the recordings ntakker saved (NTAKKER_RECORDINGS_DIR).
    It reads ntakker's settings file, ~/.tool-agents/ntakker/.env
    (Ask provider, keys, echo filter).
  EOS
end
CASKEOF

echo ""
echo "=== $PRODUCT $VERSION packaged ==="
echo "Archives:   $OUT"
echo "Zip SHA256: $SHA"
echo "Cask:       $CASK"
echo "Next: tag $TAG, create the GitHub release on $REPO with the files in $OUT, copy the cask to the $TAP_NAME tap."
