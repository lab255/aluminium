#!/usr/bin/env bash
# Self-test for side-by-side.sh: both run at once, apart, and a failure of
# either is the step's.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/side-by-side-test.XXXXXX") && [[ -d $work ]] || exit 1
trap 'rm -rf "$work"' EXIT
export WORK=$work
failures=0
fail() { echo "FAIL: $*" >&2; failures=$((failures + 1)); }
case_() { # name, expected exit, commands, commands
  "$here/side-by-side.sh" one "$3" two "$4" >"$work/out" 2>&1
  local code=$?
  [[ $code == "$2" ]] || { fail "$1: exit $code, expected $2"; cat "$work/out" >&2; }
}
says() { grep -qxE -- "$1" "$work/out" || { fail "no line: $1"; cat "$work/out" >&2; }; }

case_ "both pass" 0 'echo a; echo b >&2' 'echo c'
[[ $(grep -vE '^\(exit 0 after [0-9]+ s\)$' "$work/out" | xargs) == "===== one: passed a b ===== two: passed c" ]] \
  || { fail "the output is not apart"; cat "$work/out" >&2; }
# Each waits for the other's file, so they do run at once.
meet='touch $WORK/$me; for i in $(seq 100); do [[ -e $WORK/$other ]] && exit; sleep 0.1; done; exit 1'
case_ "at once" 0 "me=x other=y; $meet" "me=y other=x; $meet"
case_ "the first fails" 1 'echo a; false; echo not this' 'sleep 0.3; echo c'
says '===== one: FAILED'; says '===== two: passed'; says c; says '::error::failed: one'
grep -q 'not this' "$work/out" && fail "went on after a failure"
case_ "the second fails" 1 'echo a' 'false | true; echo not this'
says '===== one: passed'; says '===== two: FAILED'; says '::error::failed: two'
case_ "both fail" 1 'exit 3' 'exit 4'
says '\(exit 3 after [0-9]+ s\)'; says '\(exit 4 after [0-9]+ s\)'; says '::error::failed: one two'
case_ "folders of their own" 0 'echo "$TMPDIR" >"$WORK/t1"; touch "$TMPDIR/f"' 'echo "$TMPDIR" >"$WORK/t2"; touch "$TMPDIR/g"'
cmp -s "$work/t1" "$work/t2" && fail "one folder for both"
[[ -e $(cat "$work/t1") ]] && fail "a folder is left behind"
# Stopped from outside, it ends both and says what it has.
"$here/side-by-side.sh" one 'echo a; sleep 60 & echo $! >"$WORK/p1"; wait' \
  two 'echo c; sleep 60 & echo $! >"$WORK/p2"; wait' >"$work/out" 2>&1 &
pid=$!
sleep 1
kill -TERM $pid
start=$SECONDS
wait $pid
[[ $? == 143 ]] || fail "stopped, but exit is not 143"
((SECONDS - start < 20)) || fail "did not stop"
for p in p1 p2; do
  kill -0 "$(cat "$work/$p")" 2>/dev/null && { fail "what it started still runs"; kill "$(cat "$work/$p")"; }
done
says '===== one: stopped'; says a; says '===== two: stopped'; says c
"$here/side-by-side.sh" one true >/dev/null 2>&1
[[ $? == 2 ]] || fail "one list is taken for two"
case_ "the first is empty" 2 '' true
case_ "the second is empty" 2 true ' '

((failures)) && exit 1
echo "side-by-side self-test: ok"
