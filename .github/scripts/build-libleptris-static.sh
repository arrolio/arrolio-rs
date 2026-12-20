#!/usr/bin/env bash
# Build a static, position-independent libleptris for a Rust target triple.
#
# Prints the path of the static archive as the last line of stdout (logs go
# to stderr) and exports it through $GITHUB_ENV as LEPTRIS_LIB_PATH when
# running on GitHub Actions. Used by the precompiled builds (Ruby gem
# cross-gem pre-script, Python wheels, release binaries) that link the
# engine into a cdylib or Ruby extension so no libleptris shared library is
# needed at install or run time.
#
# Usage: build-libleptris-static.sh [rust-target-triple]
#
# Environment:
#   LEPTRIS_REF          engine tag to fetch when no source tree is given
#                        (default v1.9.470, the arrolio-rs CI pin)
#   LEPTRIS_SRC_PATH     existing engine source tree (skips the download)
#   LEPTRIS_CC/CXX/AR    compiler overrides (native / musl builds)
#   LEPTRIS_UNIVERSAL=1  macOS: build one arm64+x86_64 archive
#   CC_<target> CXX_<target> AR_<target> CMAKE_<target>
#                        per-target toolchain env (rb-sys-dock containers)
#   LEPTRIS_BUILD_ROOT   repo root for tmp/ (default: $PWD)
set -euo pipefail

REF="${LEPTRIS_REF:-v1.9.470}"
ROOT="${LEPTRIS_BUILD_ROOT:-$PWD}"
TARGET="${1:-${RUST_TARGET:-}}"
if [ -z "$TARGET" ]; then
  TARGET="$(rustc -vV | sed -n 's/^host: //p')"
fi
VAR="${TARGET//-/_}"

log() {
  echo "build-libleptris-static: $*" >&2
}

cd "$ROOT"

# --- Engine source tree --------------------------------------------------
# Relative paths keep Windows (Git Bash) happy; only the final archive path
# handed to cargo is converted to a native path.
SRC="${LEPTRIS_SRC_PATH:-tmp/libleptris-src-$REF}"
if [ ! -f "$SRC/src/CMakeLists.txt" ]; then
  log "fetching libleptris $REF into $SRC"
  mkdir -p "$SRC"
  URL="https://codeload.github.com/leptris/leptris/tar.gz/refs/tags/$REF"
  TGZ="$(mktemp "${TMPDIR:-/tmp}/libleptris-XXXXXX.tgz")"
  ok=0
  for attempt in 1 2 3; do
    if curl -sfL --retry 4 --retry-delay 2 -o "$TGZ" "$URL" &&
      [ "$(head -c 2 "$TGZ" | od -An -tx1 | tr -d ' \n')" = "1f8b" ]; then
      ok=1
      break
    fi
    log "download attempt $attempt failed; retrying"
    sleep 3
  done
  if [ "$ok" != "1" ]; then
    log "could not download $URL"
    exit 1
  fi
  # Read the archive from stdin: GNU tar on Git Bash treats `D:/...` paths
  # as a remote host spec.
  tar --strip-components=1 -xzf - -C "$SRC" < "$TGZ"
  rm -f "$TGZ"
fi

# --- Toolchain selection -------------------------------------------------
cc_var="CC_$VAR"
cxx_var="CXX_$VAR"
ar_var="AR_$VAR"
cmake_var="CMAKE_$VAR"
CC_SEL="${!cc_var:-${LEPTRIS_CC:-}}"
CXX_SEL="${!cxx_var:-${LEPTRIS_CXX:-}}"
AR_SEL="${!ar_var:-${LEPTRIS_AR:-}}"
CMAKE="${!cmake_var:-cmake}"
if [ -n "$AR_SEL" ]; then
  resolved_ar="$(command -v "$AR_SEL" 2>/dev/null || true)"
  if [ -n "$resolved_ar" ]; then
    AR_SEL="$resolved_ar"
  fi
fi

# The musl rb-sys-dock images ship CMake 3.16; libleptris needs >= 3.20.
ensure_cmake() {
  local c="$1"
  local ver major minor
  ver="$("$c" --version 2>/dev/null | head -1 | grep -oE '[0-9]+\.[0-9]+(\.[0-9]+)?' | head -1 || true)"
  if [ -n "$ver" ]; then
    major="${ver%%.*}"
    minor="${ver#*.}"
    minor="${minor%%.*}"
    if [ "$major" -gt 3 ] 2>/dev/null ||
      { [ "$major" -eq 3 ] && [ "$minor" -ge 20 ]; }; then
      return 0
    fi
  fi
  log "cmake ${ver:-unknown} is older than 3.20; installing a newer cmake"
  if command -v apk >/dev/null 2>&1; then
    apk add --no-cache cmake >&2
  elif command -v apt-get >/dev/null 2>&1; then
    apt-get update >&2 && apt-get install -y cmake >&2
  elif command -v pip3 >/dev/null 2>&1; then
    pip3 install --quiet cmake >&2
  fi
  CMAKE="$(command -v cmake || echo "$c")"
  log "using cmake $(command -v "$CMAKE" || echo "$CMAKE")"
}
ensure_cmake "$CMAKE"

