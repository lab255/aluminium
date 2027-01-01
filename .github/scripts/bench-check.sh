#!/usr/bin/env bash
# Run the benchmarks against the criterion baseline <name> and check them
# with bench-compare.sh, up to <attempts> times (default 3); pass on the
# first attempt with no regression. A real regression fails every attempt,
# a noisy neighbour on a shared runner rarely does. CI's self-test runs this
# same check with a seeded 2x slowdown, which must fail all attempts.
#
# MEASURE_BASE, if set, is a command that measures the baseline again. It
# runs before every attempt but the first, so that each compares two
# measurements close in time: against one baseline, a runner that slows down
# after it, or a benchmark that happened to be fast in it, fails them all.
# It must give every benchmark of the baseline again (exit 2 if not).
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
# PLACE, if set, is asked after the last attempt (bench-place.py): with the ids
# of all benchmarks that were slower on any of them as arguments, and the last
# table's file as $MEASURED. It exits 0 when they are slower only where the
# linker put the code, and the check passes then.
#
# BENCH is the benchmark command (default: the testkit's list benchmarks).
set -uo pipefail
baseline=${1:?usage: bench-check.sh <baseline> [attempts]}
attempts=${2:-3}
here=$(cd "$(dirname "$0")" && pwd)
criterion=${CRITERION_HOME:-target/criterion}
read -r -a bench <<<"${BENCH:-cargo bench -p aluminium-testkit --bench list --locked --}"
list=$(mktemp "${TMPDIR:-/tmp}/bench-check.XXXXXX") || exit 2
table=$list.table
trap 'rm -f "$list" "$table"' EXIT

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

# Measure the baseline again. The old one is deleted first, so a benchmark
# that is not measured again cannot be compared with it.
measure_base() {
  local saved="*/$baseline/estimates.json" missing=() k
  echo "bench-check: measuring the baseline $baseline again"
  # All of it: Criterion reports an error for one without its estimates.
  for k in "${!expected[@]}"; do
    rm -rf "${expected[$k]:?}/${baseline:?}" || fail "cannot delete the old baseline"
  done
  find_all "$saved"
  [[ -s $list ]] && fail "an old baseline is still there"
  bash -c "$MEASURE_BASE" || fail "the baseline could not be measured again"
  for k in "${!expected[@]}"; do
    if [[ ! -f ${expected[$k]}/$baseline/estimates.json ]] ||
      [[ $(identity "${expected[$k]}/$baseline") != "${ids[$k]}" ]]; then
      missing+=("${expected[$k]#"$criterion"/}")
    fi
  done
  if ((${#missing[@]})); then
    fail "the baseline measured again has no ${missing[*]}"
  fi
}

slower=()
# The ids of the benchmarks that the table calls slower, into $slower.
note_slower() {
  local name k id
  while read -r name; do
    for k in "${!expected[@]}"; do
      [[ ${expected[$k]#"$criterion"/} == "$name" ]] || continue
      id=$(jq -r 'map(values) | join("/")' <<<"${ids[$k]}")
      [[ " ${slower[*]-} " == *" $id "* ]] || slower+=("$id")
    done
  done < <(awk '$NF == "SLOWER" { print $1 }' "$table")
}

for ((i = 1; i <= attempts; i++)); do
  if ((i > 1)) && [[ -n ${MEASURE_BASE:-} ]]; then
    measure_base
  fi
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
  if "$here/bench-compare.sh" "$criterion" | tee "$table"; then
    echo "bench-check: no regression (attempt $i)"
    exit 0
  fi
  note_slower
done
echo "bench-check: regressed on all $attempts attempts"
if [[ -n ${PLACE:-} ]] && ((${#slower[@]})); then
  if MEASURED=$table "$PLACE" "${slower[@]}"; then
    echo "bench-check: no regression but for the placement of the code"
    exit 0
  fi
fi
exit 1
