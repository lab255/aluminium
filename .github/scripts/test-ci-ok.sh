#!/usr/bin/env bash
# Table tests for ci-ok.sh and ci-plan.sh, and a check that the
# workflow wires them so that ci-ok always runs.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
workflow="$here/../workflows/ci.yml"
failures=0
fail() { echo "FAIL: $*"; failures=$((failures + 1)); }

# needs <plan result> <oses> <native plan> <bench plan> <check> <native> [bench]
#       [msrv] [deny] [typescript] [rebaseline]
needs() {
  jq -n --arg plan "$1" --arg oses "$2" --arg pnative "$3" --arg pbench "$4" \
        --arg check "$5" --arg native "$6" --arg bench "${7:-success}" \
        --arg msrv "${8:-success}" --arg deny "${9:-success}" --arg ts "${10:-success}" \
        --arg rebaseline "${11:-success}" '
    { plan: { result: $plan,
              outputs: (if $plan == "success" then { oses: $oses, native: $pnative, bench: $pbench } else {} end) },
      check: { result: $check, outputs: {} },
      test: { result: $check, outputs: {} },
      native: { result: $native, outputs: {} },
      "macos-oldest": { result: $native, outputs: {} },
      bench: { result: $bench, outputs: {} },
      "bench-selftest": { result: "skipped", outputs: {} },
      msrv: { result: $msrv, outputs: {} },
      deny: { result: $deny, outputs: {} },
      typescript: { result: $ts, outputs: {} },
      rebaseline: { result: $rebaseline, outputs: {} },
      winui: { result: "skipped", outputs: {} },
      "winui-content": { result: "skipped", outputs: {} },
      "winui-conformance": { result: "skipped", outputs: {} } }'
}

# ok <name> <expected exit> <needs json>
ok() {
  local name=$1 want=$2 code
  NEEDS_JSON=$3 "$here/ci-ok.sh" >/dev/null 2>&1
  code=$?
  (( code == want )) || fail "ci-ok $name: exit $code, expected $want"
}

ALL='["macos-26","ubuntu-26.04","windows-2025"]'
LINUX='["ubuntu-26.04"]'
ok "full, all succeed"                    0 "$(needs success "$ALL" true true success success)"
ok "full, native skipped"                 1 "$(needs success "$ALL" true true success skipped)"
ok "full, bench skipped"                  1 "$(needs success "$ALL" true true success success skipped)"
ok "no bench planned, bench skipped"      0 "$(needs success "$ALL" true false success success skipped)"
ok "linux draft, native+bench skipped"    0 "$(needs success "$LINUX" false false success skipped skipped)"
ok "linux draft, check failed"            1 "$(needs success "$LINUX" false false failure skipped skipped)"
ok "linux draft, check skipped"           1 "$(needs success "$LINUX" false false skipped skipped skipped)"
ok "linux draft with native, succeeds"    0 "$(needs success "$LINUX" true false success success skipped | jq '."macos-oldest".result = "skipped"')"
for result in failure cancelled skipped; do
  ok "linux draft with native, $result"   1 "$(needs success "$LINUX" true false success "$result" skipped | jq '."macos-oldest".result = "skipped"')"
done
ok "captures only, all succeed"          1 "$(needs success "$ALL" true false success success skipped | jq '.plan.outputs.captures = "true"')"
ok "captures output empty"                0 "$(needs success "$ALL" true false success success skipped | jq '.plan.outputs.captures = ""')"
ok "docs only, all three skipped"         0 "$(needs success '[]' false false skipped skipped skipped)"
ok "docs only, msrv failed"               1 "$(needs success '[]' false false skipped skipped skipped failure)"
ok "plan failed, all skipped"             1 "$(needs failure '' '' '' skipped skipped skipped)"
ok "plan cancelled"                       1 "$(needs cancelled '' '' '' skipped skipped skipped)"
ok "native failed"                        1 "$(needs success "$ALL" true true success failure)"
ok "native cancelled"                     1 "$(needs success "$ALL" true true success cancelled)"
ok "iPad simulator failed"                1 "$(needs success "$ALL" true true success failure | jq '.plan.outputs.ios = "true"')"
ok "native skipped with iPad requested"   1 "$(needs success "$ALL" true true success skipped | jq '.plan.outputs.ios = "true"')"
ok "native failed where not planned"      1 "$(needs success "$LINUX" false false success failure skipped)"
ok "check failed, native skipped"         1 "$(needs success "$ALL" true true failure skipped)"
ok "msrv failed"                          1 "$(needs success "$ALL" true true success success success failure)"
ok "deny cancelled"                       1 "$(needs success "$ALL" true true success success success success cancelled)"
ok "typescript skipped"                   1 "$(needs success "$ALL" true true success success success success success skipped)"
ok "rebaseline rule failed"               1 "$(needs success "$ALL" true true success success success success success success failure)"
selftest() { jq --arg planned "$1" --arg result "$2" '.plan.outputs.selftest = $planned | ."bench-selftest".result = $result' \
  <<<"$(needs success "$ALL" true true success success)"; }
