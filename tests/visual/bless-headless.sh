#!/usr/bin/env bash
# Take the headless baselines of every platform from a CI run's reports
# (docs/TESTING.md, "Re-blessing the headless baselines").
#
#   tests/visual/bless-headless.sh <run id>            downloads with gh
#   tests/visual/bless-headless.sh --from <directory>  already downloaded:
#                                      <directory>/visual-headless-<image>/
#
# Each platform's baselines become exactly that platform's captures: the
# files of scenes that no longer exist are deleted. Review `git diff`
# afterwards.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
# <image>:<std::env::consts::OS>; the images are ci.yml's matrix.
platforms=(macos-26:macos ubuntu-26.04:linux windows-2025:windows)

case "${1-}" in
  --from)
    from=${2:?--from needs a directory}
    ;;
  "" | -*)
    sed -n '2,11s/^# \{0,1\}//p' "$0" >&2
    exit 2
    ;;
  *)
    # The repository CI runs in, whichever remote gh would pick here.
    export GH_REPO=${GH_REPO:-lab255/aluminium}
    from=$(mktemp -d)
    trap 'rm -rf "${from:?}"' EXIT
    for platform in "${platforms[@]}"; do
      name=visual-headless-${platform%%:*}
      gh run download "$1" --name "$name" --dir "$from/$name"
    done
    ;;
esac

# Check all three reports before touching any baseline.
shopt -s nullglob
for platform in "${platforms[@]}"; do
  report=$from/visual-headless-${platform%%:*}
  layouts=("$report"/*.layout.txt)
  if [[ ${#layouts[@]} -eq 0 ]]; then
    echo "$report has no layouts" >&2
    exit 1
  fi
  for layout in "${layouts[@]}"; do
    # A scene that was not captured has an empty layout in the report.
    if [[ ! -s $layout ]]; then
      echo "$layout is empty: the scene was not captured in that run" >&2
      exit 1
    fi
  done
done

for platform in "${platforms[@]}"; do
  report=$from/visual-headless-${platform%%:*}
  baselines=$root/tests/visual/baselines/headless-${platform##*:}
  mkdir -p "$baselines"
  for old in "${baselines:?}"/*.layout.txt; do
    if [[ ! -e $report/$(basename "$old") ]]; then
      rm "${old:?}"
      echo "deleted $(basename "$old"): the baseline of no scene"
    fi
  done
  count=0
  for layout in "$report"/*.layout.txt; do
    tr -d '\r' < "$layout" > "$baselines/$(basename "$layout")"
    count=$((count + 1))
  done
  echo "headless-${platform##*:}: $count baselines"
done
