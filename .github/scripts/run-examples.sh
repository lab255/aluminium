#!/usr/bin/env bash
# Run every Rust example binary once and fail if any of them fails.
#
#   run-examples.sh headless <bin-dir>   ALUMINIUM_HEADLESS=1: build the UI on
#                                        the headless backend (contract checked
#                                        on every batch) and exit.
#   run-examples.sh native   <bin-dir>   The platform backend, closed by the
#                                        ALUMINIUM_SMOKE_MS self-quit hook.
#
# In native mode an example must also stay up at least ALUMINIUM_SMOKE_MS,
# measured from launch to exit with bash's `time`: exiting with status 0
# sooner means the backend returned before its event loop ran the
# self-quit timer, which is a failure, not a pass.
#
# Examples are discovered from examples/*-rs, so new ones are covered
# automatically. Run from the repository root (examples load assets relative
# to the working directory). Each run is killed after $SMOKE_TIMEOUT seconds
# (default 60) so a hung event loop fails fast instead of eating the job's
# time limit.
set -uo pipefail

mode=${1:?usage: run-examples.sh headless|native <bin-dir>}
bin_dir=${2:?usage: run-examples.sh headless|native <bin-dir>}
timeout_s=${SMOKE_TIMEOUT:-60}

work_dir=$(mktemp -d "${TMPDIR:-/tmp}/run-examples.XXXXXX") && [[ -d $work_dir ]] || {
  echo "cannot create a temporary directory" >&2
  exit 2
}
trap 'rm -rf "$work_dir"' EXIT

min_ms=0
case "$mode" in
  headless) export ALUMINIUM_HEADLESS=1 ;;
  native)
    unset ALUMINIUM_HEADLESS
    export ALUMINIUM_SMOKE_MS=${ALUMINIUM_SMOKE_MS:-1500}
    min_ms=$ALUMINIUM_SMOKE_MS
    ;;
  *) echo "unknown mode: $mode" >&2; exit 2 ;;
esac

suffix=""
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) suffix=".exe" ;; esac

failures=()
for dir in examples/*-rs; do
  name=$(basename "$dir")
  exe="$bin_dir/$name$suffix"
  if [[ ! -x "$exe" ]]; then
    echo "::error::$name: missing binary $exe"
    failures+=("$name (missing)")
    continue
  fi
  echo "::group::$mode $name"
  # Watchdog: kill a hung example. It polls, but only to bound a hang; it
  # plays no part in timing. It starts before the example and reads its pid
  # from a file, so forking it does not delay the timing below (under load
  # that fork took 460 ms, which a 600 ms example then failed by).
  rm -f "$work_dir/timeout" "$work_dir/pid"
  (
    until [[ -s "$work_dir/pid" ]]; do sleep 0.05; done
    pid=$(<"$work_dir/pid")
    deadline=$((SECONDS + timeout_s))
    while kill -0 "$pid" 2>/dev/null; do
      if (( SECONDS >= deadline )); then
        : > "$work_dir/timeout"
        kill -9 "$pid" 2>/dev/null
        break
      fi
      sleep 0.2
    done
  ) &
  dog=$!
  "$exe" &
  pid=$!
  echo "$pid" > "$work_dir/pid"
  # The example's runtime: bash's `time` around `wait`, which returns the
  # moment the example exits (no polling). Between the launch and `time`
  # there is only the builtin `echo` above, so it can only under-count, and
  # by next to nothing; it never over-counts, so an early exit cannot pass.
  TIMEFORMAT=%3R
  { time wait "$pid"; } 2>"$work_dir/time"
  code=$?
  wait "$dog" 2>/dev/null
  # The last line is time's report, "1.452" (or "1,452"): milliseconds.
  digits=$(tail -n 1 "$work_dir/time" | tr -cd '0-9')
  elapsed_ms=$((10#${digits:-0}))
  if [[ -e "$work_dir/timeout" ]]; then
    status="timeout after ${timeout_s}s"
  elif (( code != 0 )); then
    status="exit $code"
  elif (( elapsed_ms < min_ms )); then
    status="exited after ${elapsed_ms}ms, before the ${min_ms}ms ALUMINIUM_SMOKE_MS timer could fire"
  else
    status=ok
  fi
  echo "$name: $status (${elapsed_ms}ms)"
  echo "::endgroup::"
  if [[ "$status" != ok ]]; then
    echo "::error::$mode smoke: $name: $status"
    failures+=("$name ($status)")
  fi
done

if (( ${#failures[@]} )); then
  echo "$mode smoke failed: ${failures[*]}"
  exit 1
fi
echo "$mode smoke: all examples passed"
