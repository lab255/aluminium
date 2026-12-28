#!/bin/sh
# Run the conformance scenarios on the UIKit backend, in an iOS simulator on
# an Apple Silicon Mac. No signing identity is used.
#
#   tests/conformance/ios/run-simulator.sh               every scenario
#   tests/conformance/ios/run-simulator.sh form focus    those whose name has one of these
#   tests/conformance/ios/run-simulator.sh --self-test   only the harness's check of itself
#
# The test binary (crates/aluminium-testkit/tests/conformance.rs) is built
# twice: for the simulator, where it is an app that runs one scenario inside
# its process and prints the outcome, and for the Mac, where it launches that
# app once per scenario and judges the outcomes against expected-fail/ios.txt.
# Set ALUMINIUM_IOS_HARNESS to an executable Mac conformance binary from the
# same checkout to reuse it. Relative paths start at the repository root.
#
# DEVICE is a simulator's name or UDID (default: iPad Pro 11-inch (M5)). It is
# shut down at the end if this script booted it, and the apps are removed.
set -eu
cd "$(dirname "$0")/../../.."

device=${DEVICE:-"iPad Pro 11-inch (M5)"}
target=aarch64-apple-ios-sim
out=${CARGO_TARGET_DIR:-target}/$target/conformance
id=dev.aluminium.conformance

# The path of the test binary cargo built, from its messages.
build() {
    cargo test --no-run --locked -j "${JOBS:-2}" -p aluminium-testkit --test conformance \
        --message-format=json-render-diagnostics "$@" |
        sed -n 's/.*"name":"conformance".*"executable":"\([^"]*\)".*/\1/p' | tail -1
}
harness=
if [ "${ALUMINIUM_IOS_HARNESS+x}" = x ]; then
    harness=$ALUMINIUM_IOS_HARNESS
    case $harness in
        */*) ;;
        *) harness=./$harness ;;
    esac
    if [ ! -f "$harness" ] || [ ! -x "$harness" ]; then
        echo "error: ALUMINIUM_IOS_HARNESS must name an executable file: $harness" >&2
        exit 1
    fi
fi
app=$(IPHONEOS_DEPLOYMENT_TARGET=17.0 build --target "$target")
harness=${harness:-$(build)}
if [ -z "$app" ] || [ -z "$harness" ]; then
    echo "error: cargo named no conformance binary" >&2
    exit 1
fi

# bundle <directory> <identifier>
bundle() {
    rm -rf "$1"
    mkdir -p "$1"
    cp "$app" "$1/conformance"
    cp tests/conformance/ios/Info.plist "$1/"
    plutil -replace CFBundleIdentifier -string "$2" "$1/Info.plist"
}
bundle "$out/conformance.app" "$id"
# The same app without the scene manifest key.
bundle "$out/no-manifest.app" "$id.no-manifest"
plutil -remove UIApplicationSceneManifest "$out/no-manifest.app/Info.plist"

booted=
case $(xcrun simctl list devices booted) in
    *"$device"*) ;;
    *) booted=1 ;;
esac
clean_up() {
    xcrun simctl uninstall "$device" "$id" || true
    xcrun simctl uninstall "$device" "$id.no-manifest" || true
    [ -z "$booted" ] || xcrun simctl shutdown "$device" || true
}
trap clean_up EXIT
trap 'exit 130' INT TERM

# Waits until it is up.
xcrun simctl bootstatus "$device" -b >/dev/null
runtime=$(xcrun simctl getenv "$device" SIMULATOR_RUNTIME_VERSION)
xcrun simctl install "$device" "$out/conformance.app"
xcrun simctl install "$device" "$out/no-manifest.app"

ALUMINIUM_CONFORMANCE=ios-simulator \
    ALUMINIUM_IOS_RUNTIME=$runtime \
    ALUMINIUM_IOS_DEVICE=$device \
    ALUMINIUM_IOS_BUNDLE=$id \
    ALUMINIUM_IOS_BUNDLE_WITHOUT_MANIFEST=$id.no-manifest \
    "$harness" "$@"
