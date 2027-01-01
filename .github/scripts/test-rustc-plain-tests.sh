#!/usr/bin/env bash
# Self-test for rustc-plain-tests.rs: of an optimised package a library keeps
# its opt-level and a test program loses it, and nothing else changes.
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/rustc-plain-tests.XXXXXX") && [[ -d $work ]] || exit 1
trap 'rm -rf "$work"' EXIT
failures=0
fail() { echo "FAIL: $*" >&2; failures=$((failures + 1)); }
wrapper=$work/wrapper
rustc --edition 2021 -D warnings "$root/.github/rustc-plain-tests.rs" -o "$wrapper" || exit 1

# What it hands on, to a rustc that prints that and ends with 7.
printf '#!/bin/sh\nfor arg; do echo "[$arg]"; done\nexit 7\n' >"$work/rustc"
chmod +x "$work/rustc"
hands_on() { # what, expected arguments, arguments
  local what=$1 want=$2 got code
  shift 2
  got=$("$wrapper" "$work/rustc" "$@" 2>&1)
  code=$?
  [[ $code == 7 ]] || fail "$what: exit $code, not rustc's"
  [[ $(xargs <<<"$got") == "$want" ]] || fail "$what: $got"
}
flags=(-C opt-level=1 -C debug-assertions=on -C overflow-checks=on)
kept_all='[-C] [opt-level=1] [-C] [debug-assertions=on] [-C] [overflow-checks=on]'
kept='[-C] [debug-assertions=on] [-C] [overflow-checks=on]'
hands_on library "[--crate-type] [lib] [-C] [opt-level=1] $kept" --crate-type lib "${flags[@]}"
hands_on "test program" "$kept [--test] [a b]" "${flags[@]}" --test 'a b'
hands_on "test program of its own harness" "$kept [--cfg] [test]" "${flags[@]}" --cfg test
hands_on "the core's unit tests" "[--crate-name] [aluminium_core] $kept_all [--test]" \
  --crate-name aluminium_core "${flags[@]}" --test
hands_on "a test program of the core" "[--crate-name] [layout] $kept [--test]" --crate-name layout "${flags[@]}" --test
hands_on "test program without an opt-level" '[--test]' --test
hands_on probe '[-vV]' -vV

# A name that no crate has would change nothing, without a word.
names=$(sed -n 's/^const KEEP: .*= &\[\(.*\)\];$/\1/p' "$root/.github/rustc-plain-tests.rs" | tr -d '", ' )
[[ -n $names && -f $root/crates/${names//_/-}/src/lib.rs ]] || fail "KEEP names $names, which is no one library of ours"

refuses() { # arguments
  local said code
  said=$("$wrapper" "$work/rustc" "$@" 2>&1)
  code=$?
  [[ $code == 101 && $said == "error: rustc-plain-tests: "* ]] || fail "takes $*: exit $code, $said"
}
refuses @file
refuses --test -C opt-level=2
refuses --test -Copt-level=1
refuses --test -O
said=$("$wrapper" "$work/none" -vV 2>&1)
[[ $? == 101 && $said == *"cannot run"* ]] || fail "a rustc that is not there: $said"

# And as cargo calls it, with a rustc that notes its arguments.
mkdir -p "$work/p/src" "$work/p/tests"
cat >"$work/p/Cargo.toml" <<'T'
[package]
name = "p"
version = "0.0.0"
edition = "2021"
[[test]]
name = "own"
harness = false
[workspace]
T
echo 'pub fn f() -> bool { cfg!(debug_assertions) } #[test] fn unit() { assert!(f()); }' >"$work/p/src/lib.rs"
echo '#[test] fn outside() { assert!(p::f() && cfg!(debug_assertions)); }' >"$work/p/tests/outside.rs"
echo 'fn main() { assert!(p::f() && cfg!(debug_assertions)); }' >"$work/p/tests/own.rs"
printf '[profile.dev.package.p]\nopt-level = 1\n' >"$work/p/optimised.toml"
real=$(cd "$root" && rustc --print sysroot)/bin/rustc
printf '#!/bin/sh\necho "$*" >>"%s"\nexec "%s" "$@"\n' "$work/calls" "$real" >"$work/noting"
chmod +x "$work/noting"
(cd "$work/p" && RUSTC=$work/noting RUSTC_WORKSPACE_WRAPPER=$wrapper CARGO_TARGET_DIR=$work/target \
  cargo test --offline --config optimised.toml) >"$work/out" 2>&1 || { fail "cargo test"; cat "$work/out" >&2; }
built() { grep -E "crate-name $1 " "$work/calls" | grep -E -- "$2"; }
[[ $(built p '--crate-type lib' | grep -c 'opt-level=1') == 1 ]] || fail "the library is not optimised"
for test in 'p --test' 'outside --test' 'own --cfg test'; do
  call=$(built "${test%% *}" "${test#* }")
  [[ $(grep -c . <<<"$call") == 1 && $call != *opt-level* ]] || fail "$test: $call"
done

if ((failures)); then
  cat "$work/calls" >&2
  exit 1
fi
echo "rustc-plain-tests: all cases pass"
