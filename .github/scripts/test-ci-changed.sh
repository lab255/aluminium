#!/usr/bin/env bash
# Tests ci-changed.sh on a small repository, with a gh that prints a list.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/test-ci-changed.XXXXXX") && [[ -d $work ]] || exit 2
trap 'rm -rf "$work"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
failures=0

mkdir "$work/bin" "$work/repo"
cat >"$work/bin/gh" <<'GH'
#!/usr/bin/env bash
echo "$*" >>"$FAKE/asked"
left=$(cat "$FAKE/failures"); echo $((left - 1)) >"$FAKE/failures"
(( left > 0 )) && { echo "HTTP 502" >&2; exit 1; }
cat "$FAKE/answer"
GH
chmod +x "$work/bin/gh"

cd "$work/repo" || exit 2
git init -q -b main .
commit() { git add -A && git commit -q -m "$1" && git rev-parse HEAD; }
echo 0 >start; echo "a file that moves" >old; first=$(commit first)
echo 1 >one; one=$(commit one)
echo 2 >two; two=$(commit two)
git mv old new; echo 3 >three; head=$(commit three)
git checkout -q -b elsewhere "$first"; echo x >x; other=$(commit other)
git checkout -q main

run() { printf '{"status":"%s","conclusion":%s,"head_sha":"%s"}' "$1" "$2" "$3"; }
green() { run completed '"success"' "$1"; }
red() { run completed '"failure"' "$1"; }
cancelled() { run completed '"cancelled"' "$1"; }
this=$(run in_progress null "$head")
runs() { local IFS=,; echo "{\"workflow_runs\":[$*]}"; }

# expect <name> <exit> <paths> <answer> [times that gh fails first]
expect() {
  local have code=0
  echo "$4" >"$work/answer"; echo "${5:-0}" >"$work/failures"; : >"$work/asked"
  have=$(FAKE=$work PATH="$work/bin:$PATH" GITHUB_REPOSITORY=o/r RETRY_S=0 \
    "$here/ci-changed.sh" 2>"$work/said" | xargs; exit "${PIPESTATUS[0]}") || code=$?
  if [[ $code != "$2" || $have != "$3" ]]; then
    echo "FAIL: $1: exit $code '$have', expected exit $2 '$3'"; cat "$work/said"
    failures=$((failures + 1))
  fi
}

expect "the last run is green"        0 "new old three" "$(runs "$this" "$(green "$two")" "$(green "$one")")"
expect "a cancelled run in between"   0 "new old three two" "$(runs "$this" "$(cancelled "$two")" "$(green "$one")")"
expect "a red run in between"         0 "new old three two" "$(runs "$this" "$(red "$two")" "$(green "$one")")"
expect "both in between"              0 "new old one three two" \
  "$(runs "$this" "$(cancelled "$two")" "$(red "$one")" "$(green "$first")")"
expect "one still running"            0 "new old three two" "$(runs "$this" "$(run in_progress null "$two")" "$(green "$one")")"
expect "no answer"                    1 "" "$(runs "$(green "$two")")" 9
[[ $(wc -l <"$work/asked") -eq 3 ]] || { echo "FAIL: it does not ask three times"; failures=$((failures + 1)); }
expect "an answer at the second try"  0 "new old three" "$(runs "$(green "$two")")" 1
expect "an empty answer"              1 "" ""
expect "no JSON"                      1 "" "<html>"
expect "no runs"                      1 "" "$(runs)"
expect "none is green"                1 "" "$(runs "$this" "$(red "$two")" "$(cancelled "$one")")"
expect "not an ancestor"              1 "" "$(runs "$this" "$(green "$other")" "$(green "$one")")"
expect "a commit nobody has"          1 "" "$(runs "$(green 1234567890123456789012345678901234567890)")"
expect "nothing changed"              0 "" "$(runs "$this" "$(green "$head")")"

if (( failures )); then echo "$failures failure(s)"; exit 1; fi
echo "ci-changed: all cases pass"
