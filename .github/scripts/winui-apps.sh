#!/usr/bin/env bash
# Two apps of one Cargo workspace that both ship WinUI's runtime
# (docs/WINUI.md): they share target/debug, so neither may take from the
# other, and cargo has to bring back what is gone. On Windows.
#
#   winui-apps.sh <folder of its own, which it deletes at the end>
set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
work=$(cd "$1" && pwd)/two-apps
trap 'rm -rf "$work"' EXIT
rm -rf "$work"
mkdir -p "$work"
setup=$(cygpath -m "$repo/crates/aluminium-winui-setup")

fail() { echo "::error::winui-apps: $*"; exit 1; }

cat > "$work/Cargo.toml" <<EOF
[workspace]
members = ["one", "two", "three", "setup"]
resolver = "2"
# For the copy of the setup crate.
[workspace.package]
version = "0.9.9"
edition = "2021"
license = "MIT"
repository = "https://example.com"
rust-version = "1.85"
EOF
# The versions of the repository's lock file.
cp "$repo/Cargo.lock" "$work/"
# The third app is of another version of Aluminium, whose pin has one language
# less.
mkdir "$work/setup"
cp -r "$setup/"{Cargo.toml,src,pin,tests} "$work/setup/"
gone=zh-TW/Microsoft.UI.Xaml.Phone.dll.mui
for list in files sha256; do
  grep -vF "$gone" "$setup/pin/$list.txt" > "$work/setup/pin/$list.txt"
  test "$(wc -l < "$work/setup/pin/$list.txt")" -lt "$(wc -l < "$setup/pin/$list.txt")" || fail "no $gone"
done
for app in one two three; do
  crate=$setup
  if [[ $app == three ]]; then crate=../setup; fi
  mkdir -p "$work/$app/src"
  cat > "$work/$app/Cargo.toml" <<EOF
[package]
name = "$app"
version = "0.0.0"
edition = "2021"
[dependencies]
aluminium-winui-setup = { path = "$crate", default-features = false }
[build-dependencies]
aluminium-winui-setup = { path = "$crate" }
EOF
  cat > "$work/$app/src/main.rs" <<EOF
fn main() {
    if let Err(why) = aluminium_winui_setup::check() {
        eprintln!("$app: {why}");
        std::process::exit(3);
    }
    println!("$app: the runtime is there");
}
EOF
done
# One has a manifest of its own, the other has none.
cp "$repo/crates/aluminium-winui-setup/tests/reference/app.manifest" "$work/one/"
cat > "$work/one/build.rs" <<'EOF'
fn main() {
    let setup = aluminium_winui_setup::Setup::new().accept_microsoft_licence();
    setup.manifest("app.manifest").run();
}
EOF
cat > "$work/two/build.rs" <<'EOF'
fn main() {
    aluminium_winui_setup::Setup::new().accept_microsoft_licence().run();
}
EOF
cp "$work/two/build.rs" "$work/three/"

cd "$work"
unset CARGO_TARGET_DIR
there=target/debug
whole() { # what was done
  local file
  for app in one two; do "$there/$app.exe" || fail "$1: $app does not find its runtime"; done
  while read -r file; do
    if [[ $file == "#"* ]]; then continue; fi
    test -f "$there/${file%$'\r'}" || fail "$1: $file is on the list and not there"
  done < "$there/winui-files.txt"
  cmp -s "$there/winui-files.txt" list || fail "$1: the list changed"
  echo "$1: whole, $(grep -vc "^#" list) files on the list"
}

cargo build -p one -p two
cp "$there/winui-files.txt" list
test "$(grep -c '\.mui' list)" -gt 100 || fail "not every language is there"
whole "both built"

# A build with nothing to do runs no build script: they would read 58 MB.
cargo build -v -p one -p two 2> again.log || { cat again.log; fail "the second build"; }
if grep -E 'Running .*build-script-build' again.log; then
  fail "a second build ran the build scripts again"
fi
echo "a second build runs nothing"

rm "$there/CoreMessagingXP.dll" "$there/de-DE/Microsoft.ui.xaml.dll.mui"
cargo build -p one
whole "two files deleted, one app built"

printf '?' > "$there/resources.pri"
cargo build -p two
whole "resources.pri overwritten, the other app built"

cargo clean -p one
test -f "$there/CoreMessagingXP.dll" || fail "cargo clean -p took the runtime"
cargo build -p one -p two
whole "one app cleaned and built again"

rm "$there/winui-files.txt"
cargo build -p one
whole "the list deleted, one app built"

# Two versions of Aluminium in one folder: each app that is built has its own
# files, and cargo says so.
cargo build -p three 2> three.log || { cat three.log; fail "the third app"; }
grep -E 'three@.*had the files of Windows App SDK .*replaced by those of' three.log \
  || { cat three.log; fail "nothing said that another pin's files were replaced"; }
"$there/three.exe" || fail "three does not find its runtime"
test ! -e "$there/$gone" || fail "$gone is not of the third app's pin"
cargo build -p one 2> one.log || { cat one.log; fail "the first app again"; }
grep -F 'had the files of' one.log || { cat one.log; fail "one did not stage its own again"; }
whole "another version's app built, and one again"

# A build for docs.rs stages nothing, and the one after it does.
DOCS_RS=1 CARGO_TARGET_DIR=docs cargo build -p two
test ! -e docs/debug/winui-files.txt || fail "staged for docs.rs"
CARGO_TARGET_DIR=docs cargo build -p two
test -f docs/debug/CoreMessagingXP.dll || fail "nothing staged after a build for docs.rs"
echo "after a build for docs.rs: staged"

# An app's own resources.pri is not ours to replace.
mkdir -p other/debug
printf "the app's" > other/debug/resources.pri
if CARGO_TARGET_DIR=other cargo build -p one 2> occupied.log; then
  fail "a resources.pri of the app's own was no error"
fi
grep -F 'resources.pri is in the way' occupied.log || { cat occupied.log; fail "another error"; }
test "$(cat other/debug/resources.pri)" = "the app's" || fail "it was replaced"
test ! -e other/debug/winui-files.txt || fail "something was staged with an error"
echo "a resources.pri of the app's own: an error, and nothing changed"
