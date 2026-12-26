#!/usr/bin/env bash
set -euo pipefail

# Build, icon-bundle, compile helpers, sign, optionally notarize, verify, and
# package build/Locus.app (Apple Silicon arm64, macOS 14.0+) into both a
# drag-to-Applications DMG and an auto-updater ZIP, each with a .sha256 sidecar.
#
# Local ad-hoc package:
#   scripts/package-dmg.sh
#
# Public signed + notarized package (requires a "Developer ID Application" cert in your
# keychain and an `xcrun notarytool store-credentials` profile):
#   DEVELOPER_ID="Developer ID Application: Your Name (TEAMID)" \
#   NOTARY_PROFILE="locus-notary" \
#   scripts/package-dmg.sh

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
APP="$ROOT/build/Locus.app"
TARGET_ARCH="${TARGET_ARCH:-arm64}"

if [[ "$TARGET_ARCH" != "arm64" ]]; then
  echo "Unsupported TARGET_ARCH='${TARGET_ARCH}'. Locus v1.0.0 supports macOS Apple Silicon (arm64) only; Intel (x86_64) is not supported." >&2
  exit 1
fi

RUST_TARGET="aarch64-apple-darwin"
BIN="$ROOT/target/${RUST_TARGET}/release/locus-app"
ICON_SVG="$ROOT/assets/icon/locus-icon.svg"
ICON_BUNDLE="$ROOT/assets/icon/Locus.icon"
ICON_ICNS="$APP/Contents/Resources/Locus.icns"
ICON_CAR="$APP/Contents/Resources/Assets.car"
INFO_TEMPLATE="$ROOT/scripts/Info.plist.template"
HELPERS_SRC="$ROOT/scripts/helpers"
HELPERS_DST="$APP/Contents/Helpers"
SPEECH_ENTITLEMENTS="$HELPERS_SRC/locus-speech.entitlements"
VERSION="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)}"
BUILD_NUMBER="${BUILD_NUMBER:-${GITHUB_RUN_NUMBER:-1}}"
BUNDLE_ID="${BUNDLE_ID:-io.github.ifeakinloye.locus}"
OUT_DMG="${OUT_DMG:-$ROOT/build/Locus-${VERSION}-macOS-${TARGET_ARCH}.dmg}"
OUT_ZIP="${OUT_ZIP:-$ROOT/build/Locus-${VERSION}-macOS-${TARGET_ARCH}.zip}"
DEVELOPER_ID="${DEVELOPER_ID:-}"
NOTARY_PROFILE="${NOTARY_PROFILE:-}"
NOTARY_KEYCHAIN="${NOTARY_KEYCHAIN:-}"

if [[ -n "$NOTARY_PROFILE" && -z "$DEVELOPER_ID" ]]; then
  echo "NOTARY_PROFILE requires DEVELOPER_ID to be set." >&2
  exit 1
fi

if [[ ! -f "$INFO_TEMPLATE" ]]; then
  echo "Info.plist template not found at $INFO_TEMPLATE" >&2
  exit 1
fi

if [[ ! -f "$SPEECH_ENTITLEMENTS" ]]; then
  echo "Speech entitlements plist not found at $SPEECH_ENTITLEMENTS" >&2
  exit 1
fi

TMP_DIRS=()
cleanup() {
  local dir
  for dir in "${TMP_DIRS[@]:-}"; do
    if [[ -n "$dir" && -d "$dir" ]]; then
      rm -rf "$dir"
    fi
  done
}
trap cleanup EXIT

