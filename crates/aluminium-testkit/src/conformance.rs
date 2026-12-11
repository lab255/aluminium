//! Native conformance: the scenario set, the per-platform expected-failure
//! lists, and the verdict over a run.
//!
//! [`scenarios`] is the set every backend runs through its test driver
//! (`tests/conformance.rs`, through [`DriverTarget`](crate::DriverTarget)):
//! after every step the native tree must equal the headless one, and each
//! [`Step::A11y`](crate::Step::A11y) compares the accessibility trees. Each
//! scenario exercises one feature, so a platform that lacks the feature
//! fails exactly the scenarios that need it.
//!
//! A scenario a backend cannot pass yet is listed, with the reason, in
//! `tests/conformance/expected-fail/<platform>.txt` ([`ExpectedFailures`]).
//! A listed scenario that fails is reported as an expected failure; one
//! that passes fails the run ([`verdict`]), so the list cannot go stale.
//! Each backend's PR removes its own entries as it implements features.
//!
//! The scenario set must exercise every `Prop` and `Event` variant of the
//! protocol: `tests/coverage.rs` enumerates the variants from
//! `aluminium-core/src/protocol.rs`, records which ones the scenarios
//! produce, and fails on any variant that is neither covered nor exempted
//! in `tests/conformance/uncovered.txt`.

use crate::examples::Example;
use crate::scenario::{Expect, Locator, Scenario};
use aluminium_core::prelude::*;
use aluminium_core::{
    interval, open_file_dialog, set_window_appearance, use_appearance, Appearance,
    FileDialogOptions, FontFamily, ImageFit, Material, Rgba, WidgetKind, WindowAppearance,
};
use aluminium_core::{Checkbox, Slider, Switch, TextArea, TextInput};
use aluminium_core::{Column, Row, Text};
use aluminium_core::{Image, NumberInput, ProgressBar, RadioGroup, SecureInput, Select, Surface};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

/// The platforms with a native conformance run, as named in the
/// expected-failure file names.
pub const PLATFORMS: [&str; 3] = ["macos", "windows", "linux"];

/// The checked-in expected-failure list of each platform.
pub const EXPECTED_FAILURES: [(&str, &str); 3] = [
    (
        "macos",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/macos.txt"
        )),
    ),
    (
        "windows",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/windows.txt"
        )),
    ),
    (
        "linux",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/linux.txt"
        )),
    ),
];

/// The platform this build runs natively on, if it has a backend.
pub fn current_platform() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("macos")
    } else if cfg!(target_os = "windows") {
        Some("windows")
    } else if cfg!(target_os = "linux") {
        Some("linux")
    } else {
        None
    }
}

/// The parsed expected-failure list of `platform`.
pub fn expected_failures(platform: &str) -> Result<ExpectedFailures, String> {
    let (_, text) = EXPECTED_FAILURES
        .iter()
        .find(|(name, _)| *name == platform)
        .ok_or_else(|| format!("no expected-failure list for {platform:?}"))?;
    ExpectedFailures::parse(text).map_err(|e| format!("expected-fail/{platform}.txt: {e}"))
}

/// Scenarios a platform is known to fail, each with the reason.
///
/// The file format: one entry per line, `<scenario>: <reason>`. Blank
/// lines and lines starting with `#` are ignored. A reason is required,
/// and a scenario may be listed once.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ExpectedFailures {
    pub entries: BTreeMap<String, String>,
}

impl ExpectedFailures {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut entries = BTreeMap::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fail = |m: &str| format!("line {}: {m}: {line:?}", number + 1);
            let (name, reason) = line
                .split_once(':')
                .ok_or_else(|| fail("expected `<scenario>: <reason>`"))?;
            let (name, reason) = (name.trim(), reason.trim());
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Err(fail("the scenario name must be one word"));
            }
            if reason.is_empty() {
                return Err(fail("every expected failure needs a reason"));
            }
            if entries
                .insert(name.to_string(), reason.to_string())
                .is_some()
            {
                return Err(fail("scenario listed twice"));
            }
        }
        Ok(ExpectedFailures { entries })
    }

    /// Entries that name no scenario in `names`.
    pub fn unknown<'a>(&'a self, names: &[String]) -> Vec<&'a str> {
        self.entries
            .keys()
            .filter(|name| !names.contains(name))
            .map(String::as_str)
            .collect()
    }
}

