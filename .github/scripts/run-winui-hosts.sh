#!/usr/bin/env bash
# The WinUI look in Node and in Bun, as an app has it: the packages, the debug
# libraries in target/debug, and the runtime in the app's own `winui` folder.
#
#   run-winui-hosts.sh <folder> [times]   makes the app in <folder>, and starts and
#                                     uses it <times> times (1) for each case
#
# Needs node and bun in PATH, and winui-sdk.exe, host_drive.exe and both
# libraries built. The cases (crates/aluminium-winui/examples/host_drive.rs):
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
target/debug/winui-sdk.exe stage "$app/winui/win32-x64" x64 en-us

app=$(cygpath -wa "$app") red=0
for host in node bun; do
  program=$(cygpath -w "$(node -p 'process.argv[1] === "node" ? process.execPath : require("node:child_process").execFileSync("bun", ["-p", "process.execPath"], { encoding: "utf8" }).trim()' "$host")")
  echo "== $program $("$program" --version)"
  target/debug/examples/host_drive.exe "$app" "$program" "$times" \
    plain two cli broken fails leaves dialog main-exit main-throws no-listener || red=1
done
exit $red
