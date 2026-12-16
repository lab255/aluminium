#!/usr/bin/env bash
# Take the native goldens (pixels and layouts) from a CI run's visual
# reports (docs/TESTING.md, "Changing a native golden").
#
#   tests/visual/bless-native.sh [options] <run id>   downloads with gh
#   tests/visual/bless-native.sh [options] --from <directory>
#                  already downloaded: <directory>/visual-<image>/visual-report/
#
#   --revision <commit>  the run captured this commit (default: HEAD)
#   --image <image>      bless this runner image only; repeatable
#                        (default: macos-26, ubuntu-26.04 and windows-2025)
#   --only <scene>       take this scene only, and delete nothing; repeatable.
#                        Without its appearance (gallery.forms): both
#
# Nothing is written unless each report is of that commit and holds a
# capture of every scene taken. A scene the platform could not capture (an
# expected failure) is skipped and named. Without --only, each image's
# goldens become exactly that run's captures: the goldens of scenes it did
# not capture are deleted. Review `git diff --stat tests/visual/baselines`
# and the images afterwards; a pull request that changes goldens needs the
# `rebaseline` label and its report (.github/scripts/rebaseline-check.sh).
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)

usage() {
  sed -n '2,16s/^# \{0,1\}//p' "$0" >&2
  exit 2
}
die() {
  echo "bless-native: $*" >&2
  echo "bless-native: nothing was changed" >&2
  exit 1
}

from= run= revision=HEAD only=() images=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --from | --revision | --only | --image)
      [[ -n ${2-} ]] || usage
      case "$1" in
        --from) from=$2 ;;
        --revision) revision=$2 ;;
        --only) only+=("$2") ;;
        --image) images+=("$2") ;;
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
[[ -n $from && -z $run || -z $from && -n $run ]] || usage
[[ ${#images[@]} -gt 0 ]] || images=(macos-26 ubuntu-26.04 windows-2025)
for image in "${images[@]}"; do
  case "$image" in
    macos-26 | ubuntu-26.04 | windows-2025) ;;
    *) die "$image is not a pinned runner image (ci.yml's matrix)" ;;
  esac
done
commit=$(git -C "$root" rev-parse --verify --quiet "$revision^{commit}") ||
  die "$revision is no commit of this repository"

work=$(mktemp -d "${TMPDIR:-/tmp}/bless-native.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
if [[ -n $run ]]; then
  export GH_REPO=${GH_REPO:-lab255/aluminium}
  from=$work/reports
  for image in "${images[@]}"; do
    gh run download "$run" --name "visual-$image" --dir "$from/visual-$image" ||
      die "run $run has no visual-$image"
  done
fi

# Check every report before touching any golden.
for image in "${images[@]}"; do
  report=$from/visual-$image/visual-report
  manifest=$work/$image.manifest
  [[ -f $report/manifest.txt ]] || die "$report has no manifest.txt: not a finished run's report"
  tr -d '\r' <"$report/manifest.txt" >"$manifest"
  captured=$(sed -n 's/^revision //p' "$manifest")
  [[ $captured == "$commit" ]] ||
    die "$report was captured from ${captured:-no revision}, not $commit (--revision names another)"
  sed -n 's/^captured //p' "$manifest" | sort -u >"$work/$image.captured"
  sed -n 's/^missing //p' "$manifest" | sort -u >"$work/$image.missing"
  if [[ ${#only[@]} -eq 0 ]]; then
    cp "$work/$image.captured" "$work/$image.take"
  else
    for name in "${only[@]}"; do
      grep -xF -e "$name" -e "$name.light" -e "$name.dark" "$work/$image.captured" ||
        die "$name was not captured on $image"
    done | sort -u >"$work/$image.take"
  fi
  while IFS= read -r scene; do
    [[ -s $report/$scene.layout.txt && -s $report/$scene.actual.png ]] ||
      die "$image: $scene has no layout or no pixels in the report"
  done <"$work/$image.take"
done

for image in "${images[@]}"; do
  report=$from/visual-$image/visual-report
  goldens=$root/tests/visual/baselines/$image
  mkdir -p "$goldens"
  if [[ ${#only[@]} -eq 0 ]]; then
    for old in "$goldens"/*; do
      [[ -f $old ]] || continue
      file=$(basename "$old")
      scene=${file%.layout.txt}
      scene=${scene%.png}
      if ! grep -qxF "$scene" "$work/$image.take"; then
        rm "${old:?}"
        echo "$image: deleted $file: no capture of it in this run"
      fi
    done
  fi
  while IFS= read -r scene; do
    tr -d '\r' <"$report/$scene.layout.txt" >"$goldens/$scene.layout.txt"
    cp "$report/$scene.actual.png" "$goldens/$scene.png"
  done <"$work/$image.take"
  echo "$image: $(wc -l <"$work/$image.take" | tr -d ' ') goldens"
  if [[ -s $work/$image.missing ]]; then
    echo "$image: not captured (expected failures or broken), no golden: $(tr '\n' ' ' <"$work/$image.missing")"
  fi
done
