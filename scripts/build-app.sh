#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Skyplane"
BUILD_CONFIG="${1:-release}"
case "$BUILD_CONFIG" in
  release) PROFILE=release; export CARGO_INCREMENTAL=0 ;;
  debug) PROFILE=dev ;;
  *) echo "Error: the build is either release or debug." >&2; exit 2 ;;
esac
# The committed release version. Override both values to build a release candidate from a clean checkout.
COMMITTED_VERSION="$(awk -F'"' '/^version = / {print $2; exit}' "$ROOT_DIR/linux/Cargo.toml")"
VERSION="${SKYPLANE_DESKTOP_VERSION:-$COMMITTED_VERSION}"
BUILD_NUMBER="${SKYPLANE_DESKTOP_BUILD_NUMBER:-10}"
if [[ ! "$VERSION" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-((0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(\.(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*))?$ ]]; then
  echo "Error: SKYPLANE_DESKTOP_VERSION must be MAJOR.MINOR.PATCH with an optional SemVer pre-release, such as 0.7.0-rc.1." >&2
  exit 2
fi
if [[ "${VERSION%%-*}" =~ [0-9]{10} ]]; then
  echo "Error: MAJOR, MINOR and PATCH must have at most nine digits so that installed copies can read them." >&2
  exit 2
fi
if [[ ! "$BUILD_NUMBER" =~ ^[1-9][0-9]{0,8}$ ]]; then
  echo "Error: SKYPLANE_DESKTOP_BUILD_NUMBER must be a positive integer of at most nine digits." >&2
  exit 2
fi
DIST_DIR="$ROOT_DIR/dist"
APP_BUNDLE="$DIST_DIR/${APP_NAME}.app"

# Detect any prior stable (non-ad-hoc) signing authority before replacing the bundle so rebuilds
# do not silently downgrade to ad-hoc and invalidate macOS TCC permissions.
PREV_AUTHORITY=""
for EXISTING_BUNDLE in "$APP_BUNDLE" "/Applications/${APP_NAME}.app"; do
  if [[ -d "$EXISTING_BUNDLE" ]]; then
    CODESIGN_INFO="$(codesign -dvv "$EXISTING_BUNDLE" 2>&1 || true)"
    if ! grep -q '^Signature=adhoc$' <<<"$CODESIGN_INFO"; then
      PREV_AUTHORITY="$(awk -F= '/^Authority=/ {print $2; exit}' <<<"$CODESIGN_INFO")"
      if [[ -n "$PREV_AUTHORITY" ]]; then
        break
      fi
    fi
  fi
done

SIGN_IDENTITY="${SKYPLANE_DESKTOP_SIGN_IDENTITY:-}"
IDENTITIES="$(security find-identity -v -p codesigning 2>/dev/null || true)"
if [[ -z "$SIGN_IDENTITY" ]]; then
  SIGN_IDENTITY="$(awk -F'"' '/Developer ID Application:/ {print $2; exit}' <<<"$IDENTITIES")"
fi
if [[ -z "$SIGN_IDENTITY" && -n "$PREV_AUTHORITY" ]]; then
  if grep -Fq "\"$PREV_AUTHORITY\"" <<<"$IDENTITIES"; then
    SIGN_IDENTITY="$PREV_AUTHORITY"
  fi
fi
if [[ -z "$SIGN_IDENTITY" && -n "$PREV_AUTHORITY" && "${SKYPLANE_DESKTOP_ALLOW_ADHOC:-0}" != "1" ]]; then
  echo "Error: existing bundle uses stable signature '$PREV_AUTHORITY', but no stable signing identity is available." >&2
  echo "Refusing to fall back to ad-hoc signing so macOS permissions are preserved. Set SKYPLANE_DESKTOP_SIGN_IDENTITY or SKYPLANE_DESKTOP_ALLOW_ADHOC=1 to override." >&2
  exit 1
fi

echo "Building Skyplane ($BUILD_CONFIG)..."
cd "$ROOT_DIR"
# The ready-made speech library, unless another one is named.
export TRANSCRIBE_DIR="${TRANSCRIBE_DIR:-$(bun linux/scripts/fetch-transcribe.ts)}"
export MACOSX_DEPLOYMENT_TARGET=14.0
(cd linux && cargo build --locked --profile "$PROFILE" -p cg-app)
BIN_PATH="${CARGO_TARGET_DIR:-$ROOT_DIR/linux/target}/$BUILD_CONFIG/skyplane-desktop"

# Keep the previous verified app intact if the timestamp service is unavailable.
FINAL_BUNDLE="$APP_BUNDLE"
mkdir -p "$DIST_DIR"
STAGING="$(mktemp -d "$DIST_DIR/.skyplane-desktop-build.XXXXXX")"
trap 'rm -rf "$STAGING"' EXIT
APP_BUNDLE="$STAGING/$APP_NAME.app"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"
cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/Skyplane"
chmod +x "$APP_BUNDLE/Contents/MacOS/Skyplane"
# The build also knows the place of the library on the computer it ran on.
install_name_tool -delete_rpath "$TRANSCRIBE_DIR/lib" "$APP_BUNDLE/Contents/MacOS/Skyplane"
mkdir -p "$APP_BUNDLE/Contents/Frameworks"
cp -X "$TRANSCRIBE_DIR"/lib/*.dylib "$APP_BUNDLE/Contents/Frameworks/"
cp -RX "$TRANSCRIBE_DIR/lib/licenses" "$APP_BUNDLE/Contents/Resources/transcribe.cpp"
cp -X "$ROOT_DIR/LICENSE" "$APP_BUNDLE/Contents/Resources/"

if [[ -f "$ROOT_DIR/assets/icon.svg" ]]; then
  bash scripts/icon.sh "$APP_BUNDLE/Contents/Resources/Skyplane.icns"
fi

cat > "$APP_BUNDLE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Skyplane</string>
  <key>CFBundleExecutable</key>
  <string>Skyplane</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.theoneand33.skyplane-desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleIconFile</key>
  <string>Skyplane.icns</string>
  <key>CFBundleName</key>
  <string>Skyplane</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$VERSION</string>
  <key>CFBundleVersion</key>
  <string>$BUILD_NUMBER</string>
  <key>SkyplaneBuildConfiguration</key>
  <string>$BUILD_CONFIG</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>Skyplane uses your microphone so you can speak naturally to your Mac assistant.</string>
  <key>NSScreenCaptureUsageDescription</key>
  <string>Skyplane views your screen to understand context and verify desktop actions.</string>
  <key>NSAccessibilityUsageDescription</key>
  <string>Skyplane uses Accessibility to inspect UI controls and perform mouse and keyboard actions when you ask.</string>
  <key>NSAppleEventsUsageDescription</key>
  <string>Skyplane opens Terminal so you can sign in to an assistant's own command.</string>
</dict>
</plist>
PLIST

# Sign with the resolved stable signing identity when available so macOS preserves
# Screen Recording / Accessibility / Microphone permissions across rebuilds and passes
# Apple notarization (which requires secure timestamps + hardened runtime on every binary).
if [[ -n "$SIGN_IDENTITY" ]]; then
  echo "Signing with identity: $SIGN_IDENTITY"
  codesign --force --timestamp --options runtime --sign "$SIGN_IDENTITY" "$APP_BUNDLE"/Contents/Frameworks/*.dylib
  codesign --force --timestamp --options runtime --entitlements "$ROOT_DIR/scripts/Skyplane.entitlements" --sign "$SIGN_IDENTITY" "$APP_BUNDLE"
else
  echo "No stable signing identity found; using ad-hoc signature"
  codesign --force --timestamp=none --sign - "$APP_BUNDLE"/Contents/Frameworks/*.dylib
  codesign --force --entitlements "$ROOT_DIR/scripts/Skyplane.entitlements" --sign - "$APP_BUNDLE"
fi

codesign --verify --deep --strict "$APP_BUNDLE"

if [[ -e "$FINAL_BUNDLE" ]]; then
  mv "$FINAL_BUNDLE" "$STAGING/previous.app"
fi
if ! mv "$APP_BUNDLE" "$FINAL_BUNDLE"; then
  if [[ -d "$STAGING/previous.app" ]]; then
    trap - EXIT
    mv "$STAGING/previous.app" "$FINAL_BUNDLE"
  fi
  exit 1
fi
APP_BUNDLE="$FINAL_BUNDLE"
echo "Built standalone app bundle: $APP_BUNDLE"
echo "Launch with: open \"$APP_BUNDLE\""