/// How one scenario went.
#[derive(Clone, PartialEq, Debug)]
pub enum Outcome {
    Passed,
    /// The failure message (a [`ScenarioError`](crate::ScenarioError), a
    /// driver that could not start, or a panic).
    Failed(String),
}

/// One scenario's line in the report.
#[derive(Clone, PartialEq, Debug)]
pub enum Judgement {
    Passed,
    /// Failed, and listed with this reason.
    ExpectedFailure {
        reason: String,
        message: String,
    },
    /// Listed, but passed: the entry must be removed.
    UnexpectedPass {
        reason: String,
    },
    Failed {
        message: String,
    },
}

impl Judgement {
    pub fn is_ok(&self) -> bool {
        matches!(self, Judgement::Passed | Judgement::ExpectedFailure { .. })
    }
}

/// The result of a run against one platform's list.
#[derive(Clone, PartialEq, Debug)]
pub struct Verdict {
    pub platform: String,
    pub judgements: Vec<(String, Judgement)>,
    /// List entries that name no scenario.
    pub stale_entries: Vec<String>,
}

impl Verdict {
    pub fn passed(&self) -> bool {
        self.stale_entries.is_empty() && self.judgements.iter().all(|(_, j)| j.is_ok())
    }

    pub fn count(&self, f: impl Fn(&Judgement) -> bool) -> usize {
        self.judgements.iter().filter(|(_, j)| f(j)).count()
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = format!("tests/conformance/expected-fail/{}.txt", self.platform);
        for (name, judgement) in &self.judgements {
            match judgement {
                Judgement::Passed => writeln!(f, "conformance {name} ... ok")?,
                Judgement::ExpectedFailure { reason, message } => {
                    let first = message.lines().next().unwrap_or_default();
                    writeln!(f, "conformance {name} ... expected failure ({reason})")?;
                    writeln!(f, "    {first}")?;
                }
                Judgement::UnexpectedPass { reason } => writeln!(
                    f,
                    "conformance {name} ... UNEXPECTED PASS: remove it from {file} \
                     (it was listed as: {reason})"
                )?,
                Judgement::Failed { message } => {
                    writeln!(f, "conformance {name} ... FAILED")?;
                    for line in message.lines() {
                        writeln!(f, "    {line}")?;
                    }
                }
            }
        }
        for name in &self.stale_entries {
            writeln!(f, "{file} lists {name:?}, which is not a scenario")?;
        }
        writeln!(
            f,
            "\nconformance on {}: {} passed, {} expected failures, {} unexpected passes, {} failed{}",
            self.platform,
            self.count(|j| matches!(j, Judgement::Passed)),
            self.count(|j| matches!(j, Judgement::ExpectedFailure { .. })),
            self.count(|j| matches!(j, Judgement::UnexpectedPass { .. })),
            self.count(|j| matches!(j, Judgement::Failed { .. })),
            if self.stale_entries.is_empty() {
                String::new()
            } else {
                format!(", {} stale list entries", self.stale_entries.len())
            }
        )
    }
}

/// Judge `outcomes` against `list`. `all_names` is the whole scenario set
/// (a filtered run still checks the list for stale names).
pub fn verdict(
    platform: &str,
    outcomes: Vec<(String, Outcome)>,
    list: &ExpectedFailures,
    all_names: &[String],
) -> Verdict {
    let judgements = outcomes
        .into_iter()
        .map(|(name, outcome)| {
            let listed = list.entries.get(&name).cloned();
            let judgement = match (outcome, listed) {
                (Outcome::Passed, None) => Judgement::Passed,
                (Outcome::Passed, Some(reason)) => Judgement::UnexpectedPass { reason },
                (Outcome::Failed(message), Some(reason)) => {
                    Judgement::ExpectedFailure { reason, message }
                }
                (Outcome::Failed(message), None) => Judgement::Failed { message },
            };
            (name, judgement)
        })
        .collect();
    Verdict {
        platform: platform.to_string(),
        judgements,
        stale_entries: list
            .unknown(all_names)
            .into_iter()
            .map(str::to_string)
            .collect(),
    }
}

