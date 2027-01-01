#!/usr/bin/env bash
# macOS: `cargo test <arguments>` with the AppKit tests, which mostly wait, beside
# the other test programs. What judges time or uses the screen outside them
# (tests-in-turn.txt) runs after both, in turn. Every test runs once.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
export TESTS_IN_TURN=$here/../tests-in-turn.txt
TURN_SEEN=$(mktemp "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/turn-seen.XXXXXX")
export TURN_SEEN
trap 'rm -f "$TURN_SEEN" "$TURN_SEEN.listed"' EXIT
host=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${host}_RUNNER=$here/appkit-beside-runner.sh"

# The same packages and targets each time, so that nothing is built again.
cargo test "$@" --no-run
args=$(printf ' %q' "$@")
"$here/side-by-side.sh" \
  "the AppKit tests" "TEST_GROUP=appkit cargo test$args --lib --bins --tests" \
  "the other programs" "TEST_GROUP=others cargo test$args"
TEST_GROUP=turn cargo test "$@" --lib --bins --tests

# A name that no test has would leave it in neither group.
grep -vE '^(#|$)' "$TESTS_IN_TURN" | awk '{print $1, $2, $3}' | sort >"$TURN_SEEN.listed"
sort -o "$TURN_SEEN" "$TURN_SEEN"
if ! diff "$TURN_SEEN" "$TURN_SEEN.listed"; then
  echo "::error::tests-in-turn.txt names tests that do not exist (>), or one twice"
  exit 1
fi
