#!/usr/bin/env bash
# Document one crate and fail on any rustdoc warning or error except one
# known warning at one known place. Used for crates whose owners have a
# fix pending (see "CI exceptions" in docs/TESTING.md).
#
#   .github/scripts/rustdoc-known.sh <crate> '<warning> at <path>:<line>:<col>' [cargo doc args...]
#
# <warning> is the diagnostic's first line, for example
# 'warning: unresolved link to `Foo`', and <path>:<line>:<col> is where
# rustdoc puts it, as printed on the following "-->" line (with `/`
# separators on every OS). The location is required: the same warning
# anywhere else fails, and so does the known one if it is reported more
# than once. When the known warning disappears, prints a notice to drop
# the exception.
set -uo pipefail

if (( $# < 2 )); then
  echo "usage: $0 <crate> <known warning> [cargo doc args...]" >&2
  exit 2
fi
crate=$1
known=$2
shift 2
if [[ ! $known =~ \ at\ [^\ ]+:[0-9]+:[0-9]+$ ]]; then
  echo "$0: the known warning must end with \" at <path>:<line>:<column>\": $known" >&2
  exit 2
fi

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

unexpected=$(grep -vxF -- "$known" <<<"$diagnostics" | grep -vE -- "$summary" || true)
if [[ -n "$unexpected" ]]; then
  echo "::error::rustdoc warnings in $crate beyond the known one ($known):"
  echo "$unexpected"
  exit 1
fi
# Cargo prints a diagnostic identical to an earlier one only as a count
# in its summary ("generated 2 warnings (1 duplicate)"). Every printed
# diagnostic is the known one by now, so a duplicate is a repeat of it.
count=$(grep -cxF -- "$known" <<<"$diagnostics" || true)
duplicates=$(grep -E -- "$summary" <<<"$diagnostics" | sed -nE 's/.*\(([0-9]+) duplicates?\)$/\1/p' | head -n 1)
count=$(( count + ${duplicates:-0} ))
if (( count > 1 )); then
  echo "::error::the known rustdoc warning in $crate is reported $count times; the exception covers one: $known"
  exit 1
fi
if (( count == 0 )); then
  echo "::notice::the known rustdoc warning in $crate is fixed: drop its exception (docs/TESTING.md)"
fi
