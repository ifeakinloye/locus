#!/usr/bin/env bash
set -euo pipefail

# Build the release binary, refresh build/Locus.app/Contents/MacOS/Locus,
# remove any stray binaries in Contents/MacOS/, ad-hoc sign, and verify the
# bundled executable matches target/release/locus-app byte-for-byte.

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
APP="$ROOT/build/Locus.app"
BIN="$ROOT/target/release/locus-app"
MACOS_DIR="$APP/Contents/MacOS"
TARGET="$MACOS_DIR/Locus"

if [[ ! -d "$APP" ]]; then
  echo "Expected app bundle at $APP" >&2
  exit 1
fi

echo "Building locus-app (--release)..."
cargo build -p locus-app --release --manifest-path "$ROOT/Cargo.toml"

mkdir -p "$MACOS_DIR"

# Remove the old binary and any stray executables before copying so macOS never
# keeps a stale vnode signature on the overwritten path.
find "$MACOS_DIR" -maxdepth 1 -type f -delete

cp "$BIN" "$TARGET"
chmod +x "$TARGET"

# Verify before signing that the copy succeeded byte-for-byte.
if ! cmp -s "$BIN" "$TARGET"; then
  echo "Bundle copy mismatch: $TARGET does not match $BIN" >&2
  exit 1
fi

BUNDLE_ID="${BUNDLE_ID:-io.github.ifeakinloye.locus}"

if [[ -f "$APP/Contents/Helpers/llama-server" ]]; then
  codesign --force --sign - --identifier "${BUNDLE_ID}.llama" "$APP/Contents/Helpers/llama-server"
fi
if [[ -f "$APP/Contents/Helpers/locus-vision-ocr" ]]; then
  codesign --force --sign - --identifier "${BUNDLE_ID}.ocr" "$APP/Contents/Helpers/locus-vision-ocr"
fi
if [[ -f "$APP/Contents/Helpers/locus-speech" ]]; then
  codesign --force --sign - --identifier "${BUNDLE_ID}.dictation" "$APP/Contents/Helpers/locus-speech"
fi
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"
touch "$APP"

echo "Refreshed $APP (Contents/MacOS/Locus verified against target/release/locus-app)"
