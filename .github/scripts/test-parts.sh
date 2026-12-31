#!/usr/bin/env bash
# Each Linux part of the `test` job (ci-plan.sh lists them) must build our
# crates with the features that `cargo test --workspace` gives them. Cargo
# joins the features of the packages it is asked for, so a part with fewer
# packages can lose one that another crate turns on, and with it the tests
# behind it, without a failure anywhere: aluminium-core alone has no `wire`,
# which aluminium-testkit, -capi and -node ask for.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."

# Our crates with their features, one a line, as cargo resolves them for "$@".
ours() {
  cargo tree --color never --locked --target x86_64-unknown-linux-gnu -e normal,build,dev \
    --prefix none -f '{p}|{f}' "$@" | sed -n 's/ (\*)$//; s# (/[^)]*)|#|#p' | sort -u
}

whole=$(ours --workspace)
[[ $(grep -c '^aluminium-core ' <<<"$whole") == 1 ]] || { echo "FAIL: aluminium-core is not in the workspace's tree once"; exit 1; }
status=0 seen=0
while IFS=$'\t' read -r part packages; do
  seen=$((seen + 1))
  read -r -a args <<<"$packages"
  own=$(ours "${args[@]}")
  [[ -n $own ]] || { echo "FAIL: part $part ($packages) has none of our crates"; exit 1; }
  other=$(comm -13 <(echo "$whole") - <<<"$own")
  if [[ -n $other ]]; then
    echo "FAIL: part $part ($packages) builds these with other features than the whole workspace:"
    while IFS='|' read -r crate features; do
      echo "  $crate: '$features', in the workspace '$(grep -F "$crate|" <<<"$whole" | cut -d'|' -f2)'"
    done <<<"$other"
    status=1
  fi
done < <(EVENT=workflow_dispatch PLATFORMS=linux "$here/ci-plan.sh" 2>/dev/null | sed -n 's/^tests=//p' | jq -r '.[] | [.part, .packages] | @tsv')
(( seen == 3 )) || { echo "FAIL: $seen Linux parts, expected 3"; exit 1; }
(( status )) || echo "test parts: every one builds our crates as the whole workspace does"
exit $status
