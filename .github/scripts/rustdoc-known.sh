#!/usr/bin/env bash
# Document one crate and fail on any rustdoc warning or error except one
# known warning, matched exactly. Used for crates whose owners have a fix
# pending (see "CI exceptions" in docs/TESTING.md).
#
#   .github/scripts/rustdoc-known.sh <crate> <known warning line> [cargo doc args...]
#
# When the known warning disappears, prints a notice to drop the exception.
set -uo pipefail

if (( $# < 2 )); then
  echo "usage: $0 <crate> <known warning line> [cargo doc args...]" >&2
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

summary="^warning: \`$crate\` \\(lib doc\\) generated [0-9]+ warnings?( \\(.*\\))?\$"
unexpected=$(grep -E '^(warning|error)' <<<"$out" \
  | grep -vxF -- "$known" \
  | grep -vE -- "$summary" || true)
if [[ -n "$unexpected" ]]; then
  echo "::error::rustdoc warnings in $crate beyond the known one ($known):"
  echo "$unexpected"
  exit 1
fi
if ! grep -qxF -- "$known" <<<"$out"; then
  echo "::notice::the known rustdoc warning in $crate is fixed: drop its exception (docs/TESTING.md)"
fi