// ---- the scenarios ------------------------------------------------------

/// Every conformance scenario, in a fixed order. Names are unique.
pub fn scenarios() -> Vec<Scenario> {
    vec![
        form(),
        window_resize_and_close(),
        text_styles(),
        images(),
        progress(),
        surface_pointer(),
        accessibility_props(),
        hidden(),
        focus(),
        key_down(),
        tab_order_after_reorder(),
        insert_before(),
        key_equivalents_and_roles(),
        variants(),
        ime_commit(),
        ime_cancel(),
        scale(),
        system_appearance(),
        window_appearance_override(),
        timers(),
        file_dialog_cancel(),
        gallery_accessibility(),
    ]
}

/// Names of [`scenarios`].
pub fn scenario_names() -> Vec<String> {
    scenarios().into_iter().map(|s| s.name).collect()
}

fn window(title: &str, content: impl Fn() -> View + 'static) -> App {
    App::new().window(Window::new(title, content).size(420.0, 640.0))
}

/// One of each interactive kind, wired so most actions change another
/// widget: the base protocol (`Text`, `Placeholder`, `Checked`, `Value`,
/// `Range`, `Enabled`, `Items`, `Selected`, `Step`) and its events.
fn form() -> Scenario {
    Scenario::new("form", || {
        window("Form", || {
            let name = signal(String::new());
            let submitted = signal(String::new());
            let agree = signal(false);
            let notify = signal(true);
            let volume = signal(0.25);
            let colour = signal(1usize);
            let size = signal(0usize);
            let quantity = signal(3.0);
            let clicks = signal(0);
            let notes = signal(String::new());
            let secret = signal(String::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("Hello, {}", name.get())))
                .child(
                    TextInput::new()
                        .bind(name)
                        .placeholder("Name")
                        .on_submit(move || submitted.set(name.get())),
                )
                .child(Text::dynamic(move || {
                    format!("Submitted: {}", submitted.get())
                }))
                .child(SecureInput::new().bind(secret).placeholder("Password"))
                .child(Checkbox::new("I agree").bind(agree))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(Text::new("Notify"))
                        .child(Switch::new().bind(notify)),
                )
                .child(Slider::new(0.0, 1.0).bind(volume))
                .child(ProgressBar::new().value(move || volume.get()))
                .child(Select::new(["Red", "Green", "Blue"]).bind(colour))
                .child(RadioGroup::new(["Small", "Medium", "Large"]).bind(size))
                .child(NumberInput::new(0.0, 10.0).step(0.5).bind(quantity))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(Button::new("Click me").on_click(move || clicks.update(|c| *c += 1)))
                        .child(Button::new("Delete").enabled(move || agree.get())),
                )
                .child(Text::dynamic(move || {
                    format!(
                        "clicks {} notify {} colour {} size {} qty {} secret {}",
                        clicks.get(),
                        notify.get(),
                        colour.get(),
                        size.get(),
                        quantity.get(),
                        secret.get().len()
                    )
                }))
                .child(TextArea::new().bind(notes).height(60.0))
                .into()
        })
    })
    .type_text(Locator::placeholder("Name"), "Ada")
    .expect_shown("Hello, Ada")
    .submit(Locator::placeholder("Name"))
    .expect_shown("Submitted: Ada")
    .type_text(Locator::placeholder("Password"), "hunter2")
    .expect(Locator::text("Delete"), Expect::Enabled(false))
    .toggle("I agree")
    .expect(Locator::text("Delete"), Expect::Enabled(true))
    .toggle(Locator::nth(WidgetKind::Switch, 0))
    .set_value(Locator::nth(WidgetKind::Slider, 0), 0.75)
    .expect(
        Locator::nth(WidgetKind::ProgressBar, 0),
        Expect::Value(0.75),
    )
    .select(Locator::nth(WidgetKind::Select, 0), 2)
    .select(Locator::nth(WidgetKind::RadioGroup, 0), 1)
    .set_value(Locator::nth(WidgetKind::NumberInput, 0), 7.25)
    .spin(Locator::nth(WidgetKind::NumberInput, 0), true)
    .spin(Locator::nth(WidgetKind::NumberInput, 0), false)
    .spin(Locator::nth(WidgetKind::NumberInput, 0), false)
    .expect(
        Locator::nth(WidgetKind::NumberInput, 0),
        Expect::Value(6.75),
    )
    .click("Click me")
    .type_text(Locator::nth(WidgetKind::TextArea, 0), "line one\nline two")
    .expect_shown("clicks 1 notify false colour 2 size 1 qty 6.75 secret 7")
    .snapshot("end")
}

