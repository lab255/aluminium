#!/usr/bin/env bash
# Says whether nuget.org has a newer stable Windows App SDK than
# crates/aluminium-winui-setup/pin/packages.txt. Only reports: a newer one is
# a warning, and the exit code is 0. Not 0 when nuget.org cannot be asked or
# answers something else, since nothing is known then.
#
# WINUI_PIN and WINUI_NUGET replace the file and the server, for the test.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
pin=${WINUI_PIN:-$here/../../crates/aluminium-winui-setup/pin/packages.txt}
nuget=${WINUI_NUGET:-https://api.nuget.org/v3-flatcontainer}
summary=${GITHUB_STEP_SUMMARY:-/dev/null}

# WebView2 follows WinUI: the version WinUI's package names, not the newest.
pinned=$(awk '$1 == "Microsoft.WindowsAppSDK.Runtime" { print $2 }' "$pin")
[[ $pinned =~ ^[0-9]+(\.[0-9]+)+$ ]] || { echo "::error::no version in $pin"; exit 1; }
answer=$(curl --fail --silent --show-error --location --retry 3 \
  "$nuget/microsoft.windowsappsdk.runtime/index.json")
stable=$(jq -er '.versions[] | select(test("^[0-9]+([.][0-9]+)+$"))' <<<"$answer" | sort -V) \
  || { echo "::error::nuget.org lists no version"; exit 1; }
grep -qxF "$pinned" <<<"$stable" || { echo "::error::nuget.org does not list the pinned $pinned"; exit 1; }

newest=$(tail -n1 <<<"$stable")
line=$(grep "^${pinned%%.*}[.]" <<<"$stable" | tail -n1)
say() { echo "$1"; echo "$1" >> "$summary"; }
say "Windows App SDK (WinUI): pinned $pinned, newest ${pinned%%.*}.x $line, newest $newest."
if [[ $line != "$pinned" ]]; then
  echo "::warning title=WinUI pin::$line is out; the pin is $pinned. A patch of the same line is due within two weeks (docs/WINUI.md, Moving the pin)."
  echo "**$line is out: move the pin within two weeks.**" >> "$summary"
fi
if [[ ${newest%%.*} != "${pinned%%.*}" ]]; then
  echo "::warning title=WinUI pin::a new line is out: $newest. The pin is $pinned."
  echo "**A new line is out: $newest.**" >> "$summary"
fi
