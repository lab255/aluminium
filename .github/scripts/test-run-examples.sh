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

# stub <body>: make both example binaries run <body>. Each stub is run once
# straight away in a no-op mode, because the first exec of a new executable
# can be slow (macOS checks it, often 100-300 ms), which would blur the timed
# checks below.
stub() {
  for name in alpha-rs beta-rs; do
    printf '#!/usr/bin/env bash\n[[ -n ${STUB_WARM_UP:-} ]] && exit 0\n%s\n' "$1" > "$work/bin/$name"
    chmod +x "$work/bin/$name"
    STUB_WARM_UP=1 "$work/bin/$name"
  done
}

# exit_at <seconds>: a stub body that exits <seconds> after it starts, to
# within a few ms. A plain `sleep` can overshoot by 100 ms or more on a busy
# macOS machine (timer coalescing), and so can a short sleep before a spin,
# so it spins the whole time.
exit_at() {
  printf 'exec perl -MTime::HiRes=time -e %s %s' \
    "'\$end = time + shift; 1 while time < \$end'" "$1"
}

failed=0
# expect <want: pass|fail> <description> <grep pattern or ""> <command...>
expect() {
  local want=$1 what=$2 pattern=$3
  shift 3
  local out code
  out=$(cd "$work" && "$@" 2>&1)
  code=$?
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

export ALUMINIUM_SMOKE_MS=400

# Astra's reproduction: a backend that returns Ok(()) at once, before its
# event loop could run the smoke timer, used to pass.
stub 'exit 0'
expect fail "native: an immediate successful exit is premature" \
  "before the 400ms ALUMINIUM_SMOKE_MS timer" "$script" native bin
expect pass "headless: an immediate exit is fine (there is no timer)" \
  "" "$script" headless bin

stub 'sleep 0.6; exit 0'
expect pass "native: staying up past the smoke timer passes" \
  "native smoke: all examples passed" "$script" native bin

# Astra's second reproduction: an exit at 1.45 s passed a 1.5 s minimum,
# because the exit was noticed by polling. The runtime is now measured.
stub "$(exit_at 1.45)"
expect fail "native: an exit at 1.45 s is before a 1500 ms timer" \
  "before the 1500ms ALUMINIUM_SMOKE_MS timer" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin
stub 'exec sleep 1.6' # oversleeping only makes this pass more easily
expect pass "native: an exit at 1.6 s is after a 1500 ms timer" \
  "native smoke: all examples passed" \
  env ALUMINIUM_SMOKE_MS=1500 "$script" native bin

stub 'sleep 0.6; exit 3'
expect fail "native: a non-zero exit fails" "exit 3" "$script" native bin

stub 'exec sleep 30' # exec: the process the runner kills is the sleep itself
expect fail "native: a hung event loop is killed" "timeout after 1s" \
  env SMOKE_TIMEOUT=1 "$script" native bin

stub 'exit 0'
rm "$work/bin/beta-rs"
expect fail "headless: a missing binary fails" "beta-rs: missing binary" \
  "$script" headless bin

exit $failed