/// `WindowResized` and `WindowCloseRequested` through the native window.
fn window_resize_and_close() -> Scenario {
    Scenario::new("window-resize-and-close", || {
        window("Resizable", || {
            let size = aluminium_core::use_window_size();
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || {
                    let s = size.get();
                    format!("{}x{}", s.width, s.height)
                }))
                .child(Button::new("Grow").grow())
                .into()
        })
    })
    .expect_shown("420x640")
    .resize(520.0, 480.0)
    .expect_shown("520x480")
    .request_close()
    .expect_absent("520x480")
}

/// Label styling: `FontSize`, `Bold`, `TextColor`, `Wrap`, `Align` and
/// `FontFamily` (on a label and a secure input). Rendering is checked by
/// visual snapshots (WS-7 Phase C); here the backend must accept them and
/// keep the core's frames.
fn text_styles() -> Scenario {
    Scenario::new("text-styles", || {
        window("Text", || {
            let big = signal(false);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::new("Large").font_size(24.0))
                .child(Text::new("Bold").bold())
                .child(Text::new("Red").color(Rgba::rgb(200, 30, 30)))
                .child(
                    Text::new("A long paragraph that wraps across several lines of the window")
                        .wrap(),
                )
                .child(
                    Text::new("Centred")
                        .align_text(TextAlign::Center)
                        .width(200.0),
                )
                .child(Text::new("0123456789").font_family(FontFamily::MonoDigits))
                .child(SecureInput::new().font_family(FontFamily::Mono))
                .child(Text::dynamic(move || {
                    if big.get() { "now big" } else { "small" }.to_string()
                }))
                .child(Button::new("Embiggen").on_click(move || big.set(true)))
                .into()
        })
    })
    .click("Embiggen")
    .expect_shown("now big")
    .snapshot("styled")
}

/// `Source`, `Symbol`, `ImageTint`, `Fit` and an image's
/// `AccessibilityRole`.
fn images() -> Scenario {
    Scenario::new("images", || {
        window("Images", || {
            let symbol = signal(true);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Image::new("does-not-exist.png")
                        .fit(ImageFit::Cover)
                        .width(64.0)
                        .height(64.0)
                        .a11y_label("Photo"),
                )
                .child(
                    Image::symbol("star")
                        .tint(Rgba::rgb(0, 120, 255))
                        .width(24.0)
                        .height(24.0)
                        .a11y_label("Favourite")
                        .a11y_role(AccessibilityRole::Button),
                )
                .child(Text::dynamic(move || format!("symbol {}", symbol.get())))
                .child(Button::new("Switch").on_click(move || symbol.update(|s| *s = !*s)))
                .into()
        })
    })
    .click("Switch")
    .expect_shown("symbol false")
    .a11y("images")
}

/// A progress bar's `Value` and `Indeterminate`.
fn progress() -> Scenario {
    Scenario::new("progress", || {
        window("Progress", || {
            let busy = signal(false);
            let done = signal(0.5);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    ProgressBar::new()
                        .value(move || done.get())
                        .indeterminate(move || busy.get()),
                )
                .child(Button::new("Busy").on_click(move || busy.set(true)))
                .child(Button::new("Done").on_click(move || {
                    busy.set(false);
                    done.set(1.0);
                }))
                .into()
        })
    })
    .expect(Locator::nth(WidgetKind::ProgressBar, 0), Expect::Value(0.5))
    .click("Busy")
    .click("Done")
    .expect(Locator::nth(WidgetKind::ProgressBar, 0), Expect::Value(1.0))
}

