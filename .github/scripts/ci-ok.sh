#!/usr/bin/env bash
# CI's aggregate result, the one check branch protection needs. Reads
# `toJSON(needs)` from NEEDS_JSON and passes only if every required job
# succeeded. `plan` (ci-plan.sh) decides what a run builds, so a job may be
# skipped only where the plan said so: `check` and `test` when its list of
# runner images is empty (a docs-only pull request), `native` when the plan's
# `native` is false, `macos-oldest` then and when no macOS image is in the
# list, `bench` when its `bench` is false, `bench-selftest` unless its
# `selftest` is true, and `winui`, `winui-content` and
# `winui-conformance` unless its `winui`, `winui_content` or
# `winui_conformance` is true. Anything else
# (a failure, a cancellation, a job skipped for any other reason, a job
# missing from `needs`, no plan) fails. So does a captures-only dispatch,
# whatever its jobs say: they tested nothing.
set -uo pipefail

REQUIRED=(plan check test native macos-oldest bench bench-selftest msrv deny typescript rebaseline winui winui-content winui-conformance)

if [[ -z ${NEEDS_JSON:-} ]] || ! jq -e 'type == "object"' >/dev/null 2>&1 <<<"$NEEDS_JSON"; then
  echo "::error::NEEDS_JSON is not the needs object"
  exit 1
fi

result() { jq -r --arg job "$1" '.[$job].result // "missing"' <<<"$NEEDS_JSON"; }
plan() { jq -r --arg key "$1" '.plan.outputs[$key] // "none"' <<<"$NEEDS_JSON"; }

planned=false
[[ $(result plan) == success ]] && planned=true
may_skip() {
  $planned || return 1
  case $1 in
    check|test)  [[ $(plan oses) == "[]" ]] ;;
    native) [[ $(plan native) == false ]] ;;
    macos-oldest) [[ $(plan native) == false || $(plan oses) != *macos* ]] ;;
    bench)  [[ $(plan bench) == false ]] ;;
    bench-selftest) [[ $(plan selftest) != true ]] ;;
    winui)  [[ $(plan winui) != true ]] ;;
    winui-content) [[ $(plan winui_content) != true ]] ;;
    winui-conformance) [[ $(plan winui_conformance) != true ]] ;;
    *)      return 1 ;;
  esac
}

failed=0
if [[ $(plan captures) == true ]]; then
  echo "::error::captures only: this run took native captures and tested nothing, so it is no gate. It fails here on purpose; the captures are in its visual-<image> artifacts."
  failed=1
fi
for job in "${REQUIRED[@]}"; do
  have=$(result "$job")
  if [[ $have == success ]]; then
    echo "$job: success"
  elif [[ $have == skipped ]] && may_skip "$job"; then
    echo "$job: skipped, as planned"
  else
    echo "::error::$job: $have (plan: oses=$(plan oses) native=$(plan native) bench=$(plan bench) winui=$(plan winui) winui_content=$(plan winui_content) winui_conformance=$(plan winui_conformance))"
    failed=1
  fi
done
exit "$failed"
