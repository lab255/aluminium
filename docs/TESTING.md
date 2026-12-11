# Testing Aluminium

This is how Aluminium is tested: what runs where, how to run it locally, and
how to extend it. The plan behind it is section 3.5 of
[`docs/design/DESIGN_REVIEW.md`](design/DESIGN_REVIEW.md).

## The test pyramid

| Tier | What it checks | Where it lives | Status |
|---|---|---|---|
| 0. Headless | Runtime logic and contract invariants | `aluminium-core` unit tests, `HeadlessUi` | exists |
| 0+. Headless, extended | Golden mutation streams per example, layout snapshots, scenarios, the reconciler oracle | `crates/aluminium-testkit` | **this document** |
| 1. Native conformance | The same scenarios against each real backend through its `BackendTestDriver`, compared with headless | `aluminium-testkit` (`DriverTarget`) plus a driver per backend | runner exists; drivers arrive with WS-4/5/6 Phase A, comparison in WS-7 Phase B |
| 2. Accessibility snapshots | Platform accessibility tree compared with the headless tree | — | WS-7 Phase B |
| 3. Visual snapshots | Window captures against per-OS baselines | — | WS-7 Phase C |

Native smoke runs (every example started on the real backend and closed by
its own timer) sit between tiers 0 and 1. They prove that a backend starts,
lays out, runs timers and quits; they assert nothing about widgets.

## Running the tests

The gate every workstream runs before claiming done:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
.github/scripts/run-examples.sh headless target/debug   # after cargo build --workspace --bins
```

Lint the other platforms' backends from a Mac:

```sh
DOCS_RS=1 cargo clippy --target x86_64-unknown-linux-gnu --workspace \
  --exclude aluminium-js --exclude alu --all-targets -- -D warnings
cargo clippy --target x86_64-pc-windows-msvc -p aluminium-windows --all-targets -- -D warnings
```

Run the native smoke test on your own machine (this needs a display):

```sh
cargo build --workspace --bins
.github/scripts/run-examples.sh native target/debug
# or one example:
ALUMINIUM_SMOKE_MS=500 cargo run -p counter-rs
```

Each run is killed after `SMOKE_TIMEOUT` seconds (60 by default), so a
hung event loop fails quickly. In native mode an example must also
acknowledge the timer. When it fires, the core writes
`ALUMINIUM_SMOKE_ELAPSED_MS=<n>` to stderr: the milliseconds from arming
the timer (during `init`) to the tick, measured in the process. A run
without that line (the backend returned before its event loop ran the
timer), or with `n` below `ALUMINIUM_SMOKE_MS` (1500 by default), fails.
The runner never uses its own clock for this, so however it is scheduled,
it cannot pass an early exit or fail a full one. `.github/scripts/test-run-examples.sh` tests the
runner itself against stub examples; CI runs it on Linux.

Only the test kit:

```sh
cargo test -p aluminium-testkit
```

## The test kit (`crates/aluminium-testkit`)

### Scenarios

A `Scenario` is an app constructor and a list of steps. Steps act on widgets
(`click`, `type_text`, `submit`, `toggle`, `set_value`, `spin`, `select`,
`hover`), on windows (`resize`, `request_close`), on time (`wait`), and
assert (`expect`, `expect_text`, `expect_shown`, `expect_absent`,
`snapshot`). Widgets are found with a `Locator`: by visible text, by
placeholder, as the n-th widget of a kind, or by id.

```rust
use aluminium_testkit::{run, HeadlessTarget, Locator, Scenario};
use aluminium_core::WidgetKind;

let scenario = Scenario::new("counter", my_app)
    .click("+1")
    .expect_text(Locator::nth(WidgetKind::Label, 0), "Count: 1")
    .resize(400.0, 300.0)
    .snapshot("after-resize");
