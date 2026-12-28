# aluminium-mobile

Mobile backends for Aluminium: a **UIKit (iOS) backend** and a
concrete design for an Android backend.

## Status — honest version

| Piece | State |
|-------|-------|
| iOS backend (`IosBackend`, `launch`) | **Runs in the iPad simulator (iOS 27.3), not tried on a device.** `examples/ipad-rs` draws a label, button, text input and scroll view, and a UI test taps, types on the on-screen keyboard, scrolls and rotates it. The conformance scenarios for those four pass; `tests/conformance/expected-fail/ios.txt` lists what the others lack. The other widget kinds listed below type-check (enforced in CI) but have not been looked at on iOS. |
| Text measurement | Implemented (`NSString` `boundingRectWithSize:…` + `UIFont systemFontOfSize:`, cached fonts). |
| Rotation / iPad split-view | Implemented: `viewDidLayoutSubviews` → `Event::WindowResized` with the safe-area size. |
| On-screen keyboard | Implemented: a docked keyboard shortens the content view (`WindowResized`), and the field being edited is scrolled into view. Not while the focus is in a web page: WebKit moves the page itself. |
| Web views | Implemented (`src/ios/web_view.rs`), over the code shared with macOS (`aluminium-apple-web`). A page's dialogs show the whole host that asks, or whole labels of the end of a very long one, and piles of combining marks in the page's text are cut down so that they do not reach it. The conformance scenarios for web views pass, and the UI test types into a page. It also answers a page's dialogs, chooses it a photo, and types hardware keys into it. |
| Safe areas | Implemented: widgets live in a content view inset from the notch / home indicator. |
| Android backend | **Design only** (below). No code. |

Platform-behavior notes (all documented in `src/ios.rs`):

* `Mutation::Quit` stops timers and preference observations. UIKit controls
  process lifetime. `CloseWindow` removes the `UIWindow`.
* The main run loop delivers timers and work posted by other threads.
  Windows report light and dark appearance, including per-window overrides.
  UIKit reports reduced motion and increased contrast.
* Tab follows native sibling order after insertions and moves. Hidden
  ancestors exclude their children. Text fields and text views keep marked
  text while composing. The window routes hardware shortcuts and button
  roles after giving editing and the input method priority.
* `CreateWindow` sizes are ignored; iOS dictates geometry. The core receives
  the real size via `WindowResized` on the first layout pass.
* `WidgetKind::Checkbox` is composed (UIKit has no checkbox): a container
  `UIControl` + `UISwitch` scaled into the 24 pt chrome column the shared
  layout allocates + an adjacent `UILabel`. Tapping anywhere in the control
  toggles it; the text doubles as the switch's `accessibilityLabel`.
* `WidgetKind::ProgressBar` is composed too: `UIProgressView` has no
  indeterminate/marquee mode, so the bar carries a centered
  `UIActivityIndicatorView` — `Indeterminate(true)` empties the track and
  spins it, `false` restores the most recent `Value`.
* `WidgetKind::Select` is the modern pop-up button: a `UIButton` with
  `showsMenuAsPrimaryAction` + `changesSelectionAsPrimaryAction` and a
  `UIMenu` of `UIAction`s. `Items`/`Selected` changes rebuild the menu with
  the selection preserved/clamped silently; only a user pick runs an action
  handler, so programmatic changes never emit `SelectionChanged`.
* `WidgetKind::Switch` is a bare `UISwitch` scaled (UIKit pins it to
  51×31 pt) and centered in the protocol frame via a container view.
* `WidgetKind::RadioGroup` is composed (UIKit has no radio control): one
  container view holding a system `UIButton` per item with SF Symbol
  `circle` / `inset.filled.circle` glyphs. Selection is backend-managed;
  `Items`/`Selected` keep/clamp it silently, only a user tap emits
  `SelectionChanged`.
* `WidgetKind::NumberInput` is composed too: `UITextField` + trailing
  `UIStepper` (which owns the min/max/step state and clamps every set).
  Arrow taps emit `ValueChanged`; typed edits commit on Return or focus
  loss — unparseable input reverts the display and emits nothing.
* `WidgetKind::Divider` is a `UIView` filled with the platform separator
  color; the 1 pt frame is the line, so orientation flips need no restyle.
* `WidgetKind::WebView` is a `WKWebView`. While the focus is in a page, a
  docked keyboard counts as covering nothing: the window keeps its size, no
  `WindowResized` is sent, and WebKit moves the page. Native widgets below the
  web view stay covered meanwhile. Safari's Web Inspector can open the page
  only with this crate's `web-inspector` feature, off by default, in a build
  with debug assertions (iOS 16.4).
