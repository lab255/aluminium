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

# A runner whose speed changes. The fake command takes, for its n-th run,
# the n-th number of $SPEED as the time of a benchmark, of head $HEAD_COST
# times that. The first run is the base's, the second the first attempt.
cat >"$work/timed" <<'FAKE'
#!/usr/bin/env bash
count=$(($(cat "$COUNTER") + 1))
echo "$count" >"$COUNTER"
time=$(cut -d' ' -f"$count" <<<"$SPEED")
for name in rows/select_all rows/select_all_holes; do
  dir=$CRITERION_HOME/$name
  id="{\"group_id\":\"${name%%/*}\",\"function_id\":\"${name#*/}\",\"value_str\":null}"
  if [[ " $* " == *" --save-baseline "* ]]; then
    [[ $name == "${BASE_WITHOUT:-}" ]] && continue
    # Criterion reports an error for a baseline that is there in part.
    [[ -d $dir/base && ! -f $dir/base/estimates.json ]] && exit 101
    mkdir -p "$dir/base"
    echo "$time" >"$dir/base/estimates.json"
    echo "$id" >"$dir/base/benchmark.json"
    # Criterion writes these too when it saves over a baseline.
    mkdir -p "$dir/new" "$dir/change"
    echo "$id" >"$dir/new/benchmark.json"
    echo '{"median":{"point_estimate":0,"confidence_interval":{"lower_bound":0,"upper_bound":0}}}' \
      >"$dir/change/estimates.json"
  elif ((count <= ${HEAD_UNTIL:-9})); then
    mkdir -p "$dir/new" "$dir/change"
    echo "$id" >"$dir/new/benchmark.json"
    change=$(jq -n "$time * $HEAD_COST / $(cat "$dir/base/estimates.json") - 1")
    echo "{\"median\":{\"point_estimate\":$change,\"confidence_interval\":{\"lower_bound\":$change,\"upper_bound\":$change}}}" \
      >"$dir/change/estimates.json"
  fi
done
FAKE
chmod +x "$work/timed"
# timed <name> <expected exit> <expected runs> <head's cost> <speeds>:
# $AGAIN is the command that measures the base again.
timed() {
  local name=$1 want=$2 runs=$3
  export CRITERION_HOME="$work/$name" COUNTER="$work/$name.count" HEAD_COST=$4 SPEED=$5
  mkdir -p "$CRITERION_HOME"
  echo 0 >"$COUNTER"
  export HEAD_UNTIL=${HEAD_UNTIL:-9}
  BASE_WITHOUT='' "$work/timed" --save-baseline base
  MEASURE_BASE="${AGAIN-$work/timed --save-baseline base}" BENCH="$work/timed" \
    "$script" base 3 >"$work/$name.log" 2>&1
  local code=$? ran
  ran=$(cat "$COUNTER")
  if ((code != want || ran != runs)); then
    echo "FAIL: $name exited $code after $ran runs, not $want after $runs" >&2
    sed 's/^/  /' "$work/$name.log" >&2
    failures=$((failures + 1))
  fi
  unset CRITERION_HOME COUNTER HEAD_COST SPEED HEAD_UNTIL
}
slowing="1 1.6 1.9 2.2 2.5 2.8"
# A first attempt that passes costs one run, as without MEASURE_BASE.
timed steady 0 2 1 "1 1 1 1 1 1"
timed slowing 0 4 1 "$slowing"
# What the base measured again is for.
AGAIN='' timed slowing_one_base 1 4 1 "$slowing"
# A regression of 2x fails every attempt, whichever way the speed goes.
timed slowing_regressed 1 6 2 "$slowing"
timed regressed 1 6 2 "1 1 1 1 1 1"
timed speeding_up_regressed 1 6 2 "1.5 1.4 1.3 1.2 1.1 1"
# One lucky base does not decide the other attempts.
timed lucky_base 0 4 1 "0.6 1 1 1 1 1"
# The base measured again has to be whole, and measured.
BASE_WITHOUT=rows/select_all_holes
export BASE_WITHOUT
timed base_lost_one 2 3 1 "$slowing"
unset BASE_WITHOUT
# The base's own run is no result of head's.
HEAD_UNTIL=2 timed head_stopped 2 4 1 "$slowing"
AGAIN=false timed base_crashed 2 2 1 "$slowing"
AGAIN="$work/timed --save-baseline base; false" timed base_failed_late 2 3 1 "$slowing"
AGAIN=true timed base_not_measured 2 2 1 "$slowing"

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
