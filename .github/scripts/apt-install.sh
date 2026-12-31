#!/usr/bin/env bash
# Install packages on a hosted Ubuntu runner:
#
#   apt-install.sh <package>...
#
# The runners' own mirror is sometimes very slow: once it sent 70 MB in 28
# minutes, where 20 seconds are usual. So a download may take three minutes,
# and is then tried again without that mirror (apt keeps what it has), the
# last time with as long as it needs. Installing itself is never cut short.
set -uo pipefail
(($#)) || { echo "usage: apt-install.sh <package>..." >&2; exit 2; }
mirrors=${APT_MIRRORS:-/etc/apt/apt-mirrors.txt}

for limit in 180 180 1200; do
  if sudo timeout "$limit" apt-get update &&
    sudo timeout "$limit" apt-get install -y --no-install-recommends --download-only "$@"; then
    exec sudo apt-get install -y --no-install-recommends "$@"
  fi
  echo "::warning::apt: no download within $limit s"
  if [[ -f $mirrors ]] && grep -qv azure "$mirrors"; then
    sudo sed -i.old /azure/d "$mirrors"
  fi
done
echo "::error::apt: could not download $*"
exit 1
