#!/usr/bin/env bash
# A runtime that was staged inside a crate's folder is not in the crate that
# is published. Leaves nothing behind. On any system.
set -euo pipefail
cd "$(dirname "$0")/../.."

# Only what this script made is deleted: mktemp makes a new folder or fails.
stray=
trap 'if [[ -n $stray ]]; then rm -rf "$stray"; fi' EXIT
for crate in alu aluminium-winui-setup; do
  stray=
  stray=$(mktemp -d "crates/$crate/winui-stray-XXXXXX")
  touch "$stray/resources.pri"
  cp crates/aluminium-winui-setup/tests/reference/app.manifest "$stray/a.rs"
  files=$(cargo package --locked --list --allow-dirty -p "$crate" | tr '\\' /)
  rm -rf "$stray"
  stray=
  if grep winui-stray <<< "$files"; then
    echo "::error::$crate would publish what was staged in its folder"; exit 1
  fi
  # And nothing that belongs to it is left out.
  while read -r file; do
    grep -qxF "${file#"crates/$crate/"}" <<< "$files" || {
      echo "::error::$crate would be published without $file"; exit 1; }
  done < <(git ls-files "crates/$crate" | grep -v '/tests/reference/\|/tests/.*/')
  echo "$crate: $(wc -l <<< "$files") files, nothing that was staged"
done
