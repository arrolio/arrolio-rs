#!/usr/bin/env bash
# Retries a release-plz command on failure with exponential backoff.
#
# The release-plz CLI talks to the GitHub REST API with the owner's personal
# token — the same 5,000/hr bucket every local gh call and other workflow
# uses. When the bucket is momentarily exhausted the run fails with a 403
# rate-limit response; a short wait lets it recover and the (idempotent)
# command succeed. Genuine failures still exit non-zero after all attempts.
#
# Usage: retry.sh <command> [args...]
#   RELEASE_RETRY_ATTEMPTS  total attempts (default 5)
#   RELEASE_RETRY_DELAY     base delay in seconds; attempt n waits n*delay (default 60)

set -u

attempts="${RELEASE_RETRY_ATTEMPTS:-5}"
delay="${RELEASE_RETRY_DELAY:-60}"

attempt=1
while [ "$attempt" -le "$attempts" ]; do
  "$@"
  status=$?
  if [ "$status" -eq 0 ]; then
    exit 0
  fi
  if [ "$attempt" -eq "$attempts" ]; then
    echo "retry.sh: \"$*\" failed after ${attempts} attempts (exit ${status})" >&2
    exit "$status"
  fi
  wait_for=$((delay * attempt))
  echo "retry.sh: \"$*\" failed (exit ${status}); attempt ${attempt}/${attempts}, retrying in ${wait_for}s" >&2
  sleep "$wait_for"
  attempt=$((attempt + 1))
done
