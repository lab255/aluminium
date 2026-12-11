#!/usr/bin/env bash
# Run every Rust example binary once and fail if any of them fails.
#
#   run-examples.sh headless <bin-dir>   ALUMINIUM_HEADLESS=1: build the UI on
#                                        the headless backend (contract checked
#                                        on every batch) and exit.
#   run-examples.sh native   <bin-dir>   The platform backend, closed by the
#                                        ALUMINIUM_SMOKE_MS self-quit hook.
#
# In native mode an example must also stay up at least ALUMINIUM_SMOKE_MS:
# exiting with status 0 sooner means the backend returned before its event
# loop ran the self-quit timer, which is a failure, not a pass.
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

# Milliseconds since the epoch: EPOCHREALTIME on bash 5 (Linux, Git Bash on
# Windows), perl on the bash 3.2 that macOS ships.
now_ms() {
  if [[ -n "${EPOCHREALTIME:-}" ]]; then
    local us=${EPOCHREALTIME/[.,]/}
    echo $((us / 1000))
  else
    perl -MTime::HiRes=time -e 'printf "%d\n", time() * 1000'
  fi
}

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
  start=$SECONDS
  start_ms=$(now_ms)
  "$exe" &
  pid=$!
  # Watchdog: poll so a fast exit is not delayed by a long sleep.
  while kill -0 "$pid" 2>/dev/null && (( SECONDS - start < timeout_s )); do
    sleep 0.2
  done
  if kill -0 "$pid" 2>/dev/null; then
    kill -9 "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    status="timeout after ${timeout_s}s"
  else
    wait "$pid"
    code=$?
    elapsed_ms=$(( $(now_ms) - start_ms ))
    if (( code != 0 )); then
      status="exit $code"
    elif (( elapsed_ms < min_ms )); then
      status="exited after ${elapsed_ms}ms, before the ${min_ms}ms ALUMINIUM_SMOKE_MS timer could fire"
    else
      status=ok
    fi
  fi
  echo "$name: $status ($(( $(now_ms) - start_ms ))ms)"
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