* A page's `alert`, `confirm` and `prompt` are `UIAlertController`s over the
  web view's window, one at a time (`src/ios/dialog.rs`). Limits, the offer to
  stop them and the answers are macOS's; `docs/BACKEND_CONTRACT.md` has them.
  An alert has no checkbox, so the offer is a button, which also cancels.
  A `prompt` names the page's origin twice: in the title, and in the line above
  the field, which stays in sight when a long message has scrolled the title
  away. A dialog that UIKit takes down with a controller below it is cancelled.
* A file input is WebKit's own: its menu, and the photo and document pickers.
  The menu can offer the camera on a device, so any app whose pages can have a
  file input needs `NSCameraUsageDescription` in its `Info.plist`, also if it
  never uses the camera itself: iOS ends an app that opens the camera without
  it. Choosing photos or files needs no description.
* While a page has the focus it gets every hardware key, except that the
  window's shortcuts with Command come first. Taking the focus ends that of
  the control that had it, and any key repeat.
* `WindowResized` is sent when the size has changed, not after every layout.
* Scene lifecycle, with one scene: UIKit stops an app linked with the iOS 27
  SDK at launch if it does not use scenes, so the backend names its own scene
  delegate. Keep the `UIApplicationSceneManifest` key in the app's
  `Info.plist`, with `UIApplicationSupportsMultipleScenes` false and no scene
  configurations, as `examples/ipad-rs/Info.plist` has it. On iOS 27 and
  later the conformance self-test also requires an app without the key to
  start. On iOS 17 to 26 the key opts the app into scenes, so the harness
  skips that one case.
* Only an ordinary application scene gets the windows. An external display's
  scene, which iOS before 27 connects by itself, is left empty, and a second
  application scene does not take the windows while the first is connected.
  Every window fills the one scene, the newest on top. This decision and the
  keyboard's overlap are in `src/rules.rs`, with tests that run on any host.

## Known gaps

What the core protocol has and this backend does not do yet:

* **Keys a page has no use for** end in the page: WebKit does not say which
  they are. On macOS they go on to the window's buttons and focus order.
* **Ignored** props include accessibility props other than the identifier,
  button styles, control sizes, numeric font weights, font families and
  context menus.
* **Untested on a real system event:** an external display connecting, the
  system disconnecting and replacing the scene, and a floating keyboard.
* **Drawn as an empty view:** `Surface` (its children show, its background,
  border and clicks do not), `SecureInput`, `Shape`, `SplitView`,
  `LogView`, `Table`, `DatePicker`, `ColorWell`, `CellGrid`.
* **Colours:** system colours are the light-appearance table, also in dark
  mode; only the default label colour follows it.
* **Sizes are a Mac's:** 13pt text and 24pt controls. The core has no iOS
  platform, so the theme's type scale and spacing are macOS'.
* **Stale against the contract:** the checkbox's 24pt glyph column (the core
  now reserves 22pt) and the radio rows' pitch (`RADIO_ROW_GAP`).

## Tests

* `src/rules.rs` has unit tests that run on any host.
* `tests/conformance/ios/run-simulator.sh` runs the test kit's scenarios inside
  a test app, through `IosTestDriver` (`src/ios/driver.rs`), and compares every
  widget with the headless reference. What fails, and which card is to fix it,
  is in `tests/conformance/expected-fail/ios.txt`.
  The `environment` scenario injects an event into the driver. It checks how
  the app responds, but does not change system settings or exercise UIKit's
  notifications for reduced motion and increased contrast. The `wake` scenario
  includes a worker post while the app is idle. The `window-focus` scenario
  also checks which UIKit window is key after a request to focus a control.
* `examples/ipad-rs/test-simulator.sh` is a UI test, for what needs a real
  touch, the on-screen keyboard, the safe area or a rotation: the driver sends
  actions to the controls, and gives windows a size of their own.

## Try it in the simulator

```sh
examples/ipad-rs/run-simulator.sh    # build, bundle, install, launch
examples/ipad-rs/test-simulator.sh   # drive it with touches (needs xcodegen)
tests/conformance/ios/run-simulator.sh   # the conformance scenarios
```

No signing identity or Xcode project is needed: the script puts the binary and
an `Info.plist` in a bundle.

## Building for iOS

Prerequisites: macOS with Xcode (device builds need a signing identity), and
the iOS Rust target:

```sh
rustup target add aarch64-apple-ios        # device
rustup target add aarch64-apple-ios-sim    # Apple Silicon simulator
```

### 1. Sanity check the crate compiles for iOS

```sh
cargo check --target aarch64-apple-ios -p aluminium-mobile
```

### 2. Write the app crate

```toml
# Cargo.toml
[package]
name = "my-app"

[lib]
crate-type = ["staticlib"]   # for the Xcode route; cargo-mobile2 sets this up itself

[dependencies]
aluminium-core = { path = "../aluminium/crates/aluminium-core" }
aluminium-mobile = { path = "../aluminium/crates/aluminium-mobile" }
```