BUILD="tmp/libleptris-build-$TARGET"
FLAGS=(
  -DCMAKE_BUILD_TYPE=Release
  -DLEPTRIS_BUILD_STATIC=ON
  -DLEPTRIS_BUILD_SHARED=OFF
  -DBUILD_TESTING=OFF
  -DLEPTRIS_BUILD_CLI=OFF
  -DLEPTRIS_BUILD_BENCHMARKS=OFF
  -DLEPTRIS_BUILD_MAN_PAGES=OFF
  -DLEPTRIS_ENABLE_UTF8PROC=OFF
  -DLEPTRIS_ENABLE_DUCET=OFF
  -DLEPTRIS_ENABLE_ICONV=OFF
  -DLEPTRIS_ENABLE_LTO=OFF
  -DCMAKE_POSITION_INDEPENDENT_CODE=ON
  -DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY
)

cross=""
if [ -n "$CC_SEL" ]; then
  cross=1
fi

case "$TARGET" in
  *-apple-darwin)
    host_arch="$(uname -m)"
    case "$host_arch" in arm64 | aarch64) host_arch=aarch64 ;; x86_64 | amd64) host_arch=x86_64 ;; esac
    target_arch="${TARGET%%-*}"
    case "$target_arch" in
      arm64 | aarch64) target_arch=aarch64; cmake_arch=arm64 ;;
      x86_64 | amd64) target_arch=x86_64; cmake_arch=x86_64 ;;
      *) cmake_arch="$target_arch" ;;
    esac
    if [ "${LEPTRIS_UNIVERSAL:-0}" = "1" ]; then
      FLAGS+=(-DCMAKE_OSX_ARCHITECTURES="arm64;x86_64")
    else
      FLAGS+=(-DCMAKE_OSX_ARCHITECTURES="$cmake_arch")
      # Cross-arch (or osxcross container): pin the processor so CMake selects
      # the right per-ISA sources (simd_text_neon.c is aarch64-only).
      if [ "$target_arch" != "$host_arch" ] || [ -n "$cross" ]; then
        FLAGS+=(-DCMAKE_SYSTEM_NAME=Darwin -DCMAKE_SYSTEM_PROCESSOR="$target_arch")
      fi
    fi
    ;;
  *-linux-*)
    if [ -n "$cross" ]; then
      FLAGS+=(-DCMAKE_SYSTEM_NAME=Linux)
      case "$TARGET" in
        aarch64-*) FLAGS+=(-DCMAKE_SYSTEM_PROCESSOR=aarch64) ;;
        x86_64-*) FLAGS+=(-DCMAKE_SYSTEM_PROCESSOR=x86_64) ;;
        arm-* | armv7-*) FLAGS+=(-DCMAKE_SYSTEM_PROCESSOR=arm) ;;
      esac
    fi
    ;;
  *-windows-*)
    if [ -n "$cross" ]; then
      FLAGS+=(-DCMAKE_SYSTEM_NAME=Windows)
    fi
    ;;
esac

if [ -n "$CC_SEL" ]; then
  FLAGS+=(-DCMAKE_C_COMPILER="$CC_SEL")
fi
if [ -n "$CXX_SEL" ]; then
  FLAGS+=(-DCMAKE_CXX_COMPILER="$CXX_SEL")
fi
if [ -n "$AR_SEL" ]; then
  FLAGS+=(-DCMAKE_AR="$AR_SEL")
fi
if [ -n "${LEPTRIS_CMAKE_PLATFORM:-}" ]; then
  FLAGS+=(-A "$LEPTRIS_CMAKE_PLATFORM")
fi

log "configuring $TARGET in $BUILD (cc=${CC_SEL:-default}, cmake=$CMAKE)"
"$CMAKE" -B "$BUILD" -S "$SRC" "${FLAGS[@]}" >&2
log "building"
"$CMAKE" --build "$BUILD" --config Release -j >&2

LIB="$(find "$BUILD" \( -type f -o -type l \) | grep -iE '(^|/)(lib)?leptris\.(a|lib)$' | head -1 || true)"
if [ -z "$LIB" ]; then
  log "static libleptris archive not found under $BUILD"
  exit 1
fi
LIB="$(cd "$(dirname "$LIB")" && pwd)/$(basename "$LIB")"
# MSVC names a static library `leptris.lib` (no lib prefix), while the
# leptris crate links `libleptris` on Windows: provide that name too.
if [ "$(basename "$LIB")" = "leptris.lib" ] && [ ! -f "$(dirname "$LIB")/libleptris.lib" ]; then
  cp "$LIB" "$(dirname "$LIB")/libleptris.lib"
  LIB="$(dirname "$LIB")/libleptris.lib"
fi
if command -v cygpath >/dev/null 2>&1; then
  LIB="$(cygpath -m "$LIB")"
fi
log "built $LIB"
if [ -n "${GITHUB_ENV:-}" ]; then
  echo "LEPTRIS_LIB_PATH=$LIB" >> "$GITHUB_ENV"
fi
echo "$LIB"
