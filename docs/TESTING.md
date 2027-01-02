# Testing Aluminium

This is how Aluminium is tested: what runs where, how to run it locally, and
how to extend it. The plan behind it is section 3.5 of
[`docs/design/DESIGN_REVIEW.md`](design/DESIGN_REVIEW.md).

## The test pyramid

| Tier | What it checks | Where it lives | Status |
|---|---|---|---|
| 0. Headless | Runtime logic and contract invariants | `aluminium-core` unit tests, `HeadlessUi` | exists |
| 0+. Headless, extended | Golden mutation streams per example, layout snapshots, scenarios, the reconciler oracle | `crates/aluminium-testkit` | **this document** |
| 1. Native conformance | The same scenarios against each real backend through its `BackendTestDriver`, compared with headless after every step | `aluminium-testkit` (`conformance`, `native`, `tests/conformance.rs`) | runs on all three OSes; per-platform expected failures in `tests/conformance/expected-fail/` |
| 2. Accessibility snapshots | Platform accessibility tree compared with the headless tree | `aluminium-testkit` (`a11y`) | format, comparison and scenarios exist; each backend's driver dump arrives with its Phase B |
| 2+. Polish assertions | Spacing on the scale, margins, form columns, leading edges, clipped text, hit targets, pixel grid, button order, contrast, under each platform preset | `aluminium-testkit` (`polish`, `tests/polish.rs`, `tests/polish_native.rs`) | blocking: headless under every preset, and on layouts read back natively on all three OSes |
| 3. Visual snapshots | Layout, then pixels, against baselines per runner image | `aluminium-testkit` (`visual`, `tests/visual.rs`), `tests/visual/baselines/` | headless layouts gate on all three OSes; native goldens gate on macOS, Linux and Windows |
| — Benchmarks | Reconcile and layout of a 1,000-row list | `aluminium-testkit/benches/list.rs` | blocking above +50% against the base branch |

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
ALUMINIUM_CONFORMANCE=headless .github/scripts/without-dev.sh
```

The last one builds and tests `alu`, `aluminium-js`, `aluminium-capi` and
`aluminium-node` without the feature `dev`, and checks that neither dev.js nor
the dev session is in what it built (and that both are in the default build).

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

Run an app in JavaScript in a real window: a text is typed and a button
pressed through the backend's test driver, first in the signals API's
`temperature` example, then in its React twin. What fails in both is no fault
of React's. The driver is behind the `native-driver` feature of
`aluminium-node`, off by default, and `packages/scripts/stage.mjs` refuses to
stage a library that has it:

```sh
cargo build -p aluminium-node && cp target/debug/libaluminium_node.dylib target/debug/plain.node
cargo build -p aluminium-node --features native-driver
npm ci --prefix packages/aluminium-react
ALUMINIUM_NODE_ADDON=$PWD/target/debug/plain.node \
ALUMINIUM_NATIVE_DRIVER=target/debug/libaluminium_node.dylib \
  node packages/aluminium-react/test/native.mjs