build_icns() {
  local svg="$1"
  local out_icns="$2"

  if [[ ! -f "$svg" ]]; then
    if [[ -f "$out_icns" ]]; then
      echo "Icon source missing at $svg; keeping existing $out_icns."
      return 0
    fi
    echo "Icon source not found at $svg" >&2
    exit 1
  fi

  if ! command -v rsvg-convert >/dev/null 2>&1; then
    if [[ -f "$out_icns" ]]; then
      echo "rsvg-convert not found; keeping existing $out_icns."
      return 0
    fi
    echo "rsvg-convert is required to generate $out_icns (brew install librsvg)." >&2
    exit 1
  fi

  if ! command -v iconutil >/dev/null 2>&1; then
    echo "iconutil is required to generate $out_icns." >&2
    exit 1
  fi

  local tmp_root iconset size size2
  tmp_root="$(mktemp -d "${TMPDIR:-/tmp}/locus-icon.XXXXXX")"
  TMP_DIRS+=("$tmp_root")
  iconset="$tmp_root/Locus.iconset"
  mkdir -p "$iconset" "$(dirname "$out_icns")"

  for size in 16 32 64 128 256 512; do
    size2=$((size * 2))
    rsvg-convert -w "$size" -h "$size" "$svg" -o "$iconset/icon_${size}x${size}.png"
    rsvg-convert -w "$size2" -h "$size2" "$svg" -o "$iconset/icon_${size}x${size}@2x.png"
  done

  iconutil -c icns "$iconset" -o "$out_icns"
  rm -rf "$tmp_root"
}

build_liquid_glass_icon() {
  local icon_bundle="$1"
  local out_car="$2"

  if [[ ! -d "$icon_bundle" ]]; then
    echo "Liquid Glass icon bundle not found at $icon_bundle; using Locus.icns only."
    return 0
  fi

  if ! xcrun --find actool >/dev/null 2>&1; then
    echo "xcrun actool not found; using Locus.icns only."
    return 0
  fi

  local tmp_root actool_version_plist actool_major
  tmp_root="$(mktemp -d "${TMPDIR:-/tmp}/locus-actool.XXXXXX")"
  TMP_DIRS+=("$tmp_root")
  actool_version_plist="$tmp_root/actool-version.plist"
  xcrun actool --version > "$actool_version_plist" 2>/dev/null || true
  actool_major="$(/usr/libexec/PlistBuddy -c 'Print :com.apple.actool.version:short-bundle-version' "$actool_version_plist" 2>/dev/null | cut -d. -f1 || true)"

  if [[ ! "$actool_major" =~ ^[0-9]+$ || "$actool_major" -lt 26 ]]; then
    echo "actool ${actool_major:-unknown} does not support .icon bundles (Xcode 26+ required); using Locus.icns only."
    rm -rf "$tmp_root"
    return 0
  fi

  mkdir -p "$(dirname "$out_car")"

  # Compile to a staging directory so Assets.car is copied without overwriting the full-resolution Locus.icns fallback.
  xcrun actool "$icon_bundle" \
    --compile "$tmp_root" \
    --output-format human-readable-text \
    --notices --warnings --errors \
    --output-partial-info-plist "$tmp_root/partial.plist" \
    --app-icon Locus \
    --include-all-app-icons \
    --enable-on-demand-resources NO \
    --development-region en \
    --target-device mac \
    --minimum-deployment-target 14.0 \
    --platform macosx

  if [[ ! -f "$tmp_root/Assets.car" ]]; then
    echo "actool did not produce Assets.car from $icon_bundle" >&2
    exit 1
  fi

  cp "$tmp_root/Assets.car" "$out_car"
  rm -rf "$tmp_root"
}

write_sha256() {
  local file="$1"
  (cd "$(dirname "$file")" && shasum -a 256 "$(basename "$file")") > "${file}.sha256"
}

render_info_plist() {
  local template="$1"
  local output="$2"
  local content
  content="$(<"$template")"
  content="${content//__VERSION__/$VERSION}"
  content="${content//__BUILD_NUMBER__/$BUILD_NUMBER}"
  content="${content//__BUNDLE_ID__/$BUNDLE_ID}"
  printf '%s\n' "$content" > "$output"
  plutil -lint "$output" >/dev/null
}

assert_arm64() {
  local bin="$1"
  local archs
  archs="$(/usr/bin/lipo -archs "$bin")"
  if [[ "$archs" != "arm64" ]]; then
    echo "Expected $bin arch 'arm64', got '${archs}'" >&2
    exit 1
  fi
}

assert_minos_14() {
  local bin="$1"
  local vtool_out minos
  vtool_out="$(/usr/bin/vtool -show-build "$bin")"
  minos="$(printf '%s\n' "$vtool_out" | awk '$1 == "minos" { print $2; exit }')"
  if [[ "$minos" != "14.0" ]]; then
    echo "Expected $bin minos '14.0', got '${minos:-missing}'" >&2
    echo "$vtool_out" >&2
    exit 1
  fi
}