/// Surface painting (`Background`, `BorderColor`, `BorderWidth`,
/// `CornerRadius`, `Material`) and pointer events (`Clickable` →
/// `Clicked`, `Hoverable` → `HoverChanged`).
fn surface_pointer() -> Scenario {
    Scenario::new("surface-pointer", || {
        window("Surfaces", || {
            let clicks = signal(0);
            let hovered = signal(false);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .background(Rgba::rgb(240, 240, 250))
                        .border_color(Rgba::rgb(40, 40, 120))
                        .border_width(1.0)
                        .corner_radius(8.0)
                        .padding(12.0)
                        .test_id("card")
                        .a11y_label("Card")
                        .on_click(move || clicks.update(|c| *c += 1))
                        .on_hover(move |inside| hovered.set(inside))
                        .child(Text::new("Press me")),
                )
                .child(
                    Surface::new()
                        .material(Some(Material::Sidebar))
                        .height(40.0)
                        .child(Text::new("Sidebar")),
                )
                .child(Text::dynamic(move || {
                    format!("clicks {} hovered {}", clicks.get(), hovered.get())
                }))
                .into()
        })
    })
    .click(Locator::test_id("card"))
    .hover(Locator::test_id("card"), true)
    .expect_shown("clicks 1 hovered true")
    .hover(Locator::test_id("card"), false)
    .expect_shown("clicks 1 hovered false")
}

/// `AccessibilityLabel`, `AccessibilityHelp`, `AccessibilityRole` (on a
/// surface), `AccessibilityHidden` and `AccessibilityIdentifier`, compared
/// through the platform accessibility tree.
fn accessibility_props() -> Scenario {
    Scenario::new("accessibility-props", || {
        window("Accessibility", || {
            let label = signal("Volume".to_string());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::new("Settings"))
                .child(
                    Slider::new(0.0, 1.0)
                        .a11y_label(move || label.get())
                        .a11y_help("How loud alerts are")
                        .test_id("volume"),
                )
                .child(
                    Surface::new()
                        .a11y_role(AccessibilityRole::Heading)
                        .a11y_label("Section")
                        .child(Text::new("Section")),
                )
                .child(Text::new("Decoration").a11y_hidden(true))
                .child(
                    Button::new("Rename")
                        .test_id("rename")
                        .on_click(move || label.set("Loudness".to_string())),
                )
                .into()
        })
    })
    .a11y("before")
    .click(Locator::test_id("rename"))
    .a11y("after")
}

/// `Hidden`: a hidden widget takes no space and stays alive; showing it
/// restores the same widget.
fn hidden() -> Scenario {
    Scenario::new("hidden", || {
        window("Hidden", || {
            let shown = signal(true);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Toggle").on_click(move || shown.update(|s| *s = !*s)))
                .child(
                    Surface::new()
                        .hidden(move || !shown.get())
                        .padding(8.0)
                        .child(Text::new("Inside")),
                )
                .child(Text::new("Details").hidden(move || !shown.get()))
                .child(Text::new("Below"))
                .into()
        })
    })
    .expect_hidden("Details", false)
    .click("Toggle")
    .expect_hidden("Details", true)
    .expect_hidden("Inside", true)
    .a11y("hidden")
    .click("Toggle")
    .expect_hidden("Inside", false)
    .a11y("shown")
}

/// `Mutation::Focus` from `.autofocus()` and a focus handle,
/// `FocusChanged` driving `.on_focus`, and focus moved by the user.
fn focus() -> Scenario {
    Scenario::new("focus", || {
        window("Focus", || {
            let log = signal(String::new());
            let handle = aluminium_core::FocusHandle::new();
            let second = handle.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    TextInput::new()
                        .placeholder("First")
                        .autofocus()
                        .on_focus(move |f| {
                            if f {
                                log.update(|l| l.push('1'))
                            }
                        }),
                )
                .child(
                    TextInput::new()
                        .placeholder("Second")
                        .focus_handle(&handle)
                        .on_focus(move |f| {
                            if f {
                                log.update(|l| l.push('2'))
                            }
                        }),
                )
                .child(Button::new("Focus second").on_click(move || second.focus()))
                .child(Text::dynamic(move || format!("focus log {}", log.get())))
                .into()
        })
    })
    .expect_focused(Locator::placeholder("First"), true)
    .expect_shown("focus log 1")
    .focus(Locator::placeholder("Second"))
    .expect_focused(Locator::placeholder("Second"), true)
    .expect_focused(Locator::placeholder("First"), false)
    .focus(Locator::placeholder("First"))
    .click("Focus second")
    .expect_focused(Locator::placeholder("Second"), true)
    .expect_shown("focus log 1212")
}

