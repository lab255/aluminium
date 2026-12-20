#!/usr/bin/env bash
# Table tests for rebaseline-check.sh, with a fake gh that knows two runs:
# 111 holds both gated reports, 222 only the macOS one.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/rebaseline-test.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
failures=0
fail() { echo "FAIL: $*"; failures=$((failures + 1)); }

cat >"$work/gh" <<'EOF'
#!/usr/bin/env bash
case "$2" in
  */runs/111/artifacts) printf 'visual-macos-26\nvisual-ubuntu-26.04\nvisual-windows-2025\n' ;;
  */runs/222/artifacts) printf 'visual-macos-26\n' ;;
  *) exit 1 ;;
esac
EOF
chmod +x "$work/gh"

printf 'revision abc\nscenes 2\ncaptured a.light\ncaptured b.dark\nchanged b.dark\n' >"$work/manifest"
printf 'revision abc\nscenes 1\ncaptured a.light\n' >"$work/clean"

run=https://github.com/lab255/aluminium/actions/runs
golden=tests/visual/baselines/macos-26/gallery.forms.light.png
layout=tests/visual/baselines/ubuntu-26.04/gallery.forms.dark.layout.txt
headless=tests/visual/baselines/headless-linux/gallery.forms.light.layout.txt

# check <name> <expected exit> <labels> <changed> <body> [manifest]
check() {
  local name=$1 want=$2 code out
  out=$(LABELS=$3 CHANGED=$4 BODY=$5 MANIFEST=${6:-} REPO=lab255/aluminium GH="$work/gh" \
    "$here/rebaseline-check.sh" 2>&1)
  code=$?
  (( code == want )) || fail "$name: exit $code, expected $want"$'\n'"$out"
}

section() { printf 'Summary\n\n## Rebaseline\n%s\n\n## Tests\nall green\n' "$1"; }

check "no label, no golden change"              0 "" "src/lib.rs" ""
check "no label, a headless baseline changes"   0 "" "$headless" ""
check "no label, a native golden changes"       1 "native" "$golden" ""
check "no label, a native layout changes"       1 "" "$layout" ""
check "no label, the run differs (gate's job)"  0 "" "src/lib.rs" "" "$work/manifest"
check "label, no section"                       1 rebaseline "$golden" "Summary only"
check "label, section without a run"            1 rebaseline "$golden" "$(section '- gallery.forms: why')"
check "label, a run of another repository"      1 rebaseline "$golden" \
  "$(section "https://github.com/other/repo/actions/runs/111 gallery.forms")"
check "label, a run without both reports"       1 rebaseline "$golden" \
  "$(section "$run/222"$'\n'"- gallery.forms: why")"
check "label, an unknown run"                   1 rebaseline "$golden" \
  "$(section "$run/333"$'\n'"- gallery.forms: why")"
check "label, report and the scene named"       0 rebaseline "$golden" \
  "$(section "Report: $run/111"$'\n'"- gallery.forms.light: why")"
check "label, the scene without its appearance" 0 rebaseline "$golden"$'\n'"$layout" \
  "$(section "$run/111"$'\n'"- gallery.forms: both appearances, why")"
check "label, one of two scenes unnamed"        1 rebaseline "$golden"$'\n'"$layout" \
  "$(section "$run/111"$'\n'"- gallery.forms.light: why")"
check "label, a longer name is not the scene"   1 rebaseline "$golden" \
  "$(section "$run/111"$'\n'"- gallery.forms-error.light: why")"
check "label, named only outside the section"   1 rebaseline "$golden" \
  "$(printf 'gallery.forms.light\n\n## Rebaseline\n%s/111\n' "$run")"
check "label, the run's difference unnamed"     1 rebaseline "" \
  "$(section "$run/111"$'\n'"- a.light")" "$work/manifest"
check "label, the run's difference named"       0 rebaseline "" \
  "$(section "$run/111"$'\n'"- b: why")" "$work/manifest"
check "label, nothing changed"                  0 rebaseline "" "$(section "$run/111")" "$work/clean"
check "label, CRLF description"                 0 rebaseline "$golden" \
  "$(section "$run/111"$'\r\n'"- gallery.forms.light: why" | sed 's/$/\r/')"
check "label, missing manifest file"            1 rebaseline "" "$(section "$run/111")" "$work/none"

if (( failures > 0 )); then
  echo "rebaseline-check: $failures failures"
  exit 1
fi
echo "rebaseline-check: all cases pass"