let report = run(&scenario, &mut HeadlessTarget::new(scenario.app()))?;
```

`run` executes a scenario against any `ScenarioTarget` and stops at the
first failing step. The error names the step and includes the rendered tree
at that moment. There are three targets:

| Target | Drives | Use |
|---|---|---|
| `HeadlessTarget` | the core's `HeadlessUi` | the reference; every batch is checked against the contract |
| `RecordingTarget` | a `UiCore` directly, with its own validating mirror | records the exact mutation and event stream for golden files |
| `DriverTarget<D>` | a native backend's `BackendTestDriver` | native conformance; a headless shadow in lockstep supplies structure and resolves locators |

A test requires `HeadlessTarget` and `RecordingTarget` to produce identical
trees after every step of every example scenario, so the recorder's mirror
cannot drift from the reference. The recorder declares the same
capabilities as `HeadlessUi` and, like it, checks native sibling order
against the core's document order after every batch, and applies `Focus`
requests after the batch with the same rules (the old owner hears
`FocusChanged(false)` first; a widget that is gone, hidden, disabled or not
focusable is skipped). Each widget's state includes whether it has focus,
so the trees differ if focus does, and snapshots mark the focused widget
`focused`.

### Examples, golden files and layout snapshots

`build.rs` compiles each `examples/*-rs/src/main.rs` into the kit. It
redirects the example's `aluminium::` imports to a shim whose `run()`
captures the `App`, so `Example::app()` returns exactly the app the
example's own `main` builds. Examples are discovered from the directory, so
a new example is picked up automatically. Until someone writes a bespoke
scenario for it (`src/examples/scenarios.rs`), it runs the default scenario,
which snapshots the initial tree.

For every example, `tests/examples.rs` checks three golden files in
`crates/aluminium-testkit/tests/snapshots/`:

| File | Content |
|---|---|
| `<example>.mutations.txt` | The full event and mutation stream: init, then the example's scenario. Every mutation is printed in `Debug` form, so nothing the core emits is left out. |
| `<example>.scenario.txt` | The rendered tree at each `snapshot` step of the scenario. Widgets are nested under their native parents, siblings in native order. |
| `<example>.layout.txt` | The rendered tree at the window's minimum size, its default size, and 1280×900. |

When a change alters output on purpose, re-bless and review the diff:

```sh
ALUMINIUM_BLESS=1 cargo test -p aluminium-testkit
git diff crates/aluminium-testkit/tests/snapshots
```

A golden diff is part of code review. A change to the core that moves
frames or adds props shows up here line by line.

**Adding an example.** Create `examples/<name>-rs` as usual. The test kit
compiles it in and covers it with the default scenario. The only failures
are three golden tests, each naming the missing file and the command that
generates it:

```sh
ALUMINIUM_BLESS=1 cargo test -p aluminium-testkit
git add crates/aluminium-testkit/tests/snapshots/<name>.*.txt
```

Three new files are generated: `<name>.mutations.txt`,
`<name>.scenario.txt` and `<name>.layout.txt`. Who commits them is covered
under ownership below. The example's initial tree must be deterministic,
so do not read the wall clock or random numbers while building it. Timers
are fine; the default scenario never advances time.

**Ownership of snapshots.** The files in
`crates/aluminium-testkit/tests/snapshots/` are generated, but they belong
to WS-7 like the rest of the test kit, under the design review's ownership
rule (§4.0). Suppose your change alters them or adds an example:

1. Run the bless command locally and review the diff.
2. List the affected files under "Cross-workstream requests" in your PR.

WS-7 then commits them, or the owner approves committing them in your PR.
Nothing else in the test kit changes for a new example.

### The reconciler oracle

`tests/oracle.rs` is a property test (proptest). Each case is a random view
tree with nested containers, scrolls, surfaces, `Dyn`s, keyed lists and
theme scopes (`ThemeScope` with its own accent, around widgets that may use
the accent token), followed by up to six random changes. A change is one of three kinds:
rebuild the whole tree, re-run a keyed list, or re-run a nested `Dyn`.
Each change goes through the real event path (a hidden button) and the
reconciler. After every change, the headless tree must equal the tree that
mounting the updated view from scratch produces, compared strictly:
structure, every prop (including colours resolved through a scope) and
every frame. Contract violations (for example, a parent destroyed before
its children) fail the case inside `HeadlessUi`. proptest then
shrinks the case to a minimal counterexample.

Each case runs on its own thread, and so on a fresh reactive runtime. The
runtime does not restore its bookkeeping when a panic unwinds through the
core, so cases sharing a thread would run on a broken runtime after any
such panic, and shrinking would go astray. Within a case, every mount is
torn down when the case ends: on success, on failure and on every
shrinking attempt. Each mount is registered for teardown in its own
reactive scope before it is built, so even a mount whose construction
panics leaves nothing behind (`oracle::live_mounts()` stays at zero).
Teardown is part of the case. If the trees matched, a panic while tearing
down, or an oracle mount left live, fails the case, and `oracle::run`
requires zero live mounts on the case thread before it exits.
`CaseOptions::cleanup_fault` (test only) injects a panicking cleanup into
every `Scroll` the oracle app builds, to keep this under test.

| Variable | Default | Meaning |
|---|---|---|
| `ALUMINIUM_ORACLE_CASES` | 1000 | number of cases |
| `ALUMINIUM_ORACLE_SEED` | fixed | RNG seed; CI is reproducible, set another to explore |

1,000 cases take 3 to 8 seconds in a debug build.

**Checking that the oracle catches a real bug.** Inject the design
review's example bug into `remove_subtree`
(`crates/aluminium-core/src/runtime/mount.rs`): push the node's
`Mutation::Destroy` *before* the loop that removes its children. Then run
`cargo test -p aluminium-testkit --test oracle`. The oracle fails in under a
second and shrinks the failure to the minimal case: a root `Scroll(Label)`
replaced by a `Label`, rejected with "Destroy #2 while children
[WidgetId(3)] still exist". Revert the injection afterwards.
`tests/runner.rs` (`a_parent_destroyed_before_its_children_is_caught`)
keeps the detection path under test in CI, by applying the same bug to a
real core batch.

The oracle tests itself, too. `OracleConfig::perturb` injects a fault into
the incremental tree after every step. `tests/oracle.rs` shifts every frame
a step updates one point to the right, on a case that removes nothing,
and requires the oracle to fail.

Siblings are compared in native order. The contract requires native
sibling order to equal document order (`Create { before }` and
`Mutation::Reorder`), and `HeadlessUi` checks that after every batch, so a
reconcile that puts the right widgets in the wrong order fails.

### Known issues

**An updated select keeps a selection clamped to its old items.** Rebuild a
select whose selection index is out of range for its old items but in
range for its new ones. It keeps index 0, while a fresh mount clamps to
the last item. The oracle found this with `ALUMINIUM_ORACLE_SEED=26`; the
default seed does not reach it. `tests/known_issues.rs` pins it as an
ignored test. The fix belongs to the core or the headless backend (WS-1).

`tests/known_issues.rs` also keeps a fixed one as a regression test:
shrinking a `list` left stale layout, because `remove_subtree` did not mark
the removed node's taffy parent dirty. The strict oracle found it, and
WS-1B fixed it.

### Writing a native test driver

A backend implements `aluminium_core::inspect::BackendTestDriver`:

* `pump` runs the native loop until it is idle;
* `snapshot` reads a widget's native state by id;
* `perform` carries out a `NativeAction` through the native control, so
  events take the real path.

It also implements the test kit's `TestDriverExt`, which is a local
extension until the core trait gains the same methods:

* `perform_window` resizes or closes a window;
* `window` reads a window's state back, or returns
  `WindowReadback::Unverifiable`;
* `advance` lets scenario time pass.

`DriverTarget` runs a headless shadow of the app in lockstep. The shadow
supplies structure and resolves locators. Everything else is read back
from the driver:

* Every id the shadow destroys is retired. A retired widget that the
  driver still reports fails the scenario.
* Window state comes from `window`. A window the app closed but the backend
  still shows fails the scenario.
* A snapshot that includes an unverifiable window fails instead of trusting
  the shadow.

Scenario time passes only in `wait` steps, by the same amount on the shadow
and on the driver (`advance`). Actions do not move the clock. After an
action the runner pumps for at most `settle`, which is a wall-clock budget
for the native loop to go idle. A real backend can spend that time, so
keep timers in conformance scenarios longer than `settle` (50 ms by
default).

`HeadlessDriver` in `src/driver.rs` is the minimal loopback implementation.
`tests/examples.rs` runs every example scenario through it, and
`tests/driver.rs` covers the checks above with deliberately faulty drivers.

## CI (`.github/workflows/ci.yml`)

| Job | Runs on | Blocking | What it does |
|---|---|---|---|
| `check (os)` | macOS, Ubuntu, Windows | yes | fmt, clippy (`-D warnings`), rustdoc (`-D warnings`), build, `cargo test --workspace` (test kit included), headless smoke of every Rust and TypeScript example; on Linux also the self-tests of the smoke runner and of the rustdoc exception script; on macOS also check, clippy and rustdoc for the iOS backend |
| `native smoke (os)` | macOS, Ubuntu (Xvfb), Windows | macOS and Windows | every Rust example on the native backend, quit by `ALUMINIUM_SMOKE_MS` and required to stay up that long, reusing the binaries `check` built |
| `msrv` | Ubuntu | yes | `cargo check` at the `rust-version` in `Cargo.toml`, for the workspace and for the Win32 and AppKit backends on their targets |
| `cargo deny` | Ubuntu | yes | advisories, licenses, bans and sources per `deny.toml`; known advisories are ignored there one by one, each with a reason and an owner |
| `typescript (…)` | Ubuntu | yes | `npm ci`, `npm run typecheck` and `npm test` in `packages/aluminium-ts`, then the reactive tests under Bun; every step is skipped while `packages/aluminium-ts/package.json` does not exist |
| `ci-ok` | Ubuntu | — | passes only if every blocking job passed; the single check to require in branch protection |

Exceptions in blocking checks, and what removes each:

| Exception | Removed when |
|---|---|
| `rustdoc aluminium-macos` (every OS) tolerates exactly one warning at one place, the unresolved link to `MacosBackend::run` at `crates/aluminium-macos/src/lib.rs:11:20`. It runs on the AppKit backend on macOS and on the non-macOS stub on Linux and Windows, so a broken link in the stub fails too | WS-4 fixes the link in `crates/aluminium-macos/src/lib.rs`: drop `--exclude aluminium-macos` and the extra step |
| `rustdoc aluminium-core` (every OS) tolerates exactly one warning at one place, the redundant explicit link target at `crates/aluminium-core/src/layout.rs:7:25` | its owner drops the explicit target from the `PlatformMetrics` link: drop `--exclude aluminium-core` and the extra step |
| `rustdoc aluminium-windows` (Windows) tolerates exactly one warning at one place, the private `[module docs](self)` link on `Win32TestDriver` at `crates/aluminium-windows/src/win32/driver.rs:43:63` | WS-5 fixes the link in `crates/aluminium-windows/src/win32/driver.rs`: drop the Windows-only `--exclude aluminium-windows` and the extra step |
| `deny.toml` ignores RUSTSEC-2026-0649, -0650 and -0659 (serde_json 1.0.151 via oxc) | WS-8 updates serde_json to 1.0.157 or later: delete the three entries |

Each rustdoc exception runs `.github/scripts/rustdoc-known.sh` with the
warning's first line and its exact `<path>:<line>:<column>`; the location
is required. The step fails on any other warning, on the same warning
anywhere else, and on the known one reported more than once, counting a
copy that cargo prints only as "(1 duplicate)" in its summary. Its
self-test, `.github/scripts/test-rustdoc-known.sh`, runs on Linux.

Every step and job is blocking, including native smoke on all three OSes
(Windows since WS-5 Phase A, Linux since WS-6 Phase A), and `ci-ok`
fails if any of them does. On Linux the `Test` step sets
`ALUMINIUM_GTK_REQUIRE_DISPLAY=1`, so aluminium-gtk's native suite fails
rather than skips if it cannot start Xvfb.

**Speed and caching.** Each OS does all of its Rust work in one job, with
one checkout, toolchain install and cache restore. The smoke jobs download
that job's binaries instead of compiling again. `Swatinem/rust-cache` keys
the cache per job, OS and `Cargo.lock`, and saves only on a miss. A pull
request that does not change dependencies restores main's cache and writes
nothing, so many parallel PRs do not evict each other's caches. Pull
request runs cancel superseded runs of the same branch.

**TypeScript (WS-8).** The `typescript` job runs the commands WS-8 Phase A
specified: `npm ci --prefix packages/aluminium-ts`,
`npm run typecheck --prefix packages/aluminium-ts`,
`npm test --prefix packages/aluminium-ts`, and
`bun packages/aluminium-ts/test/reactive.test.mjs`. Each step is guarded on
`packages/aluminium-ts/package.json` existing, so the job is a no-op before
WS-8 Phase A merges.