/// A focusable surface (`Focusable`) reports `KeyDown`.
fn key_down() -> Scenario {
    Scenario::new("key-down", || {
        window("Keys", || {
            let last = signal(String::from("none"));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .focusable(true)
                        .a11y_label("Canvas")
                        .test_id("canvas")
                        .height(80.0)
                        .on_key_down(move |key, _| last.set(format!("{key:?}"))),
                )
                .child(Text::dynamic(move || format!("last key {}", last.get())))
                .into()
        })
    })
    .focus(Locator::test_id("canvas"))
    .expect_focused(Locator::test_id("canvas"), true)
    .key(Key::Character('x'))
    .expect_shown("last key Character('x')")
    .key(Key::ArrowDown)
    .expect_shown("last key ArrowDown")
}

/// A keyed reorder (`Mutation::Reorder`) puts native siblings in document
/// order: the accessibility tree and the Tab loop follow it.
fn tab_order_after_reorder() -> Scenario {
    Scenario::new("tab-order-after-reorder", || {
        window("Order", || {
            let rows = signal(vec!["a", "b", "c"]);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Reverse").on_click(move || {
                    rows.update(|r| r.reverse());
                }))
                .child(aluminium_core::list_keyed(
                    move || rows.get(),
                    |r| *r,
                    |_, r| {
                        TextInput::new()
                            .placeholder(format!("field {r}"))
                            .a11y_label(format!("Field {r}"))
                            .into()
                    },
                ))
                .into()
        })
    })
    .click("Reverse")
    .a11y("reversed")
    .focus("Reverse")
    .key(Key::Tab)
    .expect_focused(Locator::placeholder("field c"), true)
    .key(Key::Tab)
    .expect_focused(Locator::placeholder("field b"), true)
    .key(Key::Tab)
    .expect_focused(Locator::placeholder("field a"), true)
    .key_with(Key::Tab, Modifiers::SHIFT)
    .expect_focused(Locator::placeholder("field b"), true)
}

/// A widget inserted mid-list is created `before` its next sibling.
fn insert_before() -> Scenario {
    Scenario::new("insert-before", || {
        window("Insert", || {
            let rows = signal(vec![1, 3]);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Insert").on_click(move || rows.set(vec![1, 2, 3])))
                .child(aluminium_core::list_keyed(
                    move || rows.get(),
                    |r| *r,
                    |_, r| Button::new(format!("row {r}")).into(),
                ))
                .into()
        })
    })
    .click("Insert")
    .expect_shown("row 2")
    .a11y("inserted")
}

/// `KeyEquivalent` and `ButtonRole`: Return clicks the default button,
/// Escape the cancel button, and a shortcut its button.
fn key_equivalents_and_roles() -> Scenario {
    Scenario::new("key-equivalents-and-roles", || {
        window("Dialog", || {
            let log = signal(String::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("pressed {}", log.get())))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(
                            Button::new("Cancel")
                                .role(ButtonRole::Cancel)
                                .on_click(move || log.update(|l| l.push('C'))),
                        )
                        .child(
                            Button::new("Save")
                                .role(ButtonRole::Default)
                                .on_click(move || log.update(|l| l.push('S'))),
                        )
                        .child(
                            Button::new("Delete")
                                .role(ButtonRole::Destructive)
                                .shortcut(Shortcut::primary('d'))
                                .on_click(move || log.update(|l| l.push('D'))),
                        ),
                )
                .into()
        })
    })
    .key(Key::Enter)
    .expect_shown("pressed S")
    .key(Key::Escape)
    .expect_shown("pressed SC")
    .key_with(Key::Character('d'), Modifiers::PRIMARY)
    .expect_shown("pressed SCD")
}

