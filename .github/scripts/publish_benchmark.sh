#!/usr/bin/env bash
# Publishes the CI benchmark JSON to the website repository's ci-benchmark
# data branch and asks the website to rebuild.
#
# The data branch is a plain file feed on a non-main branch: the website
# code itself stays PR-only, and the /performance page fetches the file at
# build time (with a committed fallback when the branch is unreachable).
#
# Required environment:
#   GH_TOKEN       token with contents:write on the website repository
#   WEBSITE_REPO   owner/name of the website repository
#   DATA_BRANCH    the data branch name
#   DATA_PATH      the file path on the data branch
#   COMMIT_SHA     the arrolio-rs commit that was measured
#   RUN_URL        the workflow run that produced the measurement

set -euo pipefail

: "${GH_TOKEN:?GH_TOKEN is required}"
repo="${WEBSITE_REPO:?WEBSITE_REPO is required}"
branch="${DATA_BRANCH:?DATA_BRANCH is required}"
path="${DATA_PATH:?DATA_PATH is required}"
commit="${COMMIT_SHA:?COMMIT_SHA is required}"
run_url="${RUN_URL:?RUN_URL is required}"

python3 - "$commit" "$run_url" > ci-benchmark.json <<'PY'
import datetime
import json
import sys

report = json.load(open("benchmark.json"))
report.update(
    {
        "commit": sys.argv[1],
        "measured_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "run_url": sys.argv[2],
        "runner": "GitHub Actions ubuntu-latest (shared runner)",
    }
)
json.dump(report, sys.stdout, indent=2)
sys.stdout.write("\n")
PY

if ! gh api "repos/$repo/git/ref/heads/$branch" >/dev/null 2>&1; then
  default_branch=$(gh api "repos/$repo" --jq '.default_branch')
  default_sha=$(gh api "repos/$repo/git/ref/heads/$default_branch" --jq '.object.sha')
  gh api -X POST "repos/$repo/git/refs" -f "ref=refs/heads/$branch" -f "sha=$default_sha"
fi

content=$(base64 < ci-benchmark.json | tr -d '\n')
sha=$(gh api "repos/$repo/contents/$path?ref=$branch" --jq '.sha' 2>/dev/null || true)
request=(-X PUT "repos/$repo/contents/$path"
  -f "message=CI benchmark ${commit:0:7}"
  -f "content=$content"
  -f "branch=$branch")
[ -n "$sha" ] && request+=(-f "sha=$sha")
gh api "${request[@]}" --jq '.commit.html_url'

gh api -X POST "repos/$repo/dispatches" -f "event_type=arrolio-repo-update" \
  -f "client_payload[source]=arrolio-rs-benchmark" -f "client_payload[commit]=$commit"