```

Only the test kit:

```sh
cargo test -p aluminium-testkit
```

## The test kit (`crates/aluminium-testkit`)

### Scenarios

A `Scenario` is an app constructor and a list of steps. Steps act on widgets
(`click`, `type_text`, `submit`, `toggle`, `set_value`, `spin`, `select`,
`hover`, `focus`), on windows (`resize`, `request_close`), on time (`wait`),
send other input (`key`, `key_with`, `compose`, `commit_composition`,
`cancel_composition`, `scale`, `system_appearance`,
`cancel_next_file_dialog`, `choose_in_next_file_dialog`), drive the WS-1
Phase D chrome (`click_toolbar_item`, `type_in_toolbar_search` (the search
field found by its placeholder), `click_status_item`, `drag_split_divider`,
`simulate_reopen`, `simulate_quit_request`, `web_navigate`,
`web_set_page_title`, `web_post_from_page`, `intercept_open_url`), and
assert (`expect`, `expect_text`, `expect_shown`, `expect_absent`,
`expect_focused`, `expect_hidden`, `expect_field`, `expect_clipboard`,
`expect_opened_urls`, `snapshot`, `a11y`). A scenario that needs a backend
capability the headless reference does not declare (icons, surface roles)
says so with `with_capabilities(|c| ...)`; the headless and recording
targets then declare it (`HeadlessTarget::for_scenario`), and natively the
shadow declares what the backend's core reports. `expect_field` reads
back a property the tree does not carry (`Field`: tooltip, selectable,
line limit, truncation, control size, button style, indeterminate). A file
panel's response is armed *before* the action that opens it, because some
platforms run the panel modally inside that action; a panel opened with
nothing armed is cancelled. Widgets are found
with a `Locator`: by visible text, by placeholder, as the n-th widget of a
kind, by test id (`.test_id()`), or by id.

`key` routes a key press the way "Keyboard dispatch" in
`docs/BACKEND_CONTRACT.md` describes (focused widget, then key equivalents,
then button roles); plain Tab and Shift-Tab move focus through the key-view
loop. `expect_hidden` is about effective visibility: a widget inside a
hidden surface is hidden. A target that cannot perform an input fails the
step; nothing is skipped.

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

`build.rs` compiles each `examples/*-rs/src/main.rs` and `examples/showcase-*/src/main.rs` into the kit (an example with `pub fn app() -> App` and no `fn main` gets a generated `main` that runs it). It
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
| `<example>.layout.txt` | The rendered tree at the window's minimum size, its default size, and 1280×900. Compared without the numbers of the widgets' ids, as the visual layouts are. |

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

WS-7 then commits them, or the coordinator approves committing them in
your PR.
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

None open. `tests/known_issues.rs` keeps the fixed ones as regression
tests:

* Shrinking a `list` left stale layout, because `remove_subtree` did not
  mark the removed node's taffy parent dirty. The strict oracle found it,
  and WS-1B fixed it.
* An updated select kept a selection clamped to its old items: rebuilt
  with an index out of range for its old items but in range for its new
  ones, it kept index 0 while a fresh mount clamped to the last item. The
  oracle found it with `ALUMINIUM_ORACLE_SEED=26` (the default seed does
  not reach it), and WS-3A fixed it (#9).

### Native conformance

`aluminium_testkit::conformance::scenarios()` is the conformance set: one
small scenario per feature, so a backend that lacks a feature fails exactly
the scenarios that need it. `tests/conformance.rs` (its own harness, since
AppKit and GTK need the main thread) runs each scenario in a child process
of itself against the platform's backend, through
`aluminium_testkit::native::launch` and `DriverTarget`:

```sh
cargo test -p aluminium-testkit --test conformance              # headless
ALUMINIUM_CONFORMANCE=native cargo test -p aluminium-testkit --test conformance -- focus
```

A native run opens windows and moves the pointer, so it only happens when
asked for; `native_shadow` and `preset_metrics` go by the same variable. On
macOS it needs an unsandboxed shell (a sandboxed process gets no
window server). On Linux it needs `DISPLAY` (for example under `xvfb-run`).
On Windows the scenarios that compose with an input method, and the tests of
`aluminium-windows` that do, run in CI only and say that they are skipped
elsewhere: with the first composition Windows writes the place of its own
composition window into the user's registry
(`HKCU\Software\Microsoft\CTF\CUAS`). `ALUMINIUM_TEST_COMPOSITION=1` runs them.
`--list` lists the scenarios; other arguments filter by substring.

**iOS.** From an Apple Silicon Mac with a simulator:

```sh
tests/conformance/ios/run-simulator.sh            # every scenario
tests/conformance/ios/run-simulator.sh form       # by substring; one that matches nothing fails
```

An iOS app starts no processes, and `UIApplicationMain` never gives the main
thread back. So the same test binary, built for the simulator and put in a
bundle, is the test app: `aluminium_mobile::run_tests` starts the application
and runs one scenario from its run loop, and `IosTestDriver` turns that loop.
The binary built for the Mac (`ALUMINIUM_CONFORMANCE=ios-simulator`) launches
the app once per scenario with `simctl`, reads the outcome from a file the app
writes, and judges it against `expected-fail/ios.txt` like any other
platform's. Under the driver a window has the size the app asks for, without safe area or keyboard,
so that frames compare; those rules, and real touches, are the UI test's
(`examples/ipad-rs/test-simulator.sh`). CI does not run it.

What no scenario can say of UIKit runs in the app after one, from a
`run_each!` list (`tests/support/ios_*.rs`). Under its scenario the log has a
line for each of these tests that passed: `ran answers()`.

The harness first launches the app once and prints how long that took: a
simulator that has only just started is slow. This launch has the 300 s of a
scenario and has to pass. When the app hangs, there or later, the
failure has the last lines of the simulator's log about it.

`simctl` may say nothing of what it does, so the harness looks for itself. The
app reports its process id first and its exit status last, and its process is
one of the Mac's:

- An app that has not started within 120 s (or its scenario's time, if that is
  shorter) is launched once more, and the output says so. Nothing of the scenario has run
  by then. If it does not start again, the scenario fails.
- An app that has ended although `simctl` has not returned 10 s later is judged
  by its report. Without an exit status there it has crashed.
- An app that runs on until its time is over hangs, and fails.

`cargo test` checks this on Unix with a script in the place of `simctl`, in the
harness's self-test.

The harness runs one extra self-test on iOS 27 and later. It launches a
copy of the app without `UIApplicationSceneManifest`. On iOS 17 through 26
the key opts the app into scenes, so the harness reports that case as
skipped. All other self-tests and the strict `expected-fail/ios.txt`
checks apply on every supported runtime.

**Request iPad conformance in CI.** Add `ios-simulator` to a pull request,
then re-run **all jobs** or push a commit. Changing labels alone doesn't
start a run. The label stays on, so each later push repeats the suite.
Remove it when done. If CI can't read the labels in three attempts,
planning fails.

The label applies only when macOS native is already planned, on a ready
pull request or a draft with `full-ci`. For docs-only changes or a draft
without `full-ci`, the plan prints a notice and adds no macOS work.
Pushes to main and manual dispatches never request the simulator.

After the desktop tests, `native (macos-26)` runs
`tests/conformance/ios/run-simulator.sh` on the newest installed iOS
runtime with an available iPad (iOS 17 or later). CI sets
`ALUMINIUM_IOS_HARNESS=conformance-bin/conformance` to reuse the executable
Mac harness from `check`. Without that variable the script builds both
the Mac harness and the simulator app. The step has 30 minutes.
A missing compatible simulator, a timeout or a test failure fails the
native job and `ci-ok`. Download the `ios-simulator` artifact for the
failure log.

**Win32, twice.** `ALUMINIUM_CONFORMANCE=native` on Windows runs the scenarios
on what an app gets there: the metrics of Windows, and the controls that the
kit draws (`ControlStyle::Auto`). `ALUMINIUM_CONFORMANCE=native-controls` runs
them on the same metrics with the common controls, which an app gets that asks
for them (`ControlStyle::Native`), and is judged by a list of its own,
`windows-native-controls.txt`. Text has the headless measurer's width in both,
so that the frames match the reference's exactly.

A drawn control is a surface with texts in it, so a step acts on it and reads
it as a user does, through the widget that has the control's role:

| Step | On a drawn control |
|---|---|
| `click`, `toggle` | a click on the surface |
| `select` of a radio group | a click on the option with that label |
| a slider's value | a press at the value's place on it; an arrow key for a step |
| `focus` | the surface, not the text in it |
| `expect_field` of the text, the checked state, the value, the selection, whether it is enabled | what the platform's accessibility API says of that element; an element with another role fails the step |

The same scenarios, steps and expectations run both ways.

**GTK.** `native` on Linux runs on the metrics that GTK gives an app, so the core
knows that it is on GNOME and a scenario that differs by platform expects what
is right there. Text has the headless measurer's width, as on Win32.
`ALUMINIUM_GTK_ADWAITA=0` runs the same without libadwaita.

Every scenario is a process of its own on one X server. What one leaves behind,
such as a button that is down, is there for the next as long as some client stays
on the display: with the session bus inside `xvfb-run`, its services do. With the
bus outside, as CI has it, the server starts anew when the last client goes, and
hides it. So a scenario that fails only after others, and only in one of the two
orders, has found something that is left behind. A scenario that ends with a
button still down fails on every platform for that reason; one that means to
(to capture what is pressed) says so with `Scenario::ends_pressed`.

**WinUI.** The optional WinUI content runs the same scenarios, on Windows
beside Win32, as a platform of its own, `winui`:
`ALUMINIUM_CONFORMANCE=winui` in a build with the feature `winui` of
`aluminium-testkit`. The program needs WinUI's files beside it and their
manifest in it, so `cargo test` alone cannot start it; the steps are those of
the job `WinUI conformance` in `ci.yml`.

`WinUiTestDriver` (`crates/aluminium-winui/src/content/driver/`) has the
shell's half in common with `Win32TestDriver`: windows, menus, alerts, file
dialogs, and keys as messages to the window with the focus. XAML takes no
messages for the mouse's, so the rest is done in one of these ways:

| Action | How |
|---|---|
| pointer presses, moves and drags, `hover`, `secondary_click`, `wheel` | real input (`SendInput`): the window comes to the front, and the step fails if something else is at that point |
| `click` on a surface whose automation peer has nothing to press | the same, in its middle |
| `click`, `toggle`, `set_text`, `set_value`, a radio group's `select`, `adjust_accessibility` | the widget's automation peer, as assistive technology does it |
| `submit`, `step` | the focus, then the key, as a message |
| a select's `select`, the text of a number field | the control's own property: no list is opened, nothing is typed |
| composition | an input method of the driver's own in the process, through the Text Services Framework |

Each is refused where the user could not do it either, for a widget that is
disabled, hidden or behind a dialog, and the step then fails. What a peer or a
property does says nothing about a real click: `content_probe` tests those
(`WinUI content`).

**What is compared.** `DriverTarget` (with `compare` on, the default)
compares every tree it reads with its headless shadow, widget by widget:
kind, frame, enabled, effective visibility, and the kind's own state (text,
checked, value, selection), plus each window's title and content size.
Every difference is a problem, so a scenario fails at the first step after
which the backend and the reference disagree, with both values in the
message. Both sides measure text with the same headless measurer, and the shadow
lays each window out at the scale the backend reported to the core
(`window_scale`), snapping to the same device-pixel grid, so frames must
match exactly. While a progress bar is indeterminate its value is not
compared (the contract lets the platform ignore it); `expect_field` checks
the indeterminate state instead, and the value once it is determinate
again. `expect_field` steps compare the platform's read-back value with the
reference's. Focus is asserted only by `expect_focused` steps, because
platforms legitimately differ about the first responder of a new window.
Each `a11y` step compares the accessibility trees (below).

**Expected failures.** A scenario a backend cannot pass yet is listed in
`tests/conformance/expected-fail/<platform>.txt` with the exact failure and
its owner, the workstream whose change will remove the line:

```text
<scenario>: step <n> <kind> — <reason> (owner WS-<n>[, WS-<m>...])
```

The header of [`ios.txt`](../tests/conformance/expected-fail/ios.txt) defines
the iOS owner tags (`HOST-<n>`). Use `(owner unplanned)` for work that has
no assigned owner.

The same file lists the native visual scenes the platform cannot capture,
as `visual/<scene>: …`. A line without a reason or an owner does not parse,
and a run prints its expected failures by owner.

`<n>` is the failing step's index (from 0, as failure messages print it).
`<kind>` is the `FailureKind` the runner gives every failure:

| Kind | Meaning |
|---|---|
| `missing-hook <hook>` | the driver lacks a hook (table below) |
| `missing-readback <field>` | the driver cannot read a `Field` back |
| `mismatch <subject>.<field>,...` | after the step, the platform differs from the reference in these fields of these subjects: `#<widget id>` or `window<id>`, as the message prints them (`#4.text`, `window1.size`), so the same field differing on another widget is another failure; `.widget` is a widget the platform lacks, `.extra` one only the platform has |
| `expectation` | an `expect…` step does not hold |
| `a11y-mismatch <fingerprint>` | the accessibility trees differ in exactly these differences: the fingerprint is `FailureKind::a11y_fingerprint` of the difference lines (16 hex digits, as the failure prints it), so another or an extra difference is another failure; an entry's reason quotes the differences |
| `refused` | the driver has the hook but refused to act |

A step's differences take precedence over its own error: when a step both
leaves the trees different and fails (a missing hook, say), the failure is
the `mismatch`, so a listed missing hook cannot hide a broken layout at the
same step. An input step goes to the driver first; if the driver cannot
deliver it, the shadow does not get it either, so the comparison is not
thrown off by the undelivered input itself.

Every native driver starts in the Light appearance
(`simulate_system_appearance(Some(Light))` where the driver has it, and on
macOS `NSApp.appearance = Aqua` as well), as the headless shadow does, so
the results do not depend on the desktop's appearance.
`ALUMINIUM_CONFORMANCE_HOST_APPEARANCE=light|dark` runs every child as if
the desktop had that appearance (on macOS through the process's argument
domain), to check that.

`winui.txt`, and no other list, has a second form, for an app that the content
refuses because it asks for what is not there yet:

```text
<scenario>: start "<message>" — <reason> (owner WS-<n>[, WS-<m>...])
```

The message is the whole of what the backend says.

Only that failure matches the entry. Failing at another step, with another
kind or message, or by a process failure (a crash, a panic, a hang, in
`winui.txt` too; elsewhere a driver that cannot start) fails the run, and so does a pass ("UNEXPECTED PASS: remove
it from ...") or a line naming no scenario. `other` (a malformed
accessibility dump, a locator that matches nothing) cannot be listed. Each
backend's PR deletes its own entries as it implements the features.
`tests/conformance_targets.rs` checks every list's format, owners and names
(scenarios and scenes) on every OS. In headless mode (the `test` job) the lists do not apply: the
reference must pass every scenario.

Each child runs in its own process group (a job object on Windows), which
is killed when the child ends or times out, and its output is read with a
deadline, so a process it leaves behind cannot stall the run.

The harness checks itself before every run: self-test scenarios whose
child fails on purpose in each way (the listed failure, a pass, a crash,
an earlier step, another cause at the listed step, a panic, a hang, a
broken layout at the step of a listed missing hook, the listed field
differing on another widget, a helper process that outlives the child, an app
refused in the listed words, in others, and not at all)
must be judged an expected failure only in the listed cases, each within
4.5 s (`cargo test -p aluminium-testkit --test conformance -- --self-test`).
For iOS the same faults go through the app in the simulator, except the helper
process, and three cases run on the UIKit backend itself: a scenario broken on
purpose must fail, a pass must fail if the app then crashes in an exit handler,
and the scenario must pass unbroken from a second copy of the app that has no
`UIApplicationSceneManifest` in its `Info.plist`. `simctl` hides an app's exit
status, so the app reports it from its first exit handler; a crash after that,
in a system library's own clean-up, is not seen.