```rust
use aluminium_core::prelude::*;

fn build_app() -> App {
    App::new().window(Window::new("Hello", || {
        Column::new().child(Text::new("Hello from Aluminium on iOS")).into()
    }))
}

#[no_mangle]
pub extern "C" fn aluminium_main() {
    aluminium_mobile::launch(build_app()); // never returns
}
```

### 3a. Package with cargo-mobile2

```sh
cargo install cargo-mobile2
cargo mobile init          # generates the Xcode project around your crate
cargo apple open           # open in Xcode; run on simulator/device from there
```

Use your Rust `main`/entry point as the template dictates (recent templates
call straight into Rust; `launch` works from either a `fn main()` or the
exported `extern "C"` symbol — see the `launch` rustdoc for both patterns).

### 3b. Or a hand-rolled Xcode project (xcodegen)

1. `cargo build --target aarch64-apple-ios-sim --release` → produces
   `target/aarch64-apple-ios-sim/release/libmy_app.a`.
2. Create a minimal `main.m`:

   ```objc
   extern void aluminium_main(void);
   int main(int argc, char *argv[]) { aluminium_main(); }
   ```

3. `project.yml` (xcodegen): an `application` target with `main.m` as the
   only source; link `libmy_app.a` plus `UIKit.framework`; add an
   `Info.plist` (see `examples/ipad-rs/Info.plist`).
4. `xcodegen && open MyApp.xcodeproj`, then build & run.

### What to verify first on a simulator

1. Launch → window appears, background follows light/dark mode.
2. Rotate → layout reflows (a `Dyn` over `use_breakpoint()` restructures).
3. Type in a `TextInput` → caret survives reactive echoes (controlled-input
   rule).
4. A long `Column` inside `Scroll` scrolls with correct content size.
5. Type in a `TextArea` → Enter inserts a newline (no `Submitted`), caret
   survives echoes.
6. Pick from a `Select` → the pop-up menu opens, the button title tracks the
   pick, and rebuilding `Items` reactively keeps/clamps the selection
   without firing the app's `on_select`.
7. Flip a `ProgressBar` to `Indeterminate` and back → spinner runs, then the
   last value reappears.
8. Tap `RadioGroup` rows → the filled glyph follows the tap, and a reactive
   `Items` swap keeps/clamps the selection without firing `on_select`.
9. In a `NumberInput`, tap the stepper arrows (value clamps at the range
   ends) and type a value + Return → parseable input commits clamped,
   garbage reverts to the last value without firing `on_change`.

## Android design (one page, actionable)

Goal: the same thin-backend shape — a flat `WidgetId → android.view.View`
map, no layout logic — implemented in Rust via the `jni` crate against
`android.widget`. Rust runs on the Android **UI thread**; there is no
`UiCore` off-thread access, same as every other backend.

### Process shape and event loop

* Ship as a `cdylib` loaded by a tiny Kotlin/Java `Activity`
  (`System.loadLibrary`), or via `cargo-mobile2`'s android template
  (`android-activity` crate not required — we don't need a native window,
  we need the JVM widget toolkit).
* `Activity.onCreate` calls `native void aluminiumInit(Activity)`. That JNI
  entry stores a `JavaVM` + global ref to the activity, calls
  `core.set_measurer(...)`, `core.init()`, and applies the batch. All later
  calls arrive on the UI thread via listener callbacks, mirroring
  `UIApplicationMain` never returning: Rust never owns the loop, Android
  does.
* `Mutation::Quit` maps to `Activity.finish()` (unlike iOS, Android has a
  sanctioned way to close an activity).

### Widget mapping table

