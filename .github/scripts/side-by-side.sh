#!/usr/bin/env bash
# Runs two lists of commands beside each other:
#
#   side-by-side.sh <name> <commands> <name> <commands>
#
# Each is a bash script that stops at its first failure (-eo pipefail), with a
# temporary folder of its own. What it says is kept apart and printed whole,
# the first one's first, with how long it took. Exits 1 when either failed;
# the other still runs to its end. When this is stopped, as by a job's time
# limit, it ends both and prints what they said so far.
set -uo pipefail
# An empty list is a mistake, as a misspelt variable, and not a pass.
[[ $# == 4 && $2 == *[![:space:]]* && $4 == *[![:space:]]* ]] || { echo "usage: $0 <name> <commands> <name> <commands>" >&2; exit 2; }

base=${RUNNER_TEMP:-${TMPDIR:-/tmp}}
if command -v cygpath >/dev/null; then base=$(cygpath -u "$base"); fi
work=$(mktemp -d "$base/side-by-side.XXXXXX") && [[ -d $work ]] || {
  echo "cannot create a temporary directory" >&2
  exit 1
}
names=("$1" "$3") commands=("$2" "$4") pids=() printed=()

for i in 0 1; do
  mkdir "$work/tmp$i"
  tmp=$work/tmp$i
  if command -v cygpath >/dev/null; then tmp=$(cygpath -w "$tmp"); fi
  (
    export TMPDIR=$tmp TMP=$tmp TEMP=$tmp
    start=$SECONDS
    set -m # a process group of its own, so that what it started ends with it
    bash -eo pipefail -c "${commands[$i]}" &
    child=$!
    trap 'kill -- -$child 2>/dev/null; exit 143' TERM
    wait $child
    code=$?
    echo "(exit $code after $((SECONDS - start)) s)"
    exit $code
  ) >"$work/log$i" 2>&1 </dev/null &
  pids+=($!)
done

show() { # index, what it came to
  [[ -n ${printed[$1]:-} ]] && return
  printed[$1]=1
  echo "===== ${names[$1]}: $2"
  cat "$work/log$1"
}
stopped() {
  kill "${pids[@]}" 2>/dev/null
  show 0 "stopped"
  show 1 "stopped"
  exit 143
}
trap 'rm -rf "$work"' EXIT
trap stopped TERM INT

failed=()
for i in 0 1; do
  if wait "${pids[$i]}"; then
    show "$i" "passed"
  else
    failed+=("${names[$i]}")
    show "$i" "FAILED"
  fi
done
if ((${#failed[@]})); then
  echo "::error::failed: ${failed[*]}"
  exit 1
fi
