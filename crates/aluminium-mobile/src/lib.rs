//! # aluminium-mobile
//!
//! Mobile backends for [Aluminium](https://github.com/eliotlim/aluminium):
//! a **UIKit (iOS) backend** plus a concrete Android design
//! (see this crate's `README.md`).
//!
//! ## The same core, on a phone
//!
//! Aluminium backends are thin by design: the core owns the widget tree,
//! reactivity, and layout, and talks to the platform through the small
//! `aluminium_core::Mutation`/`aluminium_core::Event`
//! protocol (`docs/BACKEND_CONTRACT.md`). Nothing in that protocol is
//! desktop-specific, so the mobile story is *the same application code*:
//!
//! * **Reactivity and views** — signals, memos, `Dyn` rebuilds, and the
//!   view builders (`Column`, `Text`, `Button`, …) run unchanged; they never
//!   touch platform APIs.
//! * **Layout** — the core computes every frame with the same flexbox engine
//!   and hands the backend final rectangles. UIKit is natively y-down with a
//!   top-left origin and logical points, so the backend applies frames
//!   verbatim — no flipping, no DPI math.
//! * **Responsive breakpoints** — `use_breakpoint()` maps window width to
//!   `Compact` / `Medium` / `Expanded`. A phone *is* the `Compact`
//!   breakpoint (portrait iPhones are < 600 pt wide), an iPad is `Medium`
//!   or `Expanded` depending on orientation and split-view. An app whose
//!   desktop window narrows to a phone-ish layout at `Compact` is already a
//!   mobile app; rotation and iPad split-view arrive as ordinary
//!   `WindowResized` events.
//! * **Controls** — the fourteen protocol widget kinds map to first-class
//!   UIKit controls: `UILabel`, `UIButton`, `UITextField`, `UISwitch` (+
//!   adjacent `UILabel`, composed as a checkbox; bare and scaled to frame
//!   for `Switch`), `UISlider`, `UIScrollView`, `UITextView`, `UIImageView`,
//!   `UIProgressView` (+ overlaid `UIActivityIndicatorView` for
//!   `Indeterminate`), a pop-up `UIButton` (`UIMenu` of `UIAction`s) for
//!   `Select`, SF-Symbol-glyph `UIButton` rows for `RadioGroup`, a
//!   `UITextField` + `UIStepper` composite for `NumberInput`, and a
//!   separator-colored hairline `UIView` for `Divider`.
//!
//! What *does* differ is process shape, and it is contained entirely inside
//! this crate: iOS owns window geometry (`CreateWindow` sizes are ignored;
//! real sizes arrive via `WindowResized`), the app never exits
//! (`Mutation::Quit` stops native event sources), and startup runs through
//! `UIApplicationMain` rather than a `main` loop the backend writes itself.
//!
//! ## What is implemented vs. scaffold
//!
//! | Piece | Status |
//! |-------|--------|
//! | iOS backend ([`IosBackend`], [`launch`]) | Draws and reacts in the iPad simulator (`examples/ipad-rs`); **not tried on a device**. Gaps are listed in `README.md` |
//! | Text measurement (`NSString` bounding rects, system font) | Implemented |
//! | Rotation / split-view resizes → `WindowResized` | Implemented (`viewDidLayoutSubviews`) |
//! | On-screen keyboard → `WindowResized` | Implemented; not while the focus is in a web page, which WebKit moves itself |
//! | Web views (`WKWebView`) | Implemented, over `aluminium-apple-web`; a page's `alert` and `confirm` are `UIAlertController`s, its `prompt` a view like one |
//! | Safe-area handling (content view inset from notch/home indicator) | Implemented |
//! | Test driver ([`run_tests`], [`IosTestDriver`]) | Runs the conformance scenarios in the simulator (`tests/conformance/ios/run-simulator.sh`) |
//! | Android backend | **Design only** — JNI → `android.widget` mapping in `README.md`, no code |
//!
//! On non-iOS targets this crate compiles to documentation only; the
//! [`IosBackend`] type and [`launch`] entry point exist when
//! `target_os = "ios"`.
//!
//! ## Building for iOS
//!
//! Requires the `aarch64-apple-ios` toolchain (`rustup target add
//! aarch64-apple-ios`) and an app shell (cargo-mobile2 or an Xcode project
//! linking a Rust static library). `README.md` has step-by-step
//! instructions; [`launch`] documents the entry-point patterns.

#![warn(missing_docs)]

#[cfg(target_os = "ios")]
mod ios;
#[cfg(any(target_os = "ios", test))]
mod ios_metrics;
#[cfg(any(target_os = "ios", test))]
mod rules;

#[cfg(target_os = "ios")]
pub use ios::{
    launch, run_tests, IosBackend, IosTestDriver, PageDialogPlaces, PageDialogSnapshot, PromptInput,
};
