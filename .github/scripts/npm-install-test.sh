#!/usr/bin/env bash
# The install test on the tarballs in npm-release/, with real windows: on Linux
# on a screen without a monitor.
#
#   npm-install-test.sh [--versions <node> <bun>] [--published] [npm] [bun]
#
# With --versions it is an error if node and bun are not these. With --published
# the packages come from npm, and npm-release/release.json says which they are.
set -euo pipefail

echo "node $(node --version), bun $(bun --version)"
if [[ ${1-} == --versions ]]; then
  [[ "$(node --version) $(bun --version)" == "v$2 $3" ]] || { echo "::error::not Node $2 and Bun $3"; exit 1; }
  shift 3
fi
test=(node packages/scripts/test/install.test.mjs "$@" --release npm-release --windows)
if [[ "$(uname)" == Linux ]]; then
  export GSK_RENDERER=cairo GDK_BACKEND=x11
  dbus-run-session -- xvfb-run --auto-servernum -s "-screen 0 1920x1080x24" "${test[@]}"
else
  "${test[@]}"
fi
