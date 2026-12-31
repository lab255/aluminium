#!/usr/bin/env bash
# Prints the paths a push to main changes, one per line, for ci-plan.sh:
# against the last commit on main whose CI completed green, not against the
# push's own parent. A waiting run is cancelled when a newer push arrives,
# and a run may fail: what only such runs should have tested is still
# untested, and the next run has to plan for it too.
#
# Exits 1, and prints no paths, when it cannot tell: GitHub gives no answer,
# no run in the list is green, or that commit is no ancestor of HEAD. The
# plan then runs every job.
#
# Needs gh with `actions: read` ($GH_TOKEN), $GITHUB_REPOSITORY, and a
# checkout with its history (blobs are not needed).
set -uo pipefail

unknown() { echo "::notice::every job runs: $1" >&2; exit 1; }

# Newest first. A run that is not over has no conclusion yet, this one too.
# Only pushes: a dispatch may test less.
runs="repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?branch=main&event=push&per_page=100"
for attempt in 1 2 3; do
  if list=$(gh api "$runs"); then break; fi
  (( attempt < 3 )) || unknown "GitHub does not list main's runs"
  sleep "${RETRY_S:-2}"
done
base=$(jq -er 'first(.workflow_runs[] | select(.status == "completed" and .conclusion == "success") | .head_sha)' <<<"$list") \
  || unknown "none of main's last runs is green"
git merge-base --is-ancestor "$base" HEAD 2>/dev/null \
  || unknown "$base, main's last green commit, is no ancestor of this one"
# A file that moved away counts by its old path too.
paths=$(git diff --name-only --no-renames "$base" HEAD) || unknown "no diff against $base"
echo "plan: changes since $base, main's last green commit" >&2
printf '%s\n' "$paths"
