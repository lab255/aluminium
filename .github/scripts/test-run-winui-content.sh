#!/usr/bin/env bash
# Tests run-winui-content.sh with programs that only print.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/test-winui-content.XXXXXX") || exit 2
trap 'rm -rf "$work"' EXIT
failures=0

cat >"$work/probe.rs" <<'RS'
        match case.as_str() {
            "one" => one(),
            "two-more" => cases::two(),
            _ => {
RS

# expect <name> <exit> <text in the output> <what content_probe does> [<what kinds_probe does>]
good='echo "RESULT x: ok 1"; echo "RESULT total: 0 wrong"'
kinds='echo "RESULT x: ok 1"; echo "RESULT case: $1 finished"'
expect() {
  local code=0 out
  printf '#!/usr/bin/env bash\n%s\n' "$4" >"$work/content_probe.exe"
  printf '#!/usr/bin/env bash\n%s\n' "${5:-$kinds}" >"$work/kinds_probe.exe"
  chmod +x "$work"/*.exe
  out=$(CONTENT_SOURCE=${SOURCE:-$work/probe.rs} CASE_TIMEOUT=2 "$here/run-winui-content.sh" "$work" 2>&1) || code=$?
  if (( code != $2 )) || ! grep -qF -- "$3" <<<"$out"; then
    echo "FAIL: $1: exit $code, expected $2 and '$3' in:"
    echo "$out"
    failures=$((failures + 1))
  fi
}

expect "all pass" 0 "all 11 cases pass" "$good"
expect "lines of Windows" 0 "all 11 cases pass" 'printf "RESULT total: 0 wrong\r\n"'
expect "one fails" 1 "content_probe two-more (exit 1)" "$good; [[ \$1 == one ]]"
expect "its output is shown" 1 "the reason" "echo the reason; exit 1"
expect "WRONG with exit 0" 1 "kinds_probe second (a check is WRONG)" "$good" \
  "[[ \$1 == second ]] && echo 'RESULT x: WRONG 1'; $kinds"
expect "ends early with 0" 1 "content_probe one (did not come to its end)" "true"
expect "hangs" 1 "content_probe one (killed after 2 s)" "[[ \$1 == one ]] && exec sleep 20; $good"
echo 'fn main() {}' >"$work/none.rs"
SOURCE=$work/none.rs expect "no cases" 2 "cannot read the cases" "$good"
sed 's/"one" =>/"one" | "1" =>/' "$work/probe.rs" >"$work/odd.rs"
SOURCE=$work/odd.rs expect "a case it cannot read" 2 "cannot read the cases" "$good"

if (( failures )); then exit 1; fi
echo "run-winui-content: all cases pass"
