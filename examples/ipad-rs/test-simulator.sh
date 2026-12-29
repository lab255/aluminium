#!/bin/sh
# Drive the installed example in the simulator with a UI test: touches,
# scrolling, the on-screen keyboard and rotation. Run run-simulator.sh first.
# Needs xcodegen. Screenshots go to SHOTS (default: target/ipad-shots).
#
# DEVICE is a simulator's name or UDID (default: iPad Pro 11-inch (M5)).
#
#   examples/ipad-rs/test-simulator.sh [Tests/testRotation ...]
set -eu
cd "$(dirname "$0")/../.."
device=${DEVICE:-"iPad Pro 11-inch (M5)"}
# A UDID or a name, as run-simulator.sh takes.
case $device in
    ????????-????-????-????-????????????) destination="id=$device" ;;
    *) destination="name=$device" ;;
esac
build=${CARGO_TARGET_DIR:-$PWD/target}/ipad-uitest
SHOTS=${SHOTS:-$PWD/target/ipad-shots}
mkdir -p "$SHOTS" "$build"
only=
for test; do only="$only -only-testing:IpadExampleTests/$test"; done

cp examples/ipad-rs/uitest/* "$build/"
xcodegen generate --quiet --spec "$build/project.yml"
# shellcheck disable=SC2086 # one argument per test
TEST_RUNNER_SHOTS=$SHOTS xcodebuild test -quiet \
    -project "$build/IpadExample.xcodeproj" -scheme IpadExampleTests \
    -destination "platform=iOS Simulator,$destination" \
    -derivedDataPath "$build/dd" -parallel-testing-enabled NO $only
echo "Passed. Screenshots in $SHOTS"