ok "bench self-test planned, succeeds"    0 "$(selftest true success)"
ok "bench self-test planned, failed"      1 "$(selftest true failure)"
ok "bench self-test planned, skipped"     1 "$(selftest true skipped)"
ok "bench self-test not planned"          0 "$(selftest false skipped)"
ok "bench self-test not planned, failed"  1 "$(selftest false failure)"
ok "bench self-test missing"              1 "$(selftest false skipped | jq 'del(."bench-selftest")')"
winui() { jq --arg planned "$1" --arg result "$2" '.plan.outputs.winui = $planned | .winui.result = $result' \
  <<<"$(needs success "$ALL" true true success success)"; }
ok "WinUI planned, succeeds"              0 "$(winui true success)"
ok "WinUI planned, failed"                1 "$(winui true failure)"
ok "WinUI planned, skipped"               1 "$(winui true skipped)"
ok "WinUI not planned, failed"            1 "$(winui '' failure)"
ok "WinUI missing"                        1 "$(winui '' skipped | jq 'del(.winui)')"
content() { jq --arg planned "$1" --arg result "$2" '.plan.outputs.winui_content = $planned | ."winui-content".result = $result' \
  <<<"$(needs success "$ALL" true true success success)"; }
ok "WinUI content planned, succeeds"      0 "$(content true success)"
ok "WinUI content planned, failed"        1 "$(content true failure)"
ok "WinUI content planned, skipped"       1 "$(content true skipped)"
ok "WinUI content not planned, failed"    1 "$(content '' failure)"
ok "WinUI content missing"                1 "$(content '' skipped | jq 'del(."winui-content")')"
conforms() { jq --arg planned "$1" --arg result "$2" '.plan.outputs.winui_conformance = $planned | ."winui-conformance".result = $result' \
  <<<"$(needs success "$ALL" true true success success)"; }
ok "WinUI conformance planned, succeeds"  0 "$(conforms true success)"
ok "WinUI conformance planned, failed"    1 "$(conforms true failure)"
ok "WinUI conformance planned, skipped"   1 "$(conforms true skipped)"
ok "WinUI conformance not planned, failed" 1 "$(conforms '' failure)"
ok "WinUI conformance missing"            1 "$(conforms '' skipped | jq 'del(."winui-conformance")')"
ok "only packaging planned, both skipped" 1 "$(winui true skipped | jq '."winui-content".result = "skipped"')"
# with_test <result>: a full run in which only `test` ended otherwise. A
# matrix has one result: failure or cancelled as soon as one part has it.
with_test() { jq --arg result "$1" '.test.result = $result' <<<"$(needs success "$ALL" true true success success)"; }
ok "test succeeds"                        0 "$(with_test success)"
ok "test failed"                          1 "$(with_test failure)"
ok "test cancelled"                       1 "$(with_test cancelled)"
ok "test skipped"                         1 "$(with_test skipped)"
ok "test missing"                         1 "$(with_test success | jq 'del(.test)')"
ok "linux draft, test failed"             1 "$(needs success "$LINUX" false false success skipped skipped | jq '.test.result = "failure"')"
ok "linux draft, test skipped"            1 "$(needs success "$LINUX" false false success skipped skipped | jq '.test.result = "skipped"')"
ok "docs only, test failed"               1 "$(needs success '[]' false false skipped skipped skipped | jq '.test.result = "failure"')"
# oldest <oses> <result>: a run with native jobs in which only the oldest macOS ended otherwise.
oldest() { jq --arg result "$2" '."macos-oldest".result = $result' <<<"$(needs success "$1" true true success success)"; }
ok "oldest macOS failed"                  1 "$(oldest "$ALL" failure)"
ok "oldest macOS skipped"                 1 "$(oldest "$ALL" skipped)"
ok "oldest macOS skipped, no macOS run"   0 "$(oldest '["windows-2025"]' skipped)"
ok "oldest macOS failed, no macOS run"    1 "$(oldest '["windows-2025"]' failure)"
ok "oldest macOS missing"                 1 "$(oldest "$ALL" success | jq 'del(."macos-oldest")')"
ok "a job missing"                        1 "$(needs success "$ALL" true true success success | jq 'del(.deny)')"
ok "bench missing"                        1 "$(needs success "$ALL" true true success success | jq 'del(.bench)')"
ok "plan missing"                         1 "$(needs success "$ALL" true true success success | jq 'del(.plan)')"
ok "not the needs object"                 1 "[]"
ok "empty"                                1 ""

