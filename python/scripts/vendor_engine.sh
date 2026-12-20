#!/usr/bin/env bash
# Build the arrolio-ffi cdylib from this repository and vendor it into
# python/src/arrolio/lib/ for the wheel build.
#
# Native runners build for their host target; macOS builds arm64 + x86_64
# slices and lipos a universal2 libarrolio.dylib (ARROLIO_UNIVERSAL=1 or no
# ARROLIO_RUST_TARGET); musl legs pass ARROLIO_RUST_TARGET plus
# ARROLIO_MUSL_CC/CXX/LINKER.
set -euo pipefail

PY_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(cd "$PY_DIR/.." && pwd)"
cd "$ROOT"

LIB_DIR="$PY_DIR/src/arrolio/lib"
mkdir -p "$LIB_DIR"

OS="$(uname -s)"
TARGET="${ARROLIO_RUST_TARGET:-}"

build_target() {
  local target="$1"
  local lib
  lib="$(bash .github/scripts/build-libleptris-static.sh "$target" | tail -n 1)"
  export LEPTRIS_LIB_PATH="$lib"
  cargo build -p arrolio-ffi --release --target "$target"
}

case "$OS" in
  Darwin)
    if [ -n "$TARGET" ]; then
      build_target "$TARGET"
      cp "target/$TARGET/release/libarrolio.dylib" "$LIB_DIR/libarrolio.dylib"
    else
      # universal2: both slices built against their own-arch libleptris
      # (libleptris' NEON source is aarch64-only, so no single universal
      # static archive), then lipo'd into one dylib.
      rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null 2>&1 || true
      build_target aarch64-apple-darwin
      cp target/aarch64-apple-darwin/release/libarrolio.dylib "$LIB_DIR/libarrolio.dylib.arm64"
      build_target x86_64-apple-darwin
      lipo -create \
        "$LIB_DIR/libarrolio.dylib.arm64" \
        target/x86_64-apple-darwin/release/libarrolio.dylib \
        -output "$LIB_DIR/libarrolio.dylib"
      rm "$LIB_DIR/libarrolio.dylib.arm64"
    fi
    ;;
  Linux)
    if [ -z "$TARGET" ]; then
      TARGET="$(rustc -vV | sed -n 's/^host: //p')"
    fi
    case "$TARGET" in
      *-musl)
        rustup target add "$TARGET" >/dev/null 2>&1 || true
        # musl targets default to crt-static, which cannot produce a cdylib;
        # wheels link against the dynamic musl libc (musllinux).
        export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=-crt-static -C link-arg=-static-libgcc"
        if [ -n "${ARROLIO_MUSL_CC:-}" ]; then
          export LEPTRIS_CC="$ARROLIO_MUSL_CC"
        fi
        if [ -n "${ARROLIO_MUSL_CXX:-}" ]; then
          export LEPTRIS_CXX="$ARROLIO_MUSL_CXX"
        fi
        if [ -n "${ARROLIO_MUSL_LINKER:-}" ]; then
          var="CARGO_TARGET_$(echo "$TARGET" | tr 'a-z-' 'A-Z_')_LINKER"
          export "$var=$ARROLIO_MUSL_LINKER"
        fi
        ;;
    esac
    build_target "$TARGET"
    cp "target/$TARGET/release/libarrolio.so" "$LIB_DIR/libarrolio.so"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    if [ -z "$TARGET" ]; then
      TARGET="$(rustc -vV | sed -n 's/^host: //p')"
    fi
    build_target "$TARGET"
    cp "target/$TARGET/release/arrolio.dll" "$LIB_DIR/arrolio.dll"
    ;;
  *)
    echo "unsupported OS $OS" >&2
    exit 1
    ;;
esac

echo "vendored arrolio engine into $LIB_DIR: $(ls "$LIB_DIR")"
