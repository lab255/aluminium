#!/usr/bin/env bash
# Self-test for rustdoc-known.sh: runs it against a fake `cargo` that
# prints canned rustdoc output, and checks each verdict.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
script="$here/rustdoc-known.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/rustdoc-known-test.XXXXXX") && [[ -d $work ]] || {
  echo "cannot create a temporary directory" >&2
  exit 1
}
trap 'rm -rf "$work"' EXIT

mkdir "$work/bin"
cat >"$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
cat "$FAKE_RUSTDOC_OUT"
exit "${FAKE_RUSTDOC_EXIT:-0}"
EOF
chmod +x "$work/bin/cargo"

KNOWN='warning: unresolved link to `Foo::run`'
AT='crates/foo/src/lib.rs:11:20'

# One diagnostic: <first line> <location as printed, after "-->">.
diag() {
  printf '%s\n  --> %s\n   |\n11 | //! see [`Foo::run`]\n   |\n\n' "$1" "$2"
}
summary() { echo "warning: \`foo\` (lib doc) generated $1"; }

failures=0
# check <name> <expected exit> <expected text or ""> [known]
# The fake cargo prints $work/out. Not run in a pipeline: it must count
# failures in this shell.
check() {
  local name=$1 want=$2 text=$3 known=${4:-"$KNOWN at $AT"} code
  FAKE_RUSTDOC_OUT="$work/out" PATH="$work/bin:$PATH" \
    "$script" foo "$known" >"$work/log" 2>&1
  code=$?
  if (( code != want )) || { [[ -n $text ]] && ! grep -qF -- "$text" "$work/log"; }; then
    echo "FAIL: $name (exit $code, want $want${text:+, with \"$text\"})"
    sed 's/^/    | /' "$work/log"
    failures=$((failures + 1))
  else
    echo "ok: $name"
  fi
}

{ diag "$KNOWN" "$AT"; summary "1 warning"; } >"$work/out"
check "the known warning at its place passes" 0 ""

# rustc prints `\` separators on Windows.
{ diag "$KNOWN" 'crates\foo\src\lib.rs:11:20'; summary "1 warning"; } >"$work/out"
check "a Windows path to the known place passes" 0 ""

echo "    Finished \`dev\` profile" >"$work/out"
check "no warnings passes with a notice to drop the exception" 0 "::notice::"

{ diag "$KNOWN" 'crates/foo/src/lib.rs:30:4'; summary "1 warning"; } >"$work/out"
check "the known warning elsewhere fails" 1 "beyond the known one"

{ diag "$KNOWN" "$AT"; diag 'warning: unclosed HTML tag `T`' "$AT"; summary "2 warnings"; } >"$work/out"
check "another warning fails" 1 "unclosed HTML tag"

# The same doc comment reported twice, as from a macro expanded twice.
{ diag "$KNOWN" "$AT"; diag "$KNOWN" "$AT"; summary "2 warnings"; } >"$work/out"
check "the known warning reported twice fails" 1 "reported 2 times"

# Cargo prints an identical second copy only as a count in its summary.
{ diag "$KNOWN" "$AT"; summary "2 warnings (1 duplicate)"; } >"$work/out"
check "the known warning deduplicated by cargo fails" 1 "reported 2 times"

{ diag "$KNOWN" "$AT"; summary "1 warning"; } >"$work/out"
check "an exception without a location is refused" 2 "must end with" "$KNOWN"

echo "error: could not document \`foo\`" >"$work/out"
FAKE_RUSTDOC_EXIT=101 check "a failing cargo doc fails with its exit code" 101 ""

if (( failures )); then
  echo "$failures check(s) failed"
  exit 1
fi
echo "all checks passed"
