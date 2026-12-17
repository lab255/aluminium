#!/usr/bin/env bash
# Table tests for ci-ok.sh and native-decision.sh, and a check that the
# workflow wires them so that ci-ok always runs.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
workflow="$here/../workflows/ci.yml"
failures=0
fail() { echo "FAIL: $*"; failures=$((failures + 1)); }

# needs <check> <native decision> <native> [msrv] [deny] [typescript] [bench]
#       [rebaseline]
needs() {
  jq -n --arg check "$1" --arg decision "$2" --arg native "$3" \
        --arg msrv "${4:-success}" --arg deny "${5:-success}" --arg ts "${6:-success}" \
        --arg bench "${7:-success}" --arg rebaseline "${8:-success}" '
    { check: { result: $check, outputs: (if $decision == "" then {} else { native: $decision } end) },
      native: { result: $native, outputs: {} },
      bench: { result: $bench, outputs: {} },
      msrv: { result: $msrv, outputs: {} },
      deny: { result: $deny, outputs: {} },
      typescript: { result: $ts, outputs: {} },
      rebaseline: { result: $rebaseline, outputs: {} } }'
}

# ok <name> <expected exit> <needs json>
ok() {
  local name=$1 want=$2 code
  NEEDS_JSON=$3 "$here/ci-ok.sh" >/dev/null 2>&1
  code=$?
  (( code == want )) || fail "ci-ok $name: exit $code, expected $want"
}

ok "all succeed"                          0 "$(needs success true success)"
ok "ready PR, native skipped"             1 "$(needs success true skipped)"
ok "quiet draft, native skipped"          0 "$(needs success false skipped)"
ok "quiet draft, native ran and passed"   0 "$(needs success false success)"
ok "quiet draft, check failed"            1 "$(needs failure false skipped)"
ok "no decision, native skipped"          1 "$(needs success '' skipped)"
ok "check cancelled, no decision"         1 "$(needs cancelled '' skipped)"
ok "native failed"                        1 "$(needs success true failure)"
ok "native cancelled"                     1 "$(needs success true cancelled)"
ok "native failed on a quiet draft"       1 "$(needs success false failure)"
ok "msrv failed"                          1 "$(needs success true success failure)"
ok "deny cancelled"                       1 "$(needs success true success success cancelled)"
ok "typescript skipped"                   1 "$(needs success true success success success skipped)"
ok "a job missing"                        1 "$(needs success true success | jq 'del(.deny)')"
ok "bench failed"                         1 "$(needs success true success success success success failure)"
ok "bench missing"                        1 "$(needs success true success | jq 'del(.bench)')"
ok "rebaseline rule failed"               1 "$(needs success true success success success success success failure)"
ok "rebaseline missing"                   1 "$(needs success true success | jq 'del(.rebaseline)')"
ok "not the needs object"                 1 "[]"
ok "empty"                                1 ""

# decide <name> <expected run> EVENT DRAFT LABELS CHANGED
decide() {
  local name=$1 want=$2 have
  have=$(EVENT=$3 DRAFT=$4 LABELS=$5 CHANGED=$6 "$here/native-decision.sh" 2>/dev/null)
  [[ $have == "run=$want" ]] || fail "decision $name: '$have', expected run=$want"
}

docs=$'docs/TESTING.md\nREADME.md'
backend=$'crates/aluminium-gtk/src/lib.rs\ndocs/x.md'
decide "push to main"                    true  push         ""    ""                 "$docs"
decide "ready PR"                        true  pull_request false ""                 "$docs"
decide "ready PR, unrelated label"       true  pull_request false $'docs\nwip'       "$docs"
decide "quiet draft"                     false pull_request true  ""                 "$docs"
decide "quiet draft, unrelated label"    false pull_request true  $'docs\nnative-ish' "$docs"
decide "draft, native label"             true  pull_request true  $'docs\nnative'    "$docs"
decide "draft touching a backend"        true  pull_request true  ""                 "$backend"
decide "draft touching the test kit"     true  pull_request true  "" "crates/aluminium-testkit/src/lib.rs"
decide "draft touching a list"           true  pull_request true  "" "tests/conformance/expected-fail/linux.txt"
decide "draft touching a visual baseline" true pull_request true  "" "tests/visual/baselines/macos-26/gallery.light.png"
decide "draft touching CI"               true  pull_request true  "" ".github/workflows/ci.yml"
decide "draft touching the core only"    false pull_request true  "" "crates/aluminium-core/src/lib.rs"
decide "draft touching a component"      true  pull_request true  "" "crates/aluminium-core/src/components/form.rs"
decide "draft touching a control"        true  pull_request true  "" $'docs/x.md\ncrates/aluminium-core/src/controls/button.rs'
decide "draft touching the theme"        true  pull_request true  "" "crates/aluminium-core/src/theme/kit.rs"
decide "draft touching a Rust example"   true  pull_request true  "" "examples/counter-rs/src/main.rs"
decide "draft touching a TS example"     true  pull_request true  "" "examples/todo.ts"
decide "draft touching a visual scene"   true  pull_request true  "" "tests/visual/scenes/counter.scenes"
decide "draft touching core layout only" false pull_request true  "" $'crates/aluminium-core/src/layout.rs\ncrates/aluminium-core/src/themes.rs'
decide "draft, nested examples dir"      false pull_request true  "" "docs/examples/counter.md"
decide "draft, components outside core"  false pull_request true  "" "crates/aluminium-ts/src/components/x.rs"

# The workflow: ci-ok runs whatever happened (no label or event filter),
# needs every required job, and no job filters on labels (a label event
# must never leave ci-ok skipped).
block=$(awk '/^  ci-ok:/{on=1; next} on && /^  [a-z]/{exit} on' "$workflow")
grep -qxF '    if: always()' <<<"$block" || fail "ci-ok's if: is not exactly always()"
grep -qxF '    needs: [check, native, bench, msrv, deny, typescript, rebaseline]' <<<"$block" \
  || fail "ci-ok does not need every required job"
grep -qF 'ci-ok.sh' <<<"$block" || fail "ci-ok does not run ci-ok.sh"
if grep -nE 'github\.event\.(label|action)' "$workflow"; then
  fail "the workflow filters on a label event"
fi
if grep -nE '^\s+types:.*labeled' "$workflow"; then
  fail "the workflow runs on label events"
fi

if (( failures )); then
  echo "$failures failure(s)"
  exit 1
fi
echo "ci-ok and native-decision: all cases pass"
