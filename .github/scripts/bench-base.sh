#!/usr/bin/env bash
# Benchmark the base commit, saving its Criterion baseline as "base" for
# head to compare against:
#
#   BENCH="cargo bench ... --" CRITERION_HOME=<abs dir> bench-base.sh <base sha> <base dir>
#
# The base is checked out as a worktree at <base dir> and built in its own
# target directory, <base dir>/target. It must not share head's: Cargo then
# took base's freshly built aluminium-core as up to date for head (head's
# sources were checked out earlier, so they are older than base's
# artifacts), and head's testkit failed to compile against the old core on
# every pull request that adds a core API. Only the Criterion baselines are
# shared, through CRITERION_HOME, which must be an absolute path.
#
# Run again with the same base it measures again and builds nothing: the
# worktree and its target directory are still there.
#
# Exits 0 without benchmarking when there is no base commit or the base has
# no benchmarks yet, printing why.
set -euo pipefail
base_sha=${1:-}
base_dir=${2:?usage: bench-base.sh <base sha> <base dir>}
: "${BENCH:?BENCH must name the benchmark command}"
if [[ ${CRITERION_HOME:-} != /* ]]; then
  echo "::error::CRITERION_HOME must be an absolute path shared with head (is '${CRITERION_HOME:-}')" >&2
  exit 2
fi

if [[ -z "$base_sha" || "$base_sha" =~ ^0+$ ]] || ! git cat-file -e "$base_sha^{commit}" 2>/dev/null; then
  echo "::notice::no base commit to compare with"
  exit 0
fi
if [[ -e "$base_dir/.git" ]]; then
  there=$(git -C "$base_dir" rev-parse HEAD)
  if [[ "$there" != "$(git rev-parse "$base_sha^{commit}")" ]]; then
    echo "::error::$base_dir has $there checked out, not the base $base_sha" >&2
    exit 2
  fi
else
  git worktree add --detach "$base_dir" "$base_sha"
fi
if [[ ! -f "$base_dir/crates/aluminium-testkit/benches/list.rs" ]]; then
  echo "::notice::the base has no benchmarks yet; nothing to compare"
  exit 0
fi
base_dir=$(cd "$base_dir" && pwd)
cd "$base_dir"
# shellcheck disable=SC2086 # BENCH is a command line.
CARGO_TARGET_DIR="$base_dir/target" $BENCH --save-baseline base
