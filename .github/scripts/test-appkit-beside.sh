#!/usr/bin/env bash
# Self-test for appkit-beside-runner.sh: each test runs in exactly one group,
# and arguments, folder and exit code are the program's.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/appkit-beside.XXXXXX") && [[ -d $work ]] || exit 1
trap 'rm -rf "$work"' EXIT
failures=0
fail() { echo "FAIL: $*" >&2; failures=$((failures + 1)); }
cat >"$work/list" <<'L'
# a comment
aluminium-macos native slow a reason
aluminium-macos aluminium_macos * a reason
core core slow a reason
core threads * a reason
L
# A program with the tests "fast" and "slow" that says what it is asked for.
for name in native aluminium_macos core threads layout; do
  cat >"$work/$name-0123456789abcdef" <<'P'
#!/bin/sh
[ "$1" = --list ] && { printf 'fast: test\nslow: test\n'; exit 0; }
echo "RAN $*"
exit ${CODE:-0}
P
  chmod +x "$work/$name-0123456789abcdef"
done
runs() { # group, package, program, expected
  local got
  got=$(TEST_GROUP=$1 CARGO_PKG_NAME=$2 TESTS_IN_TURN=$work/list TURN_SEEN=$work/seen \
    "$here/appkit-beside-runner.sh" "$work/$3-0123456789abcdef" ${ARGS:-} | grep RAN)
  [[ $got == "$4" ]] || fail "$1: $2 $3: '$got', not '$4'"
}
runs appkit aluminium-macos native 'RAN --exact --skip slow'
runs others aluminium-macos native ''
runs turn aluminium-macos native 'RAN --exact slow'
runs appkit aluminium-macos aluminium_macos ''
runs others aluminium-macos aluminium_macos ''
runs turn aluminium-macos aluminium_macos 'RAN '
runs appkit core core ''
runs others core core 'RAN --exact --skip slow'
runs turn core core 'RAN --exact slow --test-threads 1'
runs others core threads ''
runs turn core threads 'RAN '
ARGS=--nocapture runs others core layout 'RAN --nocapture'
runs turn core layout ''
# Another package's program of the same name is another.
runs others gtk native 'RAN '
runs turn gtk native ''
want=$'aluminium-macos aluminium_macos *\naluminium-macos native slow\ncore core slow\ncore threads *'
[[ $(sort "$work/seen") == "$want" ]] || fail "it found: $(cat "$work/seen")"
CODE=7 TEST_GROUP=others CARGO_PKG_NAME=core TESTS_IN_TURN=$work/list \
  "$here/appkit-beside-runner.sh" "$work/layout-0123456789abcdef" >/dev/null
[[ $? == 7 ]] || fail "the exit code is not the program's"

# The whole: a cargo that says for which group it is called, and can fail there.
mkdir -p "$work/bin" "$work/.github/scripts"
cp "$here"/{appkit-beside,appkit-beside-runner,side-by-side}.sh "$work/.github/scripts"
cp "$work/list" "$work/.github/tests-in-turn.txt"
cat >"$work/bin/cargo" <<'P'
#!/bin/bash
echo "${TEST_GROUP:-build}: $*" >>"$CALLS"
echo "said by ${TEST_GROUP:-build}"
[[ ${TEST_GROUP:-} == turn ]] && printf '%s\n' "$FOUND" >>"$TURN_SEEN"
[[ ${TEST_GROUP:-build} != "${FAILS:-}" ]]
P
chmod +x "$work/bin/cargo"
export CALLS=$work/calls
whole() { # expected code, FAILS, FOUND
  local code
  : >"$CALLS"
  FAILS=$2 FOUND=$3 PATH=$work/bin:$PATH "$work/.github/scripts/appkit-beside.sh" --config 'a b' --workspace >"$work/out" 2>&1
  code=$?
  [[ $code == "$1" ]] || { fail "with '$2' failing it ends with $code, not $1"; cat "$work/out" >&2; }
}
whole 0 '' "$want"
[[ $(sort "$CALLS") == "appkit: test --config a b --workspace --lib --bins --tests
build: test --config a b --workspace --no-run
others: test --config a b --workspace
turn: test --config a b --workspace --lib --bins --tests" ]] || fail "it calls: $(cat "$CALLS")"
whole 1 appkit "$want"
grep -A1 '^===== the AppKit tests: FAILED' "$work/out" | grep -q 'said by appkit' || fail "the AppKit log is not under its name"
grep -A1 '^===== the other programs: passed' "$work/out" | grep -q 'said by others' || fail "the others' log is not under its name"
grep -q turn "$CALLS" && fail "it goes on after a failure"
whole 1 others "$want"
whole 1 turn "$want"
whole 1 build "$want"
grep -q appkit "$CALLS" && fail "it goes on after a failed build"
whole 1 '' "${want%$'\n'*}"
grep -q 'core threads' "$work/out" || fail "it does not name the test that does not exist"

((failures)) && exit 1
echo "appkit-beside: all cases pass"
