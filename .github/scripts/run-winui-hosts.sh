#!/usr/bin/env bash
# The WinUI look in Node and in Bun, as an app has it: the packages, the debug
# libraries in target/debug, and the runtime in the app's own `winui` folder,
# where the packages' command puts it.
#
#   run-winui-hosts.sh <folder> [times]   makes the app in <folder>, and starts and
#                                     uses it <times> times (1) for each case
#
# Needs node and bun in PATH, and host_drive.exe and both libraries built. The cases (crates/aluminium-winui/examples/host_drive.rs):
#
#   plain        does not ask for WinUI, and loads none of its files
#   two          two apps, one after the other, in one process
#   cli          alu-node|alu-bun run app.mjs --winui
#   broken       the second app's code does not load
#   fails        a handler of the app throws, and it goes on
#   leaves       the app calls process.exit()
#   dialog       the same while a dialog is open
#   main-exit    the program calls process.exit() after the app
#   main-throws  the program throws after the app
#   no-listener  the program removes our `exit` listener, and the driver has to
#                tell that run from the others
set -euo pipefail

app=${1:?usage: run-winui-hosts.sh <folder> [times]} times=${2:-1}

mkdir -p "$app/node_modules/@able.online"
cp packages/aluminium-ts/test/winui/{app,main}.mjs "$app/"
echo '{ "name": "winui-hosts", "private": true, "type": "module" }' > "$app/package.json"
node -e '
  const { existsSync, symlinkSync } = require("node:fs"), { resolve } = require("node:path");
  for (const [from, to] of [["ts", ""], ["node", "-node"], ["bun", "-bun"]]) {
    const link = resolve(process.argv[1], `node_modules/@able.online/aluminium${to}`);
    if (!existsSync(link)) symlinkSync(resolve(`packages/aluminium-${from}`), link, "junction");
  }' "$app"
app=$(cygpath -wa "$app") red=0
# Microsoft's packages: in target/, which the job deletes.
ALUMINIUM_WINUI_CACHE=$(cygpath -wa target/winui-hosts-cache)
export ALUMINIUM_WINUI_CACHE
for host in node bun; do
  program=$(cygpath -w "$(node -p 'process.argv[1] === "node" ? process.execPath : require("node:child_process").execFileSync("bun", ["-p", "process.execPath"], { encoding: "utf8" }).trim()' "$host")")
  echo "== $program $("$program" --version)"
  # As an app's developer does it, in the app's folder. Node's fetches, and
  # Bun's finds the packages there.
  cli="$PWD/packages/aluminium-$host/bin/alu-$host.js"
  rm -rf "$app/winui"
  set +e # Or `set -e` has no effect in the parentheses.
  (
    set -e
    cd "$app"
    if "$program" "$cli" winui stage 2> refused.txt; then
      echo "::error::it staged without consent"; exit 1
    fi
    grep -q 'Microsoft.WindowsAppSDK.Runtime/.*/License and .*Microsoft.Web.WebView2/.*/License' refused.txt
    [[ ! -e winui ]]
    if "$program" "$cli" run app.mjs --winui 2> missing.txt; then
      echo "::error::it ran without the runtime"; exit 1
    fi
    grep -F "alu-$host winui stage --accept-microsoft-licence" missing.txt
    "$program" "$cli" winui stage --accept-microsoft-licence --languages en-US 2> progress.txt ||
      { cat progress.txt; exit 1; }
    cat progress.txt
    if [[ $host == node ]]; then
      head -1 progress.txt | grep -q '181.7 MB to fetch from nuget.org'
      grep -q 'WindowsAppSDK.Runtime .*: 172.7 MB of 172.7 MB' progress.txt
    else
      [[ ! -s progress.txt ]] # Nothing is fetched twice.
    fi
    grep -qx '\*' winui/.gitignore
  )
  code=$?
  set -e
  if ((code)); then
    echo "::error::winui stage in $host"
    red=1
    continue
  fi
  target/debug/examples/host_drive.exe "$app" "$program" "$times" \
    plain two cli broken fails leaves dialog main-exit main-throws no-listener || red=1
done
exit $red
