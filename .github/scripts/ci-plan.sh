#!/usr/bin/env bash
# Decides what a CI run builds, and prints, for $GITHUB_OUTPUT:
#
#   oses=<JSON list>     the runner images `check` (and `native`) run on
#   ios=true             run iPad conformance in native (macos-26)
#   tests=<JSON list>    the parts of the `test` job on those images: each with
#                        its image (os), name (part) and the packages it
#                        tests
#   native=true|false    whether the native jobs run
#   bench=true|false     whether the benchmarks run
#   selftest=true|false  whether the benchmark check's 2x self-test runs
#   winui=true           run the WinUI packaging job: on every push to main,
#                        and on a pull request, a draft too, that changes alu,
#                        the WinUI crates or scripts, or ci.yml. What reaches
#                        it otherwise (Cargo.lock) is found on main
#   winui_content=true   run the cases of the WinUI preview: on a push to main
#                        and on a pull request, a draft too, that changes the
#                        preview, the line to it in aluminium-windows, what
#                        Node and Bun have for it, the
#                        job's scripts or ci.yml
#   winui_conformance=true  run the conformance scenarios on the WinUI
#                        preview: on every push to main, and on a pull
#                        request, a draft too, that changes the preview,
#                        aluminium-windows, the scenarios or what runs them,
#                        or ci.yml
#   captures=true        only for a dispatch with CAPTURES_ONLY: `check` only
#                        builds the visual runner, `native` only takes the
#                        captures, and ci-ok fails, as nothing was tested
#
# after a line on stderr saying why. Runner minutes are the scarce
# resource: macOS bills ten times Linux and a full run costs about 45 macOS
# minutes, so the full matrix runs only when its result is wanted.
#
#   push (main)            everything
#   workflow_dispatch      PLATFORMS (all, macos, windows or linux; default
#                          all) with its native job; no benchmarks
#   pull request, docs     nothing but the cheap jobs, when every change is
#                          under docs/ or a top-level *.md file
#   pull request, ready    everything (benchmarks only when code changes)
#   draft with `full-ci`   the same as ready
#   other drafts           check and test on Linux only: no macOS, no Windows, no
#                          benchmarks; and the native job, on Linux too, when
#                          the change reaches what GTK draws
#   plus `ios-simulator`   run the iPad suite if macOS native is already
#                          planned (pull requests only)
#
# The inputs are the pull request's current state (the workflow reads it
# from the API, so a re-run after labelling sees the label):
#
#   EVENT      the event name (pull_request, push, workflow_dispatch, ...)
#   DRAFT      true when the pull request is a draft
#   LABELS     its label names, one per line
#   CHANGED    the paths it changes, one per line; on a push, those since
#              main's last green run (ci-changed.sh)
#   CHANGED_UNKNOWN  true when ci-changed.sh cannot tell: whatever is decided
#              by files then runs
#   PLATFORMS  workflow_dispatch's platforms input
#   CAPTURES_ONLY  its captures_only input, true or false
set -uo pipefail

ALL='["macos-26","ubuntu-26.04","windows-2025"]'
LINUX='["ubuntu-26.04"]'
MACOS='["macos-26"]'

# One part that tests everything, except on Linux, which tests three more
# configurations: there three parts of about the same length. A part names the
# features that the rest of the workspace turns on (test-parts.sh).
tests() { # oses
  jq -c 'map(. as $os
    | if startswith("ubuntu") then
        {part: "gtk", packages: "-p aluminium-gtk --features aluminium-core/wire"},
        {part: "core", packages: "-p aluminium-core --features wire"},
        {part: "rest", packages: "--workspace --exclude aluminium-gtk --exclude aluminium-core"}
      else {part: "all", packages: "--workspace"} end
    | {os: $os} + .)' <<<"$1"
}

