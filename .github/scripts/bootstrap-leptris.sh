#!/usr/bin/env bash
# Build libleptris (the XML engine behind the XSL-FO front end) and
# export LEPTRIS_LIB_PATH / loader path for the rest of the job.
#
# The leptris family directive: XML formats go through libleptris,
# never hand-rolled parsers. The pinned engine tag is LEPTRIS_REF.
set -euo pipefail

REF="${LEPTRIS_REF:-v1.9.470}"
SRC=".leptris-engine"

if [ ! -d "$SRC" ]; then
  git clone --depth 1 --branch "$REF" https://github.com/leptris/leptris "$SRC"
fi

# utf8proc / DUCET are optional Unicode features; the XML parser and
# SAX face used here need neither, so the build stays dependency-free
# (no apt / brew installs).
CMAKE_FLAGS=(
  -DCMAKE_BUILD_TYPE=Release
  -DLEPTRIS_BUILD_SHARED=ON
  -DLEPTRIS_BUILD_STATIC=OFF
  -DBUILD_TESTING=OFF
  -DLEPTRIS_BUILD_CLI=OFF
  -DLEPTRIS_BUILD_BENCHMARKS=OFF
  -DLEPTRIS_ENABLE_UTF8PROC=OFF
  -DLEPTRIS_ENABLE_DUCET=OFF
)

case "${RUNNER_OS:-$(uname -s)}" in
  Windows*|MINGW*|MSYS*)
    CMAKE_FLAGS+=(-DLEPTRIS_ENABLE_ICONV=OFF)
    ;;
esac

cmake -B "$SRC/build-shared" -S "$SRC" "${CMAKE_FLAGS[@]}"
cmake --build "$SRC/build-shared" --config Release -j

LIB=$(find "$SRC/build-shared" \( -type f -o -type l \) \
  | grep -iE '(lib)?leptris\.(dylib|so|dll)(\.[0-9]+)?$' | head -1)
if [ -z "$LIB" ]; then
  echo "ERROR: libleptris shared library not found" >&2
  exit 1
fi

# Git Bash's `pwd` yields /d/... which the native Windows build script
# and the runner PATH cannot resolve; `pwd -W` yields D:/...
OS="${RUNNER_OS:-$(uname -s)}"
case "$OS" in
  Windows*|MINGW*|MSYS*)
    LIBDIR=$(cd "$(dirname "$LIB")" && pwd -W)
    ;;
  *)
    LIBDIR=$(cd "$(dirname "$LIB")" && pwd)
    ;;
esac

echo "Built: $LIB"
echo "LEPTRIS_LIB_PATH=$LIBDIR" >> "$GITHUB_ENV"
case "$OS" in
  Linux)
    echo "LD_LIBRARY_PATH=$LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" >> "$GITHUB_ENV"
    ;;
  macOS|Darwin)
    echo "DYLD_LIBRARY_PATH=$LIBDIR${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}" >> "$GITHUB_ENV"
    ;;
  Windows*|MINGW*|MSYS*)
    echo "$LIBDIR" >> "$GITHUB_PATH"
    ;;
esac
