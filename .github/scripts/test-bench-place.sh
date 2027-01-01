#!/usr/bin/env bash
# Self-test for bench-place.py and its linker, bench-place-cc.sh, under
# bench-check.sh: with a fake cargo, compiler and benchmark programs, whose
# times each case names. Green only where the fastest of each side's four
# placements says so; red, with the reason, whenever that was not measured.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/bench-place-test.XXXXXX") && [[ -d $work ]] || {
  echo "cannot create a temporary directory" >&2
  exit 1
}
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/head/testkit" "$work/base/testkit"

# A benchmark program. Built by `cargo bench` it lists its benchmarks; linked
# by bench-place-cc.sh as <work>/<side>/<program>/<bytes> it writes the time
# that $TIMES has for <side>-<bytes>, or for <id>:<side>-<bytes> (1000 if
# none), and nothing for `lost`.
cat >"$work/program" <<'FAKE'
#!/usr/bin/env bash
here=$(cd "$(dirname "$0")" && pwd)
if [[ " $* " == *" --list "* ]]; then
  for id in $(cat "$0.ids"); do echo "$id: benchmark"; done
  exit 0
fi
bytes=$(basename "$0") side=$(basename "$(dirname "$here")")
echo "$side-$bytes ${ALUMINIUM_BENCH_SLOWDOWN:-1}" >>"$LOG"
id=${*: -1} id=${id#^} id=${id%$}
id=${id//\\/}
time=1000
for word in $TIMES; do [[ $word == "$side-$bytes="* || $word == "$id:$side-$bytes="* ]] && time=${word#*=}; done
[[ $time == lost ]] && exit 0
dir=$CRITERION_HOME/$id/placed
mkdir -p "$dir"
echo "{\"median\":{\"point_estimate\":$((time * ${ALUMINIUM_BENCH_SLOWDOWN:-1}))}}" >"$dir/estimates.json"
echo "{\"group_id\":\"${id%%/*}\",\"function_id\":\"${id#*/}\",\"value_str\":null}" >"$dir/benchmark.json"
FAKE

cat >"$work/bin/cargo" <<'FAKE'
#!/usr/bin/env bash
echo "cargo $1 in $(basename "$PWD") to ${CARGO_TARGET_DIR:-own}" >>"$LOG"
case $1 in
  bench)
    out=$(pwd)/built
    mkdir -p "$out"
    for program in list wave6; do
      cp "$WORK/program" "$out/$program"
      chmod +x "$out/$program"
      echo "{\"executable\":\"$out/$program\",\"target\":{\"name\":\"$program\"},\"manifest_path\":\"$PWD/testkit/Cargo.toml\"}"
    done
    echo "reconcile/mount" >"$out/list.ids"
    echo "${IDS:-rows/select_all rows/select_all_holes}" >"$out/wave6.ids"
    ;;
  rustc)
    linker=$(printf '%s\n' "$@" | sed -n 's/^linker=//p')
    "$linker" -m64 first.o -o "$(pwd)/built/linked" -Wl,--gc-sections
    ;;
esac
FAKE

cat >"$work/bin/rustc" <<'FAKE'
#!/usr/bin/env bash
case $1 in
  -vV) echo "host: x86_64-unknown-linux-gnu" ;;
  --print) echo /sysroot ;;
esac
FAKE