# plan <name> <expected "oses native bench selftest"> EVENT DRAFT LABELS CHANGED [PLATFORMS]
#      [CAPTURES_ONLY]. Keep the names of optional outputs. The tests follow
#      from the images and are checked on their own.
plan() {
  local name=$1 want=$2 have
  have=$(EVENT=$3 DRAFT=$4 LABELS=$5 CHANGED=$6 PLATFORMS=${7:-} CAPTURES_ONLY=${8:-} "$here/ci-plan.sh" 2>/dev/null \
    | sed -E '/^tests=/d; s/^(oses|native|bench|selftest)=//' | paste -sd' ' -)
  [[ $have == "$want" ]] || fail "plan $name: '$have', expected '$want'"
}

# parts <name> <expected "os/part[packages] ..."> EVENT DRAFT CHANGED [PLATFORMS]
parts() {
  local name=$1 want=$2 have
  have=$(EVENT=$3 DRAFT=$4 LABELS='' CHANGED=$5 PLATFORMS=${6:-} "$here/ci-plan.sh" 2>/dev/null \
    | sed -n 's/^tests=//p' | jq -r '[.[] | "\(.os)/\(.part)[\(.packages)]"] | join(" ")')
  [[ $have == "$want" ]] || fail "tests $name: '$have', expected '$want'"
}
linux_parts="ubuntu-26.04/gtk[-p aluminium-gtk --features aluminium-core/wire] ubuntu-26.04/core[-p aluminium-core --features wire] ubuntu-26.04/rest[--workspace --exclude aluminium-gtk --exclude aluminium-core]"
parts "on main"        "macos-26/all[--workspace] $linux_parts windows-2025/all[--workspace]" push "" x
parts "on a draft"     "$linux_parts"                      pull_request true  Cargo.lock
parts "on Windows"     "windows-2025/all[--workspace]"     workflow_dispatch "" "" windows
parts "of docs only"   ""                                  pull_request false README.md

