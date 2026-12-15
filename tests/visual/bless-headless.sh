#!/usr/bin/env bash
# Take the headless baselines of every platform from a CI run's reports
# (docs/TESTING.md, "Re-blessing the headless baselines").
#
#   tests/visual/bless-headless.sh [options] <run id>   downloads with gh
#   tests/visual/bless-headless.sh [options] --from <directory>
#                  already downloaded: <directory>/visual-headless-<image>/
#
#   --revision <commit>  the run captured this commit (default: HEAD)
#   --only <scene>       take this scene only, and delete nothing; repeatable.
#                        Without its appearance (counter.count-2): both
#
# Nothing is written unless all three reports are of that commit, list the
# same scenes and hold a capture of each. Whether the run passed does not
# matter: one that is red because its baselines differ is the one to take.
# Without --only, each platform's baselines become exactly that platform's
# captures: every other file there is deleted. Review `git diff` afterwards.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
# <image>:<std::env::consts::OS>; the images are ci.yml's matrix.
platforms=(macos-26:macos ubuntu-26.04:linux windows-2025:windows)

usage() {
  sed -n '2,15s/^# \{0,1\}//p' "$0" >&2
  exit 2
}
die() {
  echo "bless-headless: $*" >&2
  echo "bless-headless: nothing was changed" >&2
  exit 1
}

from= run= revision=HEAD only=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --from | --revision | --only)
      [[ -n ${2-} ]] || usage
      case "$1" in
        --from) from=$2 ;;
        --revision) revision=$2 ;;
        --only) only+=("$2") ;;
      esac
      shift 2
      ;;
    "" | -*) usage ;;
    *)
      [[ -z $run ]] || usage
      run=$1
      shift
      ;;
  esac
done
# One source: a run or a directory.
[[ -n $from && -z $run || -z $from && -n $run ]] || usage
commit=$(git -C "$root" rev-parse --verify --quiet "$revision^{commit}") ||
  die "$revision is no commit of this repository"

# A template of our own: macOS's `mktemp -d` alone ignores TMPDIR.
work=$(mktemp -d "${TMPDIR:-/tmp}/bless-headless.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
if [[ -n $run ]]; then
  # The repository CI runs in, whichever remote gh would pick here.
  export GH_REPO=${GH_REPO:-lab255/aluminium}
  from=$work/reports
  for platform in "${platforms[@]}"; do
    name=visual-headless-${platform%%:*}
    gh run download "$run" --name "$name" --dir "$from/$name" ||
      die "run $run has no $name"
  done
fi

# Check all three reports before touching any baseline.
first=
for platform in "${platforms[@]}"; do
  os=${platform##*:}
  report=$from/visual-headless-${platform%%:*}
  manifest=$work/$os.manifest
  [[ -f $report/manifest.txt ]] || die "$report has no manifest.txt: not a finished run's report"
  tr -d '\r' < "$report/manifest.txt" > "$manifest"

  captured=$(sed -n 's/^revision //p' "$manifest")
  [[ $captured == "$commit" ]] ||
    die "$report was captured from ${captured:-no revision}, not $commit (--revision names another)"

  # Every scene of the registry at that commit, as its own run listed it.
  sed -n -e 's/^captured //p' -e 's/^missing //p' "$manifest" |
    sort -u > "$work/$os.scenes"
  listed=$(wc -l < "$work/$os.scenes" | tr -d ' ')
  stated=$(sed -n 's/^scenes //p' "$manifest")
  [[ $listed -gt 0 && $listed == "$stated" ]] ||
    die "$report/manifest.txt lists $listed scenes of ${stated:-an unknown number}"
  if [[ -z $first ]]; then
    first=$os
  elif ! cmp -s "$work/$first.scenes" "$work/$os.scenes"; then
    diff "$work/$first.scenes" "$work/$os.scenes" >&2 || true
    die "$first and $os captured different scenes"
  fi

  # The scenes to take: all, or those named.
  if [[ ${#only[@]} -eq 0 ]]; then
    cp "$work/$os.scenes" "$work/$os.take"
    # A layout the manifest does not know is not that run's.
    for layout in "$report"/*.layout.txt; do
      [[ -e $layout ]] || continue
      scene=$(basename "$layout" .layout.txt)
      grep -qxF "$scene" "$work/$os.scenes" || die "$layout is no scene of $report/manifest.txt"
    done
  else
    for name in "${only[@]}"; do
      grep -xF -e "$name" -e "$name.light" -e "$name.dark" "$work/$os.scenes" ||
        die "$name is no scene of $report/manifest.txt"
    done | sort -u > "$work/$os.take"
  fi
  while IFS= read -r scene; do
    grep -qxF "captured $scene" "$manifest" && [[ -s $report/$scene.layout.txt ]] ||
      die "$scene was not captured on $os"
  done < "$work/$os.take"
done

for platform in "${platforms[@]}"; do
  os=${platform##*:}
  report=$from/visual-headless-${platform%%:*}
  baselines=$root/tests/visual/baselines/headless-$os
  mkdir -p "$baselines"
  if [[ ${#only[@]} -eq 0 ]]; then
    for old in "${baselines:?}"/*; do
      [[ -f $old ]] || continue
      file=$(basename "$old")
      if [[ $file != *.layout.txt ]] || ! grep -qxF "${file%.layout.txt}" "$work/$os.take"; then
        rm "${old:?}"
        echo "deleted $file: the baseline of no scene"
      fi
    done
  fi
  while IFS= read -r scene; do
    tr -d '\r' < "$report/$scene.layout.txt" > "$baselines/$scene.layout.txt"
  done < "$work/$os.take"
  echo "headless-$os: $(wc -l < "$work/$os.take" | tr -d ' ') baselines"
done
