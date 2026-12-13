#!/usr/bin/env bash
# Run every Rust example binary once and fail if any of them fails.
#
#   run-examples.sh headless <bin-dir>   ALUMINIUM_HEADLESS=1: build the UI on
#                                        the headless backend (contract checked
#                                        on every batch) and exit.
#   run-examples.sh native   <bin-dir>   The platform backend, closed by the
#                                        ALUMINIUM_SMOKE_MS self-quit hook.
#
# In native mode an example must also acknowledge the self-quit timer: when
# it fires, the core prints ALUMINIUM_SMOKE_ELAPSED_MS=<n>, the milliseconds
# from arming the timer to the tick, measured in the process. A run without
# that line (the backend returned before its event loop ran the timer), or
# with n more than $SMOKE_SLACK_MS (default 32) below ALUMINIUM_SMOKE_MS,
# fails. The slack is two ticks of the Windows timer clock (15.6 ms), which
# can fire a timer a few milliseconds early (CI saw 1,496 ms for 1,500). The runner's own clock plays no
# part, so however the runner is scheduled, it cannot pass an early exit or
# fail a full one.
#
# Examples are discovered from examples/*-rs and examples/showcase-*, so new ones are covered
# automatically. Run from the repository root (examples load assets relative
# to the working directory). Each run is killed after $SMOKE_TIMEOUT seconds
# (default 60) so a hung event loop fails fast instead of eating the job's
# time limit.
set -uo pipefail

mode=${1:?usage: run-examples.sh headless|native <bin-dir>}
bin_dir=${2:?usage: run-examples.sh headless|native <bin-dir>}
timeout_s=${SMOKE_TIMEOUT:-60}
slack_ms=${SMOKE_SLACK_MS:-32}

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
for dir in examples/*-rs examples/showcase-*; do
  [[ -d $dir ]] || continue
  name=$(basename "$dir")
  exe="$bin_dir/$name$suffix"
  if [[ ! -x "$exe" ]]; then
    echo "::error::$name: missing binary $exe"
    failures+=("$name (missing)")
    continue
  fi
  echo "::group::$mode $name"
  # Watchdog: kill a hung example. It polls, but only to bound a hang; it
  # plays no part in judging the run. It starts before the example and
  # reads its pid from a file.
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
  "$exe" >"$work_dir/out" 2>&1 &
  pid=$!
  echo "$pid" > "$work_dir/pid"
  wait "$pid"
  code=$?
  wait "$dog" 2>/dev/null
  cat "$work_dir/out"
  # The last acknowledgment line, if any (CR-tolerant for Windows).
  ack=$(tr -d '\r' <"$work_dir/out" | grep -E '^ALUMINIUM_SMOKE_ELAPSED_MS=[0-9]+$' | tail -n 1)
  ack_ms=${ack#ALUMINIUM_SMOKE_ELAPSED_MS=}
  detail=""
  if [[ -e "$work_dir/timeout" ]]; then
    status="timeout after ${timeout_s}s"
  elif (( code != 0 )); then
    status="exit $code"
  elif [[ $mode == native && -z $ack ]]; then
    status="exited without acknowledging the ${min_ms}ms ALUMINIUM_SMOKE_MS timer (no ALUMINIUM_SMOKE_ELAPSED_MS line): the backend returned before its event loop ran the timer"
  elif [[ $mode == native ]] && (( 10#$ack_ms + slack_ms < min_ms )); then
    status="acknowledged the timer after ${ack_ms}ms, before the ${min_ms}ms ALUMINIUM_SMOKE_MS minimum (less ${slack_ms}ms of timer slack)"
  else
    status=ok
    [[ $mode == native ]] && detail=" (acknowledged ${ack_ms}ms)"
  fi
  echo "$name: $status$detail"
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
