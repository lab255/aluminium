#!/bin/sh
# Build the example for the Apple Silicon simulator, bundle it, install it
# and launch it. No signing identity is used: the linker's ad-hoc signature
# is all the simulator asks for.
#
#   examples/ipad-rs/run-simulator.sh            build, install and launch
#   examples/ipad-rs/run-simulator.sh --bundle   build and bundle only
#
# DEVICE is a simulator's name or UDID (default: iPad Pro 11-inch (M5)).
# The simulator is left booted; shut it down with the command printed last.
set -eu
cd "$(dirname "$0")/../.."

device=${DEVICE:-"iPad Pro 11-inch (M5)"}
target=aarch64-apple-ios-sim
out=${CARGO_TARGET_DIR:-target}/$target/debug
bundle=$out/ipad-rs.app
id=dev.aluminium.ipad-example

IPHONEOS_DEPLOYMENT_TARGET=17.0 \
    cargo build -j "${JOBS:-2}" --locked -p ipad-rs --target "$target"

rm -rf "$bundle"
mkdir -p "$bundle"
cp examples/ipad-rs/Info.plist "$out/ipad-rs" "$bundle/"
echo "Bundled $bundle"
[ "${1:-}" = --bundle ] && exit 0

# Boots it if it is shut down, and waits until it is up either way.
xcrun simctl bootstatus "$device" -b
xcrun simctl install "$device" "$bundle"
xcrun simctl launch --terminate-running-process "$device" "$id"
echo "Shut it down with: xcrun simctl shutdown \"$device\""
