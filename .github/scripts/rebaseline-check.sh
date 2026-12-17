#!/usr/bin/env bash
# The rebaseline rule (docs/TESTING.md, "Changing a native golden"): a pull
# request changes what a gated scene looks like only with the `rebaseline`
# label and a report.
#
# Without the label, a pull request may not change a native golden
# (tests/visual/baselines/{macos-26,ubuntu-26.04,windows-2025}/); the
# native visual step fails on any difference it captures (ALUMINIUM_VISUAL_GATE=1).
# With the label (which never turns the gate off: the native step still
# compares captures with the goldens the pull request carries), its
# description must carry the report: a `## Rebaseline` section that links a CI run of this
# repository (https://github.com/<repo>/actions/runs/<id>) whose artifacts
# include the gated platforms' visual reports (visual-macos-26,
# visual-ubuntu-26.04: baseline, capture and diff per scene), and that
# names every scene whose golden it changes or whose capture differs, with
# or without its appearance (`gallery.forms` covers `.light` and `.dark`).
#
# Inputs (environment):
#   LABELS    the pull request's label names, one per line
#   BODY      its description
#   CHANGED   the paths it changes, one per line
#   MANIFEST  optional: a native report's manifest.txt, whose `changed
#             <scene>` lines are this run's differences (the native job)
#   REPO      owner/name, for the run link (default: $GITHUB_REPOSITORY)
#   GH        the gh command (default: gh); the tests give a fake one
#   ARTIFACTS the artifacts the linked run must hold, one per line
#             (default: visual-macos-26 and visual-ubuntu-26.04)
# Exit 0 when the rule holds, 1 when it does not (with ::error:: lines).
set -uo pipefail

REPO=${REPO:-${GITHUB_REPOSITORY:-lab255/aluminium}}
GH=${GH:-gh}
ARTIFACTS=${ARTIFACTS:-$'visual-macos-26\nvisual-ubuntu-26.04'}
NATIVE='^tests/visual/baselines/(macos-26|ubuntu-26\.04|windows-2025)/'

errors=0
error() { echo "::error::$*"; errors=$((errors + 1)); }

labelled=false
grep -qxF rebaseline <<<"${LABELS:-}" && labelled=true

# The scenes whose goldens this pull request changes, and those whose
# capture differs in this run: `<scene>` lines, sorted, unique.
golden_scenes=$(grep -E "$NATIVE" <<<"${CHANGED:-}" |
  sed -E -e 's#.*/##' -e 's/\.(png|layout\.txt)$//' | sort -u)
run_scenes=
if [[ -n ${MANIFEST:-} ]]; then
  [[ -f $MANIFEST ]] || { error "no manifest at $MANIFEST"; exit 1; }
  run_scenes=$(tr -d '\r' <"$MANIFEST" | sed -n 's/^changed //p' | sort -u)
fi

if [[ $labelled == false ]]; then
  if [[ -n $golden_scenes ]]; then
    error "native goldens change without the rebaseline label: $(tr '\n' ' ' <<<"$golden_scenes")"
    echo "Add the rebaseline label and the report (docs/TESTING.md, \"Changing a native golden\"), or drop the changes."
  else
    echo "rebaseline: no native golden changes, no label"
  fi
  exit $((errors > 0))
fi

# The `## Rebaseline` section: from its heading to the next `## `.
section=$(tr -d '\r' <<<"${BODY:-}" | awk '
  /^## / { inside = ($0 ~ /^## Rebaseline[[:space:]]*$/) ; next }
  inside { print }')
if [[ -z $section ]]; then
  error "the rebaseline label needs a \"## Rebaseline\" section in the pull request's description"
  exit 1
fi

# The report: a run of this repository with the gated platforms' reports.
runs=$(grep -oE "https://github\.com/${REPO//./\\.}/actions/runs/[0-9]+" <<<"$section" |
  sed 's#.*/##' | sort -u)
if [[ -z $runs ]]; then
  error "the Rebaseline section links no CI run of $REPO (https://github.com/$REPO/actions/runs/<id>)"
else
  reported=false
  for run in $runs; do
    if have=$($GH api "repos/$REPO/actions/runs/$run/artifacts" \
        --jq '.artifacts[] | select(.expired | not) | .name' 2>/dev/null); then
      missing=$(grep -vxF -f <(printf '%s\n' "$have") <<<"$ARTIFACTS" || true)
      if [[ -z $missing ]]; then
        reported=true
        echo "rebaseline: run $run holds the reports ($(tr '\n' ' ' <<<"$ARTIFACTS"))"
      else
        echo "rebaseline: run $run lacks $(tr '\n' ' ' <<<"$missing")"
      fi
    else
      echo "rebaseline: cannot read run $run's artifacts"
    fi
  done
  [[ $reported == true ]] ||
    error "no linked run holds the visual reports ($(tr '\n' ' ' <<<"$ARTIFACTS")): link the run whose report shows the change"
fi

# Every changed scene is named, by its full name or without its appearance.
named() {
  local scene=$1 base=${1%.light}
  base=${base%.dark}
  local token='(^|[^A-Za-z0-9.-])'
  grep -qE "${token}(${scene//./\\.}|${base//./\\.})([^A-Za-z0-9.-]|$)" <<<"$section"
}
while IFS= read -r scene; do
  [[ -n $scene ]] || continue
  named "$scene" || error "the Rebaseline section does not name $scene"
done < <(printf '%s\n%s\n' "$golden_scenes" "$run_scenes" | sort -u)

if ((errors == 0)); then
  echo "rebaseline: labelled, the report is linked and names every changed scene"
fi
exit $((errors > 0))
