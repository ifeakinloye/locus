#!/usr/bin/env bash
set -euo pipefail

# Download, verify, build, strip, and check the pinned llama-server binary
# for Apple Silicon macOS (arm64, deployment target 14.0).
#
# Output:
#   build/llama/llama-server
#   build/llama/LICENSE-llama.cpp.txt
#   build/llama/.pin

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

LLAMA_TAG="v1.2.0"
LLAMA_URL="https://github.com/ggml-org/llama.cpp/archive/refs/tags/${LLAMA_TAG}.tar.gz"
LLAMA_SHA256="37b7738ab4410424bc0534720c39b9cfd0157f2ee99f971b2428f512c386f895"

OUT_DIR="$ROOT/build/llama"
OUT_BIN="$OUT_DIR/llama-server"
OUT_PIN="$OUT_DIR/.pin"
OUT_LICENSE="$OUT_DIR/LICENSE-llama.cpp.txt"

CMAKE_FLAGS=(
  -DCMAKE_BUILD_TYPE=Release
  -DCMAKE_OSX_ARCHITECTURES=arm64
  -DCMAKE_OSX_DEPLOYMENT_TARGET=14.0
  -DBUILD_SHARED_LIBS=OFF
  -DGGML_METAL=ON
  -DGGML_METAL_EMBED_LIBRARY=ON
  -DGGML_NATIVE=OFF
  -DLLAMA_OPENSSL=OFF
  -DLLAMA_BUILD_UI=OFF
  -DLLAMA_USE_PREBUILT_UI=OFF
  -DLLAMA_SUBPROCESS=OFF
  -DLLAMA_BUILD_TESTS=OFF
  -DLLAMA_BUILD_EXAMPLES=OFF
  -DLLAMA_BUILD_APP=OFF
  -DLLAMA_BUILD_IS_DEV=OFF
)

FLAGS_HASH="$(printf '%s\n' "${CMAKE_FLAGS[@]}" | shasum -a 256 | awk '{print $1}')"
EXPECTED_PIN="${LLAMA_TAG} ${LLAMA_SHA256} ${FLAGS_HASH}"

if [[ -x "$OUT_BIN" && -f "$OUT_PIN" && -f "$OUT_LICENSE" ]]; then
  if [[ "$(cat "$OUT_PIN")" == "$EXPECTED_PIN" ]]; then
    echo "llama-server ${LLAMA_TAG} is up to date at $OUT_BIN"
    exit 0
  fi
fi

# Prefer macOS system Mach-O tools to avoid third-party wrappers (e.g. conda).
LIPO="/usr/bin/lipo"
OTOOL="/usr/bin/otool"
VTOOL="/usr/bin/vtool"
STRIP="/usr/bin/strip"

for tool in "$LIPO" "$OTOOL" "$VTOOL" "$STRIP"; do
  if [[ ! -x "$tool" ]]; then
    echo "Required macOS tool not found at $tool" >&2
    exit 1
  fi
done

if ! command -v cmake >/dev/null 2>&1; then
  echo "cmake is required to build llama-server (brew install cmake)." >&2
  exit 1
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/locus-llama.XXXXXX")"
cleanup() {
  if [[ -n "${TMP_DIR:-}" && -d "$TMP_DIR" ]]; then
    rm -rf "$TMP_DIR"
  fi
}
trap cleanup EXIT

TARBALL="$TMP_DIR/llama.cpp-${LLAMA_TAG}.tar.gz"
SRC_DIR="$TMP_DIR/src"
BUILD_DIR="$TMP_DIR/build"
mkdir -p "$SRC_DIR" "$BUILD_DIR" "$OUT_DIR"

echo "Downloading llama.cpp ${LLAMA_TAG}..."
curl -fsSL "$LLAMA_URL" -o "$TARBALL"

