#!/usr/bin/env bash
# cargo's runner for appkit-beside.sh: `<this> <test program> <arguments>`, in the
# package's folder. Of tests-in-turn.txt's tests it runs, by $TEST_GROUP:
#   appkit   the AppKit tests, without those listed
#   others   every other program, without those listed
#   turn     those listed, and notes in $TURN_SEEN which it found
set -euo pipefail
program=$1
shift
name=$(basename "$program")
name=${name%-*}
package=${CARGO_PKG_NAME:-}
appkit=
[[ $package == aluminium-macos && $name == native ]] && appkit=1

whole= tests=()
while read -r p n test _; do
  [[ $p == "$package" && $n == "$name" ]] || continue
  if [[ $test == '*' ]]; then whole=1; else tests+=("$test"); fi
done <"$TESTS_IN_TURN"

case $TEST_GROUP in
  appkit | others)
    [[ $TEST_GROUP == appkit ]] && want=1 || want=
    if [[ $appkit != "$want" || -n $whole ]]; then
      echo "(not in this group)"
      exit 0
    fi
    if ((${#tests[@]})); then
      set -- "$@" --exact
      for test in "${tests[@]}"; do set -- "$@" --skip "$test"; done
    fi
    ;;
  turn)
    if [[ -z $whole ]] && ! ((${#tests[@]})); then
      echo "(not in this group)"
      exit 0
    fi
    if [[ -n $whole ]]; then
      echo "$package $name *" >>"$TURN_SEEN"
    else
      all=$("$program" --list)
      for test in "${tests[@]}"; do
        grep -qxF "$test: test" <<<"$all" || continue
        echo "$package $name $test" >>"$TURN_SEEN"
      done
      set -- "$@" --exact "${tests[@]}"
      # In turn inside the program, too.
      [[ -n $appkit ]] || set -- "$@" --test-threads 1
    fi
    ;;
  *)
    echo "TEST_GROUP is '$TEST_GROUP'" >&2
    exit 2
    ;;
esac
start=$SECONDS
code=0
"$program" "$@" || code=$?
echo "(took $((SECONDS - start)) s)"
exit $code
