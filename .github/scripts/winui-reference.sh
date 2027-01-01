#!/usr/bin/env bash
# Compares our stage of the WinUI runtime with what Microsoft's own build
# puts beside a program of ours (crates/aluminium-winui-setup/tests/reference):
# files by hash, resources, and the manifest by its meaning. On Windows, with
# the .NET SDK. Either processor's can be compared on either.
#
#   winui-reference.sh <x64|arm64> <folder of its own> [programs]
#
# programs: those whose manifests to compare, `program=its own manifest`,
# or `program=the program before it was staged`, separated by `;`. Everything of Microsoft's, .NET's packages too, is in that
# folder and is deleted at the end, whatever that is.
set -euo pipefail

arch=$1 programs=${3:-}
mkdir -p "$2"
own=$(cd "$2" && pwd)
crate=$(cd "$(dirname "$0")/../../crates/aluminium-winui-setup" && pwd)
version=$(awk '$1 == "Microsoft.WindowsAppSDK.Runtime" { print $2 }' "$crate/pin/packages.txt")
test -n "$version"
echo "Reference: Windows App SDK $version, $arch, unpackaged, self-contained, component WinUI"

work=$(mktemp -d "$own/reference.XXXXXX")
trap 'rm -rf "$work"' EXIT
# .NET keeps what it downloads for the whole computer otherwise.
NUGET_PACKAGES=$(cygpath -w "$work/packages")
NUGET_HTTP_CACHE_PATH=$(cygpath -w "$work/downloads")
export NUGET_PACKAGES NUGET_HTTP_CACHE_PATH
mkdir "$work/app"
cp "$crate"/tests/reference/* "$work/app/"
(
  cd "$work/app"
  dotnet --version
  # Without the servers it leaves running, which keep files open.
  dotnet build Reference.csproj --disable-build-servers -c Release -p:Platform="$arch" -p:WinUiVersion="$version" -v minimal
)
made=$(dirname "$(find "$work/app/bin" -name Reference.exe | head -n1)")
test -f "$made/Reference.pri"

export WINUI_ARCH=$arch WINUI_PROGRAMS=$programs
WINUI_REFERENCE=$(cygpath -w "$made")
export WINUI_REFERENCE
cargo test --locked -p aluminium-winui-setup --lib -- --ignored --nocapture --test-threads 1