/// Control variants and text options: `ButtonStyle`, `ControlSize`,
/// `Tooltip`, `LineLimit`, `Truncation` and `Selectable`. The core sizes
/// controls from `PlatformMetrics`, so frames must still match.
fn variants() -> Scenario {
    Scenario::new("variants", || {
        window("Variants", || {
            let tip = signal("Saves the file".to_string());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Plain").button_style(ButtonStyle::Plain))
                .child(Button::new("Prominent").button_style(ButtonStyle::Prominent))
                .child(Button::new("Link").button_style(ButtonStyle::Link))
                .child(Button::new("Small").control_size(ControlSize::Small))
                .child(Checkbox::new("Large").control_size(ControlSize::Large))
                .child(
                    Button::new("Save")
                        .tooltip(move || tip.get())
                        .on_click(move || tip.set("Saved".to_string())),
                )
                .child(
                    Text::new(
                        "A long description that is limited to one line and truncated \
                         in the middle so it never grows the window",
                    )
                    .wrap()
                    .line_limit(1)
                    .truncation(Truncation::Middle),
                )
                .child(Text::new("Copy me").selectable(true))
                .into()
        })
    })
    .click("Save")
    .snapshot("variants")
}

fn ime_app() -> App {
    window("IME", || {
        let text = signal(String::from("draft"));
        let edits = signal(0);
        Column::new()
            .padding(16.0)
            .gap(8.0)
            // One-way: the app's value is what the core wants shown, so a
            // write held during a composition is re-sent when it ends.
            .child(
                TextInput::new()
                    .placeholder("Compose here")
                    .text(move || text.get())
                    .on_input(move |_| edits.update(|e| *e += 1)),
            )
            .child(Text::dynamic(move || {
                format!("value {:?} edits {}", text.get(), edits.get())
            }))
            .child(Button::new("Reset").on_click(move || text.set("reset".to_string())))
            .into()
    })
}

/// IME composition (`TextEdited` with `composing`): marked text is
/// reported as provisional, and a commit replaces it.
fn ime_commit() -> Scenario {
    Scenario::new("ime-commit", ime_app)
        .focus(Locator::placeholder("Compose here"))
        .compose(Locator::placeholder("Compose here"), "draftか")
        .compose(Locator::placeholder("Compose here"), "draftかん")
        .commit_composition(Locator::placeholder("Compose here"), "draft漢")
        .expect_text(Locator::placeholder("Compose here"), "draft漢")
        .snapshot("committed")
}

/// Cancelling a composition reverts the input; a programmatic write held
/// during the composition is then applied (the coordinator's rule: a
/// cancel applies the held write).
fn ime_cancel() -> Scenario {
    Scenario::new("ime-cancel", ime_app)
        .focus(Locator::placeholder("Compose here"))
        .compose(Locator::placeholder("Compose here"), "draftか")
        .click("Reset")
        .cancel_composition(Locator::placeholder("Compose here"))
        .expect_text(Locator::placeholder("Compose here"), "reset")
        .snapshot("cancelled")
}

/// `WindowScaleChanged`: at scale 1.5 the core snaps frame edges to the
/// device-pixel grid, and the backend must apply those frames.
fn scale() -> Scenario {
    Scenario::new("scale", || {
        window("Scale", || {
            Column::new()
                .padding(15.0)
                .gap(7.0)
                .child(Text::new("Scaled"))
                .child(Button::new("Snap"))
                .child(Slider::new(0.0, 1.0))
                .into()
        })
    })
    .scale(1.5)
    .snapshot("scaled")
}

/// `WindowAppearanceChanged` when the system appearance changes.
fn system_appearance() -> Scenario {
    Scenario::new("system-appearance", || {
        window("Appearance", || {
            let appearance = use_appearance();
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || format!("{:?}", appearance())))
                .into()
        })
    })
    .expect_shown("Light")
    .system_appearance(Appearance::Dark)
    .expect_shown("Dark")
    .system_appearance(Appearance::Light)
    .expect_shown("Light")
}

