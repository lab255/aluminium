#!/usr/bin/env bash
# Self-test for apt-install.sh, against a fake sudo, timeout and apt-get.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/apt-install-test.XXXXXX") && [[ -d $work ]] || exit 1
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
printf '#!/usr/bin/env bash\nexec "$@"\n' >"$work/bin/sudo"
# The command's own exit, or 124 as when the time is up.
printf '#!/usr/bin/env bash\necho "limit $1" >>"$LOG"\nshift\nexec "$@"\n' >"$work/bin/timeout"
# Downloads fail $SLOW times.
cat >"$work/bin/apt-get" <<'FAKE'
#!/usr/bin/env bash
echo "$*" >>"$LOG"
if [[ " $* " == *" --download-only "* ]]; then
  (($(grep -c -- --download-only "$LOG") > SLOW)) || exit 124
fi
[[ $* != *"$BROKEN"* || " $* " == *" --download-only "* ]] || exit 100
FAKE
chmod +x "$work"/bin/*
failures=0
# case <name> <slow downloads> <expected exit> <expected downloads> <mirrors left> [broken package]
case_() {
  local code tries left
  export LOG="$work/log" SLOW=$2 BROKEN=${6:-none-such}
  : >"$LOG"
  printf 'http://azure.archive.ubuntu.com/ubuntu\nhttp://archive.ubuntu.com/ubuntu\n' >"$work/mirrors"
  PATH="$work/bin:$PATH" APT_MIRRORS="$work/mirrors" "$here/apt-install.sh" one two >"$work/out" 2>&1
  code=$?
  tries=$(grep -c -- --download-only "$LOG") left=$(($(wc -l <"$work/mirrors")))
  if [[ "$code $tries $left" != "$3 $4 $5" ]]; then
    echo "FAIL: $1: exit, downloads, mirrors are $code $tries $left, not $3 $4 $5" >&2
    failures=$((failures + 1))
  fi
  if ((code == 0)) && [[ $(tail -n 1 "$LOG") != "install -y --no-install-recommends one two" ]]; then
    echo "FAIL: $1: not installed" >&2
    failures=$((failures + 1))
  fi
}
case_ quick 0 0 1 2
case_ slow_once 1 0 2 1
case_ slow_twice 2 0 3 1
case_ never 9 1 3 1
case_ install_fails 0 100 1 2 two
if ((failures)); then exit 1; fi
echo "apt-install self-test: ok"
