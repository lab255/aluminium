#!/usr/bin/env bash
# Run the benchmarks against the criterion baseline <name> and check them
# with bench-compare.sh, up to <attempts> times (default 3); pass on the
# first attempt with no regression. A real regression fails every attempt,
# a noisy neighbour on a shared runner rarely does. CI's self-test runs this
# same check with a seeded 2x slowdown, which must fail all attempts.
#
#   bench-check.sh <baseline> [attempts]
#
# Every benchmark the baseline has must give a fresh comparison on every
# attempt, under the same identity (the group, function and value of its
# benchmark.json): one that is renamed, removed or not run fails the check
# (exit 2), as does a baseline with no benchmarks. Old comparisons are
# deleted before each attempt, so none from an earlier run or attempt is
# counted; an error finding or deleting them fails the check too. A
# benchmark the baseline does not have (one this change adds) is measured
# and not compared.
#
# BENCH is the benchmark command (default: the testkit's list benchmarks).
set -uo pipefail
baseline=${1:?usage: bench-check.sh <baseline> [attempts]}
attempts=${2:-3}
here=$(cd "$(dirname "$0")" && pwd)
criterion=${CRITERION_HOME:-target/criterion}
read -r -a bench <<<"${BENCH:-cargo bench -p aluminium-testkit --bench list --locked --}"
list=$(mktemp "${TMPDIR:-/tmp}/bench-check.XXXXXX") || exit 2
trap 'rm -f "$list"' EXIT

fail() {
  echo "bench-check: $*" >&2
  exit 2
}

# Every path under the results matching `-path <pattern>`, into $list;
# any error reading the tree fails the check.
find_all() {
  find "$criterion" -path "$1" -print0 >"$list" || fail "cannot read $criterion"
}

# A benchmark's identity as Criterion recorded it in <dir>/benchmark.json.
identity() {
  jq -c '[.group_id, .function_id, .value_str]' "$1/benchmark.json" 2>/dev/null
}

# The benchmarks the baseline has: the directories holding <baseline>/,
# with their identities.
expected=()
ids=()
if [[ -d $criterion ]]; then
  find_all "*/$baseline/estimates.json"
  while IFS= read -r -d '' saved; do
    dir=$(dirname "$(dirname "$saved")")
    id=$(identity "$dir/$baseline") || fail "no identity for ${dir#"$criterion"/} in its baseline"
    expected+=("$dir")
    ids+=("$id")
  done < <(sort -z "$list")
fi
if ((${#expected[@]} == 0)); then
  fail "no benchmark has the baseline $baseline"
fi
echo "bench-check: ${#expected[@]} benchmark(s) have the baseline $baseline"

for ((i = 1; i <= attempts; i++)); do
  echo "bench-check: attempt $i of $attempts against baseline $baseline"
  # Nothing from before may count: an earlier comparison, or an earlier
  # run's record of what was measured.
  for stale in '*/change/estimates.json' '*/new/benchmark.json'; do
    find "$criterion" -path "$stale" -delete || fail "cannot delete the old $stale"
    find_all "$stale"
    [[ -s $list ]] && fail "an old $stale is still there"
  done
  "${bench[@]}" --baseline-lenient "$baseline" --noplot || exit 2
  missing=()
  for k in "${!expected[@]}"; do
    dir=${expected[$k]}
    if [[ ! -f $dir/change/estimates.json ]] || [[ $(identity "$dir/new") != "${ids[$k]}" ]]; then
      missing+=("${dir#"$criterion"/}")
    fi
  done
  if ((${#missing[@]})); then
    fail "${#missing[@]} benchmark(s) of the baseline gave no result as themselves (renamed, removed or not run): ${missing[*]}"
  fi
  if "$here/bench-compare.sh" "$criterion"; then
    echo "bench-check: no regression (attempt $i)"
    exit 0
  fi
done
echo "bench-check: regressed on all $attempts attempts"
exit 1
