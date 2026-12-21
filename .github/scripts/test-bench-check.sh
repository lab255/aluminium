#!/usr/bin/env bash
# Self-test for bench-check.sh: runs it against a fake benchmark command
# that writes Criterion's comparison files as a scenario says, and checks
# its exit status: 0 with every baseline benchmark compared and none
# slower, 1 for a regression on every attempt, 2 when a benchmark of the
# baseline gives no fresh result (renamed, removed, none run at all, or
# only a stale comparison left from before) or the command fails. A
# benchmark only head has is measured and not compared.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
script="$here/bench-check.sh"
work=$(mktemp -d "${TMPDIR:-/tmp}/bench-check-test.XXXXXX") && [[ -d $work ]] || {
  echo "cannot create a temporary directory" >&2
  exit 1
}
trap 'rm -rf "$work"' EXIT

# The fake benchmark command: for attempt n it reads the line n of
# $SCENARIO (the last line for later attempts), a list of
# <bench>[@<id>]=<lower bound> to compare, `crash` to fail, or `none`. A
# bench with a saved baseline gets change/estimates.json; every bench gets
# new/, with its identity in benchmark.json: <id> (group/function), as
# Criterion keeps a renamed function in the old one's directory, or else
# the directory's.
cat >"$work/bench" <<'FAKE'
#!/usr/bin/env bash
count=$(($(cat "$COUNTER" 2>/dev/null || echo 0) + 1))
echo "$count" >"$COUNTER"
line=$(sed -n "${count}p" "$SCENARIO")
[[ -n $line ]] || line=$(tail -n 1 "$SCENARIO")
[[ $line == crash ]] && exit 101
[[ $line == none ]] && exit 0
for item in $line; do
  name=${item%%=*} lo=${item#*=}
  id=$name
  [[ $name == *@* ]] && id=${name#*@} name=${name%%@*}
  mkdir -p "$CRITERION_HOME/$name/new"
  echo '{}' >"$CRITERION_HOME/$name/new/estimates.json"
  printf '{"group_id":"%s","function_id":"%s","value_str":null}\n' "${id%%/*}" "${id#*/}" \
    >"$CRITERION_HOME/$name/new/benchmark.json"
  if [[ -d $CRITERION_HOME/$name/base ]]; then
    mkdir -p "$CRITERION_HOME/$name/change"
    printf '{"median":{"point_estimate":%s,"confidence_interval":{"lower_bound":%s,"upper_bound":%s}}}\n' \
      "$lo" "$lo" "$lo" >"$CRITERION_HOME/$name/change/estimates.json"
  fi
done
FAKE
chmod +x "$work/bench"

failures=0
# case <name> <expected exit> <scenario lines...>: the baseline has
# rows/select_all and rows/select_all_holes, each with a stale passing
# comparison and record of the run from an earlier run. $PREP, if set, is
# run on the results first; $COMMAND replaces the fake benchmark command.
case_() {
  local name=$1 want=$2
  shift 2
  local home="$work/$name"
  rm -rf "$home"
  for bench in rows/select_all rows/select_all_holes; do
    mkdir -p "$home/$bench/base" "$home/$bench/change" "$home/$bench/new"
    echo '{}' >"$home/$bench/base/estimates.json"
    local id="{\"group_id\":\"${bench%%/*}\",\"function_id\":\"${bench#*/}\",\"value_str\":null}"
    echo "$id" >"$home/$bench/base/benchmark.json"
    echo "$id" >"$home/$bench/new/benchmark.json"
    echo '{"median":{"point_estimate":0,"confidence_interval":{"lower_bound":0,"upper_bound":0}}}' \
      >"$home/$bench/change/estimates.json"
  done
  [[ -n ${PREP:-} ]] && (cd "$home" && eval "$PREP")
  printf '%s\n' "$@" >"$work/$name.scenario"
  CRITERION_HOME="$home" SCENARIO="$work/$name.scenario" COUNTER="$work/$name.count" \
    BENCH="${COMMAND:-$work/bench}" "$script" base 3 >"$work/$name.log" 2>&1
  local code=$?
  # What a case made unreadable or unwritable can be removed again.
  chmod -R u+rwx "$home" 2>/dev/null
  if ((code != want)); then
    echo "FAIL: $name exited $code, not $want" >&2
    sed 's/^/  /' "$work/$name.log" >&2
    failures=$((failures + 1))
  fi
}

both="rows/select_all=0 rows/select_all_holes=0"
case_ compared 0 "$both"
case_ added 0 "$both rows/new_case=0"
case_ renamed 2 "rows/select_all_renamed=0 rows/select_all_holes=0"
case_ removed 2 "rows/select_all_holes=0"
case_ zero 2 none
case_ crashed 2 crash
case_ slower 1 "rows/select_all=0.9 rows/select_all_holes=0"
case_ noisy 0 "rows/select_all=0.9 rows/select_all_holes=0" "$both"
# The second attempt must not count the first one's comparisons.
case_ stale_attempt 2 "rows/select_all=0.9 rows/select_all_holes=0" "rows/select_all_holes=0"
# A function renamed from select_all to select/all: Criterion keeps it in
# rows/select_all/, under another identity.
case_ renamed_in_place 2 "rows/select_all@rows/select/all=0 rows/select_all_holes=0"
# Cleanup or discovery that fails: with a command that runs nothing, the
# stale passing comparison must not count.
if (($(id -u) == 0)); then
  echo "bench-check self-test: as root, permissions hold nothing; the unwritable and unreadable cases are skipped" >&2
else
  # No old comparison can be deleted and nothing runs: only stale ones.
  PREP='chmod a-w rows/*/change' COMMAND=true case_ unwritable 2 none
  # One benchmark's baseline cannot be read: it would go uncompared.
  PREP='chmod a-r rows/select_all_holes' case_ unreadable 2 "$both"
fi

# No baseline at all.
mkdir -p "$work/empty"
CRITERION_HOME="$work/empty" SCENARIO=/dev/null COUNTER="$work/empty.count" BENCH="$work/bench" \
  "$script" base 3 >"$work/empty.log" 2>&1
code=$?
if ((code != 2)); then
  echo "FAIL: a baseline with no benchmarks exited $code, not 2" >&2
  failures=$((failures + 1))
fi

if ((failures)); then
  echo "bench-check self-test: $failures failure(s)" >&2
  exit 1
fi
echo "bench-check self-test: ok"
