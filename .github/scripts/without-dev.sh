#!/usr/bin/env bash
# The build without dev mode, as a shipped binary may want it
# (docs/TYPESCRIPT.md, "Shipping without dev mode"): the four crates with the
# feature `dev` build and pass their tests without it, and nothing of dev
# mode is in what they build: not its script (dev.js), not the session
# (aluminium_capi::dev), not its C functions.
#
# The same search has to find all of that in the default build, which this
# leaves in target/debug, so it cannot pass by looking for the wrong thing.
set -euo pipefail

PACKAGES=(-p alu -p aluminium-js -p aluminium-capi -p aluminium-node)
OUT=${CARGO_TARGET_DIR:-target}/debug
case "$(uname -s)" in
  Darwin) exe='' lib=lib so=.dylib ;;
  Linux) exe='' lib=lib so=.so ;;
  *) exe=.exe lib='' so=.dll ;;
esac

SCRIPT='Turn dev mode on. Returns what the host drives it by'
SESSION='the session has an app already: make one for each'
fail=0

# look <yes|no> <file> <what> <text>: whether the text has to be in the file.
look() {
  local want=$1 file=$OUT/$2 what=$3 text=$4 got=no
  if [[ ! -f $file ]]; then
    echo "FAIL $file was not built"
    fail=1
    return
  fi
  if LC_ALL=C grep -qaF -- "$text" "$file"; then got=yes; fi
  if [[ $got == "$want" ]]; then
    echo "ok   $file: $what: $got"
  else
    echo "FAIL $file: $what: $got, want $want"
    fail=1
  fi
}

look_all() {
  look "$1" "alu$exe" 'dev.js' "$SCRIPT"
  look "$1" "alu$exe" 'the session' "$SESSION"
  look "$1" "${lib}aluminium_capi$so" 'the session' "$SESSION"
  look "$1" "${lib}aluminium_capi$so" 'the C functions' alu_dev_new
  look "$1" "${lib}aluminium_node$so" 'the session' "$SESSION"
}

# The crates of `package` that have the feature.
with_dev() {
  cargo tree --locked -e normal --prefix none -f '{p}|{f}' "$@" \
    | sed -nE 's/^([a-z-]+) [^|]*\|(.*,)?dev(,.*)?$/\1/p' | sort -u | tr '\n' ' '
}

# Each by itself: built together, one that turns `dev` on again for another
# would go unnoticed.
for package in alu aluminium-js aluminium-capi aluminium-node; do
  got=$(with_dev -p "$package" --no-default-features)
  usual=$(with_dev -p "$package")
  if [[ -n $got || $usual != *aluminium-capi* ]]; then
    echo "FAIL $package: dev in [$got] without default features, in [$usual] with them"
    fail=1
  else
    echo "ok   $package: dev in [$usual], and nowhere without default features"
  fi
done

cargo clippy "${PACKAGES[@]}" --no-default-features --all-targets --locked -- -D warnings
cargo test "${PACKAGES[@]}" --no-default-features --locked
# React without dev mode: what a shipped `alu` may be.
cargo clippy -p alu -p aluminium-js --no-default-features --features alu/react --all-targets --locked -- -D warnings
cargo test -p aluminium-js --no-default-features --features react --lib --locked
cargo build "${PACKAGES[@]}" --no-default-features --locked
look_all no
cargo build "${PACKAGES[@]}" --locked
look_all yes

exit $fail