docs=$'docs/TESTING.md\nREADME.md'
core=$'crates/aluminium-core/src/lib.rs\ndocs/x.md'
backend=$'crates/aluminium-gtk/src/lib.rs'
benches=$'crates/aluminium-testkit/benches/rows.rs'
ci=$'.github/scripts/bench-check.sh'
plan "push to main"                  "winui=true winui_conformance=true $ALL true true true"            push              ""    ""              "$docs"
plan "dispatch, default"             "$ALL true false false"          workflow_dispatch ""    ""              ""
plan "dispatch, all"                 "$ALL true false false"          workflow_dispatch ""    ""              ""   all
plan "dispatch, windows"             '["windows-2025"] true false false' workflow_dispatch "" ""            ""   windows
plan "dispatch, macos"               '["macos-26"] true false false'  workflow_dispatch ""    ""              ""   macos
plan "dispatch, linux"               "$LINUX true false false"        workflow_dispatch ""    ""              ""   linux
plan "dispatch, windows, all of it"  '["windows-2025"] true false false' workflow_dispatch "" ""            ""   windows false
plan "dispatch, windows, captures"   '["windows-2025"] true false false captures=true' workflow_dispatch "" "" "" windows true
plan "captures only on a dispatch"   "$ALL true true false"           pull_request      false ""              "$core" "" true
plan "ready, docs only"              "[] false false false"           pull_request      false ""              "$docs"
plan "draft, docs only"              "[] false false false"           pull_request      true  ""              "$docs"
plan "ready, nested md is not docs"  "$ALL true true false"           pull_request      false ""              "crates/aluminium-core/README.md"
plan "ready, core change"            "$ALL true true false"           pull_request      false ""              "$core"
plan "ready, bench change"           "$ALL true true true"            pull_request      false ""              "$benches"
plan "ready, bench script"           "$ALL true true true"            pull_request      false ""              "$ci"
plan "ready, tests only"             "$ALL true false false"          pull_request      false ""              "tests/visual/scenes/x.scenes"
plan "draft, core change"            "$LINUX true false false"        pull_request      true  ""              "$core"
plan "draft, backend change"         "$LINUX true false false"        pull_request      true  ""              "$backend"
plan "draft, old native label"       "$LINUX false false false"       pull_request      true  native          Cargo.lock
plan "draft, full-ci label"          "$ALL true true false"           pull_request      true  $'x\nfull-ci'   "$backend"
plan "draft, full-ci-ish label"      "$LINUX true false false"        pull_request      true  "full-ci-ish"   "$backend"
plan "draft, no changes listed"      "$LINUX false false false"       pull_request      true  ""              ""
plan "ready, iPad"                   "ios=true $ALL true true false" pull_request false $'x\nios-simulator\ny' "$core"
plan "ready, iPad near miss"         "$ALL true true false" pull_request false ios-simulator-old "$core"
plan "draft, full and iPad"          "ios=true $ALL true true false" pull_request true $'full-ci\nios-simulator' "$core"
plan "draft, iPad"                   "$LINUX true false false" pull_request true ios-simulator "$core"
plan "docs only, iPad"               "[] false false false" pull_request false ios-simulator "$docs"
plan "draft, docs, full and iPad"    "[] false false false" pull_request true $'full-ci\nios-simulator' "$docs"
winui=crates/aluminium-winui-setup/pin/packages.txt
plan "draft, WinUI pin"              "winui=true winui_content=true winui_conformance=true $LINUX false false false" pull_request true "" "$winui"
plan "ready, WinUI launch script"    "winui=true $ALL true true false" pull_request false "" .github/scripts/winui-launch.ps1
for file in crates/alu/{src/main.rs,src/winui.rs,src/winui/windows.rs,Cargo.toml} \
  .github/scripts/winui-{apps.sh,reference.sh,launch.ps1} crates/aluminium-winui-launch/build.rs; do
  plan "draft, $file" "winui=true $LINUX false false false" pull_request true "" "$file"
done
plan "draft, ci.yml" "winui=true winui_content=true winui_conformance=true $LINUX true false false" pull_request true "" .github/workflows/ci.yml
for file in crates/aluminium-winui/{src/lib.rs,src/kinds/slider.rs,runtime/app.manifest,Cargo.toml} \
  crates/aluminium-winui-sdk/{src/main.rs,Cargo.toml} crates/aluminium-windows/src/win32/{line,content}.rs \
  .github/scripts/let-programs-come-to-front.ps1; do
  plan "draft, $file" "winui_content=true winui_conformance=true $LINUX false false false" pull_request true "" "$file"
done
for file in crates/aluminium-windows/{src/win32/app.rs,Cargo.toml} .github/scripts/minimise-runner-windows.ps1; do
  plan "draft, $file" "winui_conformance=true $LINUX false false false" pull_request true "" "$file"
done
# GTK runs these too.
for file in crates/aluminium-testkit/{src/{conformance,examples/mod}.rs,tests/conformance.rs,Cargo.toml} tests/conformance/expected-fail/winui.txt; do
  plan "draft, $file" "winui_conformance=true $LINUX true false false" pull_request true "" "$file"
done
for file in crates/aluminium-winui/examples/support/desk.rs \
  crates/aluminium-capi/src/platform.rs packages/aluminium-ts/{host/{winui,winui-stage,runner}.js,test/winui/app.mjs} \
  packages/aluminium-node/main-native.js packages/aluminium-bun/{main-native,ffi}.js \
  .github/scripts/{run-winui-hosts.sh,{,test-}run-winui-content.sh}; do
  plan "draft, $file" "winui_content=true $LINUX false false false" pull_request true "" "$file"
