#!/usr/bin/env bash
# The public `aluminium` crate's Linux features, as an app gets them.
# An app that depends on `aluminium` with its defaults (an example) gets
# the GTK backend with libadwaita and WebKitGTK; one that turns the
# defaults off gets neither, and can turn each back on alone. This reads
# Cargo's resolved features (`cargo tree`), so it builds nothing and runs
# on any host.
set -euo pipefail

TARGET=x86_64-unknown-linux-gnu
fail=0

# The native libraries one resolution links: `libadwaita` and `webkit`
# (the libadwaita and webkit6 crates), sorted.
gtk_features() {
  cargo tree --locked --target "$TARGET" -e normal --prefix none "$@" \
    | sed -n -e 's/^libadwaita v.*/libadwaita/p' -e 's/^webkit6 v.*/webkit/p' \
    | sort -u | tr '\n' ' '
}

expect() {
  local what=$1 want=$2
  shift 2
  local got
  got=$(gtk_features "$@")
  local missing=0
  for feature in libadwaita webkit; do
    local has=no
    [[ " $got " == *" $feature "* ]] && has=yes
    local should=no
    [[ " $want " == *" $feature "* ]] && should=yes
    if [[ $has != "$should" ]]; then
      missing=1
    fi
  done
  if [[ $missing == 1 ]]; then
    echo "FAIL $what: links [$got], want [$want]"
    fail=1
  else
    echo "ok   $what: links [$got]"
  fi
}

# An app on the defaults (every example depends on `aluminium` so).
expect "an app on aluminium's defaults (counter-rs)" "libadwaita webkit" -p counter-rs
expect "aluminium, defaults" "libadwaita webkit" -p aluminium
expect "aluminium, no default features" "" -p aluminium --no-default-features
expect "aluminium, adwaita only" "libadwaita" -p aluminium --no-default-features --features adwaita
expect "aluminium, webkit only" "webkit" -p aluminium --no-default-features --features webkit

exit $fail