| Protocol | android.widget | Notes |
|----------|----------------|-------|
| Window / content area | `Activity` + one `FrameLayout` content view | `setContentView`; frames via `FrameLayout.LayoutParams(width, height)` + `leftMargin`/`topMargin` — y-down top-left origin matches the protocol. |
| `Label` | `TextView` | `setText`, `setTextSize(TypedValue.COMPLEX_UNIT_DIP, pt)`, `setTypeface(BOLD)`, `setTextColor`, `setGravity` for `Align`, `setMaxLines(1)`/unbounded for `Wrap`. |
| `Button` | `Button` | `setOnClickListener` → `Clicked`. |
| `TextInput` | `EditText` | `addTextChangedListener` → `TextChanged`; `setOnEditorActionListener` (IME_ACTION_DONE) → `Submitted`; controlled-input rule: compare `getText()` before `setText`, and guard the watcher with a `suppress` flag — **Android fires watchers on programmatic sets**, unlike UIKit. |
| `Checkbox` | `CheckBox` | Real checkbox with built-in label — simpler than iOS. `setOnCheckedChangeListener` → `Toggled`; guard programmatic `setChecked`. |
| `Slider` | `SeekBar` | Integer-valued: scale `Range{min,max}` onto 0..=10_000 ticks and map back in `onProgressChanged` (`fromUser == true` only) → `ValueChanged`. |
| `Scroll` | `ScrollView` + inner `FrameLayout` | Content size = inner layout's `LayoutParams` from `SetScrollContentSize`. |
| `TextArea` | `EditText` | `setSingleLine(false)` + `setGravity(TOP\|START)`; same `TextWatcher` + suppress-flag rule as `TextInput`. No editor action listener — Enter inserts a newline, there is no `Submitted`. |
| `Image` | `ImageView` | `BitmapFactory.decodeFile` (null on failure → clear the drawable, log, never throw); `setScaleType`: `FIT_CENTER` / `CENTER_CROP` / `FIT_XY` for `Contain` / `Cover` / `Stretch`. |
| `ProgressBar` | `ProgressBar` (`progressBarStyleHorizontal`) | Indeterminate is native here (`setIndeterminate`), unlike iOS; determinate values scale onto `setMax(10_000)`/`setProgress` like the slider. |
| `Select` | `Spinner` + `ArrayAdapter<String>` | `onItemSelectedListener` → `SelectionChanged`; keep/clamp selection on adapter swaps and guard programmatic `setSelection` with a suppress flag — **Android fires the listener on programmatic selection**, unlike UIKit's menu rebuild. |
| `Switch` | `SwitchCompat` / `Switch` | Native switch (no composition needed); `setOnCheckedChangeListener` → `Toggled`, guard programmatic `setChecked`. |
| `RadioGroup` | `RadioGroup` + `RadioButton` children | Android's grouping container maps 1:1 to the one-logical-widget rule; `setOnCheckedChangeListener` → `SelectionChanged`, guard programmatic `check()` and adapter-style item swaps (keep/clamp silently). |
| `NumberInput` | `EditText` (`inputType=numberDecimal\|numberSigned`) + two small `Button`s (or `NumberPicker`) | No stock spin box outside pickers; arrows step-and-clamp → `ValueChanged`, commit typed text on IME done / focus loss, revert on parse failure. |
| `Divider` | `View` with `?android:attr/listDivider` background | The 1 px-scaled frame is the line; orientation falls out of the frame. |

Logical points ↔ pixels: multiply by `displayMetrics.density` when setting
pixel-based `LayoutParams`; text APIs take DIP directly. This is the Win32
`dpi/96` rule with a different constant source.

### Event bridging (JNI callback class)

One Java class, `AluminiumBridge`, is the single listener for everything
(the Android analogue of iOS's `AluminiumEventProxy`):

* Implements `View.OnClickListener`, `TextWatcher`,
  `OnCheckedChangeListener`, `OnSeekBarChangeListener`,
  `OnEditorActionListener`, and a layout listener
  (`View.addOnLayoutChangeListener` on the content view → `WindowResized`;
  configuration changes/rotation arrive here).
* Each callback calls **one** native method:
  `native void emit(long widgetId, int eventKind, String text, double value)`
  — flat args, no JNI object marshalling on the hot path.
* The Rust side of `emit` looks up the id, builds the `Event`, calls
  `core.handle_event`, and applies the batch by calling back *into* Java
  through cached `jmethodID`s (cache every method id at init; JNI lookups
  are the slow part).
* View↔id: store the widget id directly on the view with `View.setTag`
  (or key the bridge's listener registration per-view so `emit` gets the id
  from the registration closure) — no reverse pointer map needed.

### Text measurement

`android.text.StaticLayout` (wrapping) / `Paint.measureText` +
`Paint.FontMetrics` (single line) with `Typeface.DEFAULT`/`DEFAULT_BOLD` at
the DIP-scaled size, returning DIPs. One cached `TextPaint` per (size, bold),
mirroring the iOS font cache. Called synchronously during layout via JNI —
measured to be fine at UI scale, but batchable later (measure requests could
be arrays) if profiling demands.

### What the protocol needs (gaps found by this design)

Nothing blocking: all ten mutations and eight events map. Two friction
points worth noting for core evolution:

1. **Slider granularity** — `SeekBar` is integer-based; the 10k-tick
   scaling is invisible at UI scale. `Prop::Step` now exists for
   `NumberInput`; extending it to `Slider` would let all backends express
   discrete sliders honestly.
2. **IME insets** — on-screen keyboards shrink the usable area. Reporting
   the keyboard-adjusted viewport as `WindowResized` (Android:
   `WindowInsetsCompat.Type.ime()`; iOS: `keyboardWillChangeFrame`) is the
   right protocol-preserving move; no new message needed, but backends must
   agree on the convention.

Estimated size: comparable to `ios.rs` (~1,400 lines Rust + ~150 lines
Java).
