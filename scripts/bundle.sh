#!/bin/bash
# Builds ebrowser.app: a release build for Apple silicon, signed with the
# hardened runtime, and with --notarize sent to Apple's notary service and stapled.
#
#   scripts/bundle.sh                 build and sign
#   scripts/bundle.sh --notarize      also notarize, staple and zip for sharing
#
# Settings, from the environment:
#   EBROWSER_SIGN_IDENTITY   the signing identity (default below); "-" signs ad hoc, for this Mac only
#   EBROWSER_NOTARY_PROFILE  a notarytool Keychain profile, made once with
#                            xcrun notarytool store-credentials <name> --apple-id <id> --team-id <team>
#   EBROWSER_BUNDLE_ID       default no.wirelabs.ebrowser: changing it later makes macOS ask for the
#                            Keychain again and forget the app's privacy choices
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

IDENTITY="${EBROWSER_SIGN_IDENTITY:-Developer ID Application: Knut Horne (52AT44QFCM)}"
BUNDLE_ID="${EBROWSER_BUNDLE_ID:-no.wirelabs.ebrowser}"
MIN_MACOS=14.0
NOTARIZE=0
for arg in "$@"; do
  case "$arg" in
    --notarize) NOTARIZE=1 ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
if [ "$NOTARIZE" = 1 ]; then
  [ -n "${EBROWSER_NOTARY_PROFILE:-}" ] || { echo "--notarize needs EBROWSER_NOTARY_PROFILE" >&2; exit 2; }
  [ "$IDENTITY" != "-" ] || { echo "--notarize needs a Developer ID identity, not ad hoc" >&2; exit 2; }
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/ebrowser-app/Cargo.toml | head -1)"
BUILD="$(git rev-list --count HEAD 2>/dev/null || echo 1)"
OUT="$ROOT/target/bundle"
APP="$OUT/ebrowser.app"

echo "==> ebrowser $VERSION ($BUILD), $BUNDLE_ID, Apple silicon"
export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"
cargo build --release --locked -p ebrowser-app --target aarch64-apple-darwin

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/aarch64-apple-darwin/release/ebrowser-app "$APP/Contents/MacOS/ebrowser"
sed -e "s/__VERSION__/$VERSION/" -e "s/__BUILD__/$BUILD/" -e "s/__BUNDLE_ID__/$BUNDLE_ID/" \
    -e "s/__MIN_MACOS__/$MIN_MACOS/" packaging/Info.plist > "$APP/Contents/Info.plist"
plutil -lint -s "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
cp packaging/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
# Arc's own space glyphs (planet, pizza, skull), registered for the app by ATSApplicationFontsPath.
cp -R packaging/fonts "$APP/Contents/Resources/fonts"
# Cra's MIT licence travels with the port.
cp NOTICE "$APP/Contents/Resources/NOTICE"
cp LICENSE "$APP/Contents/Resources/LICENSE"

echo "==> signing with: $IDENTITY"
if [ "$IDENTITY" = "-" ]; then
  codesign --force --sign - --options runtime --entitlements packaging/ebrowser.entitlements "$APP"
else
  codesign --force --sign "$IDENTITY" --options runtime --timestamp \
      --entitlements packaging/ebrowser.entitlements "$APP"
fi
codesign --verify --strict --verbose=2 "$APP"

if [ "$NOTARIZE" = 1 ]; then
  echo "==> notarizing (profile $EBROWSER_NOTARY_PROFILE)"
  SUBMIT="$OUT/ebrowser-submit.zip"
  rm -f "$SUBMIT"
  ditto -c -k --keepParent "$APP" "$SUBMIT"
  xcrun notarytool submit "$SUBMIT" --keychain-profile "$EBROWSER_NOTARY_PROFILE" --wait
  rm -f "$SUBMIT"
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  spctl --assess --type execute --verbose=2 "$APP"
  SHARE="$OUT/ebrowser-$VERSION.zip"
  rm -f "$SHARE"
  ditto -c -k --keepParent "$APP" "$SHARE"
  echo "==> $SHARE"
fi
echo "==> $APP"
