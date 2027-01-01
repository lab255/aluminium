#!/usr/bin/env bash
# Tests of winui-pin.sh, with a folder for nuget.org.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/winui-pin.XXXXXX") || exit 1
trap 'rm -rf "$work"' EXIT
mkdir "$work/microsoft.windowsappsdk.runtime"
echo 'Microsoft.WindowsAppSDK.Runtime 2.7.2 00' > "$work/pin"
failures=0

# check <name> <versions as JSON> <expected exit> <warnings> [text]
check() {
  local name=$1 want=$3 warnings=$4 text=${5:-} out code
  echo "{\"versions\":$2}" > "$work/microsoft.windowsappsdk.runtime/index.json"
  out=$(WINUI_PIN=$work/pin WINUI_NUGET=file://$work GITHUB_STEP_SUMMARY='' "$here/winui-pin.sh" 2>&1)
  code=$?
  if (( code != want )) || [[ $(grep -c '^::warning' <<<"$out") != "$warnings" || $out != *"$text"* ]]; then
    echo "FAIL: $name: exit $code"; echo "$out"; failures=$((failures + 1))
  fi
}
check "nothing newer"        '["2.6.0","2.7.2","2.8.0-preview1"]' 0 0
check "a patch"              '["2.7.2","2.7.10","2.7.9"]'         0 1 "2.7.10 is out"
check "a new line"           '["2.7.2","3.0.1"]'                  0 1 "a new line is out: 3.0.1"
check "both"                 '["2.7.2","2.7.3","3.0.1"]'          0 2 "2.7.3 is out"
check "the pin is not there" '["2.7.1"]'                          1 0
check "no versions"          '[]'                                 1 0
rm "$work/microsoft.windowsappsdk.runtime/index.json"
if WINUI_PIN=$work/pin WINUI_NUGET=file://$work "$here/winui-pin.sh" >/dev/null 2>&1; then
  echo "FAIL: no server, and no error"; failures=$((failures + 1))
fi
(( failures == 0 )) && echo "winui-pin.sh: all passed"
exit $(( failures > 0 ))