changes() { [[ ${CHANGED_UNKNOWN:-} == true ]] || grep -qE "$1" <<<"${CHANGED:-}"; }
# Code a benchmark measures, or the benchmark machinery.
code_changed() { changes '^(crates/|examples/|Cargo\.(toml|lock)$|\.github/)'; }
bench_changed() { changes '^(\.github/(scripts/(bench|test-bench)|workflows/)|crates/aluminium-testkit/benches/)'; }
winui_changed() { changes '^(crates/(alu|aluminium-winui-(setup|launch))/|\.github/scripts/winui-|\.github/workflows/ci\.yml$)'; }
content_changed() { changes '^(crates/aluminium-winui/(src|examples|runtime)/|crates/aluminium-winui-(sdk/src|setup/(src|pin))/|crates/aluminium-winui(-sdk)?/Cargo\.toml$|crates/aluminium-windows/src/win32/(line|content)\.rs$|crates/aluminium-capi/src/platform\.rs$|packages/aluminium-ts/(host/(winui|winui-stage|runner)\.js$|test/winui/)|packages/aluminium-(node|bun)/(main-native|ffi)\.js$|\.github/scripts/((test-)?run-winui-content\.sh|run-winui-hosts\.sh|let-programs-come-to-front\.ps1)$|\.github/workflows/ci\.yml$)'; }
# What GTK draws: the backend, the core, the test kit, the layout crate, the
# examples and scenes that are drawn, and the job itself. A list that is too
# short costs no more than finding it out on the ready pull request.
gtk_changed() { changes '^(crates/aluminium-(gtk|core|testkit)/(src/|tests/|build\.rs$|Cargo\.toml$)|vendor/taffy/|examples/|tests/(conformance|visual)/|\.github/workflows/ci\.yml$)'; }
conformance_changed() { changes '^(crates/aluminium-winui/(src|runtime)/|crates/aluminium-winui-(sdk/src|setup/(src|pin))/|crates/aluminium-(winui|winui-sdk|windows|testkit)/Cargo\.toml$|crates/aluminium-windows/src/|crates/aluminium-testkit/(src/|tests/conformance\.rs$)|tests/conformance/expected-fail/winui\.txt$|\.github/scripts/(minimise-runner-windows|let-programs-come-to-front)\.ps1$|\.github/workflows/ci\.yml$)'; }
docs_only() {
  [[ -n ${CHANGED:-} ]] && ! grep -vqE '^(docs/.*|[^/]+\.md)$' <<<"$CHANGED"
}

emit() { # oses native bench selftest reason
  echo "plan: oses=$1 native=$2 bench=$3 selftest=$4 ($5)" >&2
  printf 'tests=%s\n' "$(tests "$1")"
  printf 'oses=%s\nnative=%s\nbench=%s\nselftest=%s\n' "$1" "$2" "$3" "$4"
}

if [[ ${EVENT:-} == push ]] || { [[ ${EVENT:-} == pull_request ]] && winui_changed; }; then
  echo "plan: WinUI packaging" >&2
  echo "winui=true"
fi
if [[ ${EVENT:-} == push || ${EVENT:-} == pull_request ]] && content_changed; then
  echo "plan: WinUI content" >&2
  echo "winui_content=true"
fi
if [[ ${EVENT:-} == push ]] || { [[ ${EVENT:-} == pull_request ]] && conformance_changed; }; then
  echo "plan: WinUI conformance" >&2
  echo "winui_conformance=true"
fi

case ${EVENT:-} in
  push)
    emit "$ALL" true true true "a push to main"; exit 0 ;;
  workflow_dispatch)
    case ${PLATFORMS:-all} in
      ""|all)  emit "$ALL" true false false "dispatched, all platforms" ;;
      macos)   emit "$MACOS" true false false "dispatched, macOS only" ;;
      windows) emit '["windows-2025"]' true false false "dispatched, Windows only" ;;
      linux)   emit "$LINUX" true false false "dispatched, Linux only" ;;
      *) echo "::error::unknown platforms input: ${PLATFORMS}" >&2; exit 1 ;;
    esac
    if [[ ${CAPTURES_ONLY:-} == true ]]; then
      echo "plan: captures only, no gate" >&2
      echo "captures=true"
    fi
    exit 0 ;;
  pull_request) ;;
  *)
    emit "$ALL" true true true "${EVENT:-unknown event}: everything"; exit 0 ;;
esac

ios_requested() { grep -qxF ios-simulator <<<"${LABELS:-}"; }
if docs_only; then
  if ios_requested; then
    echo "::notice::iPad suite requested but not run. Docs-only changes have no macOS job. Apply ios-simulator to the pull request that changes the code." >&2
  fi
  emit '[]' false false false "a pull request that changes only docs"; exit 0
fi
full=
if [[ ${DRAFT:-} != true ]]; then
  full="ready for review"
elif grep -qxF full-ci <<<"${LABELS:-}"; then
  full="a draft with the full-ci label"
fi
if [[ -z $full ]]; then
  if ios_requested; then
    echo "::notice::iPad suite requested but not run. Mark the draft ready for review or add full-ci and re-run all jobs." >&2
  fi
  native=false
  if gtk_changed; then native=true; fi
  emit "$LINUX" "$native" false false \
    "a draft without the full-ci label: Linux only (add full-ci for the evidence run)"
  exit 0
fi
if ios_requested; then
  echo "plan: ios-simulator requested" >&2
  echo "ios=true"
fi
bench=false selftest=false
if code_changed; then bench=true; fi
if bench_changed; then selftest=true; fi
emit "$ALL" true "$bench" "$selftest" "$full"
