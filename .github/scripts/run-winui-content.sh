#!/usr/bin/env bash
# Run the cases of the WinUI preview (crates/aluminium-winui), one program
# after the other, and fail if one of them fails.
#
#   run-winui-content.sh <folder>   the folder has content_probe.exe and
#                                   kinds_probe.exe beside WinUI's files
#
# The cases of content_probe are read from its source, so a new one is run
# with no change here. Of kinds_probe the nine that check something are run;
# its others only measure. The programs move the pointer and type.
#
# A case passes when its program ends with 0, says that it came to its end,
# and has no line that says WRONG: kinds_probe ends with 0 even then. The
# output of a case is shown only when it fails. Each is killed after
# $CASE_TIMEOUT seconds (default 120; the longest takes about 35).
set -uo pipefail

dir=${1:?usage: run-winui-content.sh <folder>}
source=${CONTENT_SOURCE:-crates/aluminium-winui/examples/content_probe.rs}
timeout_s=${CASE_TIMEOUT:-120}

arms=$(sed -n '/match case\.as_str() {/,/^ *_ => /p' "$source" | grep -E '=>' | grep -vE '^ *_ =>')
cases=$(sed -nE 's/^ *"([a-z0-9-]+)" =>.*/\1/p' <<<"$arms")
if [[ -z $cases || $(wc -l <<<"$cases") -ne $(wc -l <<<"$arms") ]]; then
  echo "::error::cannot read the cases of $source"
  exit 2
fi

log=$(mktemp "${TMPDIR:-/tmp}/winui-content.XXXXXX") || exit 2
trap 'rm -f "$log"' EXIT

ran=0 failures=()
run() { # program case last-line
  local name="$1 $2" code=0 start=$SECONDS why=
  timeout -k 5 "$timeout_s" "$dir/$1.exe" "$2" >"$log" 2>&1 </dev/null || code=$?
  ran=$((ran + 1))
  if (( code == 124 || code == 137 )); then why="killed after $timeout_s s"
  elif (( code != 0 )); then why="exit $code"
  elif grep -qE '^RESULT .*: WRONG' "$log"; then why="a check is WRONG"
  elif ! tr -d '\r' <"$log" | grep -qxF "$3"; then why="did not come to its end"
  fi
  if [[ -z $why ]]; then
    echo "$name: ok ($((SECONDS - start)) s)"
    return
  fi
  failures+=("$name ($why)")
  echo "::group::$name: $why"
  cat "$log"
  echo "::endgroup::"
}

for case in $cases; do run content_probe "$case" "RESULT total: 0 wrong"; done
for case in first second third text number log log-long log-change log-places; do run kinds_probe "$case" "RESULT case: $case finished"; done

if (( ${#failures[@]} )); then
  for failure in "${failures[@]}"; do echo "::error::$failure"; done
  echo "${#failures[@]} of $ran cases failed"
  exit 1
fi
echo "all $ran cases pass"
