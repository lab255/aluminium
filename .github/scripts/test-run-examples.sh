#!/usr/bin/env bash
# Self-test for run-examples.sh: run it against stub "examples" and check
# that it passes and fails when it should. Unix only (the stubs are shell
# scripts). CI runs it in the Linux check job.
#
#   .github/scripts/test-run-examples.sh
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/run-examples.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/run-examples-test.XXXXXX") && [[ -d $work ]] || {
  echo "cannot create a temporary directory" >&2
  exit 1
}
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/examples/alpha-rs" "$work/examples/beta-rs" "$work/bin" || exit 1

# stub <body>: make both example binaries run <body>.
stub() {
  for name in alpha-rs beta-rs; do
    printf '#!/usr/bin/env bash\n%s\n' "$1" > "$work/bin/$name"
    chmod +x "$work/bin/$name"
  done
}

# acks <sleep seconds> <ms> [exit code]: a stub body that lives about
# <sleep seconds>, then acknowledges the smoke timer after <ms> as the core
# does (one line on stderr) and exits. The two numbers are independent on
# purpose: the runner must judge by the acknowledgment, never by its own
# clock.
acks() {
  printf 'sleep %s; echo ALUMINIUM_SMOKE_ELAPSED_MS=%s >&2; exit %s' "$1" "$2" "${3:-0}"
}

failed=0

# check <want: pass|fail> <description> <grep pattern or ""> <output> <exit code>
check() {
  local want=$1 what=$2 pattern=$3 out=$4 code=$5
  local got=pass
  (( code != 0 )) && got=fail
  if [[ $got != "$want" ]] || { [[ -n $pattern ]] && ! grep -q -- "$pattern" <<<"$out"; }; then
    echo "FAIL: $what (wanted $want${pattern:+ with \"$pattern\"}, got $got)"
    sed 's/^/    /' <<<"$out"
    failed=1
  else
    echo "ok: $what"
  fi
}

# expect <want> <description> <pattern> <command...>
expect() {
  local want=$1 what=$2 pattern=$3
  shift 3
  local out code
  out=$(cd "$work" && "$@" 2>&1)
  code=$?
  check "$want" "$what" "$pattern" "$out" "$code"
}

# expect_stalled <want> <description> <pattern> <command...>: like expect,
# but the runner process is stopped (SIGSTOP) from 0.3 s to 1.8 s, as a
# loaded machine might deschedule it. Stubs used with it exit inside that
# window, so the runner wakes up after the exit, past the 1,500 ms mark: a
# runner that timed the run itself would see about 1.8 s.
expect_stalled() {
  local want=$1 what=$2 pattern=$3
  shift 3
  (cd "$work" && exec "$@") >"$work/stalled.out" 2>&1 &
  local runner=$!
  sleep 0.3
  kill -STOP "$runner"
  sleep 1.5
  kill -CONT "$runner"
  wait "$runner"
  local code=$?
  check "$want" "$what" "$pattern" "$(<"$work/stalled.out")" "$code"
}

export ALUMINIUM_SMOKE_MS=400

# Astra's first reproduction: a backend that returns Ok(()) at once, before
# its event loop could run the smoke timer, used to pass.
stub 'exit 0'
expect fail "native: an exit without acknowledging the timer fails" \
  "without acknowledging the 400ms ALUMINIUM_SMOKE_MS timer" "$script" native bin
expect pass "headless: an immediate exit is fine (there is no timer)" \
  "" "$script" headless bin
stub 'sleep 0.5; exit 0'
expect fail "native: staying up without acknowledging the timer still fails" \
  "no ALUMINIUM_SMOKE_ELAPSED_MS line" "$script" native bin

stub "$(acks 0.1 600)"
expect pass "native: acknowledging the timer after it is due passes" \
  "native smoke: all examples passed" "$script" native bin

# Astra's later reproductions: the runner's own clock, under scheduling
# stalls, made a 1,450 ms run pass and a 1,600 ms run fail. The verdict now
# comes from the example's acknowledgment alone.
stub "$(acks 1.6 1450)"
expect fail "native: a 1,450 ms acknowledgment fails, however long the run looked" \
  "acknowledged the timer after 1450ms, before the 1500ms" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
stub "$(acks 0.2 1600)"
expect pass "native: a 1,600 ms acknowledgment passes, however short the run looked" \
  "native smoke: all examples passed" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
# Timer slack: a Windows timer can fire a tick early (CI: 1,496 ms for
# 1,500), so up to 32 ms short passes and anything more fails.
stub "$(acks 0.2 1496)"
expect pass "native: a 1,496 ms acknowledgment passes (timer slack)" \
  "native smoke: all examples passed" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
stub "$(acks 0.2 1468)"
expect pass "native: a 1,468 ms acknowledgment passes (32 ms of slack)" \
  "native smoke: all examples passed" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
stub "$(acks 0.2 1467)"
expect fail "native: a 1,467 ms acknowledgment fails (beyond the slack)" \
  "acknowledged the timer after 1467ms, before the 1500ms" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
stub "$(acks 1.45 1450)"
expect_stalled fail "native: a 1,450 ms run fails while the runner stalls" \
  "acknowledged the timer after 1450ms, before the 1500ms" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
stub "$(acks 0.8 1600)"
expect_stalled pass "native: a 1,600 ms run passes while the runner stalls" \
  "native smoke: all examples passed" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin

stub "$(acks 0.1 600 3)"
expect fail "native: a non-zero exit fails, even after acknowledging" "exit 3" \
  "$script" native bin

stub 'exec sleep 30' # exec: the process the runner kills is the sleep itself
expect fail "native: a hung event loop is killed" "timeout after 1s" \
  env SMOKE_TIMEOUT=1 "$script" native bin

stub 'exit 0'
rm "$work/bin/beta-rs"
expect fail "headless: a missing binary fails" "beta-rs: missing binary" \
  "$script" headless bin

exit $failed
