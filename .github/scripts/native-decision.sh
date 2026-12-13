#!/usr/bin/env bash
# Decides whether CI's native jobs run, and prints `run=true` or `run=false`
# (for $GITHUB_OUTPUT) after a line saying why.
#
# They always run, except on a draft pull request that neither has the
# `native` label nor changes a backend, the test kit, the conformance lists,
# the visual baselines or scenes, CI, or what the visual report shows (the
# core's components, controls and theme, and the examples): every pull
# request that touches a backend, a component or an example gets a visual
# report from all three platforms (WS-7 Phase D). The inputs are the pull request's current state (the workflow reads
# it from the API, so re-running a job after labelling sees the label):
#
#   EVENT    the event name (pull_request, push, ...)
#   DRAFT    true when the pull request is a draft
#   LABELS   its label names, one per line
#   CHANGED  the paths it changes, one per line
set -uo pipefail

decide() {
  if [[ ${EVENT:-} != pull_request ]]; then
    echo "not a pull request (${EVENT:-unknown event})"; return 0
  fi
  if [[ ${DRAFT:-} != true ]]; then
    echo "ready for review"; return 0
  fi
  if grep -qxF native <<<"${LABELS:-}"; then
    echo "a draft with the native label"; return 0
  fi
  if grep -qE '^(crates/aluminium-(macos|windows|gtk|testkit)/|tests/(conformance|visual)/|\.github/)' \
       <<<"${CHANGED:-}"; then
    echo "a draft that changes what the native jobs test"; return 0
  fi
  if grep -qE '^(crates/aluminium-core/src/(components|controls|theme)/|examples/)' \
       <<<"${CHANGED:-}"; then
    echo "a draft that changes a component, a control, the theme or an example (visual report)"
    return 0
  fi
  echo "a draft that neither has the native label nor changes a backend, the test kit, CI," \
       "a component, a control, the theme or an example"
  return 1
}

if reason=$(decide); then run=true; else run=false; fi
echo "native jobs run: $run ($reason)" >&2
echo "run=$run"
