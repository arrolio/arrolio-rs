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

CMAKE_FLAGS=(
  -DCMAKE_BUILD_TYPE=Release
  -DLEPTRIS_BUILD_SHARED=ON
  -DLEPTRIS_BUILD_STATIC=OFF
  -DBUILD_TESTING=OFF
  -DLEPTRIS_BUILD_CLI=OFF
  -DLEPTRIS_BUILD_BENCHMARKS=OFF
)

case "${RUNNER_OS:-$(uname -s)}" in
  Linux)
    sudo apt-get update
    sudo apt-get install -y libutf8proc-dev
    CMAKE_FLAGS+=(-DLEPTRIS_ENABLE_UTF8PROC=ON)
    ;;
  macOS|Darwin)
    brew install utf8proc
    CMAKE_FLAGS+=(-DLEPTRIS_ENABLE_UTF8PROC=ON)
    ;;
  Windows*|MINGW*|MSYS*)
    CMAKE_FLAGS+=(
      -DLEPTRIS_ENABLE_UTF8PROC=OFF
      -DLEPTRIS_ENABLE_DUCET=OFF
      -DLEPTRIS_ENABLE_ICONV=OFF
    )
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
LIBDIR=$(cd "$(dirname "$LIB")" && pwd)

echo "Built: $LIB"
echo "LEPTRIS_LIB_PATH=$LIBDIR" >> "$GITHUB_ENV"
case "${RUNNER_OS:-$(uname -s)}" in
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