done
plan "draft, WinUI setup"            "winui=true winui_content=true winui_conformance=true $LINUX false false false" pull_request true "" crates/aluminium-winui-setup/src/stage.rs
plan "draft, WinUI setup's notes"    "winui=true $LINUX false false false" pull_request true "" crates/aluminium-winui-setup/tests/reference/differences.txt
plan "push, WinUI preview"           "winui=true winui_content=true winui_conformance=true $ALL true true true" push "" "" crates/aluminium-winui/src/lib.rs
CHANGED_UNKNOWN=true plan "push, changes unknown" "winui=true winui_content=true winui_conformance=true $ALL true true true" push "" "" ""
CHANGED_UNKNOWN=false plan "push, changes known" "winui=true winui_conformance=true $ALL true true true" push "" "" "$core"
plan "draft, the preview's notes"    "$LINUX false false false" pull_request true "" crates/aluminium-winui/README.md
plan "draft, another list"           "$LINUX true false false" pull_request true "" tests/conformance/expected-fail/windows.txt
plan "draft, not WinUI's"            "$LINUX true false false" pull_request true "" $'Cargo.lock\ncrates/aluminium-core/src/lib.rs'
for file in crates/aluminium-gtk/{src/lib.rs,tests/native.rs,Cargo.toml} crates/aluminium-core/src/layout.rs \
  crates/aluminium-testkit/{tests/visual.rs,build.rs} vendor/taffy/src/lib.rs \
  examples/gallery-rs/src/main.rs tests/conformance/expected-fail/linux.txt tests/visual/scenes/x.scenes; do
  plan "draft, $file" "$LINUX true false false" pull_request true "" "$file"
done
for file in crates/aluminium-{macos,ios,js}/src/lib.rs crates/aluminium-testkit/benches/rows.rs \
  crates/aluminium-gtk/README.md packages/aluminium-ts/index.js Cargo.lock .github/scripts/ci-plan.sh; do
  plan "draft, $file" "$LINUX false false false" pull_request true "" "$file"
done
plan "dispatch ignores WinUI files"  "$ALL true false false" workflow_dispatch "" "" "$winui"
plan "push ignores iPad label"       "winui=true winui_conformance=true $ALL true true true" push "" ios-simulator "$core"
plan "dispatch ignores iPad label"   "$ALL true false false" workflow_dispatch "" ios-simulator ""

# Notices go to the log. Only the plan itself goes to GITHUB_OUTPUT.
notice() {
  EVENT=pull_request DRAFT=$1 LABELS=$2 CHANGED=$3 "$here/ci-plan.sh" 2>&1 >/dev/null
}
[[ $(notice true ios-simulator "$core") == *"::notice::iPad suite requested but not run"*"full-ci"* ]] \
  || fail "missing iPad notice for a draft"
[[ $(notice false ios-simulator "$docs") == *"::notice::iPad suite requested but not run"*"Docs-only"* ]] \
  || fail "missing iPad notice for docs"
[[ $(notice true "" "$core") != *"::notice::"* ]] || fail "iPad notice without a request"
[[ $(notice false ios-simulator "$core") != *"::notice::"* ]] || fail "iPad notice for a planned run"
if EVENT=workflow_dispatch PLATFORMS=bsd "$here/ci-plan.sh" >/dev/null 2>&1; then
  fail "plan accepted an unknown platform"
fi

# Device names repeat. Pick by numeric version, then prefer the default
# model. A runner without a usable iPad must fail, even if it has phones.
devices='{"devices":{
  "com.apple.CoreSimulator.SimRuntime.iOS-26-9":[
    {"name":"iPad Pro 11-inch (M5)","isAvailable":true,"udid":"older"}],
  "com.apple.CoreSimulator.SimRuntime.iOS-26-10":[
    {"name":"iPad Pro 11-inch (M5)","isAvailable":true,"udid":"wanted"},
    {"name":"iPad mini","isAvailable":true,"udid":"other"}],
  "com.apple.CoreSimulator.SimRuntime.iOS-27-0":[
    {"name":"iPad Air","isAvailable":false,"udid":"unavailable"},
    {"name":"iPhone 17","isAvailable":true,"udid":"phone"}],
  "com.apple.CoreSimulator.SimRuntime.iOS-16-4":[
    {"name":"iPad Air","isAvailable":true,"udid":"too-old"}]
}}'
device() { jq -er -f "$here/ios-simulator.jq"; }
[[ $(device <<<"$devices") == wanted ]] || fail "iPad selection"
unusable=$(jq '.devices |= with_entries(select(.key | contains("iOS-26-") | not))' <<<"$devices")
if reason=$(device <<<"$unusable" 2>&1); then
  fail "accepted a runner without a usable iPad"
elif [[ $reason != *"No available iPad simulator"* ]]; then
  fail "missing iPad diagnostic: $reason"
fi