# Links as lld would, $STUCK without moving any code, and as $LINK_FAILS not.
cat >"$work/bin/cc" <<'FAKE'
#!/usr/bin/env bash
echo "cc $*" >>"$LOG"
[[ " $* " == *" -c "* ]] && { : >"${*: -1}"; exit 0; }
[[ -n ${LINK_FAILS:-} ]] && exit 1
map= out= by=0
while (($#)); do
  case $1 in
    -o) out=$2; shift ;;
    -Wl,-Map=*) map=${1#-Wl,-Map=} ;;
    */pad*.o) by=${1##*/pad} by=${by%.o} ;;
  esac
  shift
done
cp "$WORK/program" "$out"
chmod +x "$out"
[[ -n ${STUCK:-} ]] && by=0
line() { printf '%16x %16x %8x %5d %s%s\n' "$1" "$1" 32 16 "$2" "$3"; }
{
  echo "             VMA              LMA     Size Align Out     In      Symbol"
  line 4096 "" .rodata
  line 4096 "                " "aluminium_core::A_TABLE"
  line 8192 "" .text
  line $((8192 + by)) "        " "x.o:(.text.one)"
  line $((8192 + by)) "                " "aluminium_core::one"
  line $((8256 + by)) "                " "aluminium_core::two"
} >"$map"
FAKE
chmod +x "$work/bin/"*

failures=0
# case_ <name> <expected exit> <what the output has to have> <benchmark...>
case_() {
  local name=$1 want=$2 say=$3 code=0
  shift 3
  rm -f "$work/log" "$work/summary"
  : >"$work/log"
  echo "the first table" >"$work/measured"
  (cd "$work/head" && PATH="$work/bin:$PATH" WORK="$work" LOG="$work/log" TIMES="${TIMES:-}" \
    BENCH="cargo bench -p aluminium-testkit --bench list --bench wave6 --locked -- ^rows" \
    BASE_DIR="${BASE-$work/base}" MEASURED="$work/measured" GITHUB_STEP_SUMMARY="$work/summary" \
    "$here/bench-place.py" "$@") >"$work/$name.out" 2>&1 || code=$?
  if ((code != want)); then
    echo "FAIL: $name exited $code, not $want" >&2
  elif ! grep -qF -- "$say" "$work/$name.out" || ! grep -qF -- "$say" "$work/summary"; then
    echo "FAIL: $name does not say, in both places: $say" >&2
  elif ! grep -qxF "the first table" "$work/$name.out" || ! grep -qxF "the first table" "$work/summary"; then
    echo "FAIL: $name does not show what was measured first" >&2
  else
    return
  fi
  sed 's/^/  /' "$work/$name.out" "$work/log" >&2
  failures=$((failures + 1))
}
logged() { # what the last case has to have done
  grep -qE -- "$1" "$work/log" || {
    echo "FAIL: not done: $1" >&2
    sed 's/^/  /' "$work/log" >&2
    failures=$((failures + 1))
  }
}
export IDS=
red="red in the fastest of four placements too"
green="green by the placement of the code"
nothing="red as measured, the placements say nothing"
every() { for n in 0 16 32 48; do printf '%s-%s=%s ' "$1" "$n" "$2"; done; }

# One place of head's is slow, or all but one: the code is not.
TIMES="head-0=2400" case_ one_slow 0 "$green" rows/select_all
logged '^cargo rustc in base to .*/base/target$'
logged '^cargo rustc in head to own$'
logged '^cc .*/pad48.o .*--symbol-ordering-file=.*-fuse-ld=lld'
grep -qF "rows/select_all" "$work/summary" || { echo "FAIL: no table in the summary" >&2; failures=$((failures + 1)); }
TIMES="head-0=2400 head-16=2400 head-48=2400" case_ one_fast 0 "$green" rows/select_all
# All are: it is, and not if base's are too.
TIMES="$(every head 1600)" case_ all_slow 1 "$red" rows/select_all
TIMES="$(every head 1600) $(every base 1600)" case_ both_slow 0 "$green" rows/select_all
# Base's fastest counts as well.
TIMES="$(every head 1600) base-16=2000 base-32=2000" case_ base_fastest 1 "$red" rows/select_all
TIMES="$(every head 1490)" case_ below 0 "$green" rows/select_all
# One of two is red.
IDS="rows/a rows/b" TIMES="$(every rows/b:head 1600)" case_ one_of_two 1 "$red: rows/b" rows/a rows/b
IDS="rows/a rows/b" TIMES="$(every head 1600)" case_ two 1 "$red: rows/a, rows/b" rows/a rows/b
# Without a base's checkout base is head, but for the seed.
BASE='' ALUMINIUM_BENCH_SLOWDOWN=2 case_ seeded 1 "$red" rows/select_all
logged '^base-16 1$'
logged '^head-16 2$'

# Not measured is not green.
IDS="r/1 r/2 r/3 r/4 r/5 r/6" case_ five 0 "$green" r/1 r/2 r/3 r/4 r/5
IDS="r/1 r/2 r/3 r/4 r/5 r/6" case_ six 1 "$nothing: 6 benchmarks are slower" r/1 r/2 r/3 r/4 r/5 r/6
[[ -s $work/log ]] && { echo "FAIL: six were linked" >&2; failures=$((failures + 1)); }
STUCK=1 case_ stuck 1 "did not move by 16 bytes" rows/select_all
LINK_FAILS=1 case_ no_link 1 "$nothing: exit" rows/select_all
TIMES="head-32=lost" case_ no_time 1 "head's rows/select_all gave no time" rows/select_all
case_ unknown 1 "no program of base's has rows/gone" rows/gone
PLACE_BUDGET=0 case_ no_budget 1 "no time left" rows/select_all
case_ none 1 "no benchmark was named"
export STUCK LINK_FAILS

# Under bench-check.sh: asked only after the last attempt, with every benchmark
# that was slower on any, and its answer is the check's.
cat >"$work/bench" <<'FAKE'
#!/usr/bin/env bash
count=$(($(cat "$COUNTER") + 1))
echo "$count" >"$COUNTER"
for item in $(sed -n "${count}p" "$SCENARIO"); do
  dir=$CRITERION_HOME/${item%%=*} lo=${item#*=}
  mkdir -p "$dir/new" "$dir/change"
  cp "$dir/base/benchmark.json" "$dir/new/benchmark.json"
  echo "{\"median\":{\"point_estimate\":$lo,\"confidence_interval\":{\"lower_bound\":$lo,\"upper_bound\":$lo}}}" \
    >"$dir/change/estimates.json"
done
FAKE
cat >"$work/asked" <<'FAKE'
#!/usr/bin/env bash
echo "$*" >"$LOG"
grep -q SLOWER "$MEASURED" || exit 9
exit "$ANSWER"
FAKE
chmod +x "$work/bench" "$work/asked"
# check <name> <expected exit> <the answer> <asked for> <attempt...>
check() {
  local name=$1 want=$2 answer=$3 asked=$4 code=0 id
  shift 4
  for id in rows/a rows/b rows/c; do
    mkdir -p "$work/$name/$id/base"
    echo '{}' >"$work/$name/$id/base/estimates.json"
    echo "{\"group_id\":\"rows\",\"function_id\":\"${id#*/}\",\"value_str\":null}" >"$work/$name/$id/base/benchmark.json"
  done
  printf '%s\n' "$@" >"$work/$name.scenario"
  echo 0 >"$work/$name.count"
  : >"$work/log"
  CRITERION_HOME="$work/$name" SCENARIO="$work/$name.scenario" COUNTER="$work/$name.count" LOG="$work/log" \
    ANSWER=$answer PLACE="$work/asked" BENCH="$work/bench" "$here/bench-check.sh" base 3 >"$work/$name.out" 2>&1 || code=$?
  if ((code != want)) || [[ $(cat "$work/log") != "$asked" ]]; then
    echo "FAIL: $name exited $code, not $want, and asked for '$(cat "$work/log")', not '$asked'" >&2
    sed 's/^/  /' "$work/$name.out" >&2
    failures=$((failures + 1))
  fi
}
check asked_green 0 0 "rows/a" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0.9 rows/b=0 rows/c=0"
check asked_red 1 1 "rows/a" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0.9 rows/b=0 rows/c=0"
check asked_crashed 1 127 "rows/a" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0.9 rows/b=0 rows/c=0"
check asked_any 1 1 "rows/a rows/c" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0 rows/b=0 rows/c=0.9" "rows/a=0.9 rows/b=0 rows/c=0"
check not_asked 0 1 "" "rows/a=0.9 rows/b=0 rows/c=0" "rows/a=0 rows/b=0 rows/c=0"

if ((failures)); then
  echo "bench-place self-test: $failures failure(s)" >&2
  exit 1
fi
echo "bench-place self-test: ok"