**The examples.** Every example's scenario (`aluminium_testkit::examples`)
runs natively too. The examples' `interval`s are frozen by default
(`examples::freeze_timers`, undone by `unfreeze_timers`): the timer starts
and ticks with its real period, but its callback does nothing. Native time
is wall-clock time and the shadow's is virtual, so the gallery's one-second
clock would otherwise change on one side only, whenever its first tick
lands inside a replay. The `timers` scenario covers native timer
delivery.

**Isolation.** Each scenario runs in its own process, so a panic (which can
leave the core's reactive runtime unusable for the rest of the thread), a
crash or a hang fails only that scenario, as a process failure that no
list entry matches. A scenario still running after 90 seconds is killed
and fails as hung.

**Variant coverage.** `tests/coverage.rs` enumerates every `Prop`,
`Event` and `Mutation` variant from the source of `aluminium-core/src/protocol.rs` (the
enums are `#[non_exhaustive]`, so no match outside the core can), runs the
scenarios on `RecordingTarget`, which records every prop sent and every
event delivered, and every mutation the core sent, and fails on a variant no scenario produces unless
`tests/conformance/uncovered.txt` exempts it with a reason. A new variant
without a scenario fails `every_prop_and_event_variant_has_a_scenario`;
`a_new_variant_without_a_scenario_fails` keeps that check under test.
Button styles, control sizes, tooltips, line limits, truncation and
selectable labels are read back from the native control (`expect_field`).
Colours and materials are produced and applied, but only their effect on
frames is compared until visual snapshots (WS-7 Phase C).

### Accessibility trees

This phase (WS-7 Phase B) provides the format, the comparison and the
scenarios. Each backend's own Phase B (WS-4B, WS-5B, WS-6B) provides the
dump, as the `a11y_tree` hook, and deletes its entries. Those entries are
exactly `missing-hook a11y_tree`, so a backend that adds a dump that is
wrong fails (`a11y-mismatch`) instead of staying listed.

`aluminium_testkit::a11y` defines the one normalized text format every
target dumps its accessibility tree in: the headless reference
(`HeadlessUi::a11y_tree`) and each native driver reading the platform tree
back (AX on macOS, UI Automation on Windows, AT-SPI or `GtkAccessible` on
Linux).

```text
window "Form"
  text "Hello, Ada"
  text-field "Name" id="name" value="Ada" placeholder="Name" focused
  group
    button "OK" help="Saves the form"
    button "Delete" disabled
  slider "Volume" value=0.25
```

One line per open window, then one line per widget the platform exposes,
indented two spaces per level under its native parent, siblings in native
order; hidden and `AccessibilityHidden` widgets and platform-internal
elements (clip views, scroll bars, the parts of a composite control) are
left out. Each line is the role (the `AccessibilityRole::name` vocabulary;
`a11y::ROLES` lists each platform's closest role), the accessible name in
quotes, then `id=`, `value=`, `checked`, `selected=`, `placeholder=`,
`help=`, `disabled`, `focusable`, `focused`. Strings use Rust `{:?}`
escaping.

Themed controls (a `Surface` given a control's role) follow the same rules
natively as headless: the line carries the control's role and the
control's state (`checked`, `value=`, `selected=`), no `focusable` (it is
focusable as that control is), and the inert unnamed group surfaces a
themed control is drawn with are left out, their children listed in their
place. The `themed-accessibility` conformance scenario holds every
backend's dump to that.

`A11yTree::parse` reads a dump and `A11yTree::diff` compares two
structurally: attribute order and number formatting do not matter, sibling
order does, and every difference names its path
(`window "Form" > group #3 > button "OK" #0: flags are [], expected
[disabled]`). `focused` is ignored unless `A11yCompare::focus` is set.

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

For the conformance inputs and the accessibility dump, a driver adds
**inherent public methods** with these exact signatures. The test kit
calls them by name (`aluminium_testkit::native::hooks`): Rust resolves an
inherent method before the fallback trait method of the same name, so a
backend adds the method and nothing in the test kit changes. Until it
does, the fallback refuses and the scenarios that need it fail (and are
listed as expected failures).

| Method on the driver | For |
|---|---|
| `fn a11y_tree(&self) -> String` (or `Result<String, String>`) | `a11y` steps: the platform tree in the format above |
| `fn key_press(&mut self, window: WindowId, key: Key, modifiers: Modifiers)` | `key` steps, through the platform's key event delivery |
| `fn compose_text(&mut self, id: WidgetId, text: &str)` | `compose` |
| `fn commit_composition(&mut self, id: WidgetId, text: &str)` | `commit_composition` |
| `fn cancel_composition(&mut self, id: WidgetId)` | `cancel_composition` |
| `fn simulate_scale(&mut self, window: WindowId, scale: f32)` | `scale` |
| `fn simulate_system_appearance(&mut self, appearance: Option<Appearance>)` | `system_appearance` (GTK's driver has it) |
| `fn respond_to_next_file_dialog(&mut self, response: Option<Vec<PathBuf>>) -> Result<(), String>` | `cancel_next_file_dialog` (`None`), `choose_in_next_file_dialog`: each call arms one response for the next panel; a panel opened with nothing armed is cancelled. Until GTK's driver has it, the test kit cancels through its `cancel_file_dialogs` |
| `fn window_scale(&self, window: WindowId) -> f32` | the scale the backend reported to the core; the shadow lays out at it (without the hook: 1.0) |
| `fn tooltip(&self, id: WidgetId) -> Option<String>` | `expect_field(…, Field::Tooltip, …)` |
| `fn selectable(&self, id: WidgetId) -> Option<bool>` | `Field::Selectable` |
| `fn line_limit(&self, id: WidgetId) -> Option<u32>` | `Field::LineLimit` (0: no limit) |
| `fn truncation(&self, id: WidgetId) -> Option<Truncation>` | `Field::Truncation` |
| `fn control_size(&self, id: WidgetId) -> Option<ControlSize>` | `Field::ControlSize` |
| `fn button_style(&self, id: WidgetId) -> Option<ButtonStyle>` | `Field::ButtonStyle` |
| `fn indeterminate(&self, id: WidgetId) -> Option<bool>` | `Field::Indeterminate` |
| `fn opacity(&self, id: WidgetId) -> Option<f64>` | `Field::Opacity`: the opacity the platform presents a surface at, two decimals (GTK's driver has it; on AppKit the test kit reads the `NSView`'s `alphaValue`) |

The `adjust_accessibility` step sets a surface's `AccessibilityRange` through
`BackendTestDriver::adjust_accessibility`, a trait method, which goes in by
the platform's own assistive interface. A driver without it fails the step.
`perform_accessibility` does so with one of a surface's `AccessibilityActions`,
through `BackendTestDriver::perform_accessibility`: it fails where the surface
does not offer the action, or refuses it. On macOS `Select` works only in a
selection of one, and in others the row is added and removed.
`press_row` presses a row of a native table or list in the same way, through
`BackendTestDriver::press_table_row`.

The WS-1 Phase D chrome inputs go to the core trait's methods directly
(`click_toolbar_item`, `click_status_item`, `drag_divider`,
`simulate_reopen`, `simulate_quit_request`; the toolbar and status item ids
come from the shadow), and the clipboard is read back with `clipboard_text`.
The trait has no method yet for a web page's events, toolbar search or
open-URL interception (a request to WS-1); a step that needs one fails as
`missing-hook` natively, as does a split-view or web-view step while the
backend composes that widget from fallbacks (no backend declares the
capability yet).

The #12 inputs are WS-1D's unified `BackendTestDriver` methods
(`choose_menu_item(window, path)`, `respond_to_next_context_menu`,
`secondary_click`, `respond_to_next_alert`, `pointer_down`/`pointer_move`/
`pointer_up`/`pointer_cancel`, `simulate_environment`), which the backends
adopt in wave 4. Until then their methods take other parameters, so each
backend's module in `src/native/` forwards the inputs to the methods it
has (`DriverHooks::unified_input`): AppKit's `choose_menu_item(path)`,
`context_click` and `pointer_down_with`; Win32's `(x, y)` pointer methods
and `cancel_pointer`; GTK's window-and-path `choose_menu_item`,
`secondary_click(id)` (at the widget's centre), and its widget-relative
`pointer_move` and `pointer_button`. GTK alone has fingers:
`GtkTestDriver::touch(window, finger, step, at)` gives GDK a touch screen's
events, which the virtual X server cannot. X has none for a finger the
system takes away: `touch_cancelled(window, finger)` does what the backend
does on one, below GDK. GTK's context menus and alerts are
answered by the test kit as they open, from the armed answers, through
`choose_context_menu_item`, `dismiss_context_menu` and `respond_to_alert`.
`respond_to_next_file_panel` goes to `respond_to_next_file_dialog`, which
takes every path. An input with no backend method fails as `missing-hook`
(AppKit and GTK `pointer_cancel`, GTK `simulate_environment`, Win32
`secondary_click`).

The readbacks return `None` when the property does not apply to the
widget's kind, and read the native control, not what the backend last
applied. A missing readback fails as `missing-readback <field>`. The input
hooks may return `Result<_, String>` instead, to report that they could not
act. Window actions and readback are implemented in the test kit
(`src/native/`) from each driver's public API: `NSWindow` on macOS,
`GtkWindow` on Linux, and on Windows each window's top-level `HWND` from
`Win32TestDriver::window_hwnd`.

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
a timer in a conformance scenario needs a period well above `settle` (50 ms
by default; the native run uses 250 ms, and `timers` ticks every second
with 250 ms of slack on each side).

**Waiting in a native test.** `pump(max)` is not a wait: it returns at the
first moment with nothing to do, and an animation, a sheet going away or a
page loading has many of those. `max` is only its limit. So:

| To | Use | Not |
|---|---|---|
| let what is already queued be handled | `pump(SETTLE)` | |
| wait for something to happen | `wait_for(&mut driver, "the window closed", \|d\| …)`: ten seconds at most, and it fails by saying what never came (`MacosTestDriver::pump_until` returns a `bool` instead) | a `pump` and an assertion |
| see that something does *not* happen | `run_for(QUIET)`, which runs its full time, then the assertion | `pump(SETTLE)`, which proves nothing |

`wait_for`, `SETTLE` and `QUIET` are in
`crates/aluminium-macos/tests/native/macos/common.rs`; `run_for` and
`pump_until` are `MacosTestDriver`'s.

**Hooks beyond the core trait.** The test kit reaches these through
`TestDriverExt` or an `Input`; each has a test on its platform that fails if
it does nothing.

| Hook | AppKit | GTK | Win32 |
|---|---|---|---|
| `wheel`: turn the mouse wheel at a point | line-delta scroll events through the window's `sendEvent:` | XTEST buttons 4 and 5 | `WM_MOUSEWHEEL` |
| `hold_timers(held)`: no `Event::Tick` reaches the core while held; ticks due meanwhile are dropped, and the native timers keep their schedule | yes | yes | yes |
| typing in the toolbar's search field | `type_in_toolbar_search` | `type_in_toolbar_search` | not needed: the core composes the toolbar, and the step types into its `TextInput` |
| leave an alert up (`alert hold`) | `hold_next_alert`, sheets only | the dialog is not answered | `hold_next_alert`: the pump runs on a fiber, so it returns while the task dialog's own modal loop is suspended (`driver_fiber.rs`); a `NonBlocking` alert has its own thread, and the pump waits until it is up |
| leave a context menu up (`hold_next_context_menu`) | yes: the capture is the picture AppKit drew of it | yes: the popover stays | yes: the menu's own modal loop is suspended as the alert's is, and `held_context_menu_items` reads the menu itself |

`HeadlessDriver` in `src/driver.rs` is the minimal loopback implementation.
`tests/examples.rs` runs every example scenario through it, and
`tests/driver.rs` covers the checks above with deliberately faulty drivers.

### Polish assertions

`aluminium_testkit::polish` checks the rules of `DESIGN_SYSTEM.md` §9.1 on a
headless layout, under each of the three platform presets
(`Preset::{MacOS, Windows, Gnome}`: WS-9C's `Theme::macos()`,
`Theme::fluent()` and `Theme::adwaita()` on any host, with their palette,
type scale, control styles, layout table and idiom, and the preset's
control metrics with the heuristic measurer). System colours resolve to
the core's static stand-ins headless. It reads the widgets that
components tag through their test identifier: whitespace-separated
`component.part[:group]` words (`form.label:prefs`), or a bare container
tag (`group`, `list`, `banner`). The content components (WS-10A) tag theirs
the same way, so their local copies of these assertions can go.

| Assertion | Rule |
|---|---|
| `spacing_on_scale` | Gaps between adjacent tagged frames (rows, then columns within a row) are values of the theme's spacing; a gap that changes when the window is resized (the view is laid out again at two other sizes) is flexible space, and a fixed gap of any width is checked. A tagged widget in a tagged container has its leading or trailing inset on the scale |
| `window_margin` | In a window with a `page.*` tag, the content starts exactly `Space::WindowMargin` from the leading and top edges, and ends at least that far from the others (a scrolling page: from the edges of its scrollable content) |
| `form_columns_align` | Grouped (`form.row`s, or a painted `form.group`): labels at one leading inset, controls at one trailing inset per row container. Stacked: labels and controls share a leading alignment edge. Column: labels' text edges (trailing under `LabelAlignment::Trailing`) and controls' alignment edges coincide |
| `leading_edges_align` | `vstack.item`s of a group share a leading alignment edge |
| `no_clipped_text` | No label's text is larger than its frame, at 100% and at 200% text |
| `hit_targets` | Interactive frames reach the preset's minimum hit target; a target is larger than its frame only where the core gives it the presses on a surface round it (`UiCore::press_area`), not because something larger lies behind it; a `Small` segmented control, exactly as high as the theme's small control or as its text needs, reaches 24 on Windows and GNOME |
| `pixel_grid` | Frames land on device pixels at 100%, 125%, 150% and 200% |
| `button_order` | A dialog's buttons follow the idiom's order, with a default and a cancel, and no destructive default |
| `contrast` | Label text against what is behind it reaches WCAG AA (4.5:1, or 3:1 for large text and non-text); `theme_contrast` checks a theme's token pairs through the core's `Theme::contrast_issues`, with "increase contrast" on or off |
| `baselines_align` | A `form.label` and the `form.control` beside it share a first baseline within one device pixel (the backend's readback where it reports one, else the control's metrics); stacked labels and text-less controls are not compared |
| `metric_matches_platform` | The backend's reported layout table is the platform's (unless it is the core's defaults), and each `metric.<space>:g` / `metric.control_height` probe produces the reference value |
| `command_reachability` | Every declared command (`MountOptions::commands`) is reachable on the idiom through the menu bar, a toolbar or a context menu; a declared shortcut must also be bound (a shortcut alone is invisible) |

`tests/polish.rs` runs reference scenes under every preset. Each must pass
except for the findings in its `KNOWN` list, each matched exactly once
with a reason and an owner. Each seeded `Fault` must fail its assertion
under every preset and add nothing else.

**Natively.** `tests/polish_native.rs` (its own harness, one child process
per case) mounts the same scenes on the backend's test driver and builds
the `Layout` from what it reads back (`polish::native::mount_on`): frames,
visibility, scale and the native tree from the driver (first baselines and
alignment rects where a backend reports them), props and tags from a
headless shadow. Every assertion then runs unchanged, under the host's
preset. A clean scene must find exactly what the headless readback finds
(its `KNOWN` list, each entry with a reason and an owner), and each seeded
fault must fail its assertion: among them a form label moved 2pt
(`form_columns_align`) and an off-scale gap (`spacing_on_scale`). Without
`ALUMINIUM_POLISH=native` the same cases run in process through the
`HeadlessDriver` under all three presets, so `cargo test --workspace`
checks the readback path anywhere.

```sh
ALUMINIUM_POLISH=native cargo test -p aluminium-testkit --test polish_native   # needs a display
```

### Visual snapshots

`Step::Capture { name, window }` records the window's layout and, when the
driver can render it in process, its pixels. The AppKit driver caches the
content view's display, composited over the window's background colour as
resolved in its effective appearance (no view draws the backdrop). GTK
renders the whole window through a `GtkWidgetPaintable` with its own
renderer, cropped to the part of the content the window shows: its
background and the alert libadwaita draws inside it are in the picture,
which the backend's own capture (what the app drew) leaves out. A held
context menu, or an alert with a window of its own, is drawn over it at the
capture's scale, the menu where GTK placed it.
Win32 uses `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)`. A capture
changes no state: focus stays where it is and no blur fires; only the
blinking caret is hidden for the capture (a transparent insertion point on
AppKit, a `caret-color: transparent` style provider on GTK, `HideCaret` on
Win32). The layout is read after the capture, from the same settled state
(the `capture-keeps-focus` conformance scenario checks both).

One thing in a capture is not what a user sees: **the glass of an AppKit
alert or context menu is replaced by an opaque background**, the parent window's. Cached
into a bitmap it is no glass anyway: macOS 26 gives opaque white, in a dark
appearance too, where the text on it is white. So the `NSGlassView` is
hidden for the capture and shown again after it, and the
text and buttons stand on the window's background colour. The edge and the tint of
the glass are not in the picture, and so not tested.

Captures are
taken at the runner's own backing scale, which the PNG records: a
simulated `Step::Scale` relays out the core but cannot make a 1× display
render 2× pixels.

A native visual scene runs on the backend's **production** driver
(`native::launch_production`: the platform's text measurer and measured
control metrics, as a user sees the app), not the conformance driver's
heuristic measurer, and is not compared with a headless shadow. Each run
is made deterministic (§9.2):

- **Opaque materials.** The harness sets `ALUMINIUM_TEST_OPAQUE_MATERIALS=1`
  for each scene's process. AppKit then draws a glass window with the
  default window background and a material surface with its own
  background, with no effect view (a test-only flag, read when the window
  or material is made). GTK and Win32 draw no material.
- **Reduced motion.** `native::launch_for_capture` holds the environment
  at reduced motion, normal contrast and no accent override through the
  driver's `simulate_environment` (AppKit, Win32), or turns
  `gtk-enable-animations` off (GTK).
- **Accent.** Themed controls take the theme's accent. AppKit's native
  controls draw with the platform accent, which the first line of each
  native layout records (`platform accent #007AFF`), so a runner with
  another accent shows as a layout difference. Win32 draws its controls
  with the pinned environment. GTK's accent comes from the desktop portal,
  which a CI display does not have, and is not read.
- **No blank captures.** A capture or baseline with ≥ 99.5% of its pixels
  one colour is `BLANK CAPTURE` and fails; `bless` refuses to write one.

`tests/visual.rs` (its own harness, one child process per scene) captures
every example's scenes (below) and the polish settings scene. It compares each with `tests/visual/baselines/<image>/`:

1. **Layout first.** A layout that differs fails, with a line diff, and
   pixels are not compared. The numbers of the widgets' ids do not count
   (`#12` for `#13`), as long as each stands for one other throughout.
2. **Pixels.** A pixel differs when CIEDE2000 ΔE > 2.0 and it is not
   anti-aliasing (pixelmatch's heuristic). The scene fails above 0.1% of
   its pixels, or on a connected region (8-connected) over 16 device
   pixels. §9.2 sets the region threshold in device pixels, so it is the
   same at every scale.

**When a capture is taken.** Never after a fixed time alone.
On macOS (`TestDriverExt::controls_animate`) `DriverTarget::capture` waits
until the window is at rest: four frames in a row, 25 ms apart, with the same
pixels. An AppKit switch slides for 0.8 s after a click and reports no
animation, so only its picture tells; GTK's and Win32's animations are off
in a capture. A window
that still changes after 120 frames has no capture: the scene is `NOT
CAPTURED`, which fails the run, because whichever frame came last could equal
the baseline by chance. A scene that is meant to keep moving (a spinner) says
`continuous-motion` in its scene file; it is then captured as it is, and the
report's pixel source says `(still changing)`. No scene needs it today. On GTK each capture first
waits for a frame drawn after its own style change with no layout pending,
because GTK draws nothing of a widget that waits to be laid out.

**Timers in a capture.** `launch_for_capture` holds the core's timers
(`hold_timers`) from before the app first runs, and only a scene's `wait`
step lets them tick: a toast stays up however long a slow runner takes. It
is not a frozen clock. The hold drops the ticks that fall due; the native
timers keep their schedule. So a timer whose tick was dropped ticks a whole
period later, if it may by then, and in a `wait 250` a timer of 1,000 ms fires if it was started
750 ms of real time before, which the reference, with its virtual time,
does not do. A scene that needs a timer's effect should `wait` well past
it.

**Appearance.** A dark scene turns dark before its first step, so whatever
the steps open is drawn dark: AppKit keeps the picture of a context menu
from its opening.

**Scale.** Hosted runners have 1× displays and a capture renders at the
window's own backing scale, so every committed baseline is 1×. A `scale N`
step moves the window to a display of scale N: the core lays out at N
everywhere, and Win32 renders at N (`WM_DPICHANGED`), AppKit on a 1×
display does not. When the platform resizes the window on such a change
(Windows keeps a window inside the screen, so a 1000-point window at 2× on
a 1024 × 768 runner comes back about half as wide), the reference takes
the size the platform gave, so both build the same tree.
`ALUMINIUM_VISUAL_SCALE=2` runs every scene at 2× into
`target/visual/<image>@2x/`, report-only and with no goldens, for the
scale review; 2× is not gated (D6).

It writes `index.html` with the baseline, the capture and a diff mask per
scene. `<image>` is `ALUMINIUM_RUNNER_IMAGE` (CI: the pinned matrix image)
natively, and `headless-<os>` without a display (layouts only; the default
metrics follow the compiled platform). Every requested scene has a row in
the report; one whose process failed or wrote nothing is `NOT CAPTURED`.
A scene has 90 seconds. One that hangs fails and the run goes on; when three
in a row hang, the run stops and fails with their names, and the scenes left
are `NOT CAPTURED`, "not run". Otherwise a fault in the backend that hangs
every scene would end as the job's time limit, without a report.
A **headless** run gates: a layout that differs from its baseline, a scene
with no baseline (`new` is not a pass), a baseline of no scene (`ORPHAN
BASELINE`) and a run in which nothing was compared all fail it, so
`cargo test` fails in the `test` job of each platform. A **native** run
reports differences without failing (decision D6) unless told to gate; CI
gates it on macOS, Linux and Windows (WS-7 Phase E, "Changing a native golden";
Windows since 2026-12-23),
where an orphan golden (a PNG or layout of no scene) fails it too. `ALUMINIUM_VISUAL_GATE`
overrides either: `1` fails on differences, `0` only reports them
(`visual::gates`). The harness's own failures always fail the run: a scene not captured, a capture that is blank or has no layout (checked
before any baseline is looked up, `visual::capture_problem`), a blank
baseline, a baseline or report that could not be written, and a run that
compared no scene (`visual::run_fails`). Natively, the run starts with a
probe: a label shown only under reduced motion, which the capture holds and
the headless shadow does not, must be in the recorded layout, because
layouts are built from each backend's mounted widget tree
(`TestDriverExt::native_tree`), not from the shadow's.

```sh
cargo test -p aluminium-testkit --test visual                       # headless layouts
ALUMINIUM_VISUAL=native cargo test -p aluminium-testkit --test visual   # needs a display
ALUMINIUM_VISUAL=native ALUMINIUM_RUNNER_IMAGE=macos-26 ALUMINIUM_BLESS=1 \
  cargo test -p aluminium-testkit --test visual                     # write baselines
ALUMINIUM_VISUAL=native cargo test -p aluminium-testkit --test visual -- --tune
cargo test -p aluminium-testkit --test visual -- --repeat 10        # ten identical headless runs
ALUMINIUM_VISUAL=native cargo test -p aluminium-testkit --test visual -- --repeat 3 gallery
                                                                    # natively: pixels too
```

`--repeat N` captures the chosen scenes N times, each run into a directory
of its own, and fails unless every run's layouts equal the first run's and,
natively, its pixels pass the tolerance against them. It also lists the
captures whose pixels are not bit-identical though within the tolerance:
a steady capture is bit-identical, and noise is fixed in the capture
(caret, animation, scroll bar, focus ring, font), not absorbed by the
tolerance. `alu-visual compare <dir a> <dir b>` (a test-kit binary)
compares two runs' reports the same way, so two CI runs of one tree show
the noise between runners.

#### Re-blessing the headless baselines

`tests/visual/baselines/headless-{macos,linux,windows}/` hold one layout per
scene. They depend only on the OS compiled for, never on the machine, so a
difference is always a change in the code: `--repeat N` checks that (it
captures every scene N times, each run into a directory of its own, and fails
unless all runs are identical and complete). The directories hold layouts
only: an image there is an `ORPHAN BASELINE` too. Each
OS has its own baselines, and only that OS can produce them, so a change
made on one machine takes the other two from CI:

1. Push. Each platform's `test` job (on Linux its part `rest`) fails on the differences, lists them in its log
   and uploads its captures as `visual-headless-<image>`, whether it passed
   or not.
2. `tests/visual/bless-headless.sh <run id>` downloads the three reports and
   makes each platform's baselines exactly that run's captures, deleting
   those of scenes that no longer exist. First it checks each report's
   `manifest.txt` (`visual::manifest`), and it changes nothing unless the run
   captured `HEAD` (`--revision <commit>` names another commit), the three
   list the same scenes, and every scene was captured. A run that is red only
   because its baselines differ passes these checks. `--only <scene>`
   (repeatable; without its appearance, both) takes the scenes it names and
   deletes nothing. (For the OS you are on,
   `ALUMINIUM_BLESS=1 cargo test -p aluminium-testkit --test visual` does the
   same locally.)
3. Review `git diff tests/visual/baselines`. A pull request's CI tests it
   merged with `main`, so merge `main` first if the diff shows changes that
   are not yours.
4. List every changed file, or group of files with one cause, with a
   one-line reason in the pull request. **The coordinator approves the
   list**; nobody approves their own. Native goldens (`macos-26`,
   `ubuntu-26.04`, `windows-2025`) are approved the same way, with the images
   attached.

On macOS the native run must be one unsandboxed command (AppKit needs
the window server).

#### Changing a native golden

The native goldens (`tests/visual/baselines/macos-26/`, `ubuntu-26.04/`,
`windows-2025/`: `<scene>.png` and `<scene>.layout.txt`) gate the
`native` job on macOS, Linux and Windows: a scene whose layout or pixels differ,
a scene with no golden, and a golden of no scene fail it. A field's place in a
layout is its box, also where the platform's editor in it is smaller, as on
Windows. A change that is meant:

1. Push. The native jobs fail on the differences and upload their reports
   as `visual-<image>` (baseline, capture and difference mask per scene,
   whether the job passed or not). Without a gate run to spare, dispatch the
   branch with `captures_only` (and one of `platforms`): it makes the same
   report and nothing else.
2. Add the **`rebaseline` label** to the pull request.
3. `tests/visual/bless-native.sh <run id>` takes that run's captures as the
   goldens of all three images (`--image` for one, `--only <scene>` for
   some, deleting nothing). It refuses a run of another commit than `HEAD`
   (`--revision` names one) and a scene the run did not capture; without
   `--only` the goldens of scenes it did not capture are deleted. Merge
   `main` first if the diff shows changes that are not yours.
4. Put a **`## Rebaseline` section** in the pull request's description: a
   link to the run whose reports show the change
   (`https://github.com/lab255/aluminium/actions/runs/<id>`), and a line per
   changed scene, or per group of scenes with one cause, with its reason:

   ```markdown
   ## Rebaseline
   Report: https://github.com/lab255/aluminium/actions/runs/123456789
   - gallery.forms: labels 2pt closer to their fields (the new Related gap)
   - showcase-notes.delete-alert.light, showcase-notes.delete-alert.dark: the drawn alert
   ```

   A scene is named in full or without its appearance (`gallery.forms`
   covers both); a longer name does not count (`gallery.forms-error` is
   not `gallery.forms`).
5. Push the goldens. The `rebaseline rule` job checks the label, the link
   (the run must hold `visual-macos-26` and `visual-ubuntu-26.04`) and that
   every scene whose golden changed is named. It reads the description and
   labels when it runs, so re-run it after editing them. The native jobs
   then pass against the new goldens; the label does not turn the gate off,
   so a pull request cannot merge with goldens that `main` would fail on.
6. **The coordinator approves the list and the images**; nobody approves
   their own.

A pull request that changes a native golden without the label fails the
`rebaseline rule` job; one that changes pixels without changing goldens
fails the native job. The rebaseline rule and its cases are
`.github/scripts/rebaseline-check.sh` and `test-rebaseline-check.sh`.

#### Contact sheets

`tests/visual/contact-sheets.sh <run id>` (or `--from <dir>`, or
`--goldens`) builds one PNG per scene of the gallery and both showcases,
a column per platform (macOS 26, Ubuntu 26.04 GNOME, Windows Server 2025)
and a row per appearance, at 1×, into
`docs/design/screens/wave5/contact-sheets/` with an index (`README.md`)
that lists any missing capture (a striped red cell). `--scenes <prefix>`
picks others. They are the input of the wave-gate review
(`docs/design/reviews/`, `DESIGN_SYSTEM.md` §9.3) and the owner's
sign-off.

**Scenes.** Every Rust example compiled into the test kit (`examples/*-rs`, `examples/showcase-*`)
is captured in its initial window, light and dark, as `<example>.light` and
`<example>.dark` (`<example>` without `-rs`, so `showcase-notes` stays as it is); a new example needs no change
anywhere. Named states are added in one file per example,
`tests/visual/scenes/<example>.scenes`, read when the harness runs (no CI
or harness change). Each `scene <name>` block (lower-case letters, digits,
`-`) drives a fresh copy of the example and is captured as
`<example>.<name>.light` and `.dark`. Steps, one per line: `click L`,
`toggle L`, `type L "text"`, `submit L`, `set L 42`, `select L 2`,
`spin L up|down`, `focus L`, `hover L`, `press X Y` (the primary button held down at a window point, for a pressed state), `key Name` (`Enter`, `Tab`,
`Space`, `Escape`, `Backspace`, `Delete`, arrows, `Home`, `End`, `PageUp`,
`PageDown`, `F1`…`F24`, or one character, after modifiers joined by
`+`: `key primary+shift+f`, where `primary` is ⌘ on macOS and Ctrl
elsewhere), `menu "View" "Toggle Sidebar"` (a menu bar item by its path),
`toolbar-search "text"` (the toolbar's search field; `toolbar-search
"Placeholder" "text"` picks one, and is the form to use: on a platform
without native toolbars only its placeholder tells the composed toolbar's
field from the window's others), `context-menu L "Item" …` (L's context
menu, or its row's, and the item by its path; no path dismisses it;
`context-menu L hold` keeps it for `expect-context-menu` and the capture:
GTK leaves the popover up; AppKit, whose menus track in a loop of their
own, keeps what the menu showed and then dismisses it),
`click-row L` (a pointer press and release at L's centre: a list row by
its title), `alert N` / `alert dismiss` / `alert hold` (the answer to the next alert,
given before the step that opens it; `hold` leaves it up for
`expect-alert "Title"` and the capture, where it is drawn over the window
as on screen, without its shadow; on macOS only a sheet, which the shell's
alerts are, can be held), `resize W H`, `scale N` (a backing scale from 1 to 4; see Scale), `high-contrast`
(the environment asks for more contrast, the capture's other settings
kept; what Aluminium draws turns high contrast, native controls only where
the platform reads the simulated setting: the high-contrast subset is the
scenes named `*-high-contrast`), `wait MS`,
`continuous-motion` (no step: the scene never comes to rest; before the first
`scene` line it declares this of the initial window),
`capture-newest-window` (no step: the capture is of the window opened last
and still open, such as a Settings window, not of the main window),
`without-gradients` (no step: the backend has no `shape_gradients`; headless
only, so the scene names every platform in `headless-only` too; a run whose
backend does not have the change fails, `Scenario::check_capabilities`),
`expect-shown "text"`, `expect-alert "Title"`, `expect-context-menu
"Item" …` (a held menu's top-level items, a submenu as `"Title ▸"`),
`expect-absent L`, `expect-hidden "text"` (there, but hidden: a collapsed
sidebar's), `expect-captured "text"` (shown in the window the capture takes,
not only in some window), `expect-at-most W H` (that window's content size),
`expect-cell-line L "line"` (some visible line of a cell grid, without its
trailing blanks, read through `BackendTestDriver::cells`: a backend without
the grid fails it as `missing-hook cells`). A cell grid's capture also lists
its cells in the layout file: its size, top line, cursor and selection, each
row's text with its paint runs (`paint×count`), and the paints those use.
Expect what makes the scene the one its name says, so a step that did nothing
is a failure and not a capture of the wrong state. `select` chooses from the platform's own
pop-up or from a drop-down Aluminium draws (a themed `Select`): there it
presses the pointer at the control's centre, in window coordinates, and
chooses from the menu that opens. It fails unless the platform opened a menu
on that press with the reference's items in the reference's order
(`TestDriverExt::opened_context_menu`), and unless the control then shows the
item. A locator `L` is `"text"`,
`placeholder "text"`, `id name` (a `.test_id()`), `label "name"` (the
accessible name, `.a11y_label()`), `role default` /
`role cancel` / `role destructive` (a dialog's button by its role; a button
Aluminium draws itself, as on Windows, carries no destructive role, so press
that one by its text) or
`Kind#n` (`Button#3`).
A malformed file, or one naming no example, fails the run; an expectation
that fails makes the scene `NOT CAPTURED`. The syntax is in
`visual::scenes`.

**Scenes a platform cannot capture yet** are listed, one per line, in the
conformance lists, `tests/conformance/expected-fail/<platform>.txt`
(`macos`, `windows`, `linux`; `visual::expected_failures`), as
`visual/<scene>: step <n> <kind> — <reason> (owner WS-n)`. `<scene>` is a scene
with or without its appearance (`showcase-notes.delete-alert` covers
`.light` and `.dark`). A native run judges a listed scene by the step its
process failed at (the child records `step <n> <kind>` beside its capture):
that failure is `expected failure` in the report and does not fail the job;
another step or kind is `NOT CAPTURED`, saying how it differs. A listed
scene that captures is an `UNEXPECTED PASS`, which fails the job, so the
list shrinks as hooks land; an entry naming no scene fails every visual
run, headless included, on every OS. An app
lists its own scenes in the PR that adds them, typically a
scene with a step the platform's driver has no hook for. Headless, every
scene must capture.

**Adding a scene for an example** is a one-file change: create or edit
`tests/visual/scenes/<example>.scenes`,

```text
scene empty-search
  type placeholder "Search" "zzz"
  expect-shown "No results"
```

then write its headless layouts with
`ALUMINIUM_BLESS=1 cargo test -p aluminium-testkit --test visual -- <example>.`
and list the new baseline files for approval.

**Capture path.** Pixels come from the backend's `BackendTestDriver::capture`
when it has one, and otherwise from the test kit's in-process rendering
(AppKit `cacheDisplayInRect:`, GTK widget paintable, Win32 `PrintWindow`),
with the caret hidden either way. The report shows which path produced the
capture's and the baseline's pixels (also stored in each PNG). GTK layouts
start with `platform font <family> <size>`, the face fontconfig resolved,
so a missing font shows as a layout difference (CI installs Cantarell).

**Review.** Under each scene the report has the `DESIGN_SYSTEM.md` §9.3
rubric: a 0/1/2 score for each of the ten criteria, a running total with
the pass rule (16 of 20, no zero), and rows for location, criterion and
concrete fix. `review.md` beside `index.html` is the same checklist as a
stub for the reviewing agent to fill in and post.

A stale output directory without the ownership marker (as a restored CI
cache leaves it) is replaced if it holds only harness output; any other
directory is refused. Changing a baseline needs coordinator approval: list
each file with a one-line reason.

**Tolerance calibration** (`--tune`, run natively by CI on every OS). The
settings scene is captured ten times against its first capture, and once
with its page margin one point wider (`Fault::OnePointPadding`). Result
on macOS 27.2 (Apple silicon, 1× display), 2026-12-12:

| Run | Layout | Differing pixels | Largest region | Max ΔE | Verdict |
|---|---|---|---|---|---|
| 9 unchanged reruns | same | 0 of 172,800 | 0 px | 0.00 | pass |
| one-point padding | differs | 8,314 (4.81%), 2,512 anti-aliased ignored | 717 px | 98.1 | fails on layout, and on pixels |

The starting thresholds stand: unchanged runs are bit-identical (in-process
rendering has no compositor noise), and a one-point shift is caught by
the layout check alone, by the pixel fraction (48× over) and by the region
size (45× over).

### Benchmarks

`crates/aluminium-testkit/benches/list.rs` (criterion) runs the core as
under a backend, with the mutation batches dropped:

| Benchmark | Work per iteration |
|---|---|
| `reconcile/list_1000_update_every_row` | every row's text changes; the keyed reconcile sets one prop per row |
| `reconcile/list_1000_reverse` | the order reverses; every row but one moves |
| `reconcile/list_1000_mount` | build, create and lay out every row |
| `layout/list_1000_resize` | a window resize lays out every row again |

```sh
cargo bench -p aluminium-testkit --bench list -- --save-baseline before
# ...change something...
.github/scripts/bench-check.sh before      # up to 3 runs; passes on the first clean one
```

A benchmark regresses when it is more than 50% slower with 95% confidence
(the lower bound of criterion's interval for the median's change,
`.github/scripts/bench-compare.sh`). `bench-check.sh` reruns up to three
times and passes on the first attempt with no regression: a real
regression fails every attempt, a noisy neighbour rarely does. In CI the
base is measured again before the second and third attempts
(`MEASURE_BASE`), so each compares two measurements close in time.

**The place of the code.** The same instructions may run at half the speed some
bytes further on, and each binary always the same: on one runner's processor
`rows/select_all` takes 187 or 310 µs, on another `rows/select_all_holes` took
200 or 450. Any change of the core can move it there, and three attempts with
the same two binaries do not notice. So up to five benchmarks that were slower
on every attempt go to `bench-place.py`: it links base and head four times
each, the code moved by 0, 16, 32 and 48 bytes, and compares the fastest of each
four, with the same limit. If head's is not slower the check passes, with a
warning and both tables in the job's summary. In any other case it stays red as
measured: also if a link fails, the code did not move, there is no time left, or
more than five are slower, which no placement does.

`ALUMINIUM_BENCH_SLOWDOWN=n` repeats each iteration's work n times, and
`ALUMINIUM_BENCH_SLOW_PLACE` (`benches/wave6.rs`) twice, but only where the code
lies at one place. The `bench self-test` job runs the same `bench-check.sh`
against an unchanged baseline: at 2 it must fail, in every placement too, and a
slowdown of one place must pass and say so.

Measured on a busy development Mac (2026-12-12): unchanged code passed on
its second attempt, after one attempt with a single benchmark at +68%
(lower bound). The seeded 2× failed all three attempts, with three or four
of the four benchmarks over the threshold each time (+48% to +170%, lower
bounds). A quiet runner separates the two much more cleanly.

`crates/aluminium-testkit/benches/cells.rs` measures the cell grid
(`WAVE6.md` §6.7): `cells/full_frame` is a whole new 200×60 screen of
short coloured words on a mounted grid, written, diffed and turned into
one `UpdateCells` (12,000 cells and 2,070 runs every iteration, alternating
two screens so each is all new). The target is 3 ms; a full sample on an
M-series Mac measured 0.82 ms (2026-12-22). It is not yet in CI's
benchmark job. The grid's other §6.7 numbers are tests rather than
benches: `tests/cells_counts.rs` (bytes on the wire for a typed character,
a line of output and a scroll of the history), `aluminium-core`'s
`tests/cells_memory.rs` (memory for 200 columns × 10,000 lines of history)
and `tests/wave6_grid_threads.rs` (a fast writer gets one patch a frame
and keys still get through; several writers never tear a line).

### Async flows (`until`)

A step sees only what is already on screen; a worker's result arrives
later through a `UiHandle` post. `until::run_until(&mut ui, predicate,
timeout)` drains posted work (`HeadlessUi::flush`) and advances the timers
by the wall time that really passed, until the predicate holds.
`until::run_until_idle(&mut ui, timeout)` runs posted work and timers
exactly, through the core's `HeadlessUi::run_until_idle`: the headless
clock jumps to each timer as it falls due (`next_timer_due`), so a long
timeout finishes at once and a running interval is never idle
(`has_timers`), whether or not it changes the screen. It then waits 100 ms
of wall time for a worker thread to post (`UiCore::has_posted_work`), which
starts the run again. A worker that takes longer than that to post looks
idle, so wait for its result with `run_until`.

## CI (`.github/workflows/ci.yml`)

Runner images are pinned (`macos-26`, `ubuntu-26.04`, `windows-2025`), so a
GitHub image roll-over cannot move the visual baselines or the benchmark
numbers without a commit. `ALUMINIUM_RUNNER_IMAGE` is the matrix image.


| Job | Runs on | Blocking | What it does |
|---|---|---|---|
| `plan` | Ubuntu | yes | decides what the run builds (`.github/scripts/ci-plan.sh`, on the pull request's state read from the API; after labelling a draft, re-run its CI), after the self-tests of `ci-ok.sh` and `ci-plan.sh` (`.github/scripts/test-ci-ok.sh`), of `ci-changed.sh` and of `apt-install.sh`. What it decides by files it decides on a pull request by the pull request's changes, and on a push to main by those since the last commit on main whose CI completed green (`.github/scripts/ci-changed.sh`): a run that was cancelled by a newer push, or red, leaves its changes to the next one. When that commit cannot be found, every job runs. A **draft** pull request runs `check` and `test` on **Linux only**, with no benchmarks, until it has the **`full-ci`** label, and `native` on Linux too when it changes what GTK draws (aluminium-gtk, the core, the test kit, the layout crate, the examples, the scenarios and scenes, or `ci.yml`): push work in progress freely and add `full-ci` for the evidence run. A pull request that changes only `docs/` or top-level `*.md` files builds nothing. The `ios-simulator` label never expands the matrix. A ready pull request, a draft with `full-ci`, and a push to main run `check`, `test` and `native` on all three platforms. `bench` runs only when code changes (`crates/`, `examples/`, `Cargo.*`, `.github/`), and its 2x self-test only when the benchmarks or their scripts change, and on main. A `workflow_dispatch` takes `platforms` (`all`, `windows`, `macos`, `linux`): a Windows probe dispatches `windows` only. With `captures_only` as well, a dispatch is no gate but the short way to new goldens: `check` only builds the visual runner, `native` only takes the captures (uploaded as `visual-<image>`, differences and missing goldens included), and `ci-ok` fails on purpose, since nothing was tested. macOS bills ten times Linux, and a full run costs about 45 macOS minutes. |
| `check (os)` | macOS, Ubuntu, Windows | yes | fmt, clippy (`-D warnings`), rustdoc (`-D warnings`), build, the binaries that `native` runs, headless smoke of every Rust and TypeScript example (on Node and Bun too), `@able.online/aluminium-react`'s own tests and examples on both, the Node addon with the native test driver for `native`; on Linux also clippy for aluminium-core with `--features wire`, the self-tests of the smoke runner, of the rustdoc exception script and of the rebaseline rule, and `test-parts.sh`, which fails when a part of `test` builds one of our crates with other features than the whole workspace does; the test of the stack a debug build needs (`tests/stack_depth.rs`); on macOS also check, clippy and rustdoc for the iOS backend |
| `test (os, part)` | macOS, Ubuntu, Windows | yes | beside `check`, `cargo test --workspace` with our slow crates optimised (see "Optimised tests" below; on macOS in two halves beside each other, see "The AppKit tests beside the others"; test kit included, so a new test there, such as WS-11's `no_literals` source lint, runs on every OS with no CI change; the conformance scenarios on the headless loopback driver; the polish readback through the `HeadlessDriver`); the headless visual report (layouts against `headless-<os>`) uploaded as `visual-headless-<image>` on every run. macOS and Windows have one part, `all`. Linux has three: `gtk` (aluminium-gtk, with libadwaita and without), `core` (aluminium-core, also with `--features wire`, that is the binary encoding and its tag table; and the build without dev mode) and `rest` (every other crate, a new one too). `ci-plan.sh` lists the parts |
| `native (os)` | macOS, Windows (the runner's desktop session), Ubuntu (Xvfb, D-Bus session with AT-SPI) | yes | on the binaries `check` built: every Rust example on the native backend, quit by `ALUMINIUM_SMOKE_MS` and required to stay up that long (less 32 ms of timer slack, since a Windows timer can fire a tick early); then two apps in JavaScript, of the signals API and of React, typed in and pressed under Node; then every conformance scenario and example scenario on the native backend against `tests/conformance/expected-fail/<platform>.txt` (`ALUMINIUM_CONFORMANCE=native`; on Windows once more with the common controls, `native-controls`); then the polish checks on layouts read back from the native backend (`ALUMINIUM_POLISH=native`, blocking); then the visual snapshots on the native backend (blocking on macOS, Linux and Windows; Linux with GNOME's interface font) and the tolerance calibration (`--tune`, blocking), both uploaded as `visual-<image>` with the §9.3 `review.md`. Runs when `plan` says so. When scheduled on a pull request with `ios-simulator`, macOS also runs iPad conformance. |
| `oldest macOS` | macOS 15 | yes | on the binaries `check` built: `alu run` headless, then every Rust example and every conformance scenario on the AppKit backend as in `native`, and the backend's own native tests, all but one. Runs with macOS's `native`, so not for a draft without `full-ci`; see "Oldest macOS" below |
| `bench` | Ubuntu | yes | the criterion benchmarks, head against the base branch's on the same runner (`.github/scripts/bench-check.sh`: fails when a benchmark is more than 50% slower with 95% confidence on each of three attempts, the base measured again before each repeat; up to five that fail then are measured with the code in four places, `bench-place.py`, and pass with a warning in the job's summary if only the place was slow; passes with a notice when the base has none) |
| `bench self-test` | Ubuntu | yes | the same check against head itself: a seeded 2× slowdown (`ALUMINIUM_BENCH_SLOWDOWN=2`) must fail, and one that only the place of the code brings must pass. Runs when the benchmarks or their scripts change, and on main |
| `msrv` | Ubuntu | yes | `cargo check` at the `rust-version` in `Cargo.toml`, for the workspace and for the Win32 and AppKit backends on their targets |
| `cargo deny` | Ubuntu | yes | advisories, licenses, bans and sources per `deny.toml`; known advisories are ignored there one by one, each with a reason and an owner |
| `typescript (…)` | Ubuntu | yes | `npm ci`, `npm run typecheck` and `npm test` in `packages/aluminium-ts`, then the reactive tests under Bun; every step is skipped while `packages/aluminium-ts/package.json` does not exist |
| `rebaseline rule` | Ubuntu | yes | on a pull request, `.github/scripts/rebaseline-check.sh` on its labels and description as they are now (a re-run sees an edit): a native golden changes only with the `rebaseline` label and a `## Rebaseline` section that links a run holding the visual reports and names every changed scene ("Changing a native golden"); its table tests run in `check (ubuntu)` (`test-rebaseline-check.sh`) |
| `WinUI packaging` | Windows | yes | on every push to main, and on a pull request that changes `alu`, the WinUI crates or scripts, or `ci.yml`: the stage of `aluminium-winui-setup` against MSBuild's output of a reference project, two apps that share one Cargo profile, then a launch with the network off and no Windows App Runtime installed, and launches with a file missing ([WINUI.md](WINUI.md)). Microsoft's files are deleted at its end and never uploaded or cached. `winui-pin.yml` compares the pinned version with nuget.org every week and only reports |
| `WinUI content` | Windows | yes | on a pull request or a push to main that changes the WinUI preview (`crates/aluminium-winui`, `aluminium-winui-sdk`), the line to it in `aluminium-windows`, the job's scripts or `ci.yml`: every case of `content_probe` and the nine checking cases of `kinds_probe`, one program after the other, with real input and UI Automation (`.github/scripts/run-winui-content.sh`; a failing case's output is in the log). The preview's lints, unit tests and docs are in `check` and `test`. Microsoft's files are deleted at its end and never uploaded or cached |
| `WinUI conformance` | Windows | yes | on every push to main, and on a pull request that changes the WinUI preview, `aluminium-windows`, the test kit's sources, `expected-fail/winui.txt` or `ci.yml`: every conformance scenario and example scenario on the WinUI content (see "Native conformance"). Microsoft's files are deleted at its end and never uploaded or cached |
| `ci-ok` | Ubuntu | — | always runs (`if: always()`, no label or event filter); passes only if every blocking job succeeded, except for those `plan` left out (`.github/scripts/ci-ok.sh`), and never for a `captures_only` dispatch; the single check to require in branch protection |

Exceptions in blocking checks, and what removes each:

| Exception | Removed when |
|---|---|
| `deny.toml` ignores RUSTSEC-2026-0649, -0650 and -0659 (serde_json 1.0.151 via oxc) | WS-8 updates serde_json to 1.0.157 or later: delete the three entries |

No crate has a rustdoc exception now. A new one would run
`.github/scripts/rustdoc-known.sh` with the warning's first line and its
exact `<path>:<line>:<column>`; the location is required. The step fails on any other warning, on the same warning
anywhere else, and on the known one reported more than once, counting a
copy that cargo prints only as "(1 duplicate)" in its summary. Its
self-test, `.github/scripts/test-rustdoc-known.sh`, runs on Linux.

Every step and job is blocking, including native smoke and native
conformance on all three OSes (smoke on Windows since WS-5 Phase A and on
Linux since WS-6 Phase A; conformance since WS-7 Phase B, all three backends
having merged Phase A), and `ci-ok` fails if any of them does. On Linux the `Test` step sets
`ALUMINIUM_GTK_REQUIRE_DISPLAY=1`, so aluminium-gtk's native suite fails
rather than skips if it cannot start Xvfb.

**Speed and caching.** `check` builds each OS's binaries once, and
`native` runs them without compiling. The tests take longest, so they run
beside `check`, and a failing test does not keep `native` from running.
Each `test` job compiles the workspace again, on dependencies from the
cache. `Swatinem/rust-cache` keys
the cache per job, OS and `Cargo.lock`, and only `main` saves it; a pull
request restores main's cache (or the nearest by prefix) and writes
nothing, so parallel PRs do not evict main's caches. `check` and `test`
share one cache per OS, which `check` saves with the tests' dependencies in
it: GitHub keeps 10 GB for a repository, and one set of ours is 4 GB.
Packages for Ubuntu come through `.github/scripts/apt-install.sh`, which
gives a download three minutes and then tries another mirror. The npm cache works
the same way (`actions/cache/restore` everywhere, `actions/cache/save` on
`main` only). Pull request runs cancel superseded runs of the same branch.

**TypeScript (WS-8).** The `typescript` job runs the commands WS-8 Phase A
specified: `npm ci --prefix packages/aluminium-ts`,
`npm run typecheck --prefix packages/aluminium-ts`,
`npm test --prefix packages/aluminium-ts`, and
`bun packages/aluminium-ts/test/reactive.test.mjs`. Each step is guarded on
`packages/aluminium-ts/package.json` existing, so the job is a no-op before
WS-8 Phase A merges.

### Optimised tests

The `test` job builds `aluminium-core`, `aluminium-testkit` and `aluminium-taffy` with
`opt-level = 1` (`.github/optimised-tests.toml`, given to cargo with
`--config`). The tests then take about a quarter of the CPU time. Debug
assertions and overflow checks stay on, because the file sets nothing but
`opt-level`, which `test-ci-ok.sh` checks.

- **CI only.** Building takes two and a half times the CPU time, which pays when
  every test runs once and not when you change the core and run a few. To try
  it: `cargo test --config .github/optimised-tests.toml --workspace`.
- **The stack.** Optimised frames are about half as large, so
  `tests/stack_depth.rs` would prove nothing there. `test` skips it
  (`ALUMINIUM_STACK_DEPTH=skip`) and `check` runs it, unoptimised. One of its
  tests puts a deep frame under the gallery's pickers that only an
  unoptimised build cannot bear, and fails where the build can.
- What `native` runs is built by `check`, unoptimised, as an app in
  development is.

### The AppKit tests beside the others

On macOS `test` runs `.github/scripts/appkit-beside.sh`. The AppKit tests mostly
wait, for an animation or to see that nothing happens, so they run beside the
other test programs, which compute. That is some 7 minutes less.

- **In turn, after both:** what judges time, or uses the screen, the pasteboard
  or the focus outside the AppKit tests, listed with its reason in
  `.github/tests-in-turn.txt`. **Put a new test there** when it fails if something
  takes too long, or when it opens a window outside aluminium-macos's `native`.
  The AppKit tests are one program and always run one after the other.
- **Every test runs once.** A name on the list that no test has fails the job.
- **The log** has the AppKit tests whole, then the other programs, then those in
  turn. Where a program says "(not in this group)", it runs in another.
- Cargo starts each program through `appkit-beside-runner.sh`, which picks the
  tests. `test-appkit-beside.sh` checks both scripts.

Two of the AppKit tests, `rings::a_late_one_comes_to_the_screen` and
`rings::a_click_takes_it_from_the_screen`, look at the focus ring on the screen,
as no capture of a view has it. They take a picture of their own window with
`screencapture`, and only where `ALUMINIUM_TEST_SCREEN=1`, which CI's macOS jobs
set. Elsewhere they say that they were left out: macOS may ask you to let your
terminal record the screen.

### Oldest macOS

macOS 14 is the floor: the oldest macOS that Aluminium is for
([decision D9](design/DESIGN_SYSTEM.md)).

| macOS | What we know |
|---|---|
| 26 | the full suites run on it |
| 15 | the oldest that is tested: in the job `oldest macOS` programs start, headless and with every Rust example's window, and the conformance scenarios and the backend's own native tests pass, but for one that is set aside: `behind_again::a_drag_is_over_when_the_dialog_goes_too`, where now and then the slider ends a drag that the test made as it begins |
| 14 | the floor: expected to work, never run, as GitHub has no runner for it any more |
| before 14 | not supported, even where a program starts |

The systems draw some controls at different sizes: a regular switch is 54×24 on
26 and 42×25 on 15. The switch's size in conformance is the running system's
own; the headless reference has macOS 26's.

dyld starts a program only if the system has every symbol it is linked to, used
or not, and a runner with a current macOS cannot notice one that is too new. So
`check` runs `.github/scripts/macos-oldest.mjs` on `alu`, an example and the
Node and Bun libraries: it compares what they link with the availability marks
in the SDK's headers, and refuses what came after macOS 14. If it fails, do
without the constant (a role's name is a string of our own), or load it at run
time.

It does not see classes and selectors, which are looked up as they are used.
Ask for one that is newer than macOS 14 through
`crates/aluminium-macos/src/appkit/availability.rs`, with a fallback, and test
the fallback with `MacosTestDriver::pretend_legacy_macos`.
