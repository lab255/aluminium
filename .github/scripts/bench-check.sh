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
# attempt: one that is renamed, removed or not run fails the check (exit 2),
# as does a baseline with no benchmarks. Old comparisons are deleted before
# each attempt, so none from an earlier run or attempt is counted. A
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

# The benchmarks the baseline has: the directories holding <baseline>/.
expected=()
if [[ -d $criterion ]]; then
  while IFS= read -r -d '' saved; do
    expected+=("$(dirname "$(dirname "$saved")")")
  done < <(find "$criterion" -path "*/$baseline/estimates.json" -print0 | sort -z)
fi
if ((${#expected[@]} == 0)); then
  echo "bench-check: no benchmark has the baseline $baseline" >&2
  exit 2
fi
echo "bench-check: ${#expected[@]} benchmark(s) have the baseline $baseline"

for ((i = 1; i <= attempts; i++)); do
  echo "bench-check: attempt $i of $attempts against baseline $baseline"
  find "$criterion" -path '*/change/estimates.json' -delete
  "${bench[@]}" --baseline-lenient "$baseline" --noplot || exit 2
  missing=()
  for dir in "${expected[@]}"; do
    [[ -f $dir/change/estimates.json ]] || missing+=("${dir#"$criterion"/}")
  done
  if ((${#missing[@]})); then
    echo "bench-check: ${#missing[@]} benchmark(s) of the baseline gave no result (renamed, removed or not run): ${missing[*]}" >&2
    exit 2
  fi
  if "$here/bench-compare.sh" "$criterion"; then
    echo "bench-check: no regression (attempt $i)"
    exit 0
  fi
done
echo "bench-check: regressed on all $attempts attempts"
exit 1