ACTUAL_SHA256="$(shasum -a 256 "$TARBALL" | awk '{print $1}')"
if [[ "$ACTUAL_SHA256" != "$LLAMA_SHA256" ]]; then
  echo "SHA-256 mismatch for ${LLAMA_URL}" >&2
  echo "  expected: ${LLAMA_SHA256}" >&2
  echo "  actual:   ${ACTUAL_SHA256}" >&2
  exit 1
fi
echo "Verified source tarball SHA-256: ${ACTUAL_SHA256}"

echo "Extracting llama.cpp ${LLAMA_TAG}..."
tar -xzf "$TARBALL" -C "$SRC_DIR" --strip-components=1

echo "Configuring llama-server (arm64, macOS 14.0, static, embedded Metal)..."
cmake -S "$SRC_DIR" -B "$BUILD_DIR" "${CMAKE_FLAGS[@]}"

JOBS="$(sysctl -n hw.ncpu)"
echo "Building llama-server with ${JOBS} parallel jobs..."
cmake --build "$BUILD_DIR" --target llama-server -j "$JOBS"

BUILT_BIN=""
if [[ -x "$BUILD_DIR/bin/llama-server" ]]; then
  BUILT_BIN="$BUILD_DIR/bin/llama-server"
elif [[ -x "$BUILD_DIR/llama-server" ]]; then
  BUILT_BIN="$BUILD_DIR/llama-server"
else
  echo "Built llama-server binary not found under $BUILD_DIR" >&2
  exit 1
fi

STAGED_BIN="$OUT_DIR/.llama-server.tmp.$$"
STAGED_LICENSE="$OUT_DIR/.LICENSE-llama.cpp.txt.tmp.$$"
cp "$BUILT_BIN" "$STAGED_BIN"
chmod 755 "$STAGED_BIN"

echo "Stripping llama-server..."
"$STRIP" -u -r "$STAGED_BIN"

ARCHS="$("$LIPO" -archs "$STAGED_BIN")"
echo "lipo -archs: ${ARCHS}"
if [[ "$ARCHS" != "arm64" ]]; then
  rm -f "$STAGED_BIN"
  echo "Expected llama-server arch to be 'arm64', got '${ARCHS}'" >&2
  exit 1
fi

echo "otool -L:"
OTOOL_OUT="$("$OTOOL" -L "$STAGED_BIN")"
echo "$OTOOL_OUT"
BAD_LIBS="$(printf '%s\n' "$OTOOL_OUT" | tail -n +2 | sed 's/^[[:space:]]*//' | awk '{print $1}' | grep -Ev '^(/usr/lib/|/System/)' || true)"
if [[ -n "$BAD_LIBS" ]]; then
  rm -f "$STAGED_BIN"
  echo "llama-server links non-system libraries:" >&2
  echo "$BAD_LIBS" >&2
  exit 1
fi

VTOOL_OUT="$("$VTOOL" -show-build "$STAGED_BIN")"
MINOS="$(printf '%s\n' "$VTOOL_OUT" | awk '$1 == "minos" { print $2; exit }')"
echo "minos: ${MINOS}"
if [[ "$MINOS" != "14.0" ]]; then
  rm -f "$STAGED_BIN"
  echo "Expected llama-server minos 14.0, got '${MINOS:-missing}'" >&2
  echo "$VTOOL_OUT" >&2
  exit 1
fi

if [[ ! -f "$SRC_DIR/LICENSE" ]]; then
  rm -f "$STAGED_BIN"
  echo "LICENSE file not found in $SRC_DIR" >&2
  exit 1
fi
cp "$SRC_DIR/LICENSE" "$STAGED_LICENSE"

mv -f "$STAGED_BIN" "$OUT_BIN"
mv -f "$STAGED_LICENSE" "$OUT_LICENSE"
printf '%s\n' "$EXPECTED_PIN" > "$OUT_PIN"

SIZE_BYTES="$(stat -f%z "$OUT_BIN")"
echo "Built $OUT_BIN (${SIZE_BYTES} bytes) and $OUT_LICENSE"
