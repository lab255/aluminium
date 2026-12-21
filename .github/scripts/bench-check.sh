#!/usr/bin/env bash
# Run the benchmarks against the criterion baseline <name> and check them
# with bench-compare.sh, up to <attempts> times (default 3); pass on the
# first attempt with no regression. A real regression fails every attempt,
# a noisy neighbour on a shared runner rarely does. CI's self-test runs this
# same check with a seeded 2x slowdown, which must fail all attempts.
#
#   bench-check.sh <baseline> [attempts]
#
# A benchmark the baseline does not have (one this change adds) is measured
# and not compared. A run that compared nothing at all fails (exit 2).
#
# BENCH is the benchmark command (default: the testkit's list benchmarks).
set -uo pipefail
baseline=${1:?usage: bench-check.sh <baseline> [attempts]}
attempts=${2:-3}
here=$(cd "$(dirname "$0")" && pwd)
read -r -a bench <<<"${BENCH:-cargo bench -p aluminium-testkit --bench list --locked --}"
for ((i = 1; i <= attempts; i++)); do
  echo "bench-check: attempt $i of $attempts against baseline $baseline"
  "${bench[@]}" --baseline-lenient "$baseline" --noplot || exit 2
  if [[ -z $(find "${CRITERION_HOME:-target/criterion}" -path '*/change/estimates.json' -print -quit) ]]; then
    echo "bench-check: no benchmark has the baseline $baseline" >&2
    exit 2
  fi
  if "$here/bench-compare.sh" "${CRITERION_HOME:-target/criterion}"; then
    echo "bench-check: no regression (attempt $i)"
    exit 0
  fi
done
echo "bench-check: regressed on all $attempts attempts"
exit 1
