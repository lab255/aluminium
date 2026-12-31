#!/usr/bin/env bash
# The packages in a plain container of a Linux distribution: first as it comes,
# where the host has to say what is missing, and then with GTK, where an app has
# to run.
#   npm-linux-load.sh <image> <directory with release.json and the tarballs>
# Node and Bun of this machine are lent to the container.
set -euo pipefail
image=$1
release=$(cd "$2" && pwd)
work=$(mktemp -d "${RUNNER_TEMP:-/tmp}/npm-linux-load.XXXXXX")
trap 'rm -rf "$work"' EXIT
arch=$(node -p process.arch)
modules=$work/node_modules/@able.online
for name in aluminium aluminium-node aluminium-bun "aluminium-node-linux-$arch-gnu" "aluminium-bun-linux-$arch-gnu"; do
  file=$(node -p 'const [f, n] = process.argv.slice(1); JSON.parse(require("fs").readFileSync(f)).packages.find((p) => p.name === "@able.online/" + n).file' "$release/release.json" "$name")
  mkdir -p "$modules/$name"
  tar -xzf "$release/$file" -C "$modules/$name" --strip-components 1
done
mkdir "$work/bin"
cp "$(node -p process.execPath)" "$work/bin/node"
cp "$(command -v bun)" "$work/bin/bun"
cat > "$work/app.ts" <<'TS'
import { run, ui } from '@able.online/aluminium';
run({ title: 'Loads' }, () => ui.Page({}, ui.Text({ text: 'loads' })));
TS
echo '{ "type": "module" }' > "$work/package.json"
cat > "$work/try.sh" <<'SH'
set -eu
export PATH=/w/bin:$PATH
cd /w
. /etc/os-release
echo "== $PRETTY_NAME, $(ldd --version 2>&1 | head -1)"
app() { # host
  case $1 in
    node) node node_modules/@able.online/aluminium-node/bin/alu-node.js run app.ts --headless ;;
    bun) bun node_modules/@able.online/aluminium-bun/bin/alu-bun.js run app.ts --headless ;;
  esac
}
# Node itself needs these; no distribution's Node would be without them.
if command -v apt-get > /dev/null; then
  apt-get update -q > /dev/null
  DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends libstdc++6 libatomic1 > /dev/null
else
  dnf install -yq libstdc++ libatomic > /dev/null
fi
for host in node bun; do
  if app $host > said.txt 2>&1; then echo "$host ran without GTK"; exit 1; fi
  grep -q 'It needs GTK 4.14' said.txt || { echo "$host does not say what is missing:"; cat said.txt; exit 1; }
done
grep -h 'It needs' said.txt
if command -v apt-get > /dev/null; then
  DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends libgtk-4-1 libadwaita-1-0 libwebkitgtk-6.0-4 > /dev/null
  dpkg-query -W libc6 libgtk-4-1 libadwaita-1-0 libwebkitgtk-6.0-4
else
  dnf install -yq gtk4 libadwaita webkitgtk6.0 > /dev/null
  rpm -q glibc gtk4 libadwaita webkitgtk6.0
fi
for host in node bun; do app $host; echo "ok: an app runs on $host"; done
SH
docker run --rm -v "$work:/w" "$image" sh /w/try.sh