# The workflow: ci-ok runs whatever happened (no label or event filter),
# needs every required job, and no job filters on labels (a label event
# must never leave ci-ok skipped).
block=$(awk '/^  ci-ok:/{on=1; next} on && /^  [a-z]/{exit} on' "$workflow")
grep -qxF '    if: always()' <<<"$block" || fail "ci-ok's if: is not exactly always()"
grep -qxF '    needs: [plan, check, test, native, macos-oldest, bench, bench-selftest, msrv, deny, typescript, rebaseline, winui, winui-content, winui-conformance]' <<<"$block" \
  || fail "ci-ok does not need every required job"
# Every job of the workflow is needed, a new one too, and ci-ok.sh asks for
# each.
jobs=$(awk '/^jobs:/{on=1; next} on && /^  [a-z][a-z_-]*:$/{sub(":", ""); print $1}' "$workflow")
for job in $jobs; do
  [[ $job == ci-ok ]] && continue
  grep -qE "needs: \[(.*, )?$job[],]" <<<"$block" || fail "ci-ok does not need $job"
  grep -qE "^REQUIRED=\((.* )?$job[ )]" "$here/ci-ok.sh" || fail "ci-ok.sh does not require $job"
done
# Linux's three other configurations are tested, each in one part, and a test
# that fails is never waved through.
test_job=$(awk '/^  test:/{on=1; next} on && /^  [a-z]/{exit} on' "$workflow")
for run in 'cargo test --config "$OPTIMISED" -p aluminium-gtk --no-default-features --locked' \
  'cargo test --config "$OPTIMISED" -p aluminium-core --features wire --locked' '.github/scripts/without-dev.sh' \
  'cargo test --config "$OPTIMISED" "${packages[@]}" --locked'; do
  grep -qF -- "$run" <<<"$test_job" || fail "the test job does not run: $run"
done
[[ $(grep -oE "cancelled\(\) && matrix.part == '[a-z]+'" <<<"$test_job" | cut -d"'" -f2 | xargs) == "gtk core core" ]] \
  || fail "the three configurations are not in the parts gtk, core and core"
# Only main saves the cache, and only at the end: it must not run out of time.
check_job=$(awk '/^  check:/{on=1; next} on && /^  [a-z]/{exit} on' "$workflow")
grep -qxF "    timeout-minutes: \${{ github.ref == 'refs/heads/main' && 75 || 45 }}" <<<"$check_job" \
  || fail "check has no more time on main than on a pull request"
# `test` optimises our crates and nothing else, and leaves the stack's depth to
# `check`, which optimises nothing.
if grep -vE '^(#.*|\[profile\.dev\.package\.[a-z-]+\]|opt-level = 1)?$' "$here/../optimised-tests.toml"; then
  fail "optimised-tests.toml sets more than opt-level"
fi
# cargo ignores a name that no package has. Ours have no source in the lock file.
ours=$(awk -F'"' '/^name = /{name = $2} /^source = /{name = ""} /^$/{if (name) print name; name = ""} END{if (name) print name}' \
  "$here/../../Cargo.lock")
optimised=$(sed -n 's/^\[profile\.dev\.package\.\(.*\)\]$/\1/p' "$here/../optimised-tests.toml")
[[ -n $optimised ]] || fail "optimised-tests.toml names no package"
for package in $optimised; do
  grep -qxF "$package" <<<"$ours" || fail "optimised-tests.toml names $package, which is no package of ours"
done
grep -qxF '      ALUMINIUM_STACK_DEPTH: skip' <<<"$test_job" || fail "the test job measures the stack of optimised code"
grep -qxF '        run: cargo test -p aluminium-testkit --test stack_depth --locked' <<<"$check_job" \
  || fail "the check job does not measure the stack"
if grep -nE 'optimised|OPT_LEVEL|ALUMINIUM_STACK_DEPTH' <<<"$check_job"; then fail "the check job optimises"; fi
if grep -nE '^[^#]*continue-on-error:' "$workflow"; then fail "a job or step may fail unseen"; fi
# A push plans for everything since main's last green run, and for all of it
# when that is not known. That needs the history.
plan_job=$(awk '/^  plan:/{on=1; next} on && /^  [a-z]/{exit} on' "$workflow")
for line in 'if ! CHANGED=$(.github/scripts/ci-changed.sh); then CHANGED_UNKNOWN=true; fi' \
  "fetch-depth: \${{ github.event_name == 'push' && '0' || '2' }}" \
  'export EVENT DRAFT LABELS CHANGED CHANGED_UNKNOWN PLATFORMS CAPTURES_ONLY'; do
  grep -qF -- "$line" <<<"$plan_job" || fail "the plan job has no: $line"
done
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
echo "ci-ok and ci-plan: all cases pass"
