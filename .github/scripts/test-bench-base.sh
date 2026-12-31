#!/usr/bin/env bash
# Self-test for bench-base.sh: runs it in a scratch repository against a
# fake `cargo` that records where and how it was called, and checks that
# the base is built in its own target directory (never head's), that the
# Criterion baseline still goes to the shared CRITERION_HOME, and that a
# missing base or a base without benchmarks is skipped.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
script="$here/bench-base.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/bench-base-test.XXXXXX") && [[ -d $work ]] || {
  echo "cannot create a temporary directory" >&2
  exit 1
}
trap 'rm -rf "$work"' EXIT

mkdir "$work/bin"
cat >"$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
{
  echo "cwd=$(pwd)"
  echo "target=${CARGO_TARGET_DIR:-}"
  echo "criterion=${CRITERION_HOME:-}"
  echo "args=$*"
} >"$FAKE_CARGO_LOG"
EOF
chmod +x "$work/bin/cargo"

# A head checkout whose first commit has no benchmarks and whose second
# (the base under test) has them.
repo="$work/head"
mkdir -p "$repo"
git -C "$repo" init -q
git -C "$repo" config user.email test@example.invalid
git -C "$repo" config user.name test
echo one >"$repo/README"
git -C "$repo" add README
git -C "$repo" commit -qm "no benchmarks"
no_bench=$(git -C "$repo" rev-parse HEAD)
mkdir -p "$repo/crates/aluminium-testkit/benches"
echo "// bench" >"$repo/crates/aluminium-testkit/benches/list.rs"
git -C "$repo" add crates
git -C "$repo" commit -qm "benchmarks"
with_bench=$(git -C "$repo" rev-parse HEAD)
repo=$(cd "$repo" && pwd)

failures=0
fail() {
  echo "FAIL: $1" >&2
  sed 's/^/  /' "$work/log" "$work/cargo.log" 2>/dev/null >&2
  failures=$((failures + 1))
}

# run <base sha> <base dir name> [CRITERION_HOME]: the exit status.
run() {
  rm -f "$work/cargo.log"
  (cd "$repo" && FAKE_CARGO_LOG="$work/cargo.log" PATH="$work/bin:$PATH" \
    BENCH="cargo bench -p aluminium-testkit --bench list --" \
    CRITERION_HOME="${3-$repo/target/criterion}" \
    "$script" "$1" "$work/$2") >"$work/log" 2>&1
}

run "$with_bench" base
code=$?
base=$(cd "$work/base" 2>/dev/null && pwd)
if ((code != 0)); then
  fail "a base with benchmarks exited $code"
elif [[ ! -f $work/cargo.log ]]; then
  fail "a base with benchmarks was not benchmarked"
else
  grep -qxF "cwd=$base" "$work/cargo.log" || fail "the base was not benchmarked in its worktree"
  grep -qxF "target=$base/target" "$work/cargo.log" ||
    fail "the base was not built in its own target directory"
  if grep -q "^target=$repo/target" "$work/cargo.log"; then
    fail "the base was built in head's target directory"
  fi
  grep -qxF "criterion=$repo/target/criterion" "$work/cargo.log" ||
    fail "the base baseline did not go to the shared CRITERION_HOME"
  grep -q -- "--save-baseline base$" "$work/cargo.log" || fail "the baseline was not saved as 'base'"
fi

# Again, as a repeated attempt does: measured in the same worktree.
if ! run "$with_bench" base; then
  fail "a base that is there already was not measured again"
elif ! grep -qxF "target=$base/target" "$work/cargo.log" 2>/dev/null; then
  fail "the base measured again was not run in its own target directory"
fi
# Another commit in its place is not the base.
if run "$no_bench" base || [[ -f $work/cargo.log ]]; then
  fail "a worktree of another commit was taken for the base"
fi

run "$no_bench" base-old
if (($? != 0)) || [[ -f $work/cargo.log ]] || ! grep -q "no benchmarks yet" "$work/log"; then
  fail "a base without benchmarks was not skipped"
fi

for sha in "" 0000000000000000000000000000000000000000 deadbeefdeadbeefdeadbeefdeadbeefdeadbeef; do
  run "$sha" "base-none"
  if (($? != 0)) || [[ -f $work/cargo.log ]] || ! grep -q "no base commit" "$work/log"; then
    fail "base '$sha' was not skipped"
  fi
done

run "$with_bench" base-relative target/criterion
if (($? == 0)) || [[ -f $work/cargo.log ]]; then
  fail "a relative CRITERION_HOME (not shared with head) was accepted"
fi

if ((failures)); then
  echo "bench-base self-test: $failures failure(s)" >&2
  exit 1
fi
echo "bench-base self-test: ok"