# Target macOS 14.0 and scrub local build-machine paths from release binaries.
export MACOSX_DEPLOYMENT_TARGET="14.0"
REMAP_FLAGS="--remap-path-prefix=$ROOT=/locus --remap-path-prefix=$HOME=/builder"
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$REMAP_FLAGS"

echo "Building locus-app (--locked --release --target ${RUST_TARGET})..."
cargo build --locked -p locus-app --release --target "$RUST_TARGET" --manifest-path "$ROOT/Cargo.toml"

echo "Creating clean app bundle at $APP..."
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$HELPERS_DST" "$(dirname "$OUT_DMG")" "$(dirname "$OUT_ZIP")"
cp "$BIN" "$APP/Contents/MacOS/Locus"
chmod +x "$APP/Contents/MacOS/Locus"

echo "Rendering Info.plist (bundle id: ${BUNDLE_ID}, version: ${VERSION}, build: ${BUILD_NUMBER})..."
render_info_plist "$INFO_TEMPLATE" "$APP/Contents/Info.plist"

echo "Generating app icon at $ICON_ICNS..."
build_icns "$ICON_SVG" "$ICON_ICNS"

echo "Compiling Liquid Glass icon bundle into $ICON_CAR..."
build_liquid_glass_icon "$ICON_BUNDLE" "$ICON_CAR"

echo "Compiling Vision OCR helper (arm64-apple-macosx14.0)..."
xcrun swiftc -O -target arm64-apple-macosx14.0 \
  "$HELPERS_SRC/locus-vision-ocr.swift" \
  -o "$HELPERS_DST/locus-vision-ocr"

echo "Compiling Speech dictation helper (arm64-apple-macosx14.0)..."
xcrun swiftc -O -target arm64-apple-macosx14.0 \
  "$HELPERS_SRC/locus-speech.swift" \
  -Xlinker -sectcreate \
  -Xlinker __TEXT \
  -Xlinker __info_plist \
  -Xlinker "$HELPERS_SRC/locus-speech-Info.plist" \
  -o "$HELPERS_DST/locus-speech"
chmod +x "$HELPERS_DST/locus-vision-ocr" "$HELPERS_DST/locus-speech"

echo "Building built-in llama-server helper..."
"$SCRIPT_DIR/build-llama-server.sh"
cp "$ROOT/build/llama/llama-server" "$HELPERS_DST/llama-server"
chmod 755 "$HELPERS_DST/llama-server"

BAD_LLAMA_LIBS="$(/usr/bin/otool -L "$HELPERS_DST/llama-server" | tail -n +2 | sed 's/^[[:space:]]*//' | awk '{print $1}' | grep -Ev '^(/usr/lib/|/System/)' || true)"
if [[ -n "$BAD_LLAMA_LIBS" ]]; then
  echo "$HELPERS_DST/llama-server links non-system libraries:" >&2
  echo "$BAD_LLAMA_LIBS" >&2
  exit 1
fi

echo "Bundling license and notice files..."
for lic in "$ROOT/LICENSE" "$ROOT/THIRD_PARTY_LICENSES.md" "$ROOT/THIRD_PARTY_NOTICES.txt"; do
  if [[ -f "$lic" ]]; then
    cp "$lic" "$APP/Contents/Resources/$(basename "$lic")"
  fi
