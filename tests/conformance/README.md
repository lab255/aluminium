# Native conformance lists

The conformance scenarios live in
[`crates/aluminium-testkit/src/conformance.rs`](../../crates/aluminium-testkit/src/conformance.rs)
and run on each backend through its test driver
(`crates/aluminium-testkit/tests/conformance.rs`). The full description is
in [`docs/TESTING.md`](../../docs/TESTING.md#native-conformance).

## `expected-fail/<platform>.txt`

The scenarios a backend is known to fail, one per line:

```text
<scenario>: <reason>
```

* A listed scenario that fails is reported as an expected failure, with
  the reason and the first line of its failure.
* A listed scenario that **passes fails CI** ("UNEXPECTED PASS"). When your
  change makes a scenario pass, delete its line in the same PR.
* An unlisted scenario that fails fails CI.
* A line naming no scenario fails CI, on every OS.

Name the owner in the reason (for example "WS-5 Phase B"), and say what is
missing: a driver hook (see `aluminium_testkit::native::hooks`) or a
backend feature.

Each backend's PR edits only its own platform's file.

## `uncovered.txt`

`Prop` and `Event` variants that no scenario produces, as
`Enum::Variant: reason`. `crates/aluminium-testkit/tests/coverage.rs`
enumerates every variant from `aluminium-core/src/protocol.rs` and fails on
a variant that is neither produced by a scenario nor listed here, and on a
listed variant that a scenario produces. Add a scenario rather than an
entry whenever a backend-neutral scenario can produce the variant.
