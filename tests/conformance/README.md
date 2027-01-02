# Native conformance lists

The conformance scenarios live in
[`crates/aluminium-testkit/src/conformance.rs`](../../crates/aluminium-testkit/src/conformance.rs)
and run on each backend through its test driver
(`crates/aluminium-testkit/tests/conformance.rs`). The full description is
in [`docs/TESTING.md`](../../docs/TESTING.md#native-conformance).

## `expected-fail/<platform>.txt`

The scenarios a backend is known to fail and the native visual scenes it
cannot capture yet, one per line, with the exact failure and the owner:

```text
<scenario>: step <n> <kind> — <reason> (owner WS-<n>[, WS-<m>...])
visual/<scene>: step <n> <kind> — <reason> (owner WS-<n>[, WS-<m>...])
```

Windows has three lists: `windows.txt` for Win32 as an app gets it, with the
controls that the kit draws, `windows-native-controls.txt` for Win32 with the
common controls, and `winui.txt` for the WinUI content.

`winui.txt` may also list an app that the WinUI content refuses, with the whole
message of it:

```text
<scenario>: start "<message>" — <reason> (owner WS-<n>[, WS-<m>...])
```

`<scene>` is a scene of `tests/visual.rs` with or without its appearance:
`visual/showcase-notes.delete-alert` covers `.light` and `.dark`.

`<n>` is the failing step's index, from 0, as the failure message prints
it; `<kind>` is `missing-hook <hook>`, `missing-readback <field>`,
`mismatch <subject>.<field>[,...]` (the subject is `#<widget id>` or
`window<id>`, such as `#4.text`), `expectation`,
`a11y-mismatch <fingerprint>` (the fingerprint of the exact differences,
as the failure prints it; quote them in the reason) or `refused` (see `docs/TESTING.md`). The native run prints each failure as
`failed: step <n> <kind>`, ready to copy.

* A listed scenario that fails at that step with that kind is reported as
  an expected failure.
* Any other failure fails CI: another step, another kind, and always a
  process failure (a crash, a panic, a hang) or a driver that cannot start,
  unless it is listed in `winui.txt` in the same words.
* A listed scenario that **passes fails CI** ("UNEXPECTED PASS"). When your
  change makes a scenario pass, delete its line in the same PR; when it
  makes it fail later or differently, update the line.
* An unlisted scenario that fails fails CI.
* A line naming no scenario or scene, or one without a reason or an owner,
  fails CI, on every OS.

The line ends with the workstream responsible for the fix (`(owner WS-5)`
or `(owner WS-1, WS-5)`). The header of [`ios.txt`](expected-fail/ios.txt)
defines the iOS owner tags (`HOST-<n>`). Use `(owner unplanned)` for work
that has no assigned owner. A run prints its expected failures by owner.
Explain whether the failure comes from a missing driver hook (see
`aluminium_testkit::native::hooks`), a missing backend feature or a limit
of the run's environment.

Each backend's PR edits only its own platform's file.

## `ios/`

The iPad simulator's run: `ios/run-simulator.sh` builds the conformance test as
an app, launches it once per scenario and checks the outcomes against
`expected-fail/ios.txt` ([`docs/TESTING.md`](../../docs/TESTING.md#native-conformance)).

A pass there does not always mean that iOS has the feature: the head of
`expected-fail/ios.txt` names those that pass without it.

## `uncovered.txt`

`Prop` and `Event` variants that no scenario produces, as
`Enum::Variant: reason`. `crates/aluminium-testkit/tests/coverage.rs`
enumerates every variant from `aluminium-core/src/protocol.rs` and fails on
a variant that is neither produced by a scenario nor listed here, and on a
listed variant that a scenario produces. Add a scenario rather than an
entry whenever a backend-neutral scenario can produce the variant.