done
for extra_lic in "$ROOT/build/llama"/LICENSE-*.txt "$ROOT/build/llama"/licenses/*; do
  if [[ -f "$extra_lic" ]]; then
    cp "$extra_lic" "$APP/Contents/Resources/$(basename "$extra_lic")"
  fi
done

if [[ -n "$DEVELOPER_ID" ]]; then
  echo "Signing helpers and $APP with Developer ID (hardened runtime)..."
  codesign --force --options runtime --timestamp --sign "$DEVELOPER_ID" --identifier "${BUNDLE_ID}.ocr" "$HELPERS_DST/locus-vision-ocr"
  codesign --force --options runtime --timestamp --sign "$DEVELOPER_ID" --identifier "${BUNDLE_ID}.dictation" --entitlements "$SPEECH_ENTITLEMENTS" "$HELPERS_DST/locus-speech"
  codesign --force --options runtime --timestamp --sign "$DEVELOPER_ID" --identifier "${BUNDLE_ID}.llama" "$HELPERS_DST/llama-server"
  codesign --force --options runtime --timestamp --sign "$DEVELOPER_ID" "$APP"
else
  echo "Ad-hoc signing helpers and $APP (set DEVELOPER_ID for public distribution)..."
  codesign --force --sign - --identifier "${BUNDLE_ID}.ocr" "$HELPERS_DST/locus-vision-ocr"
  codesign --force --sign - --identifier "${BUNDLE_ID}.dictation" --entitlements "$SPEECH_ENTITLEMENTS" "$HELPERS_DST/locus-speech"
  codesign --force --sign - --identifier "${BUNDLE_ID}.llama" "$HELPERS_DST/llama-server"
  codesign --force --sign - "$APP"
fi

echo "Verifying Mach-O architectures, deployment targets, and code signing..."
assert_arm64 "$APP/Contents/MacOS/Locus"
assert_arm64 "$HELPERS_DST/locus-vision-ocr"
assert_arm64 "$HELPERS_DST/locus-speech"
assert_arm64 "$HELPERS_DST/llama-server"

assert_minos_14 "$HELPERS_DST/locus-vision-ocr"
assert_minos_14 "$HELPERS_DST/locus-speech"

SPEECH_ENTITLEMENTS_OUT="$(codesign -d --entitlements :- "$HELPERS_DST/locus-speech" 2>/dev/null)"
if ! printf '%s\n' "$SPEECH_ENTITLEMENTS_OUT" | grep -q 'com.apple.security.device.audio-input'; then
  echo "Expected com.apple.security.device.audio-input entitlement on $HELPERS_DST/locus-speech" >&2
  echo "$SPEECH_ENTITLEMENTS_OUT" >&2
  exit 1
fi

codesign --verify --deep --strict --verbose=2 "$APP"
touch "$APP"

rm -f "$OUT_ZIP" "${OUT_ZIP}.sha256"
echo "Creating $OUT_ZIP..."
ditto -c -k --sequesterRsrc --keepParent "$APP" "$OUT_ZIP"

if [[ -n "$NOTARY_PROFILE" ]]; then
  NOTARY_ARGS=(--keychain-profile "$NOTARY_PROFILE" --wait)
  if [[ -n "$NOTARY_KEYCHAIN" ]]; then
    NOTARY_ARGS+=(--keychain "$NOTARY_KEYCHAIN")
  fi
  echo "Submitting $OUT_ZIP for notarization (profile: $NOTARY_PROFILE)..."
  xcrun notarytool submit "$OUT_ZIP" "${NOTARY_ARGS[@]}"
  echo "Stapling notarization ticket to $APP..."
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  rm -f "$OUT_ZIP"
  echo "Re-creating $OUT_ZIP with stapled app bundle..."
  ditto -c -k --sequesterRsrc --keepParent "$APP" "$OUT_ZIP"
fi

STAGE="$(mktemp -d "${TMPDIR:-/tmp}/locus-dmg.XXXXXX")"
TMP_DIRS+=("$STAGE")
cp -R "$APP" "$STAGE/Locus.app"
ln -s /Applications "$STAGE/Applications"

rm -f "$OUT_DMG" "${OUT_DMG}.sha256"
echo "Creating $OUT_DMG..."
hdiutil create \
  -volname "Locus" \
  -srcfolder "$STAGE" \
  -ov \
  -format UDZO \
  "$OUT_DMG"

if [[ -n "$DEVELOPER_ID" ]]; then
  echo "Signing $OUT_DMG..."
  codesign --force --timestamp --sign "$DEVELOPER_ID" "$OUT_DMG"
fi

if [[ -n "$NOTARY_PROFILE" ]]; then
  echo "Submitting $OUT_DMG for notarization (profile: $NOTARY_PROFILE)..."
  xcrun notarytool submit "$OUT_DMG" "${NOTARY_ARGS[@]}"
  echo "Stapling notarization ticket to $OUT_DMG..."
  xcrun stapler staple "$OUT_DMG"
  xcrun stapler validate "$OUT_DMG"
fi

write_sha256 "$OUT_ZIP"
write_sha256 "$OUT_DMG"

echo "Ready: $OUT_ZIP (+ .sha256)"
echo "Ready: $OUT_DMG (+ .sha256)"