/// `SetWindowAppearance`: forcing a window dark is reported back.
fn window_appearance_override() -> Scenario {
    Scenario::new("window-appearance-override", || {
        window("Override", || {
            let appearance = use_appearance();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("{:?}", appearance())))
                .child(
                    Button::new("Dark").on_click(|| set_window_appearance(WindowAppearance::Dark)),
                )
                .into()
        })
    })
    .click("Dark")
    .expect_shown("Dark")
}

/// `StartTimer` and `Tick`: an interval started by a click fires twice in
/// 600 ms of scenario time. The period is well above the runner's settle
/// time, so the native count is deterministic.
fn timers() -> Scenario {
    Scenario::new("timers", || {
        window("Timers", || {
            let ticks = signal(0);
            let handle: Rc<RefCell<Option<aluminium_core::IntervalHandle>>> = Rc::default();
            let stop = handle.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("ticks {}", ticks.get())))
                .child(Button::new("Start").on_click(move || {
                    *handle.borrow_mut() = Some(interval(250, move || ticks.update(|t| *t += 1)));
                }))
                .child(Button::new("Stop").on_click(move || {
                    stop.borrow_mut().take();
                }))
                .into()
        })
    })
    .click("Start")
    .wait(600)
    .click("Stop")
    .expect_shown("ticks 2")
}

/// `ShowFileDialog` and `FileDialogCompleted`: dismissing the panel
/// completes the request exactly once, as cancelled.
fn file_dialog_cancel() -> Scenario {
    Scenario::new("file-dialog-cancel", || {
        window("Files", || {
            let result = signal(String::from("idle"));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Open").on_click(move || {
                    result.set("open".to_string());
                    open_file_dialog(FileDialogOptions::new("Pick a file"), move |path| {
                        result.set(match path {
                            Some(p) => format!("picked {}", p.display()),
                            None => "cancelled".to_string(),
                        })
                    });
                }))
                .child(Text::dynamic(move || format!("result {}", result.get())))
                .into()
        })
    })
    .click("Open")
    .expect_shown("result open")
    .cancel_file_dialogs()
    .expect_shown("result cancelled")
}

/// The gallery's accessibility tree equals the headless reference (the
/// acceptance test each backend's Phase B names).
fn gallery_accessibility() -> Scenario {
    Scenario::new("gallery-accessibility", || {
        Example::named("gallery-rs").app()
    })
    .a11y("gallery")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_words() {
        let names = scenario_names();
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "duplicate scenario names");
        assert!(names
            .iter()
            .all(|n| !n.is_empty() && !n.contains(char::is_whitespace)));
    }

    #[test]
    fn list_format() {
        let list = ExpectedFailures::parse("# c\n\nform: no reason yet\n").unwrap();
        assert_eq!(list.entries["form"], "no reason yet");
        for bad in ["form", "form:", "two words: x", "a: x\na: y"] {
            assert!(ExpectedFailures::parse(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn verdict_rules() {
        let list = ExpectedFailures::parse("b: missing\nc: missing\ngone: renamed\n").unwrap();
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let v = verdict(
            "macos",
            vec![
                ("a".into(), Outcome::Passed),
                ("b".into(), Outcome::Failed("boom".into())),
                ("c".into(), Outcome::Passed),
                ("d".into(), Outcome::Failed("bang".into())),
            ],
            &list,
            &names,
        );
        assert!(!v.passed());
        assert_eq!(v.judgements[0].1, Judgement::Passed);
        assert!(matches!(
            v.judgements[1].1,
            Judgement::ExpectedFailure { .. }
        ));
        assert!(matches!(
            v.judgements[2].1,
            Judgement::UnexpectedPass { .. }
        ));
        assert!(matches!(v.judgements[3].1, Judgement::Failed { .. }));
        assert_eq!(v.stale_entries, ["gone"]);
        let text = v.to_string();
        assert!(text
            .contains("UNEXPECTED PASS: remove it from tests/conformance/expected-fail/macos.txt"));
        assert!(text.contains("lists \"gone\", which is not a scenario"));

        let ok = verdict(
            "linux",
            vec![("b".into(), Outcome::Failed("boom".into()))],
            &ExpectedFailures::parse("b: missing\n").unwrap(),
            &names,
        );
        assert!(ok.passed(), "{ok}");
    }
}
