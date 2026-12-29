#!/bin/sh
# Run tests/web_kit.rs in an iOS simulator, without an app around it.
#
# DEVICE is a simulator's name or UDID (default: iPad Pro 11-inch (M5)). It is
# shut down at the end if this script booted it.
set -eu
cd "$(dirname "$0")/../../.."
device=${DEVICE:-"iPad Pro 11-inch (M5)"}
test=$(IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo test --no-run --locked -j "${JOBS:-2}" \
    -p aluminium-apple-web --test web_kit --target aarch64-apple-ios-sim \
    --message-format=json-render-diagnostics |
    sed -n 's/.*"name":"web_kit".*"executable":"\([^"]*\)".*/\1/p' | tail -1)
[ -n "$test" ] || { echo "error: cargo named no test binary" >&2; exit 1; }
case $(xcrun simctl list devices booted) in
    *"$device"*) ;;
    *) trap 'xcrun simctl shutdown "$device" || true' EXIT; trap 'exit 130' INT TERM ;;
esac
xcrun simctl bootstatus "$device" -b >/dev/null
xcrun simctl spawn "$device" "$test"
