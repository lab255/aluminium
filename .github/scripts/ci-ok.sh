#!/usr/bin/env bash
# CI's aggregate result, the one check branch protection needs. Reads
# `toJSON(needs)` from NEEDS_JSON and passes only if every required job
# succeeded. The one exception: `native` may be skipped when `check`
# succeeded and decided it should not run (`check`'s `native` output is
# `false`, a quiet draft; see native-decision.sh). Anything else (a failure,
# a cancellation, a job skipped for any other reason, a job missing from
# `needs`) fails.
set -uo pipefail

REQUIRED=(check native bench msrv deny typescript rebaseline)

if [[ -z ${NEEDS_JSON:-} ]] || ! jq -e 'type == "object"' >/dev/null 2>&1 <<<"$NEEDS_JSON"; then
  echo "::error::NEEDS_JSON is not the needs object"
  exit 1
fi

result() { jq -r --arg job "$1" '.[$job].result // "missing"' <<<"$NEEDS_JSON"; }
decision=$(jq -r '.check.outputs.native // "none"' <<<"$NEEDS_JSON")

failed=0
for job in "${REQUIRED[@]}"; do
  have=$(result "$job")
  if [[ $have == success ]]; then
    echo "$job: success"
  elif [[ $job == native && $have == skipped && $decision == false && $(result check) == success ]]; then
    echo "$job: skipped, as check decided (a quiet draft)"
  else
    echo "::error::$job: $have (check's native decision: $decision)"
    failed=1
  fi
done
exit "$failed"
