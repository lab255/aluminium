#!/usr/bin/env bash
# Compares our stage of the WinUI runtime with what Microsoft's own build
# puts beside a program of ours (crates/aluminium-winui-setup/tests/reference):
# files by hash, resources, and the manifest by its meaning. On Windows, with
# the .NET SDK. Either processor's can be compared on either.
#
#   winui-reference.sh <x64|arm64> [programs whose manifest to compare, a;b]
set -euo pipefail

arch=$1 programs=${2:-}
crate=$(cd "$(dirname "$0")/../../crates/aluminium-winui-setup" && pwd)
version=$(awk '$1 == "Microsoft.WindowsAppSDK.WinUI" { print $2 }' "$crate/pin/packages.txt")
test -n "$version"
echo "Reference: Windows App SDK $version, $arch, unpackaged, self-contained, component WinUI"

# Microsoft's files are in here, and they stay on this machine.
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/winui-reference.XXXXXX")
trap 'rm -rf "$work"' EXIT
cp "$crate"/tests/reference/* "$work/"
(
  cd "$work"
  dotnet --version
  dotnet build Reference.csproj -c Release -p:Platform="$arch" -p:WinUiVersion="$version" -v minimal
)
made=$(dirname "$(find "$work/bin" -name Reference.exe | head -n1)")
test -f "$made/Reference.pri"

export WINUI_ARCH=$arch WINUI_PROGRAMS=$programs
WINUI_REFERENCE=$(cygpath -w "$made")
export WINUI_REFERENCE
cargo test --locked -p aluminium-winui-setup --lib -- --ignored --nocapture --test-threads 1
