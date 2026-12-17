#!/usr/bin/env bash
# Build the three-platform contact sheets (DESIGN_SYSTEM.md §9.3) from a CI
# run's native visual reports: one PNG per scene, a column per platform
# (macOS 26, Ubuntu 26.04 GNOME, Windows Server 2025) and a row per
# appearance, with an index (README.md) beside them.
#
#   tests/visual/contact-sheets.sh [options] <run id>     downloads with gh
#   tests/visual/contact-sheets.sh [options] --from <directory>
#                  already downloaded: <directory>/visual-<image>/visual-report/
#   tests/visual/contact-sheets.sh [options] --goldens
#                  from the committed goldens (tests/visual/baselines/<image>/)
#
#   --out <directory>  where the sheets go
#                      (default: docs/design/screens/wave5/contact-sheets)
#   --scenes <prefix>  the scenes: an example (gallery) or one scene
#                      (gallery.forms); repeatable. Default: the gallery
#                      and both showcases
#
# The output directory is replaced: it holds only what this run wrote.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
images=(macos-26 ubuntu-26.04 windows-2025)
titles=("macOS 26" "Ubuntu 26.04 (GNOME)" "Windows Server 2025")

usage() {
  sed -n '2,19s/^# \{0,1\}//p' "$0" >&2
  exit 2
}
die() {
  echo "contact-sheets: $*" >&2
  exit 1
}

from= run= goldens=false out=$root/docs/design/screens/wave5/contact-sheets scenes=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --from | --out | --scenes)
      [[ -n ${2-} ]] || usage
      case "$1" in
        --from) from=$2 ;;
        --out) out=$2 ;;
        --scenes) scenes+=("$2") ;;
      esac
      shift 2
      ;;
    --goldens)
      goldens=true
      shift
      ;;
    "" | -*) usage ;;
    *)
      [[ -z $run ]] || usage
      run=$1
      shift
      ;;
  esac
done
sources=0
[[ -n $from ]] && sources=$((sources + 1))
[[ -n $run ]] && sources=$((sources + 1))
[[ $goldens == true ]] && sources=$((sources + 1))
[[ $sources -eq 1 ]] || usage
[[ ${#scenes[@]} -gt 0 ]] || scenes=(gallery showcase-notes showcase-settings)

work=$(mktemp -d "${TMPDIR:-/tmp}/contact-sheets.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
if [[ -n $run ]]; then
  export GH_REPO=${GH_REPO:-lab255/aluminium}
  from=$work/reports
  for image in "${images[@]}"; do
    gh run download "$run" --name "visual-$image" --dir "$from/visual-$image" ||
      die "run $run has no visual-$image"
  done
  head=$(gh run view "$run" --json headSha --jq .headSha)
  source="Captured by CI run [$run](https://github.com/$GH_REPO/actions/runs/$run) (commit \`${head:0:12}\`)."
elif [[ $goldens == true ]]; then
  source="From the committed goldens at commit \`$(git -C "$root" rev-parse --short=12 HEAD)\` (\`tests/visual/baselines/<image>/\`)."
else
  source="From the reports in \`$from\`."
fi

columns=()
for i in "${!images[@]}"; do
  image=${images[$i]}
  if [[ $goldens == true ]]; then
    dir=$root/tests/visual/baselines/$image
  else
    dir=$from/visual-$image/visual-report
  fi
  [[ -d $dir ]] || die "$dir does not exist"
  columns+=(--column "${titles[$i]}=$dir")
done

(cd "$root" && cargo build --quiet -p aluminium-testkit --bin alu-visual)
tool=$(cd "$root" && cargo metadata --format-version 1 --no-deps | jq -r .target_directory)/debug/alu-visual
rm -rf "${out:?}"
"$tool" sheets --out "$out" --title "Contact sheets: the gallery and both showcases" \
  --source "$source" "${columns[@]}" "${scenes[@]}"
