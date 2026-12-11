#!/usr/bin/env bash
# Document one crate and fail on any rustdoc warning or error except one
# known warning, matched exactly. Used for crates whose owners have a fix
# pending (see "CI exceptions" in docs/TESTING.md).
#
#   .github/scripts/rustdoc-known.sh <crate> <known warning> [cargo doc args...]
#
# <known warning> is the diagnostic's first line, for example
# 'warning: unresolved link to `Foo`'. A generic message can be pinned to
# its place by appending " at <path>:<line>:<column>", as rustdoc prints
# it on the following "-->" line; then the same warning anywhere else
# fails. When the known warning disappears, prints a notice to drop the
# exception.
set -uo pipefail

if (( $# < 2 )); then
  echo "usage: $0 <crate> <known warning> [cargo doc args...]" >&2
  exit 2
fi
crate=$1
known=$2
shift 2

# Plain text, so the warning lines can be matched exactly.
out=$(CARGO_TERM_COLOR=never cargo doc -p "$crate" --no-deps --locked "$@" 2>&1)
code=$?
echo "$out"
(( code == 0 )) || exit "$code"

# Each diagnostic as its first line, plus " at <location>" when the next
# line gives one, with `/` separators on every OS (rustc prints `\` on
# Windows). Cargo's own summary line is not a diagnostic.
diagnostics=$(awk '
  function flush() { if (head != "") print head (loc != "" ? " at " loc : ""); head = ""; loc = "" }
  /^(warning|error)/ { flush(); head = $0; next }
  head != "" && /^ *--> / { if (loc == "") { loc = $0; sub(/^ *--> /, "", loc); gsub(/\\/, "/", loc) } next }
  END { flush() }
' <<<"$out")
summary="^warning: \`$crate\` \\(lib doc\\) generated [0-9]+ warnings?( \\(.*\\))?\$"

if [[ $known == *" at "* ]]; then
  matches() { grep -xF -- "$known"; }
  others() { grep -vxF -- "$known"; }
else
  # Compare the first line only.
  matches() { sed 's/ at [^ ]*$//' | grep -xF -- "$known"; }
  others() { sed 's/ at [^ ]*$//' | grep -vxF -- "$known"; }
fi

unexpected=$(others <<<"$diagnostics" | grep -vE -- "$summary" || true)
if [[ -n "$unexpected" ]]; then
  echo "::error::rustdoc warnings in $crate beyond the known one ($known):"
  echo "$unexpected"
  exit 1
fi
if ! matches <<<"$diagnostics" >/dev/null; then
  echo "::notice::the known rustdoc warning in $crate is fixed: drop its exception (docs/TESTING.md)"
fi
