#!/bin/sh
# Trial: how a page's dialogs come into sight in an iOS simulator.
#
#   DEVICE=<udid> OUT=<directory> tests/conformance/ios/dialog-trial.sh
#
# Every launch of the test app is a process of its own, so a failure in one
# stops none of the others.
#
# PROBE lines go on after a failure and say when a page's prompt arrived and
# what was in sight. RESULT lines are the checks. OUT gets pictures of the
# screen and the consoles. PARTS runs only the parts whose names it has.
set -eu
cd "$(dirname "$0")/../../.."
target=aarch64-apple-ios-sim
app=${CARGO_TARGET_DIR:-target}/$target/dialog-trial.app
id=dev.aluminium.trial
OUT=${OUT:-dialog-trial}
mkdir -p "$OUT"
tmp=$(mktemp -d)

binary=$(IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo test --no-run --locked -j "${JOBS:-2}" \
    -p aluminium-testkit --test conformance --target "$target" \
    --message-format=json-render-diagnostics |
    sed -n 's/.*"name":"conformance".*"executable":"\([^"]*\)".*/\1/p' | tail -1)
[ -n "$binary" ]
rm -rf "$app"
mkdir -p "$app"
cp "$binary" "$app/conformance"
cp tests/conformance/ios/Info.plist "$app/"
plutil -replace CFBundleIdentifier -string "$id" "$app/Info.plist"

xcrun simctl bootstatus "$DEVICE" -b >/dev/null
echo "runtime $(xcrun simctl getenv "$DEVICE" SIMULATOR_RUNTIME_VERSION), SDK $(xcrun --sdk iphonesimulator --show-sdk-version)"
xcrun simctl install "$DEVICE" "$app"

bad=0
# launch <label> <scenario> <part> <probe file or nothing>
launch() {
    label=$1
    case " ${PARTS:-$label} " in *" $label "*) ;; *) return 0 ;; esac
    report=$tmp/$label.report
    rm -f "$report"
    console=$OUT/$label.console
    started=$(date +%s)
    env SIMCTL_CHILD_ALUMINIUM_CONFORMANCE=native \
        SIMCTL_CHILD_ALUMINIUM_CONFORMANCE_CHILD="$2" \
        SIMCTL_CHILD_ALUMINIUM_CONFORMANCE_REPORT="$report" \
        SIMCTL_CHILD_ALUMINIUM_DIALOG_PART="$3" \
        ${4:+SIMCTL_CHILD_ALUMINIUM_DIALOG_PROBE="$4"} \
        xcrun simctl launch --console --terminate-running-process "$DEVICE" "$id" \
        >"$console" 2>&1 &
    pid=$!
    shots=0
    while kill -0 "$pid" 2>/dev/null; do
        if [ $(($(date +%s) - started)) -gt "${LIMIT:-300}" ]; then
            xcrun simctl terminate "$DEVICE" "$id" || true
            kill "$pid" 2>/dev/null || true
            echo "stopped after ${LIMIT:-300} s"
            break
        fi
        if { [ "$label" = probe-sizes ] || [ "$label" = low ]; } && [ "$shots" -lt 30 ]; then
            shots=$((shots + 1))
            xcrun simctl io "$DEVICE" screenshot --type=jpeg "$OUT/$label-$shots.jpg" >/dev/null 2>&1 || true
        fi
        sleep 1
    done
    wait "$pid" 2>/dev/null || true
    took=$(($(date +%s) - started))
    kind=RESULT
    if grep -qx passed "$report" 2>/dev/null; then
        echo "$kind $label passed ($took s)"
    else
        [ "$kind" = TRIGGER ] || bad=1
        last=$(grep '^STEP' "$console" | tail -1)
        echo "$kind $label FAILED ($took s) ${last:+after: $last}"
        cat "$report" 2>/dev/null || true
        # An exception of UIKit's: its reason, and who threw it.
        grep -n -A45 'Terminating app\|reason: ' "$console" | cut -c1-300 | head -60 || true
        [ -s "$report" ] || head -c 3000 "$console"
    fi
    if [ "$kind" = TRIGGER ]; then
        grep -E "^STEP|^COLLECTION" "$console" | sed 's/0x[0-9a-f]* //' | cut -c1-120
    fi
    [ -z "$4" ] || cat "$4" || true
}
launch resize-1 web-view-failure resize ""
launch resize-2 web-view-failure resize ""
launch resize-3 web-view-failure resize ""
launch probe-sizes web-view-failure sizes "$tmp/sizes.probe"
launch probe-hosts web-view-failure hosts "$tmp/hosts.probe"
launch sizes-1 web-view-failure sizes ""
launch sizes-2 web-view-failure sizes ""
launch hosts web-view-failure hosts ""
launch low web-view-failure low ""
launch early web-view-failure early ""
launch behind web-view-failure behind ""
launch buttons web-view-failure buttons ""
launch focus web-view-failure focus ""
launch two web-view-failure two ""
launch walk web-view-failure walk ""
launch window web-view-failure window ""
launch fields web-view-failure fields ""
launch handlers web-view-failure handlers ""
launch touches web-view-failure touches ""
launch covered web-view-failure covered ""
launch back web-view-failure back ""
launch away web-view-failure away ""
launch marks web-view-failure marks ""
launch other web-view "" ""
xcrun simctl uninstall "$DEVICE" "$id" || true
exit $bad
