#!/usr/bin/env bash
# Fail when a benchmark got slower than the threshold against a criterion
# baseline: run after `cargo bench ... -- --baseline <name>`, which writes
# target/criterion/<group>/<bench>/change/estimates.json.
#
#   bench-compare.sh [criterion dir] [threshold]
#
# A benchmark fails when the lower bound of the 95% confidence interval of
# its median's relative change is above the threshold, default 0.5 (+50%):
# slower by more than half, with confidence. Hosted runners vary by 10-30%
# between runs, and a doubling (+100%) must fail. Exits 0 when there is
# nothing to compare (the base branch had no benchmarks), printing why.
# bench-check.sh retries the run around this.
set -euo pipefail
dir="${1:-target/criterion}"
threshold="${2:-${ALUMINIUM_BENCH_THRESHOLD:-0.5}}"
python3 - "$dir" "$threshold" <<'PY'
import json, pathlib, sys
root, threshold = pathlib.Path(sys.argv[1]), float(sys.argv[2])
changes = sorted(root.glob("**/change/estimates.json"))
if not changes:
    print(f"bench-compare: no comparisons under {root} (no baseline to compare with); nothing to check")
    sys.exit(0)
failed = []
for path in changes:
    bench = path.parent.parent.relative_to(root)
    median = json.loads(path.read_text())["median"]
    change = median["point_estimate"]
    lo, hi = median["confidence_interval"]["lower_bound"], median["confidence_interval"]["upper_bound"]
    slower = lo > threshold
    verdict = "SLOWER" if slower else "ok"
    print(f"{str(bench):45} {change:+8.1%}  (95% CI {lo:+.1%} .. {hi:+.1%})  {verdict}")
    if slower:
        failed.append(str(bench))
if failed:
    print(f"bench-compare: {len(failed)} benchmark(s) slower than +{threshold:.0%} (CI lower bound): {', '.join(failed)}")
    sys.exit(1)
print(f"bench-compare: {len(changes)} benchmark(s) within +{threshold:.0%}")
PY
