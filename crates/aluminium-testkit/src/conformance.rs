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

mod tables;
use crate::scenario::{
    AlertResponse, Expect, FailureKind, Field, Locator, PointerPress, Scenario, ScenarioError,
};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{AccessibilityRange, ColorUpdate, GradientStop, LinearGradient};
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
use std::path::PathBuf;
use std::rc::Rc;

/// The platforms with a native conformance run, as named in the
/// expected-failure file names.
///
/// Three of them are on Windows: `windows` is Win32 as an app gets it, whose
/// controls the kit draws; [`WINDOWS_NATIVE_CONTROLS`] is the same with the
/// common controls; [`WINUI`] is the WinUI content.
pub const PLATFORMS: [&str; 6] = [
    "macos",
    "windows",
    WINDOWS_NATIVE_CONTROLS,
    "linux",
    "ios",
    WINUI,
];

/// Win32 with the common controls, for an app that asks for them
/// (`ControlStyle::Native`).
pub const WINDOWS_NATIVE_CONTROLS: &str = "windows-native-controls";

/// The platform whose list may have `start` entries ([`ExpectedFailures`]): the
/// content refuses an app that asks for what it has not got yet.
pub const WINUI: &str = "winui";

/// The platforms whose windows are captured ([`crate::visual`]).
pub const CAPTURED_PLATFORMS: [&str; 3] = ["macos", "windows", "linux"];

/// The checked-in expected-failure list of each platform.
pub const EXPECTED_FAILURES: [(&str, &str); 6] = [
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
        WINDOWS_NATIVE_CONTROLS,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/windows-native-controls.txt"
        )),
    ),
    (
        "linux",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/linux.txt"
        )),
    ),
    (
        "ios",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/ios.txt"
        )),
    ),
    (
        WINUI,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/conformance/expected-fail/winui.txt"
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
    } else if cfg!(target_os = "ios") {
        Some("ios")
    } else {
        None
    }
}

/// The Linux entries that hold only for plain GTK, the GTK backend run with
/// libadwaita off (`ALUMINIUM_GTK_ADWAITA=0`; decision D1): what the core
/// composes from widgets there instead of libadwaita's chrome.
pub const PLAIN_GTK_EXPECTED_FAILURES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/conformance/expected-fail/linux-plain-gtk.txt"
));

/// Whether this run is the GTK backend with libadwaita turned off.
fn plain_gtk() -> bool {
    std::env::var("ALUMINIUM_GTK_ADWAITA").as_deref() == Ok("0")
}

/// Everything `platform`'s checked-in file lists, scenarios and native
/// visual scenes alike ([`VISUAL_PREFIX`]).
pub(crate) fn platform_list(platform: &str) -> Result<ExpectedFailures, String> {
    let (_, text) = EXPECTED_FAILURES
        .iter()
        .find(|(name, _)| *name == platform)
        .ok_or_else(|| format!("no expected-failure list for {platform:?}"))?;
    let list = if platform == WINUI {
        ExpectedFailures::parse_with_starts(text)
    } else {
        ExpectedFailures::parse(text)
    };
    list.map_err(|e| format!("expected-fail/{platform}.txt: {e}"))
}

/// The scenarios `platform` is expected to fail (on Linux with libadwaita
/// off, with [`PLAIN_GTK_EXPECTED_FAILURES`] added). Its visual scenes are
/// [`visual::expected_failures`](crate::visual::expected_failures)'s.
pub fn expected_failures(platform: &str) -> Result<ExpectedFailures, String> {
    let mut list = platform_list(platform)?.scenarios();
    if platform == "linux" && plain_gtk() {
        let plain = ExpectedFailures::parse(PLAIN_GTK_EXPECTED_FAILURES)
            .map_err(|e| format!("expected-fail/linux-plain-gtk.txt: {e}"))?;
        if let Some(scene) = plain.clone().scenes().entries.keys().next() {
            return Err(format!(
                "expected-fail/linux-plain-gtk.txt: {VISUAL_PREFIX}{scene}: the visual \
                 scenes run with libadwaita only; list it in linux.txt"
            ));
        }
        for (name, entry) in plain.entries {
            if list.entries.insert(name.clone(), entry).is_some() {
                return Err(format!(
                    "expected-fail/linux-plain-gtk.txt: {name} is also in linux.txt"
                ));
            }
        }
    }
    Ok(list)
}

/// What the name of a native visual scene starts with in an
/// expected-failure file: `visual/showcase-notes.search`.
pub const VISUAL_PREFIX: &str = "visual/";

/// Scenarios and native visual scenes a platform is known to fail, each
/// with the exact failure, the reason and who owns it.
///
/// The file format: one entry per line,
///
/// ```text
/// <scenario>: step <n> <kind> — <reason> (owner WS-<n>[, WS-<m>...])
/// visual/<scene>: step <n> <kind> — <reason> (owner WS-<n>[, WS-<m>...])
/// ```
///
/// where `<n>` is the failing step's index (from 0, as failure messages
/// print it) and `<kind>` a listable [`FailureKind`] in its text form
/// (`missing-hook a11y_tree`, `missing-readback tooltip`,
/// `mismatch #4.frame,#4.text`, `expectation`,
/// `a11y-mismatch 5c1e0f6d2b9a8e47`, `refused`). Only that failure matches
/// the entry (an `a11y-mismatch` only with the same differences, which its
/// fingerprint names): failing at another step or with
/// another kind is an unlisted failure, and a process failure (a crash, a
/// panic, a hang, a driver that cannot start) always fails the run.
///
/// The list of [`WINUI`] may also say that the backend refuses the scenario's
/// app, in exactly these words, to the end of them:
///
/// ```text
/// <scenario>: start "<message>" — <reason> (owner WS-<n>[, WS-<m>...])
/// ```
///
/// Blank
/// lines and lines starting with `#` are ignored; a reason and an owner are
/// required, and a scenario may be listed once. `<scene>` is a visual
/// scene's name with or without its appearance
/// ([`visual::listed`](crate::visual::listed)).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ExpectedFailures {
    pub entries: BTreeMap<String, ExpectedFailure>,
}

/// One entry of [`ExpectedFailures`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExpectedFailure {
    /// A [`Cause::Step`] or a [`Cause::Start`].
    pub cause: Cause,
    /// The reason as written, the owner included.
    pub reason: String,
    /// The reason's closing `(owner ...)` lists the workstreams responsible
    /// for the fix, or `unplanned` if none is assigned. The header of
    /// `tests/conformance/expected-fail/ios.txt` defines the iOS owner tags.
    /// Never empty.
    pub owners: Vec<String>,
}

/// The owners an entry's reason ends with: `(owner WS-5)`, `(owner HOST-7)`
/// or `(owner WS-1, WS-5)`, after a reason of its own.
fn parse_owners(reason: &str) -> Result<Vec<String>, String> {
    let expected = "every expected failure ends with its owner, `(owner WS-<n>[, WS-<m>...])` \
                    or `(owner HOST-<n>)`, or with `(owner unplanned)`";
    let (why, owners) = reason
        .strip_suffix(')')
        .and_then(|r| r.rsplit_once("(owner "))
        .ok_or(expected)?;
    if why.trim().is_empty() {
        return Err("every expected failure needs a reason beside its owner".into());
    }
    owners
        .split(", ")
        .map(|owner| {
            let id = owner
                .strip_prefix("WS-")
                .or_else(|| owner.strip_prefix("HOST-"))
                .unwrap_or_default();
            let ok = owner == "unplanned"
                || id.starts_with(|c: char| c.is_ascii_digit())
                    && id.chars().all(|c| c.is_ascii_alphanumeric());
            ok.then(|| owner.to_string())
                .ok_or_else(|| format!("{expected}, not {owner:?}"))
        })
        .collect()
}

impl ExpectedFailure {
    /// The failure this entry accepts, as the list has it: `step <n> <kind>`
    /// or `start "<message>"`.
    pub fn failure(&self) -> String {
        self.cause.to_string()
    }
}

impl fmt::Display for ExpectedFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} — {}", self.failure(), self.reason)
    }
}

/// The failure at the start of `rest` and the reason after it, by
/// [`ExpectedFailures`]' format.
fn parse_failure(rest: &str) -> Result<(Cause, &str), String> {
    if let Some(rest) = rest.trim_start().strip_prefix("start ") {
        let quoted = rest.strip_prefix('"').and_then(|r| r.split_once("\" — "));
        let (message, reason) =
            quoted.ok_or("expected `start \"<message>\" — <reason>` after the name")?;
        if message.trim().is_empty() {
            return Err("name the message the backend refuses the app with".into());
        }
        return Ok((Cause::Start(message.to_string()), reason));
    }
    let (failure, reason) = rest
        .split_once(" — ")
        .ok_or("expected `step <n> <kind> — <reason>` after the name")?;
    let rest = failure
        .trim()
        .strip_prefix("step ")
        .ok_or("the failure must start with `step <n>`")?;
    let (step, kind) = rest.split_once(' ').ok_or("expected `step <n> <kind>`")?;
    let step: usize = step.parse().map_err(|_| "the step must be a number")?;
    let kind = FailureKind::parse(kind)?;
    if !kind.listable() {
        return Err(format!(
            "`{kind}` cannot be listed: name the specific failure"
        ));
    }
    Ok((Cause::Step { step, kind }, reason))
}

impl ExpectedFailures {
    /// A list without `start` entries.
    pub fn parse(text: &str) -> Result<Self, String> {
        let list = Self::parse_with_starts(text)?;
        let starts = |entry: &ExpectedFailure| matches!(entry.cause, Cause::Start(_));
        match list.entries.iter().find(|(_, entry)| starts(entry)) {
            Some((name, _)) => Err(format!(
                "{name}: only {WINUI}.txt may list an app that the backend refuses to start"
            )),
            None => Ok(list),
        }
    }

    /// The list of [`WINUI`].
    pub fn parse_with_starts(text: &str) -> Result<Self, String> {
        let mut entries = BTreeMap::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fail = |m: &str| format!("line {}: {m}: {line:?}", number + 1);
            let (name, rest) = line
                .split_once(':')
                .ok_or_else(|| fail("expected `<scenario>: step <n> <kind> — <reason>`"))?;
            let name = name.trim();
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Err(fail("the scenario name must be one word"));
            }
            let (cause, reason) = parse_failure(rest).map_err(|e| fail(&e))?;
            let reason = reason.trim();
            if reason.is_empty() {
                return Err(fail("every expected failure needs a reason"));
            }
            let owners = parse_owners(reason).map_err(|e| fail(&e))?;
            let entry = ExpectedFailure {
                cause,
                reason: reason.to_string(),
                owners,
            };
            if entries.insert(name.to_string(), entry).is_some() {
                return Err(fail("scenario listed twice"));
            }
        }
        Ok(ExpectedFailures { entries })
    }

    /// The entries for conformance scenarios.
    pub fn scenarios(mut self) -> Self {
        self.entries
            .retain(|name, _| !name.starts_with(VISUAL_PREFIX));
        self
    }

    /// The entries for native visual scenes, by scene name (without
    /// [`VISUAL_PREFIX`]).
    pub fn scenes(self) -> Self {
        let entries = self.entries.into_iter();
        ExpectedFailures {
            entries: entries
                .filter_map(|(name, entry)| {
                    Some((name.strip_prefix(VISUAL_PREFIX)?.to_string(), entry))
                })
                .collect(),
        }
    }

    /// The listed names by owner; one with two owners is under both.
    pub fn by_owner(&self) -> BTreeMap<&str, Vec<&str>> {
        let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (name, entry) in &self.entries {
            for owner in &entry.owners {
                out.entry(owner).or_default().push(name);
            }
        }
        out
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
    Failed(Failure),
}

/// Why a scenario failed, and the message.
#[derive(Clone, PartialEq, Debug)]
pub struct Failure {
    pub cause: Cause,
    pub message: String,
}

impl Failure {
    /// A step failure, from the runner's error.
    pub fn of_error(error: &ScenarioError) -> Failure {
        Failure {
            cause: Cause::Step {
                step: error.step,
                kind: error.kind.clone(),
            },
            message: error.to_string(),
        }
    }

    /// The backend refuses the app, with `message`.
    pub fn start(message: impl Into<String>) -> Failure {
        let message = message.into();
        Failure {
            cause: Cause::Start(message.clone()),
            message,
        }
    }

    /// A process failure: never an expected one.
    pub fn process(what: impl Into<String>, message: impl Into<String>) -> Failure {
        Failure {
            cause: Cause::Process(what.into()),
            message: message.into(),
        }
    }

    /// Whether `entry` lists exactly this failure.
    pub fn matches(&self, entry: &ExpectedFailure) -> bool {
        match &self.cause {
            Cause::Step { kind, .. } => self.cause == entry.cause && kind.listable(),
            Cause::Start(_) => self.cause == entry.cause,
            Cause::Process(_) => false,
        }
    }
}

/// What failed: a step, with its kind, the start, or the scenario's process.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Cause {
    Step {
        step: usize,
        kind: FailureKind,
    },
    /// The backend said that it cannot run the app, in these words.
    Start(String),
    /// The process crashed, panicked or hung.
    Process(String),
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cause::Step { step, kind } => write!(f, "step {step} {kind}"),
            Cause::Start(message) => write!(f, "start \"{message}\""),
            Cause::Process(what) => write!(f, "process failure: {what}"),
        }
    }
}

/// One scenario's line in the report.
#[derive(Clone, PartialEq, Debug)]
pub enum Judgement {
    Passed,
    /// Failed exactly as listed.
    ExpectedFailure {
        entry: ExpectedFailure,
        message: String,
    },
    /// Listed, but passed: the entry must be removed.
    UnexpectedPass {
        entry: ExpectedFailure,
    },
    /// Failed in a way the list does not accept. `listed` is the entry,
    /// if the scenario has one (it failed differently).
    Failed {
        cause: Cause,
        message: String,
        listed: Option<ExpectedFailure>,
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
                Judgement::ExpectedFailure { entry, message } => {
                    // The message up to the trees, so the log shows what
                    // the entry accepts (an a11y fingerprint's differences).
                    writeln!(f, "conformance {name} ... expected failure ({entry})")?;
                    for line in message
                        .lines()
                        .take_while(|line| !matches!(*line, "platform:" | "tree:"))
                    {
                        writeln!(f, "    {line}")?;
                    }
                }
                Judgement::UnexpectedPass { entry } => writeln!(
                    f,
                    "conformance {name} ... UNEXPECTED PASS: remove it from {file} \
                     (it was listed as: {entry})"
                )?,
                Judgement::Failed {
                    cause,
                    message,
                    listed,
                } => {
                    writeln!(f, "conformance {name} ... FAILED ({cause})")?;
                    if let Some(entry) = listed {
                        writeln!(
                            f,
                            "    {file} lists `{}`, but it failed with `{cause}`",
                            entry.failure()
                        )?;
                    }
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
        )?;
        let expected = ExpectedFailures {
            entries: self
                .judgements
                .iter()
                .filter_map(|(name, j)| match j {
                    Judgement::ExpectedFailure { entry, .. } => Some((name.clone(), entry.clone())),
                    _ => None,
                })
                .collect(),
        };
        for (owner, names) in expected.by_owner() {
            writeln!(f, "expected failures of {owner}: {}", names.join(", "))?;
        }
        Ok(())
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
                (Outcome::Passed, Some(entry)) => Judgement::UnexpectedPass { entry },
                (Outcome::Failed(failure), Some(entry)) if failure.matches(&entry) => {
                    Judgement::ExpectedFailure {
                        entry,
                        message: failure.message,
                    }
                }
                (Outcome::Failed(failure), listed) => Judgement::Failed {
                    cause: failure.cause,
                    message: failure.message,
                    listed,
                },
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
        label(),
        button(),
        text_input(),
        scroll(),
        form(),
        radio_click_focus(),
        segment_click_focus(),
        radio_press_cut("radio-press-cut-bottom", Cut::Bottom),
        radio_press_cut("radio-press-cut-top", Cut::Top),
        window_resize_and_close(),
        text_styles(),
        images(),
        progress(),
        surface_pointer(),
        accessibility_props(),
        hidden(),
        focus(),
        capture_keeps_focus(),
        key_down(),
        tab_order_after_reorder(),
        tab_after_insert_and_hide(),
        insert_before(),
        key_equivalents_and_roles(),
        surface_shortcuts(),
        shortcut_in_text_area(),
        modal_dialog(),
        key_after_a_dialog(),
        alert_held(),
        context_menu_held(),
        button_styles(),
        control_sizes(),
        tooltips(),
        line_limit(),
        truncation(),
        list_rows(),
        assistive_rows(),
        selectable(),
        ime_commit(),
        ime_tab(),
        ime_primary_return(),
        ime_cancel(),
        ime_reconvert(),
        scale(),
        system_appearance(),
        window_appearance_override(),
        window_background(),
        timers(),
        file_dialog_cancel(),
        file_dialog_choose(),
        gallery_accessibility(),
        menu_bar(),
        context_menu(),
        alert(),
        pointer(),
        shapes(),
        visual_props(),
        environment(),
        wake(),
        file_panel_multiple(),
        // WS-1 Phase D (WS-7 Phase D).
        line_height(),
        icons(),
        surface_roles(),
        split_view(),
        split_view_keys(),
        split_view_beside(),
        split_view_fixed(),
        web_view(),
        web_download(),
        web_download_limit(),
        web_view_failure(),
        web_view_new_url(),
        log_view(),
        window_insets(),
        toolbar(),
        status_item(),
        reopen(),
        quit_request(),
        clipboard(),
        open_url_intercepted(),
        scroll_to_visible(),
        accessibility_states(),
        tab_bar(),
        backdrop(),
        pointer_scrolled(),
        // Phase 5b-5: typed overrides.
        slider_steps(),
        no_standard_menu_bar(),
        pointer_split_pane(),
        menu_item_state(),
        context_menu_closed_by_rebuild(),
        themed_accessibility(),
        borderless_text(),
        themed_select(),
        window_focus(),
        app_alert(),
        // Phase 5b-7: popovers.
        popover_in_scroll(),
        popover_focus_return(),
        // Phase 5d-1: the scroll bar presentation.
        scroll_bars(),
        text_area_tab(),
        // W6-K1: the drawn date pickers.
        date_field_step(),
        date_limits(),
        date_calendar_choose(),
        date_optional(),
        // W6-K3: the platform's pickers.
        date_native_choose(),
        date_native_optional(),
        color_well_set(),
        color_well_alpha(),
        // W6-K2: gradients and adjustable surfaces (WAVE6.md §2.3).
        shape_gradient(),
        adjustable_surface(),
        color_picker_flyout(),
        color_picker_drag(),
        color_picker_low_window(),
        // W6-D: the cell grid (WAVE6.md §6.9).
        cells_type(),
        cells_keys(),
        cells_compose(),
        cells_select_copy(),
        cells_scroll_history(),
        cells_resize(),
        cells_paste(),
        cells_focus_escape(),
    ]
    .into_iter()
    // W6-C: the table scenarios.
    .chain(tables::scenarios())
    .chain([
        toolbar_behind_dialog(ModalToolbar::Blocked),
        toolbar_behind_dialog(ModalToolbar::Active),
    ])
    .chain(
        crate::examples::ALL
            .iter()
            .map(|e| crate::examples::scenario(*e)),
    )
    .collect()
}

/// The toolbar is behind a dialog, and runs nothing until it closes, unless
/// the dialog says that it does.
fn toolbar_behind_dialog(toolbar_is: ModalToolbar) -> Scenario {
    use aluminium_core::view::{ModalOverlay, OverlayHandle, OverlayPlacement};
    let (name, meanwhile) = match toolbar_is {
        ModalToolbar::Active => ("toolbar-active-behind-dialog", "Delete, Pin, "),
        _ => ("toolbar-behind-dialog", ""),
    };
    Scenario::new(name, move || {
        let ran = signal(String::new());
        let run = move |name: &'static str| move || ran.update(|all| *all += &format!("{name}, "));
        let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
        let content = move || {
            let shown = shown.clone();
            let open = Button::new("Open").on_click(move || {
                let close = shown.clone();
                let notice = ModalOverlay::new(OverlayPlacement::Center, move || {
                    let close = close.clone();
                    let done = move || {
                        let notice = close.borrow_mut().take();
                        notice.expect("the dialog").close();
                    };
                    Button::new("Done").on_click(done).into()
                });
                let notice = notice.toolbar(toolbar_is).show();
                *shown.borrow_mut() = Some(notice);
            });
            let said = Text::dynamic(move || format!("ran {}", ran.get())).test_id("said");
            Column::new().padding(16.0).child(open).child(said).into()
        };
        let toolbar = move || {
            let pin = ToolbarItem::button("Pin").checked(|| false);
            Toolbar::new()
                .item(ToolbarItem::button("Delete").on_action(run("Delete")))
                .item(pin.on_action(run("Pin")))
        };
        let main = Window::new("Toolbar", content).size(480.0, 300.0);
        App::new().window(main.toolbar(toolbar))
    })
    .click_toolbar_item("Delete")
    .expect_shown("ran Delete, ")
    .click("Open")
    .click_toolbar_item("Delete")
    .click_toolbar_item("Pin")
    .wait(300)
    .expect_text(Locator::test_id("said"), format!("ran Delete, {meanwhile}"))
    .expect_shown(&format!("ran Delete, {meanwhile}"))
    .click("Done")
    .click_toolbar_item("Pin")
    .click_toolbar_item("Delete")
    .expect_shown(&format!("ran Delete, {meanwhile}Pin, Delete, "))
}

/// `FocusWindow` (wave 5 B2): a window's button opens a second window and
/// focuses it, then focuses it again once open, as a menu-bar app's "Show
/// Window" does (`WindowHandle::focus`).
fn window_focus() -> Scenario {
    use aluminium_core::runtime::{open_window, WindowHandle};
    Scenario::new("window-focus", || {
        let details: Rc<RefCell<Option<WindowHandle>>> = Rc::default();
        let shown = signal(0u32);
        window("Focus", move || {
            let details = details.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Show details").on_click(move || {
                    let open = details.borrow().clone().filter(|w| w.is_open());
                    let window = open.unwrap_or_else(|| {
                        open_window(
                            Window::new("Details", move || {
                                Text::dynamic(move || format!("details {}", shown.get())).into()
                            })
                            .size(420.0, 200.0),
                        )
                    });
                    shown.update(|n| *n += 1);
                    window.focus();
                    *details.borrow_mut() = Some(window);
                }))
                .into()
        })
    })
    .click("Show details")
    .expect_shown("details 1")
    .click("Show details")
    .expect_shown("details 2")
}

/// `ShowAppAlert` (wave 5 B2): an alert asked for with no window current
/// (here a timer the app starts in `on_start`, as a menu-bar app's poller
/// does) belongs to no window; its answer reaches the app.
///
/// The timer is slow on purpose: a backend's clock runs from the launch,
/// the reference's only in `wait`, and the alert must show in `wait` on
/// both.
fn app_alert() -> Scenario {
    Scenario::new("app-alert", || {
        let answer = signal(String::from("none yet"));
        App::new()
            .window(
                Window::new("App alert", move || {
                    Column::new()
                        .padding(16.0)
                        .child(Text::dynamic(move || format!("answer {}", answer.get())))
                        .into()
                })
                .size(420.0, 200.0),
            )
            .on_start(move |_| {
                let timer: Rc<RefCell<Option<aluminium_core::IntervalHandle>>> = Rc::default();
                let slot = timer.clone();
                *timer.borrow_mut() = Some(interval(1500, move || {
                    if let Some(timer) = slot.borrow_mut().take() {
                        timer.cancel();
                    }
                    aluminium_core::show_alert(
                        AlertOptions::new("Stop the appliance?")
                            .button(AlertButton::new("Stop").role(ButtonRole::Destructive))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                        move |button| answer.set(format!("{button:?}")),
                    );
                }));
            })
    })
    .respond_to_next_alert(AlertResponse::Button(0))
    .wait(2000)
    .expect_shown("answer Some(0)")
}

/// Names of [`scenarios`].
pub fn scenario_names() -> Vec<String> {
    scenarios().into_iter().map(|s| s.name).collect()
}

fn window(title: &str, content: impl Fn() -> View + 'static) -> App {
    App::new().window(Window::new(title, content).size(420.0, 640.0))
}

/// A label shows its text, follows a signal, and takes the lines it needs.
fn label() -> Scenario {
    Scenario::new("label", || {
        window("Label", || {
            let long = signal(false);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Text::dynamic(move || {
                        if long.get() {
                            "wraps ".repeat(40).trim_end().to_string()
                        } else {
                            String::new()
                        }
                    })
                    .test_id("text"),
                )
                .child(Text::new("Ünïcode 日本語 👍🏽"))
                .child(Checkbox::new("Long").bind(long))
                .into()
        })
    })
    .expect_shown("Ünïcode 日本語 👍🏽")
    .expect_text(Locator::test_id("text"), "")
    .toggle("Long")
    .expect_text(
        Locator::test_id("text"),
        "wraps ".repeat(40).trim_end().to_string(),
    )
    .resize(300.0, 480.0)
    .toggle("Long")
    .expect_text(Locator::test_id("text"), "")
}

/// A button reports each click once, and follows its title and `enabled`.
fn button() -> Scenario {
    Scenario::new("button", || {
        window("Button", || {
            let clicks = signal(0);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Button::dynamic(move || format!("Clicked {}", clicks.get()))
                        .enabled(move || clicks.get() < 2)
                        .test_id("count")
                        .on_click(move || clicks.update(|c| *c += 1)),
                )
                .child(Button::new("Reset").on_click(move || clicks.set(0)))
                .into()
        })
    })
    .expect(Locator::test_id("count"), Expect::Enabled(true))
    .click("Clicked 0")
    .click("Clicked 1")
    .expect_text(Locator::test_id("count"), "Clicked 2")
    .expect(Locator::test_id("count"), Expect::Enabled(false))
    .click("Reset")
    .expect_text(Locator::test_id("count"), "Clicked 0")
    .expect(Locator::test_id("count"), Expect::Enabled(true))
}

/// A text input reports what is typed and Return, shows what the app sets, and
/// can be emptied and disabled.
fn text_input() -> Scenario {
    let field = || Locator::test_id("field");
    Scenario::new("text-input", || {
        window("Text input", || {
            let text = signal(String::new());
            let submitted = signal(String::new());
            let locked = signal(false);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    TextInput::new()
                        .placeholder("Name")
                        .test_id("field")
                        .bind(text)
                        .enabled(move || !locked.get())
                        .on_submit(move || submitted.set(text.get())),
                )
                .child(Text::dynamic(move || format!("typed [{}]", text.get())))
                .child(Text::dynamic(move || {
                    format!("submitted [{}]", submitted.get())
                }))
                .child(Button::new("Set").on_click(move || text.set("from the app".into())))
                .child(Checkbox::new("Locked").bind(locked))
                .into()
        })
    })
    .type_text(field(), "Zoë 👍🏽")
    .expect_shown("typed [Zoë 👍🏽]")
    .submit(field())
    .expect_shown("submitted [Zoë 👍🏽]")
    .type_text(field(), "")
    .expect_shown("typed []")
    .click("Set")
    .expect_text(field(), "from the app")
    .expect_shown("typed [from the app]")
    .toggle("Locked")
    .expect(field(), Expect::Enabled(false))
}

/// A scroll view holds content longer than itself, at the content's own
/// places, does not move to its end by itself, and the controls in it work.
fn scroll() -> Scenario {
    Scenario::new("scroll", || {
        window("Scroll", || {
            let rows = signal(2usize);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("{} rows", rows.get())))
                .child(
                    Scroll::new(
                        Column::new()
                            .child(
                                Button::new("Add 50 rows")
                                    .on_click(move || rows.update(|r| *r += 50)),
                            )
                            .child(Dyn::new(move || {
                                let mut column = Column::new().gap(4.0);
                                for n in 1..=rows.get() {
                                    column = column.child(Text::new(format!("Row {n}")));
                                }
                                column.into()
                            })),
                    )
                    .height(200.0),
                )
                .into()
        })
    })
    .click("Add 50 rows")
    .expect_shown("52 rows")
    .expect_scrolled_into_view("Row 52", false)
    .resize(300.0, 480.0)
    .expect_scrolled_into_view("Row 52", false)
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
    // What the controls themselves say; of drawn ones, to assistive technology.
    .expect_text("Click me", "Click me")
    .expect(Locator::nth(WidgetKind::Select, 0), Expect::Selected(2))
    .expect(Locator::nth(WidgetKind::RadioGroup, 0), Expect::Selected(1))
    .snapshot("end")
}

/// A click on an option of a drawn radio group gives the group the focus on Windows
/// and GNOME: the next arrow key chooses in it. On Apple's systems, where a click
/// takes the focus from no control, the key goes to the one that had it.
fn radio_click_focus() -> Scenario {
    Scenario::new("radio-click-focus", || {
        window("Click and key", || {
            let (volume, size) = (signal(5.0), signal(0));
            let after_key = match click_takes_focus() {
                true => (4.0, 2),
                false => (3.0, 1),
            };
            Column::new()
                .gap(12.0)
                .padding(16.0)
                .child(
                    Slider::new(0.0, 10.0)
                        .step(1.0)
                        .bind(volume)
                        .control_style(ControlStyle::Themed)
                        .test_id("before"),
                )
                .child(
                    RadioGroup::new(["Small", "Medium", "Large"])
                        .bind(size)
                        .control_style(ControlStyle::Themed)
                        .test_id("group"),
                )
                .child(Text::dynamic(move || {
                    format!("volume {} size {}", volume.get(), size.get())
                }))
                .child(Text::dynamic(move || {
                    as_the_system_does((volume.get(), size.get()) == after_key)
                }))
                .into()
        })
    })
    .focus(Locator::test_id("before"))
    .key(Key::ArrowDown)
    .expect_shown("volume 4 size 0")
    .pointer_click(Locator::text("Medium"))
    .expect_shown("volume 4 size 1")
    .key(Key::ArrowDown)
    .expect_shown("as the system does")
}

fn as_the_system_does(went: bool) -> String {
    let text = if went {
        "as the system does"
    } else {
        "not yet"
    };
    text.to_string()
}

/// What a [`radio_press_cut`] group has out of sight.
#[derive(Clone, Copy, PartialEq)]
enum Cut {
    Top,
    Bottom,
}

/// A press on a row of a radio group of which a scroll view hides two rows: the
/// group gets the focus, where a press gives it, and stays where it is under the
/// pointer, which comes up on the row it went down on.
fn radio_press_cut(name: &str, cut: Cut) -> Scenario {
    const VIEW: f32 = 200.0;
    const ROWS: [&str; 6] = ["Row 1", "Row 2", "Row 3", "Row 4", "Row 5", "Row 6"];
    let app = move || {
        window("Press on a part", move || {
            let picked = signal(5 * usize::from(cut == Cut::Bottom));
            // From one row to the next.
            let row = use_theme().with(|t| match t.idiom.platform {
                aluminium_core::Platform::Windows => 28.0,
                aluminium_core::Platform::Linux => 25.0,
                _ => 24.0,
            });
            let group = RadioGroup::new(ROWS)
                .bind(picked)
                .control_style(ControlStyle::Themed)
                .test_id("group");
            // Four rows of the group are in sight, or come after it.
            let rest = VIEW - 4.0 * row;
            let space = || Surface::new().height(rest - 30.0);
            let handle = FocusHandle::new();
            let stop = Surface::new()
                .height(30.0)
                .focus_handle(&handle)
                .test_id("stop");
            let page = Column::new();
            let page = match cut {
                Cut::Bottom => page.child(stop).child(space()).child(group),
                Cut::Top => page.child(group).child(space()).child(stop),
            };
            Column::new()
                .gap(12.0)
                .padding(16.0)
                .child(Scroll::new(page).height(VIEW))
                .child(Button::new("Show").on_click(move || handle.scroll_to_visible()))
                .child(Text::dynamic(move || {
                    format!("picked {}", ROWS[picked.get()])
                }))
                .into()
        })
    };
    let primary = PointerPress::new(PointerButton::Primary);
    // The last row in sight, or the first: two rows from its like out of sight.
    let (y, row) = match cut {
        Cut::Bottom => (16.0 + VIEW - 14.0, "picked Row 4"),
        Cut::Top => (16.0 + 14.0, "picked Row 3"),
    };
    Scenario::new(name, app)
        .click("Show")
        .expect_scrolled_into_view(Locator::test_id("stop"), true)
        .pointer_down(30.0, y, primary)
        // As long as a slow click, and as a scroll that is animated.
        .wait(600)
        .pointer_up(30.0, y, primary)
        .expect_shown(row)
        .expect_scrolled_into_view(Locator::test_id("stop"), true)
}

/// Whether a click gives a control that is not for text the focus on the system
/// that the app runs on.
fn click_takes_focus() -> bool {
    let platform = use_theme().with(|t| t.idiom.platform);
    platform != aluminium_core::Platform::MacOS
}

/// A click on a segment gives the segmented control the focus on Windows and GNOME:
/// the next arrow key chooses in it, and the field that had the focus keeps its text
/// and is told that it lost it. On Apple's systems the field keeps the focus.
fn segment_click_focus() -> Scenario {
    Scenario::new("segment-click-focus", || {
        window("Click a segment", || {
            let (text, shown) = (signal(String::new()), signal(0));
            let told = signal(String::new());
            let after_key = match click_takes_focus() {
                true => ("+-", 2),
                false => ("+", 1),
            };
            Column::new()
                .gap(12.0)
                .padding(16.0)
                .child(
                    TextInput::new()
                        .bind(text)
                        .on_focus(move |f| told.update(|t| t.push(if f { '+' } else { '-' })))
                        .test_id("field"),
                )
                .child(
                    aluminium_core::controls::Segmented::new(["List", "Grid", "Map"])
                        .bind(shown)
                        .test_id("segments"),
                )
                .child(Text::dynamic(move || {
                    format!("{} segment {}", text.get(), shown.get())
                }))
                .child(Text::dynamic(move || {
                    let went = (&*told.get(), shown.get()) == after_key;
                    as_the_system_does(went)
                }))
                .into()
        })
    })
    .focus(Locator::test_id("field"))
    .type_text(Locator::test_id("field"), "ab")
    .expect_shown("ab segment 0")
    .pointer_click(Locator::text("Grid"))
    .expect_shown("ab segment 1")
    .key(Key::ArrowRight)
    .expect_shown("as the system does")
    .expect(Locator::test_id("field"), Expect::Text("ab".into()))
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

/// `ProgressBar`: `Value`, and `Indeterminate` per the contract's rule.
/// While indeterminate the bar shows the platform's animation and its
/// value is not compared (the platform need not report one); a value set
/// meanwhile is recorded and shown once the bar is determinate again.
fn progress() -> Scenario {
    let bar = || Locator::nth(WidgetKind::ProgressBar, 0);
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
                .child(Button::new("Advance").on_click(move || done.set(0.75)))
                .child(Button::new("Resume").on_click(move || busy.set(false)))
                .child(Button::new("Done").on_click(move || done.set(1.0)))
                .into()
        })
    })
    .expect_field(bar(), Field::Indeterminate, Some("false"))
    .expect(bar(), Expect::Value(0.5))
    .click("Busy")
    .expect_field(bar(), Field::Indeterminate, Some("true"))
    .click("Advance")
    .expect_field(bar(), Field::Indeterminate, Some("true"))
    .click("Resume")
    .expect_field(bar(), Field::Indeterminate, Some("false"))
    .expect(bar(), Expect::Value(0.75))
    .click("Done")
    .expect(bar(), Expect::Value(1.0))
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
    // A real click moves the pointer onto the card first, so the card is
    // hovered while it is clicked.
    .hover(Locator::test_id("card"), true)
    .expect_shown("clicks 0 hovered true")
    .click(Locator::test_id("card"))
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

/// `Step::Capture` observes without changing anything: a focused text
/// field stays focused, with no blur reported, across a capture.
fn capture_keeps_focus() -> Scenario {
    Scenario::new("capture-keeps-focus", || {
        window("Capture", || {
            let log = signal(String::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    TextInput::new()
                        .placeholder("Name")
                        .on_focus(move |f| log.update(|l| l.push(if f { '+' } else { '-' }))),
                )
                .child(Text::dynamic(move || format!("focus log {}", log.get())))
                .into()
        })
    })
    .focus(Locator::placeholder("Name"))
    .expect_focused(Locator::placeholder("Name"), true)
    .expect_shown("focus log +")
    .capture("focused-field")
    .expect_focused(Locator::placeholder("Name"), true)
    .expect_shown("focus log +")
}

/// A focusable surface (`Focusable`) reports `KeyDown`.
fn key_down() -> Scenario {
    Scenario::new("key-down", || {
        window("Keys", || {
            let last = signal(String::from("none"));
            let presses = signal(0u32);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .focusable(true)
                        // (Drawn only: no step reads where a ring is.)
                        .focus_ring(FocusRingVisibility::Shown)
                        .a11y_label("Canvas")
                        .test_id("canvas")
                        .height(80.0)
                        .on_key_down(move |key, _| {
                            presses.update(|n| *n += 1);
                            last.set(format!("{key:?}"));
                        }),
                )
                .child(Text::dynamic(move || format!("last key {}", last.get())))
                .child(Text::dynamic(move || format!("presses {}", presses.get())))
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

/// Check the key loop independently of the accessibility dump. The
/// middle field is new, the other two are moved, and one is then hidden.
fn tab_after_insert_and_hide() -> Scenario {
    let field = |n| Locator::placeholder(format!("entry {n}"));
    Scenario::new("tab-after-insert-and-hide", || {
        window("Key loop", || {
            let rows = signal(vec![1, 3]);
            let hidden = signal(false);
            Column::new()
                .child(
                    Button::new("Change")
                        .shortcut(Shortcut::primary('r'))
                        .on_click(move || rows.set(vec![3, 2, 1])),
                )
                .child(Button::new("Hide").on_click(move || hidden.set(true)))
                .child(aluminium_core::list_keyed(
                    move || rows.get(),
                    |r| *r,
                    move |_, r| {
                        let middle = *r == 2;
                        TextInput::new()
                            .placeholder(format!("entry {r}"))
                            .hidden(move || middle && hidden.get())
                            .into()
                    },
                ))
                .into()
        })
    })
    // Reorder from the keyboard without moving focus to a button.
    .focus(field(3))
    .key_with(Key::Character('r'), Modifiers::PRIMARY)
    .expect_focused(field(3), true)
    .key(Key::Tab)
    .expect_focused(field(2), true)
    .key(Key::Tab)
    .expect_focused(field(1), true)
    .click("Hide")
    .focus(field(1))
    .key_with(Key::Tab, Modifiers::SHIFT)
    .expect_focused(field(3), true)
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

/// A text area, two drawn buttons (clickable surfaces) that share the
/// primary modifier with Return, the first of which "Next" disables, then
/// hides, and a drawn button on a key a text area edits with.
fn surface_shortcut_app() -> App {
    window("Surface shortcuts", || {
        let log = signal(String::new());
        let stage = signal(0);
        let send = Shortcut::new(Key::Enter, Modifiers::PRIMARY);
        let drawn = move |title: &str, shortcut, c| {
            Button::new(title)
                .control_style(ControlStyle::Themed)
                .shortcut(shortcut)
                .on_click(move || log.update(|l| l.push(c)))
        };
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(TextArea::new().test_id("note").height(60.0))
            .child(
                drawn("First", send, '1')
                    .enabled(move || stage.get() != 1)
                    .hidden(move || stage.get() == 2),
            )
            .child(drawn("Second", send, '2'))
            .child(drawn("All", Shortcut::primary('a'), 'A'))
            .child(Button::new("Next").on_click(move || stage.update(|s| *s += 1)))
            .child(Text::dynamic(move || format!("pressed {}", log.get())).test_id("log"))
            .into()
    })
}

/// `KeyEquivalent` on a clickable `Surface` (`surface_key_equivalents`):
/// one press clicks the first enabled, visible one, once. The three buttons
/// must be surfaces, so that "Next" is the only native one: without the
/// capability they fall back to native ones, which answer too.
fn surface_shortcuts() -> Scenario {
    let log = || Locator::test_id("log");
    Scenario::new("surface-shortcuts", surface_shortcut_app)
        .expect_absent(Locator::nth(WidgetKind::Button, 1))
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed 1")
        .key_with(Key::Character('a'), Modifiers::PRIMARY)
        .expect_text(log(), "pressed 1A")
        .click("Next")
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed 1A2")
        .click("Next")
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed 1A22")
}

/// The same from a focused text area: Return with the primary modifier is
/// the shortcut's and is not typed, and select-all stays the text area's.
fn shortcut_in_text_area() -> Scenario {
    let note = || Locator::test_id("note");
    let log = || Locator::test_id("log");
    Scenario::new("shortcut-in-text-area", surface_shortcut_app)
        .type_text(note(), "Looks good")
        .focus(note())
        .key_with(Key::Character('a'), Modifiers::PRIMARY)
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed 1")
        .expect_text(note(), "Looks good")
        .expect_focused(note(), true)
        .click("Next")
        .focus(note())
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed 12")
        .click("Next")
        .focus(note())
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed 122")
        .expect_text(note(), "Looks good")
}

/// `Modal`: while an app-drawn dialog (`show_modal_overlay`) is shown,
/// Return presses the dialog's default button, not the window's, Escape its
/// cancel button, and a key equivalent behind it does nothing. Once it
/// closes, the focus is back where it was, and Return is the window's again:
/// where a focused button has Return (Windows), that button's, and the window's
/// default button's with the focus in a field; elsewhere the default button's
/// with either.
fn modal_dialog() -> Scenario {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    let log = || Locator::test_id("log");
    Scenario::new("modal-dialog", || {
        window("Modal dialog", || {
            let log = signal(String::new());
            let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
            let close = move |slot: &Rc<RefCell<Option<OverlayHandle>>>| {
                if let Some(dialog) = slot.borrow_mut().take() {
                    dialog.close();
                }
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("pressed {}", log.get())).test_id("log"))
                .child(
                    Button::new("Window OK")
                        .role(ButtonRole::Default)
                        .on_click(move || log.update(|l| l.push('W'))),
                )
                .child(
                    Button::new("Find")
                        .shortcut(Shortcut::primary('f'))
                        .on_click(move || log.update(|l| l.push('F'))),
                )
                .child(Button::new("Open dialog").on_click(move || {
                    let slot = open.clone();
                    let dialog = show_modal_overlay(OverlayPlacement::Center, move || {
                        let (ok, cancel) = (slot.clone(), slot.clone());
                        Column::new()
                            .padding(16.0)
                            .gap(8.0)
                            .child(Text::new("Dialog"))
                            .child(
                                Button::new("Dialog Cancel")
                                    .role(ButtonRole::Cancel)
                                    .on_click(move || {
                                        log.update(|l| l.push('X'));
                                        close(&cancel);
                                    }),
                            )
                            .child(Button::new("Dialog OK").role(ButtonRole::Default).on_click(
                                move || {
                                    log.update(|l| l.push('D'));
                                    close(&ok);
                                },
                            ))
                            .into()
                    });
                    *open.borrow_mut() = Some(dialog);
                }))
                .child(TextInput::new().test_id("field"))
                .into()
        })
    })
    .click("Open dialog")
    .expect_shown("Dialog OK")
    .key_with(Key::Character('f'), Modifiers::PRIMARY)
    .key(Key::Enter)
    // The default button's, or the first one's, which has the focus there.
    // The other one is not pressed.
    .expect_text_by_return_key(log(), "pressed D", "pressed X")
    .focus("Open dialog")
    .click("Open dialog")
    .expect_shown("Dialog Cancel")
    .key(Key::Escape)
    .expect_text_by_return_key(log(), "pressed DX", "pressed XX")
    .expect("Open dialog", Expect::Focused(true))
    // The default button, or the one with the focus: the dialog is open again,
    // for Escape to close.
    .key(Key::Enter)
    .expect_text_by_return_key(log(), "pressed DXW", "pressed XX")
    .key(Key::Escape)
    .expect_text_by_return_key(log(), "pressed DXW", "pressed XXX")
    .expect_absent("Dialog Cancel")
    .focus(Locator::test_id("field"))
    .key(Key::Enter)
    .expect_text_by_return_key(log(), "pressed DXWW", "pressed XXXW")
    // With the focus on a button that is not the default one the two rules
    // differ on every platform.
    .click("Open dialog")
    .focus("Dialog Cancel")
    .key(Key::Enter)
    .expect_text_by_return_key(log(), "pressed DXWWD", "pressed XXXWX")
}

/// One key, one owner: Return submits a field, or is heard by a surface, and
/// the app's answer opens a dialog that is gone at once. The key has had its
/// effect, and presses no default button after it; the next one does.
fn key_after_a_dialog() -> Scenario {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    let (field, pad, log) = (
        || Locator::test_id("field"),
        || Locator::test_id("pad"),
        || Locator::test_id("log"),
    );
    Scenario::new("key-after-a-dialog", || {
        window("A key and a dialog", || {
            let log = signal(String::new());
            let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
            // Its field has it closed as it gets the focus.
            let flash = move |open: &Rc<RefCell<Option<OverlayHandle>>>| {
                let slot = open.clone();
                let dialog = show_modal_overlay(OverlayPlacement::Center, move || {
                    let slot = slot.clone();
                    let gone = move |has: bool| {
                        if let Some(dialog) = slot.borrow_mut().take_if(|_| has) {
                            log.update(|l| l.push('F'));
                            dialog.close();
                        }
                    };
                    TextInput::new().autofocus().on_focus(gone).into()
                });
                *open.borrow_mut() = Some(dialog);
            };
            let answer = move |heard: char, open: &Rc<RefCell<Option<OverlayHandle>>>| {
                let first = !log.get_untracked().contains(heard);
                log.update(|l| l.push(heard));
                if first {
                    flash(open);
                }
            };
            let (submitted, pressed) = (open.clone(), open);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("heard {}", log.get())).test_id("log"))
                .child(
                    TextInput::new()
                        .test_id("field")
                        .on_submit(move || answer('S', &submitted)),
                )
                .child(
                    Surface::new()
                        .width(60.0)
                        .height(30.0)
                        .focusable(true)
                        .test_id("pad")
                        .on_key_down(move |_, _| answer('K', &pressed)),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || log.update(|l| l.push('W'))),
                )
                .into()
        })
    })
    .focus(field())
    .key(Key::Enter)
    .expect_text(log(), "heard SF")
    .focus(field())
    .key(Key::Enter)
    .expect_text(log(), "heard SFSW")
    .focus(pad())
    .key(Key::Enter)
    .expect_text(log(), "heard SFSWKF")
    .focus(pad())
    .key(Key::Enter)
    .expect_text(log(), "heard SFSWKFKW")
}

/// `ButtonStyle`, read back from each native button.
fn button_styles() -> Scenario {
    Scenario::new("button-styles", || {
        window("Button styles", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Bordered"))
                .child(Button::new("Plain").button_style(ButtonStyle::Plain))
                .child(Button::new("Prominent").button_style(ButtonStyle::Prominent))
                .child(Button::new("Link").button_style(ButtonStyle::Link))
                .child(Text::new("Not a button"))
                .into()
        })
    })
    .expect_field("Bordered", Field::ButtonStyle, Some("Bordered"))
    .expect_field("Plain", Field::ButtonStyle, Some("Plain"))
    .expect_field("Prominent", Field::ButtonStyle, Some("Prominent"))
    .expect_field("Link", Field::ButtonStyle, Some("Link"))
    .expect_field("Not a button", Field::ButtonStyle, None)
}

/// `ControlSize`, read back from each native control.
fn control_sizes() -> Scenario {
    Scenario::new("control-sizes", || {
        window("Control sizes", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Small").control_size(ControlSize::Small))
                .child(Checkbox::new("Large").control_size(ControlSize::Large))
                .child(Button::new("Regular"))
                .child(Text::new("Not a control"))
                .into()
        })
    })
    .expect_field("Small", Field::ControlSize, Some("Small"))
    .expect_field("Large", Field::ControlSize, Some("Large"))
    .expect_field("Regular", Field::ControlSize, Some("Regular"))
    .expect_field("Not a control", Field::ControlSize, None)
}

/// `Tooltip`, read back, including after a reactive change and a removal.
fn tooltips() -> Scenario {
    Scenario::new("tooltips", || {
        window("Tooltips", || {
            let tip = signal("Saves the file".to_string());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Button::new("Save")
                        .tooltip(move || tip.get())
                        .on_click(move || tip.set("Saved".to_string())),
                )
                .child(Button::new("Clear").on_click(move || tip.set(String::new())))
                .child(Text::new("No tooltip"))
                .into()
        })
    })
    .expect_field("Save", Field::Tooltip, Some("Saves the file"))
    .expect_field("No tooltip", Field::Tooltip, None)
    .click("Save")
    .expect_field("Save", Field::Tooltip, Some("Saved"))
    .click("Clear")
    .expect_field("Save", Field::Tooltip, None)
}

/// `LineLimit` on labels, read back.
fn line_limit() -> Scenario {
    Scenario::new("line-limit", || {
        window("Line limit", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Text::new(
                        "A long description that is limited to one line so it never \
                         grows the window",
                    )
                    .test_id("limited")
                    .wrap()
                    .line_limit(1),
                )
                .child(Text::new("Unlimited").wrap())
                .into()
        })
    })
    .expect_field(Locator::test_id("limited"), Field::LineLimit, Some("1"))
    .expect_field("Unlimited", Field::LineLimit, Some("0"))
}

/// `Truncation` on labels, read back.
fn truncation() -> Scenario {
    Scenario::new("truncation", || {
        window("Truncation", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Text::new(
                        "A long description that is truncated in the middle so it never \
                         grows the window",
                    )
                    .test_id("middle")
                    .line_limit(1)
                    .truncation(Truncation::Middle),
                )
                .child(Text::new("At the end").truncation(Truncation::End))
                .child(Text::new("Not truncated"))
                .into()
        })
    })
    .expect_field(
        Locator::test_id("middle"),
        Field::Truncation,
        Some("Middle"),
    )
    .expect_field("At the end", Field::Truncation, Some("End"))
    .expect_field("Not truncated", Field::Truncation, Some("None"))
}

/// List rows whose title and subtitle are far longer than the window: both
/// keep to one line and end in an ellipsis, and the row's button is whole,
/// inside the window and pressable with the pointer. A row that asks for
/// every line of its subtitle still keeps its button.
fn list_rows() -> Scenario {
    use aluminium_core::components::{List, ListRow};
    const LONG: &str = "Copied 1,204 files to the backup drive, skipped 18 that were open in \
                        another app, and left 3 for you to look at because their names differ \
                        only in case, which the drive cannot store side by side in one folder";
    Scenario::new("list-rows", || {
        App::new().window(
            Window::new("List rows", || {
                let pressed = signal("nothing".to_string());
                Column::new()
                    .child(Text::dynamic(move || format!("pressed {}", pressed.get())))
                    .child(List::new(
                        || vec!["one", "all"],
                        |id| *id,
                        move |id| {
                            let id = *id;
                            ListRow::new(format!("{id}: {LONG}"))
                                .subtitle(format!("{id} detail: {LONG}"))
                                .subtitle_lines(if id == "all" { 0 } else { 1 })
                                .accessory(
                                    Button::new(format!("Open {id}"))
                                        .on_click(move || pressed.set(id.to_string())),
                                )
                        },
                    ))
                    .into()
            })
            .size(420.0, 320.0),
        )
    })
    .expect_field(format!("one: {LONG}").as_str(), Field::LineLimit, Some("1"))
    .expect_field(
        format!("one detail: {LONG}").as_str(),
        Field::Truncation,
        Some("End"),
    )
    .expect_field(
        format!("all detail: {LONG}").as_str(),
        Field::LineLimit,
        Some("0"),
    )
    .expect_pointer_in_view("Open one")
    .expect_pointer_in_view("Open all")
    .click("Open one")
    .expect_shown("pressed one")
    .click("Open all")
    .expect_shown("pressed all")
}

/// What assistive technology does with the rows of composed lists
/// (`AccessibilityActions`): where one may be selected it selects one, and
/// presses one, which activates it; where several may it adds and removes.
fn assistive_rows() -> Scenario {
    use aluminium_core::components::content::{BuildRows, List, ListRow};
    use aluminium_core::AccessibilityAction as Action;
    let row = |name: &str| Locator::test_id(format!("row-{name}"));
    let list = |names: &'static [&'static str]| {
        let row = |name: &&'static str| ListRow::new(*name).test_id(format!("row-{name}"));
        List::new(|| names.to_vec(), |name| *name, row).build_rows(BuildRows::All)
    };
    Scenario::new("assistive-rows", move || {
        window("Assistive rows", move || {
            let (one, many) = (signal(None::<&str>), signal(Vec::<&str>::new()));
            let opened = signal("nothing".to_string());
            let single = list(&["a", "b"])
                .selection(one)
                .on_activate(move |names| opened.set(names.join(" ")));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("one {:?}", one.get())))
                .child(Text::dynamic(move || format!("many {:?}", many.get())))
                .child(Text::dynamic(move || format!("opened {}", opened.get())))
                .child(single)
                .child(list(&["c", "d"]).multi_selection(many))
                .into()
        })
    })
    .expect_shown("one None")
    .perform_accessibility(row("b"), Action::Select)
    .expect_shown("one Some(\"b\")")
    .expect_shown("opened nothing")
    .perform_accessibility(row("a"), Action::Press)
    .expect_shown("one Some(\"a\")")
    .expect_shown("opened a")
    .perform_accessibility(row("d"), Action::AddToSelection)
    .expect_shown("many [\"d\"]")
    .perform_accessibility(row("c"), Action::AddToSelection)
    .expect_shown("many [\"c\", \"d\"]")
    .perform_accessibility(row("d"), Action::RemoveFromSelection)
    .expect_shown("many [\"c\"]")
}

/// `Selectable` labels, read back, including after the text changes.
fn selectable() -> Scenario {
    Scenario::new("selectable", || {
        window("Selectable", || {
            let text = signal("Copy me".to_string());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Text::dynamic(move || text.get())
                        .test_id("copy")
                        .selectable(true),
                )
                .child(Text::new("Static"))
                .child(Button::new("Edit").on_click(move || text.set("Copy me too".to_string())))
                .into()
        })
    })
    .expect_field(Locator::test_id("copy"), Field::Selectable, Some("true"))
    .expect_field("Static", Field::Selectable, Some("false"))
    .click("Edit")
    .expect_text(Locator::test_id("copy"), "Copy me too")
    .expect_field(Locator::test_id("copy"), Field::Selectable, Some("true"))
}

fn ime_app() -> App {
    ime_with_text("draft", None)
}

/// An input the app shows its own text in, `initial` at first. With
/// `answered`, the app writes "reset" when it hears that (provisional) text:
/// a write during the composition, and no press, which on some platforms ends
/// the composition first.
fn ime_with_text(initial: &'static str, answered: Option<&'static str>) -> App {
    window("IME", move || {
        let text = signal(String::from(initial));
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
                    .on_input(move |typed| {
                        edits.update(|e| *e += 1);
                        if Some(typed.as_str()) == answered {
                            text.set("reset".to_string());
                        }
                    }),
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

/// The input method has first refusal on every key: Tab while there is
/// marked text goes to the input method, so focus stays in the input and
/// the composition continues.
fn ime_tab() -> Scenario {
    Scenario::new("ime-tab", ime_app)
        .focus(Locator::placeholder("Compose here"))
        .compose(Locator::placeholder("Compose here"), "draftか")
        .key(Key::Tab)
        .expect_focused(Locator::placeholder("Compose here"), true)
        .expect_focused("Reset", false)
        .commit_composition(Locator::placeholder("Compose here"), "draft漢")
        .expect_text(Locator::placeholder("Compose here"), "draft漢")
}

/// Return with the primary modifier is a shortcut's even in a text area,
/// but not while there is marked text: the input method has it, so nothing
/// is pressed and nothing typed. The scenario ends there: whether Return
/// then accepts the marked text is the input method's choice (GTK's in the
/// test driver does; the other drivers leave the composition open).
fn ime_primary_return() -> Scenario {
    let note = || Locator::test_id("note");
    let log = || Locator::test_id("log");
    Scenario::new("ime-primary-return", surface_shortcut_app)
        .focus(note())
        .compose(note(), "か")
        .key_with(Key::Enter, Modifiers::PRIMARY)
        .expect_text(log(), "pressed ")
        .expect_text(note(), "か")
        .expect_focused(note(), true)
}

/// Cancelling a composition reverts the input; a programmatic write held
/// during the composition is then applied (the coordinator's rule: a
/// cancel applies the held write).
fn ime_cancel() -> Scenario {
    Scenario::new("ime-cancel", || ime_with_text("draft", Some("か")))
        .focus(Locator::placeholder("Compose here"))
        // Replace the whole selection. Clearing the marked range need
        // not restore the selected "draft".
        .compose(Locator::placeholder("Compose here"), "か")
        .expect_shown("value \"reset\" edits 1")
        .expect_text(Locator::placeholder("Compose here"), "か")
        .cancel_composition(Locator::placeholder("Compose here"))
        .expect_text(Locator::placeholder("Compose here"), "reset")
        .snapshot("cancelled")
}

/// A user can commit the same text they started with. The commit
/// wins over a concurrent write even when the two strings compare equal.
fn ime_reconvert() -> Scenario {
    let field = || Locator::placeholder("Compose here");
    Scenario::new("ime-reconvert", || {
        ime_with_text("東京", Some("とうきょう"))
    })
    .focus(field())
    .compose(field(), "とうきょう")
    .expect_shown("value \"reset\" edits 1")
    .commit_composition(field(), "東京")
    .expect_text(field(), "東京")
    .expect_shown("value \"reset\" edits 2")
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
                    Button::new("Dark")
                        .test_id("make-dark")
                        .on_click(|| set_window_appearance(WindowAppearance::Dark)),
                )
                .into()
        })
    })
    // The label shows "Dark" too once the window is dark (or on a dark
    // desktop), so the button is found by its test id.
    .click(Locator::test_id("make-dark"))
    .expect(
        Locator::nth(WidgetKind::Label, 0),
        Expect::Text("Dark".into()),
    )
}

/// `SetWindowBackground` (WS-9 Phase D): a kit paints its window in its
/// own `WindowBackground`, sent after `CreateWindow` to a backend that
/// claims `window_background_updates`, and re-sent in the dark variant
/// when the appearance changes. A backend that does not claim it gets no
/// mutation and keeps the platform's window; the content is the same
/// either way.
fn window_background() -> Scenario {
    Scenario::new("window-background", || {
        window("Background", || {
            let appearance = use_appearance();
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || format!("{:?}", appearance())))
                .into()
        })
        .theme(aluminium_core::theme::Theme::aluminium())
    })
    .expect_shown("Light")
    .system_appearance(Appearance::Dark)
    .expect_shown("Dark")
}

/// `StartTimer` and `Tick`: an interval started by a click fires twice in
/// 2.5 s of scenario time, and not again in the 1.5 s (more than a period)
/// after it is stopped. A native backend runs real time and spends up to
/// the runner's settle budget (250 ms) after the click, so the ticks land
/// between 1.0 and 1.25 s and between 2.0 and 2.25 s, and the third would
/// come at 3.0 s at the earliest: at least 250 ms of slack on each side,
/// which a loaded machine's timer jitter does not use up.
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
                    *handle.borrow_mut() =
                        Some(interval(TIMER_PERIOD_MS, move || ticks.update(|t| *t += 1)));
                }))
                .child(Button::new("Stop").on_click(move || {
                    stop.borrow_mut().take();
                }))
                .into()
        })
    })
    .click("Start")
    .expect_shown("ticks 0")
    .wait(2_500)
    .click("Stop")
    .expect_shown("ticks 2")
    // A stopped interval stays stopped: without the cancel, ticks would
    // come at 3.0 and 4.0 s.
    .wait(1_500)
    .expect_shown("ticks 2")
}

/// The `timers` scenario's period: four times the native settle budget.
pub const TIMER_PERIOD_MS: u64 = 1_000;

fn file_dialog_app() -> App {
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
            .child(Button::new("Unrelated").on_click(move || result.set("idle".to_string())))
            .child(Text::dynamic(move || format!("result {}", result.get())))
            .into()
    })
}

/// `ShowFileDialog` and `FileDialogCompleted`: a cancelled panel completes
/// the request exactly once, with no path. The response is armed before
/// the click, because some platforms run the panel modally inside it.
fn file_dialog_cancel() -> Scenario {
    // An action that opens no panel does not use the armed response.
    Scenario::new("file-dialog-cancel", file_dialog_app)
        .cancel_next_file_dialog()
        .click("Unrelated")
        .expect_shown("result idle")
        .click("Open")
        .expect_shown("result cancelled")
}

/// A panel that chooses a path completes the request with it.
fn file_dialog_choose() -> Scenario {
    let path = std::env::temp_dir().join("aluminium-conformance.txt");
    let shown = format!("result picked {}", path.display());
    Scenario::new("file-dialog-choose", file_dialog_app)
        .choose_in_next_file_dialog(vec![path])
        .click("Open")
        .expect_shown(&shown)
}

// ---- #12: menus, context menus, alerts, pointer, presentation, ... -------
//
// Each drives its feature through WS-1D's unified driver methods (see
// `aluminium_testkit::native::hooks::missing_unified`), so a native run
// fails at the first step needing one until the backends adopt the names
// in wave 4. Each scenario arms or performs its first input at step 0, so
// that is where a backend without the method stops.

/// `SetMenuBar` and `MenuAction`: menu bar items, including one in a
/// submenu, run their handlers.
fn menu_bar() -> Scenario {
    Scenario::new("menu-bar", || {
        let saved = signal(0);
        let exported = signal(String::from("nothing"));
        App::new()
            .window(
                Window::new("Menus", move || {
                    Column::new()
                        .padding(16.0)
                        .child(Text::dynamic(move || {
                            format!("saved {} exported {}", saved.get(), exported.get())
                        }))
                        .into()
                })
                .size(420.0, 640.0),
            )
            .menu_bar(move || {
                MenuBar::new().menu(
                    Menu::new("File")
                        .item(MenuItem::new("Save", move || saved.update(|n| *n += 1)))
                        .item(MenuItem::new("Revert", || {}).enabled(false))
                        .separator()
                        .submenu(
                            Menu::new("Export")
                                .item(MenuItem::new("PDF", move || exported.set("pdf".into()))),
                        ),
                )
            })
    })
    .choose_menu_item(&["File", "Save"])
    .expect_shown("saved 1 exported nothing")
    .choose_menu_item(&["File", "Export", "PDF"])
    .expect_shown("saved 1 exported pdf")
}

/// `ContextMenu`, `ContextMenuRequested`, `ShowContextMenu`, a chosen
/// item's `MenuAction`, and `ContextMenuClosed` for a dismissed menu.
fn context_menu() -> Scenario {
    Scenario::new("context-menu", || {
        window("Context", || {
            let renamed = signal(0);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .height(40.0)
                        .test_id("card")
                        .a11y_label("Card")
                        .context_menu(move || {
                            Menu::new("")
                                .item(MenuItem::new("Rename", move || renamed.update(|n| *n += 1)))
                                .item(MenuItem::new("Delete", || {}).enabled(false))
                                .separator()
                                .item(MenuItem::role(MenuRole::Copy))
                        }),
                )
                .child(Text::dynamic(move || format!("renamed {}", renamed.get())))
                .into()
        })
    })
    .respond_to_next_context_menu(Some(&["Rename"]))
    .secondary_click(Locator::test_id("card"), 10.0, 12.0)
    .expect_shown("renamed 1")
    // Dismissed: the menu's end is reported, and nothing runs.
    .respond_to_next_context_menu(None)
    .secondary_click(Locator::test_id("card"), 10.0, 12.0)
    .expect_shown("renamed 1")
}

/// A held context menu: it stays up unanswered and the platform reads its
/// items back (a submenu by its title, no separator). This is what a
/// native visual scene captures with `context-menu L hold`.
fn context_menu_held() -> Scenario {
    Scenario::new("context-menu-held", || {
        window("Held context menu", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .height(40.0)
                        .test_id("card")
                        .a11y_label("Card")
                        .context_menu(|| {
                            Menu::new("")
                                .item(MenuItem::new("Rename", || {}))
                                .separator()
                                .submenu(
                                    Menu::new("Move to")
                                        .item(MenuItem::new("Inbox", || {}))
                                        .item(MenuItem::new("Archive", || {})),
                                )
                        }),
                )
                .into()
        })
    })
    .hold_next_context_menu()
    .secondary_click(Locator::test_id("card"), 10.0, 12.0)
    .expect_context_menu(&["Rename", "Move to ▸"])
}

/// `ShowAlert` and `AlertCompleted`: a chosen button, and an alert the
/// user dismisses, which (Escape) answers with its Cancel-role button on
/// every backend.
fn alert() -> Scenario {
    Scenario::new("alert", || {
        window("Alerts", || {
            let answer = signal(String::from("none yet"));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Ask").on_click(move || {
                    show_alert(
                        AlertOptions::new("Delete the file?")
                            .message("This cannot be undone.")
                            .style(AlertStyle::Warning)
                            .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                        move |button| answer.set(format!("{button:?}")),
                    );
                }))
                .child(Text::dynamic(move || format!("answer {}", answer.get())))
                .into()
        })
    })
    .respond_to_next_alert(AlertResponse::Button(0))
    .click("Ask")
    .expect_shown("answer Some(0)")
    .respond_to_next_alert(AlertResponse::Dismiss)
    .click("Ask")
    .expect_shown("answer Some(1)")
}

/// A held alert: the shell's alert (a sheet on macOS) stays up unanswered,
/// the platform reads its title back, and the app has had no answer. This
/// is what a native visual scene captures with `alert hold`.
fn alert_held() -> Scenario {
    use aluminium_core::components::shell::{Alert, AlertAction};
    Scenario::new("alert-held", || {
        window("Held alert", || {
            let answer = signal(String::from("none yet"));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Ask").on_click(move || {
                    Alert::new("Discard your changes?")
                        .message("This cannot be undone.")
                        .action(AlertAction::destructive("Discard"))
                        .action(AlertAction::cancel())
                        .on_choose(move |chosen| answer.set(format!("{chosen:?}")))
                        .show();
                }))
                .child(Text::dynamic(move || format!("answer {}", answer.get())))
                .into()
        })
    })
    .respond_to_next_alert(AlertResponse::Hold)
    .click("Ask")
    .expect_alert("Discard your changes?")
    .expect_shown("answer none yet")
}

/// `PointerEvents`, `Cursor` and `Pointer`: a hover move, a press that
/// captures the pointer, a drag outside the widget, the release there, and
/// a capture the system cancels.
///
/// The pad shows each event's click count as the contract
/// (BACKEND_CONTRACT.md, "Pointer events") bounds it rather than the raw
/// number, which is the platform's: the first `Down` (a lone click) shows
/// its count, a later one `ok` for any count from 1 (it may be a double
/// click), `Up` `ok` if it repeats its `Down`'s, and `Move` and `Cancel` `ok` if they report 0
/// or the press's count (0 with no press). Anything else shows the number
/// and fails the expectation.
///
/// Coordinates are compared numerically: a coordinate within
/// [`POINTER_TOLERANCE`] of a whole point shows as that whole point (every
/// position the scenario uses is whole), so a platform's float error in
/// its transforms (GTK reports a move to 50 as 49.999996) passes, and
/// anything further off shows in full and fails. Phase and button are
/// exact.
fn pointer() -> Scenario {
    let primary = PointerPress::new(PointerButton::Primary);
    Scenario::new("pointer", || {
        window("Pointer", || {
            let last = signal(String::from("none"));
            let press = std::cell::Cell::new(0u32);
            let presses = std::cell::Cell::new(0u32);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .width(100.0)
                        .height(100.0)
                        .test_id("pad")
                        .a11y_label("Pad")
                        .cursor(CursorKind::Crosshair)
                        .on_pointer_events(PointerMask::ALL, move |e| {
                            let count = match e.phase {
                                PointerPhase::Down => {
                                    press.set(e.click_count);
                                    presses.set(presses.get() + 1);
                                    if presses.get() > 1 && e.click_count >= 1 {
                                        "ok".into()
                                    } else {
                                        format!("x{}", e.click_count)
                                    }
                                }
                                PointerPhase::Up if e.click_count == press.get() => "ok".into(),
                                PointerPhase::Move | PointerPhase::Cancel
                                    if e.click_count == 0 || e.click_count == press.get() =>
                                {
                                    "ok".into()
                                }
                                _ => format!("x{}", e.click_count),
                            };
                            if matches!(e.phase, PointerPhase::Up | PointerPhase::Cancel) {
                                press.set(0);
                            }
                            last.set(format!(
                                "{:?} {},{} {:?} {count}",
                                e.phase,
                                pointer_coordinate(e.x),
                                pointer_coordinate(e.y),
                                e.button
                            ))
                        }),
                )
                .child(Text::dynamic(move || format!("pointer {}", last.get())))
                .into()
        })
    })
    // The pad is at (16, 16) in the window, 100 pt square.
    .pointer_move(66.0, 66.0)
    .expect_shown("pointer Move 50,50 None ok")
    .pointer_down(26.0, 36.0, primary)
    .expect_shown("pointer Down 10,20 Some(Primary) x1")
    // Captured: the drag is delivered outside the pad too.
    .pointer_move(216.0, 316.0)
    .expect_shown("pointer Move 200,300 Some(Primary) ok")
    .pointer_up(216.0, 316.0, primary)
    .expect_shown("pointer Up 200,300 Some(Primary) ok")
    .pointer_down(26.0, 36.0, primary)
    .pointer_cancel()
    .expect_shown("pointer Cancel 10,20 Some(Primary) ok")
    // The user lets go in the end, which the pad hears nothing of.
    .pointer_up(26.0, 36.0, primary)
    .expect_shown("pointer Cancel 10,20 Some(Primary) ok")
}

/// How far (in points) a reported pointer coordinate may be from the
/// position the scenario moved to: float error, not a different position.
pub const POINTER_TOLERANCE: f64 = 0.01;

/// A pointer coordinate as the `pointer` scenario's pad shows it: the
/// nearest whole point when within [`POINTER_TOLERANCE`] of it, else the
/// exact value.
pub fn pointer_coordinate(v: impl Into<f64>) -> String {
    let v = v.into();
    let whole = v.round();
    if (v - whole).abs() <= POINTER_TOLERANCE {
        format!("{}", whole as i64)
    } else {
        format!("{v}")
    }
}

/// `Shape` with `Path`, `Fill` and `Stroke`, and a labelled shape.
fn shapes() -> Scenario {
    Scenario::new("shapes", || {
        window("Shapes", || {
            let triangle = PathBuilder::new(20.0, 10.0)
                .move_to(0.0, 10.0)
                .line_to(10.0, 0.0)
                .quad_to(15.0, 0.0, 20.0, 10.0)
                .close()
                .build();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::new("Shapes"))
                .child(
                    Shape::new(triangle)
                        .fill(Rgba::rgb(255, 0, 0))
                        .stroke(Stroke::new(Rgba::rgb(0, 0, 0), 2.0))
                        .test_id("triangle"),
                )
                .child(Shape::new(PathBuilder::ellipse(8.0, 8.0)).a11y_label("Status: online"))
                .into()
        })
    })
    .expect_shown("Shapes")
    .a11y("shapes")
}

/// `Gradient` on a shape: there from the start with a stroke over it,
/// changed, taken away (the fill shows again) and put back, and on a shape
/// stacked over another as a colour square is. What each backend paints is
/// read from pixels in its own native tests.
fn shape_gradient() -> Scenario {
    const HALVES: [[(f32, Rgba); 2]; 2] = [
        [(0.0, Rgba::rgb(255, 0, 0)), (1.0, Rgba::rgb(0, 0, 255))],
        [(0.25, Rgba::rgb(0, 255, 0)), (0.75, Rgba::new(0, 0, 0, 0))],
    ];
    let gradient = |stops: [(f32, Rgba); 2]| {
        LinearGradient::new(
            (0.0, 0.0),
            (1.0, 0.5),
            stops
                .into_iter()
                .map(|(offset, color)| GradientStop::new(offset, color))
                .collect(),
        )
    };
    Scenario::new("shape-gradient", move || {
        window("Gradient", move || {
            let shown = signal(0usize);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Shape::new(PathBuilder::ellipse(120.0, 40.0))
                        .fill(Rgba::rgb(90, 90, 90))
                        .stroke(Stroke::new(Rgba::rgb(0, 0, 0), 2.0))
                        .dynamic_gradient(move || {
                            HALVES.get(shown.get() % 3).copied().map(gradient)
                        })
                        .a11y_label("Preview"),
                )
                .child(
                    Column::new()
                        .child(
                            Shape::new(PathBuilder::rect(120.0, 40.0)).fill(Rgba::rgb(0, 0, 255)),
                        )
                        .child(
                            Shape::new(PathBuilder::rect(120.0, 40.0))
                                .gradient(gradient(HALVES[1]))
                                .margin(Edges {
                                    top: -40.0,
                                    ..Edges::default()
                                }),
                        ),
                )
                .child(Button::new("Next").on_click(move || shown.update(|n| *n += 1)))
                .child(Text::dynamic(move || format!("gradient {}", shown.get())))
                .into()
        })
    })
    .expect_shown("gradient 0")
    .a11y("a gradient")
    .click("Next")
    .expect_shown("gradient 1")
    .click("Next")
    .expect_shown("gradient 2")
    .a11y("the plain fill")
    .click("Next")
    .expect_shown("gradient 3")
}

/// `AccessibilityRange` on a surface: an assistive client reads the value
/// and its words, and sets it.
fn adjustable_surface() -> Scenario {
    Scenario::new("adjustable-surface", || {
        window("Adjustable", || {
            let (level, heard) = (signal(0.5f64), signal(0u32));
            let slider = Surface::new()
                .width(120.0)
                .height(20.0)
                .background(Rgba::rgb(230, 230, 230))
                .a11y_role(AccessibilityRole::Slider)
                .a11y_label("Level")
                .test_id("level")
                .a11y_range(
                    move || {
                        AccessibilityRange::new(level.get(), 0.0, 1.0, 0.25)
                            .text(format!("{} percent", (level.get() * 100.0).round()))
                    },
                    move |value| {
                        level.set(value);
                        heard.update(|n| *n += 1);
                    },
                );
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(slider)
                .child(Text::dynamic(move || {
                    format!("level {} heard {}", level.get(), heard.get())
                }))
                .into()
        })
    })
    .expect_shown("level 0.5 heard 0")
    .a11y("adjustable")
    .adjust_accessibility(Locator::test_id("level"), 0.75)
    .expect_shown("level 0.75 heard 1")
    .a11y("adjusted")
    .adjust_accessibility(Locator::test_id("level"), 0.0)
    .expect_shown("level 0 heard 2")
}

/// `Shadow`, `CornerRadii` and `Opacity` on a surface, and a change made
/// in `with_animation` (a `Transaction` where the backend animates). The
/// opacity is read back from the native view (`Field::Opacity`), before
/// and after the animated change has settled.
fn visual_props() -> Scenario {
    Scenario::new("visual-props", || {
        window("Visual", || {
            let faded = signal(false);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .height(40.0)
                        .test_id("card")
                        .background(Rgba::rgb(240, 240, 250))
                        .shadow(Shadow::new(Rgba::new(0, 0, 0, 80), 0.0, 2.0, 6.0))
                        .corner_radii(CornerRadii::new(12.0, 12.0, 0.0, 0.0))
                        .opacity(move || if faded.get() { 0.25 } else { 1.0 }),
                )
                .child(Button::new("Fade").on_click(move || {
                    with_animation(Animation::linear(120), || faded.set(true));
                }))
                .child(Text::dynamic(move || format!("faded {}", faded.get())))
                .into()
        })
    })
    .expect_field(Locator::test_id("card"), Field::Opacity, Some("1.00"))
    .click("Fade")
    .expect_shown("faded true")
    .expect_field(Locator::test_id("card"), Field::Opacity, Some("0.25"))
}

/// `EnvironmentChanged`: the app reads the platform's settings.
///
/// It simulates and shows increased contrast, which is off on every
/// runner and by default, so the platform starts where the reference does.
/// Reduce motion would not: hosted runners turn animations off, so a
/// backend that reports the platform's setting at start (as it must)
/// begins with it on, and the run would depend on the machine.
fn environment() -> Scenario {
    let mut contrast = Environment::default();
    contrast.increase_contrast = true;
    Scenario::new("environment", || {
        window("Environment", || {
            let environment = use_environment();
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || {
                    format!("increase contrast {}", environment().increase_contrast)
                }))
                .into()
        })
    })
    .simulate_environment(contrast)
    .expect_shown("increase contrast true")
}

thread_local! {
    /// The `wake` scenario's counter of each app built on this thread (a
    /// native run builds the app twice, once for the shadow), by app.
    static WAKE_COUNTERS: RefCell<BTreeMap<u64, Signal<u32>>> = const {
        RefCell::new(BTreeMap::new())
    };
}

/// `Wake`: work posted from another thread through a `UiHandle` runs on the
/// UI thread when the backend's waker fires, which a backend arranges as
/// soon as the work is posted: by the end of the step that posted it.
fn wake() -> Scenario {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_APP: AtomicU64 = AtomicU64::new(0);
    Scenario::new("wake", || {
        let app = NEXT_APP.fetch_add(1, Ordering::Relaxed);
        window("Wake", move || {
            let ran = signal(0u32);
            WAKE_COUNTERS.with(|c| c.borrow_mut().insert(app, ran));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Post").on_click(move || {
                    let handle = aluminium_core::ui_handle().expect("inside an event handler");
                    // A signal is `!Send`: the worker posts a closure that
                    // finds this app's counter on the UI thread.
                    std::thread::spawn(move || {
                        handle.run_on_ui(move || {
                            WAKE_COUNTERS.with(|c| c.borrow()[&app].update(|n| *n += 1))
                        })
                    })
                    .join()
                    .expect("the worker thread")
                    .expect("the UI accepts work");
                }))
                .child(Text::dynamic(move || format!("ran {}", ran.get())))
                .into()
        })
    })
    .click("Post")
    .expect_shown("ran 1")
    // An explicit wake with nothing posted changes nothing.
    .wake()
    .expect_shown("ran 1")
}

/// `FileDialogFinished`: a multiple-selection panel returns every path.
fn file_panel_multiple() -> Scenario {
    let dir = std::env::temp_dir();
    let paths: Vec<PathBuf> = vec![dir.join("aluminium-a.txt"), dir.join("aluminium-b.txt")];
    Scenario::new("file-panel-multiple", || {
        window("Files", || {
            let chosen = signal(String::from("nothing"));
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Choose").on_click(move || {
                    choose_files(
                        FileDialogOptions::new("Add files").multiple(true),
                        move |paths| chosen.set(format!("{} paths", paths.len())),
                    );
                }))
                .child(Text::dynamic(move || format!("chose {}", chosen.get())))
                .into()
        })
    })
    .respond_to_next_file_panel(Some(paths))
    .click("Choose")
    .expect_shown("chose 2 paths")
    .respond_to_next_file_panel(None)
    .click("Choose")
    .expect_shown("chose 0 paths")
}

/// The gallery's accessibility tree equals the headless reference (the
/// acceptance test each backend's Phase B names).
fn gallery_accessibility() -> Scenario {
    Scenario::new("gallery-accessibility", || {
        Example::named("gallery-rs").app()
    })
    .a11y("gallery")
}

// ---- WS-1 Phase D (WS-7 Phase D) -------------------------------------------
//
// One scenario per feature, against the `BackendTestDriver` methods in
// `aluminium_core::inspect`. Where the core only sends a prop to a backend
// that declares the capability (icons, surface roles), the reference
// targets declare it ([`Scenario::with_capabilities`]); a native run's
// shadow declares the backend's own capabilities instead, so both sides
// take the same path (the composed fallback, until the backend claims the
// feature).

/// `LineHeight`: a label at 1.5 lines is taller than a plain one.
fn line_height() -> Scenario {
    Scenario::new("line-height", || {
        window("Line height", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::new("plain").test_id("plain"))
                .child(Text::new("tall").line_height(1.5).test_id("tall"))
                .into()
        })
    })
    .snapshot("line heights")
}

/// `Icon`: a semantic icon, shown natively by a backend with
/// `Capabilities::icons` and drawn from the bundled path otherwise.
fn icons() -> Scenario {
    Scenario::new("icons", || {
        window("Icons", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(icon(Icon::Star).size(24.0).a11y_label("Favourite"))
                .child(Text::new("starred"))
                .into()
        })
    })
    .with_capabilities(|c| c.icons = true)
    .snapshot("icon")
}

/// `SurfaceRole`: a Group surface, given its role natively by a backend
/// with `Capabilities::surface_roles` and the theme's look otherwise.
fn surface_roles() -> Scenario {
    Scenario::new("surface-roles", || {
        window("Surface roles", || {
            Column::new()
                .padding(16.0)
                .child(
                    Surface::new()
                        .role(SurfaceRole::Group)
                        .test_id("group")
                        .child(Text::new("inside")),
                )
                .into()
        })
    })
    .with_capabilities(|c| c.surface_roles = true)
    .snapshot("group")
}

/// `SplitPanes`, `SplitAutosave` and `SplitChanged`: dragging the divider
/// resizes the sidebar within its limits, and the app hears about it.
fn split_view() -> Scenario {
    Scenario::new("split-view", || {
        App::new().window(
            Window::new("Split", || {
                let width = signal(String::from("none"));
                SplitView::new()
                    .pane(
                        Pane::new(Text::new("sidebar").test_id("sidebar"))
                            .size(200.0)
                            .limits(150.0, 400.0),
                    )
                    .pane(
                        Pane::new(Text::dynamic(move || format!("sidebar {}", width.get())))
                            .limits(200.0, f32::INFINITY),
                    )
                    .autosave("conformance")
                    .on_change(move |change| {
                        width.set(format!("{:?}", change.sizes.first().copied()))
                    })
                    .test_id("split")
                    .into()
            })
            .size(800.0, 400.0),
        )
    })
    .drag_split_divider(Locator::test_id("split"), 0, 260.0)
    .expect_shown("sidebar Some(260.0)")
}

/// A split view's divider by the keys and by assistive technology: Tab reaches it
/// between the panes, the arrows, Home and End move it, and Return collapses the
/// pane and shows it again, with the focus where it was.
fn split_view_keys() -> Scenario {
    let divider = || Locator::test_id("split-divider-0");
    Scenario::new("split-view-keys", || {
        App::new().window(
            Window::new("Split keys", || {
                let told = signal(String::from("nothing"));
                let content = Column::new()
                    .child(Button::new("In the content"))
                    .child(Text::dynamic(move || told.get()).test_id("told"));
                SplitView::new()
                    .pane(
                        Pane::new(Button::new("In the sidebar"))
                            .label("Sidebar")
                            .size(200.0)
                            .limits(150.0, 400.0)
                            .collapsible(),
                    )
                    .pane(Pane::new(content).limits(200.0, f32::INFINITY))
                    .on_change(move |change| {
                        told.set(match change.collapsed[0] {
                            true => "collapsed".to_string(),
                            false => format!("{} wide", change.sizes[0]),
                        })
                    })
                    .test_id("split")
                    .into()
            })
            .size(800.0, 400.0),
        )
    })
    .with_capabilities(|c| c.split_views = false)
    .focus("In the sidebar")
    .key(Key::Tab)
    .expect_focused(divider(), true)
    .key(Key::ArrowRight)
    .expect_text(Locator::test_id("told"), "210 wide")
    .key_with(Key::ArrowLeft, Modifiers::SHIFT)
    .expect_text(Locator::test_id("told"), "209 wide")
    .a11y("at 209 points")
    .key(Key::End)
    .expect_text(Locator::test_id("told"), "400 wide")
    .key(Key::Home)
    .expect_text(Locator::test_id("told"), "150 wide")
    .key(Key::Enter)
    .expect_text(Locator::test_id("told"), "collapsed")
    .expect_focused(divider(), true)
    .a11y("collapsed")
    .key(Key::Enter)
    .expect_text(Locator::test_id("told"), "150 wide")
    .expect_focused(divider(), true)
    .adjust_accessibility(divider(), 222.0)
    .expect_text(Locator::test_id("told"), "222 wide")
    .key(Key::Tab)
    .expect_focused("In the content", true)
}

/// `SplitDividers::Fixed` on a `NavigationSplit`: the sidebar still goes in a narrow
/// window, Show Sidebar shows it over the content, and it is back in a wide one.
fn split_view_fixed() -> Scenario {
    use aluminium_core::components::shell::NavigationSplit;
    Scenario::new("split-view-fixed", || {
        App::new().window(
            Window::new("Fixed", || {
                NavigationSplit::new(|| Text::new("the sidebar"), || Text::new("the content"))
                    .dividers(aluminium_core::SplitDividers::Fixed)
                    .into()
            })
            .size(800.0, 400.0),
        )
    })
    .expect_shown("the sidebar")
    .resize(900.0, 400.0)
    .expect_shown("the sidebar")
    .resize(500.0, 400.0)
    .expect_hidden_text("the sidebar")
    .click(Locator::Label("Show Sidebar".into()))
    .expect_shown("the sidebar")
    .resize(900.0, 400.0)
    .expect_shown("the sidebar")
}

/// What touches a split view's divider loses no more than three points to it, and on Windows two.
fn split_view_beside() -> Scenario {
    let primary = PointerPress::new(PointerButton::Primary);
    Scenario::new("split-view-beside", || {
        App::new().window(
            Window::new("Beside", || {
                let presses = signal(0);
                let row = Surface::new()
                    .height(40.0)
                    .background(Rgba::rgb(220, 220, 220))
                    .on_pointer_events(PointerMask::PRESS, move |e| {
                        if e.phase == PointerPhase::Down {
                            presses.update(|n| *n += 1);
                        }
                    });
                let sidebar = Column::new()
                    .child(row)
                    .child(Text::dynamic(move || format!("presses {}", presses.get())));
                SplitView::new()
                    .pane(Pane::new(sidebar).size(200.0).limits(150.0, 400.0))
                    .pane(Pane::new(Text::new("content")).limits(200.0, f32::INFINITY))
                    .test_id("split")
                    .into()
            })
            .size(600.0, 300.0),
        )
    })
    .pointer_down(196.0, 20.0, primary)
    .pointer_up(196.0, 20.0, primary)
    .expect_shown("presses 1")
}

/// `Url`, `NavigationRequested`, `DecideNavigation`, `WebViewNavigated`,
/// `WebViewTitleChanged`, `WebViewMessage` and `PostWebMessage`.
/// A page every web engine loads without the network.
const PAGE: &str = "about:blank?page";
const SECOND_PAGE: &str = "about:blank?second";

fn web_view() -> Scenario {
    let first = "web message ping";
    Scenario::new("web-view", || {
        window("Web", || {
            // Everything the page reported, in order: a label with only the
            // last would hide a wrong order or a repeat.
            let log = signal(Vec::<String>::new());
            let note = move |what: String| log.update(|log| log.push(what));
            let own_page = signal(false);
            let handle = WebViewHandle::new();
            let h = handle.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || {
                    format!("web {}", log.get().join(", "))
                }))
                .child(Button::new("Post").on_click(move || {
                    h.post_message("hello page");
                }))
                .child(
                    WebView::new("about:blank")
                        .on_navigation(|request| !request.url.starts_with("https:"))
                        .on_navigated(move |url| {
                            // The headless reference shows the app's own
                            // page without a report: leave out that one,
                            // once, and only where it comes first.
                            let first = log.get().is_empty() && !own_page.get();
                            if first && url == "about:blank" {
                                own_page.set(true);
                            } else {
                                note(format!("navigated {url}"));
                            }
                        })
                        .on_title_changed(move |t| note(format!("title {t}")))
                        .on_message(move |m| note(format!("message {m}")))
                        .handle(&handle)
                        .height(200.0),
                )
                .into()
        })
    })
    // about:blank has document scope. Exercise both message directions
    // on the app's own document before navigating to another one.
    .web_post_from_page(Locator::nth(WidgetKind::WebView, 0), "ping")
    .expect_shown(first)
    .expect_web_messages(Locator::nth(WidgetKind::WebView, 0), &[])
    .click("Post")
    // The page received the app's message.
    .expect_web_messages(Locator::nth(WidgetKind::WebView, 0), &["hello page"])
    .web_navigate(Locator::nth(WidgetKind::WebView, 0), PAGE)
    .expect_shown(&format!("{first}, navigated {PAGE}"))
    // Denied by the app's policy: nothing loads.
    .web_navigate(
        Locator::nth(WidgetKind::WebView, 0),
        "https://example.invalid/",
    )
    .expect_shown(&format!("{first}, navigated {PAGE}"))
    .web_set_page_title(Locator::nth(WidgetKind::WebView, 0), "Page")
    .expect_shown(&format!("{first}, navigated {PAGE}, title Page"))
}

/// Turning a page navigation into a download leaves the page in place.
/// Refuse the file so every runner can exercise the end without disk access.
fn web_download() -> Scenario {
    Scenario::new("web-download", || {
        window("Files", || {
            let result = signal("waiting");
            Column::new()
                .child(Text::dynamic(move || result.get().to_string()).test_id("result"))
                .child(
                    WebView::new("about:blank")
                        .on_navigation(|_| NavigationAnswer::Download)
                        .on_download(move |request| {
                            request.refuse().on_change(move |state| {
                                if state == WebDownloadState::Cancelled {
                                    result.set("cancelled");
                                }
                            });
                        })
                        .on_message(move |_| result.set("page still here"))
                        .height(200.0),
                )
                .into()
        })
    })
    // WebView2 can block a top-level data: URL before asking the
    // navigation policy. Use a local page that reaches every backend.
    .web_navigate(Locator::nth(WidgetKind::WebView, 0), "about:blank?report")
    .expect_text(Locator::test_id("result"), "cancelled")
    .expect_shown("cancelled")
    .web_post_from_page(Locator::nth(WidgetKind::WebView, 0), "ping")
    .expect_shown("page still here")
}

/// A download above the app's limit never starts, and the app hears of it.
fn web_download_limit() -> Scenario {
    Scenario::new("web-download-limit", || {
        window("Files", || {
            let result = signal(String::from("waiting"));
            Column::new()
                .child(Text::dynamic(move || result.get()).test_id("result"))
                .child(
                    WebView::new("about:blank")
                        .on_navigation(|_| NavigationAnswer::Download)
                        .download_limits(DownloadLimits {
                            live: 0,
                            ..Default::default()
                        })
                        .on_download(move |_| result.set("asked".into()))
                        .on_downloads_missed(move |missed| {
                            result.set(format!("{:?} {}", missed.reason, missed.count))
                        })
                        .height(200.0),
                )
                .into()
        })
    })
    .web_navigate(Locator::nth(WidgetKind::WebView, 0), "about:blank?report")
    .expect_text(Locator::test_id("result"), "Limit 1")
    .expect_shown("Limit 1")
}

/// `MaxRestarts`, `WebViewLoadFailed` and `ReloadWebView`: a page whose
/// host does not exist is reported, the page before it stays usable, a
/// reload after the failure tries that address again, and a reload of a
/// page that loaded is no failure.
fn web_view_failure() -> Scenario {
    let web = || Locator::nth(WidgetKind::WebView, 0);
    Scenario::new("web-view-failure", || {
        window("Web", || {
            let (last, failures) = (signal(String::from("none")), signal(0));
            let handle = WebViewHandle::new();
            let h = handle.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || {
                    format!("failed {} at {}", failures.get(), last.get())
                }))
                .child(Button::new("Reload").on_click(move || {
                    h.reload();
                }))
                .child(
                    WebView::new("about:blank")
                        .on_navigated(move |url| last.set(url))
                        .on_load_failed(move |_| failures.update(|n| *n += 1))
                        .max_restarts(1)
                        .keys(WebKeys::PageFirst)
                        .handle(&handle)
                        .height(200.0),
                )
                .into()
        })
    })
    .web_navigate(web(), PAGE)
    .expect_shown(&format!("failed 0 at {PAGE}"))
    .web_navigate(web(), "https://aluminium.invalid/")
    .expect_web_failures(web(), 1)
    .expect_shown(&format!("failed 1 at {PAGE}"))
    // A reload loads the failed address again, which fails again: a real
    // engine reports it later, so the click's step waits for it before
    // its tree is compared with the reference's.
    .click_awaiting_web_failures("Reload", web(), 2)
    .expect_web_failures(web(), 2)
    .expect_shown(&format!("failed 2 at {PAGE}"))
    .web_navigate(web(), SECOND_PAGE)
    .expect_shown(&format!("failed 2 at {SECOND_PAGE}"))
    // A page that loaded reloads with no failure (the count stays).
    .click_awaiting_web_failures("Reload", web(), 2)
    .expect_web_failures(web(), 2)
    .expect_shown(&format!("failed 2 at {SECOND_PAGE}"))
}

/// `Url` and `PostWebMessage` in one batch: a message is for the `Url` in
/// force when the app posted it. The page set next does not get what waited
/// for the first, and going back to an address does not bring it back.
fn web_view_new_url() -> Scenario {
    let web = || Locator::nth(WidgetKind::WebView, 0);
    Scenario::new("web-view-new-url", || {
        window("Web", || {
            let (url, last) = (signal(String::from("about:blank")), signal(String::new()));
            let handle = WebViewHandle::new();
            let shown = handle.clone();
            let visit = move |pages: &'static [&'static str]| {
                let handle = handle.clone();
                move || {
                    for page in pages {
                        url.set((*page).into());
                        handle.post_message(format!("for {page}"));
                    }
                }
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("page {}", last.get())))
                .child(Button::new("Next").on_click(visit(&[PAGE, SECOND_PAGE])))
                .child(Button::new("Back").on_click(visit(&[PAGE, SECOND_PAGE, PAGE])))
                .child(
                    WebView::new(move || url.get())
                        .on_message(move |m| last.set(m))
                        .handle(&shown)
                        .height(200.0),
                )
                .into()
        })
    })
    // What was posted for a page says that it has come: posted from sooner,
    // the script can run in the page it is about to replace.
    .click("Next")
    .expect_web_messages(web(), &["for about:blank?second"])
    .web_post_from_page(web(), "one")
    .expect_shown("page one")
    .click("Back")
    .expect_web_messages(web(), &["for about:blank?second", "for about:blank?page"])
    .web_post_from_page(web(), "two")
    .expect_shown("page two")
}

/// `Step` on a slider: a value between two steps goes to the nearer, and
/// the slider's own increment is one step, up to the end of the range.
fn slider_steps() -> Scenario {
    let slider = || Locator::nth(WidgetKind::Slider, 0);
    let level = || Locator::test_id("level");
    Scenario::new("slider-steps", || {
        window("Steps", || {
            let level = signal(0.0);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Text::dynamic(move || format!("level {}", level.get())).test_id("level"))
                .child(Slider::new(0.0, 100.0).step(30.0).bind(level))
                .into()
        })
    })
    .set_value(slider(), 40.0)
    .expect_text(level(), "level 30")
    .spin(slider(), true)
    .expect_text(level(), "level 60")
    .set_value(slider(), 88.0)
    .expect_text(level(), "level 90")
    .spin(slider(), true)
    .expect_text(level(), "level 100")
    .spin(slider(), false)
    .expect_text(level(), "level 90")
}

/// `SetStandardMenuBar`: without the platform's standard menu bar, the
/// app's own works as it does with it.
fn no_standard_menu_bar() -> Scenario {
    Scenario::new("no-standard-menu-bar", || {
        let saved = signal(0);
        App::new()
            .standard_menu_bar(StandardMenuBar::None)
            .window(
                Window::new("Menus", move || {
                    Column::new()
                        .padding(16.0)
                        .child(Text::dynamic(move || format!("saved {}", saved.get())))
                        .into()
                })
                .size(420.0, 640.0),
            )
            .menu_bar(move || {
                MenuBar::new().menu(
                    Menu::new("File")
                        .item(MenuItem::new("Save", move || saved.update(|n| *n += 1))),
                )
            })
    })
    .choose_menu_item(&["File", "Save"])
    .expect_shown("saved 1")
}

/// `MaxLines`, `FollowTail` and `AppendText`: appended lines, capped.
fn log_view() -> Scenario {
    Scenario::new("log-view", || {
        window("Log", || {
            let log = LogHandle::new();
            let next = std::cell::Cell::new(0u32);
            let l = log.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Append").on_click(move || {
                    let n = next.get();
                    next.set(n + 1);
                    l.append(format!("line {n}\n"));
                }))
                .child(
                    LogView::new(&log)
                        .max_lines(2)
                        .follow_tail(false)
                        .height(120.0),
                )
                .into()
        })
    })
    .click("Append")
    .click("Append")
    .click("Append")
    // By text: a backend without `log_view` shows the composed fallback.
    .expect_shown("line 1\nline 2\n")
}

/// `WindowInsetsChanged`: a full-size-content window reports the title
/// bar it draws its content under, and padded content clears it. The
/// title bar is the platform's (AppKit's is 32pt on macOS 27), so the
/// label says only that it is at least the reference's 28pt; natively the
/// shadow takes the platform's insets (`TestDriverExt::window_insets`), so
/// frames still compare exactly.
fn window_insets() -> Scenario {
    Scenario::new("window-insets", || {
        App::new().window(
            Window::new("Insets", || {
                SafeArea::new(
                    Text::dynamic(|| {
                        format!(
                            "clears the title bar {}",
                            use_window_insets().top >= TITLE_BAR
                        )
                    })
                    .test_id("label"),
                )
                .into()
            })
            .style(WindowStyle::FullSizeContent)
            .size(420.0, 300.0),
        )
    })
    // The app sees the reported inset as a title bar of at least 28pt…
    .expect_text(Locator::test_id("label"), "clears the title bar true")
    // …the window reports it, and the safe area puts the label below it.
    .expect_clears_title_bar(Locator::test_id("label"), TITLE_BAR)
    .snapshot("insets")
}

/// The shortest title bar a full-size-content window may report: a
/// minimum, not the platforms' values (AppKit reports 32pt, GTK 46pt
/// with libadwaita and 45pt without). The label must clear whatever the
/// platform reports, which the shadow lays out with too.
const TITLE_BAR: f32 = 28.0;

/// `SetToolbar`, `SetToolbarItemState`, `ToolbarAction` and
/// `ToolbarSearchChanged`.
fn toolbar() -> Scenario {
    Scenario::new("toolbar", || {
        let last = signal(String::from("none"));
        let can_delete = signal(false);
        App::new().window(
            Window::new("Toolbar", move || {
                Column::new()
                    .padding(16.0)
                    .child(Text::dynamic(move || format!("toolbar {}", last.get())))
                    .into()
            })
            .style(WindowStyle::Unified)
            .size(520.0, 300.0)
            .toolbar(move || {
                Toolbar::new()
                    .item(
                        ToolbarItem::button("Add")
                            .icon(Icon::Add)
                            .on_action(move || {
                                last.set("add".into());
                                can_delete.set(true);
                            }),
                    )
                    .item(
                        ToolbarItem::button("Delete")
                            .icon(Icon::Delete)
                            .enabled(can_delete)
                            .on_action(move || last.set("delete".into())),
                    )
                    .item(ToolbarItem::flexible_space())
                    .item(
                        ToolbarItem::search("Search")
                            .on_change(move |t| last.set(format!("search {t}"))),
                    )
            }),
        )
    })
    // Disabled: greyed out, the click does nothing.
    .click_toolbar_item("Delete")
    .expect_shown("toolbar none")
    .click_toolbar_item("Add")
    .expect_shown("toolbar add")
    .click_toolbar_item("Delete")
    .expect_shown("toolbar delete")
    .type_in_toolbar_search("Search", "abc")
    .expect_shown("toolbar search abc")
}

/// `SetStatusItem`, `StatusItemClicked`, `StatusMenuShown` (an item with a
/// menu opens it instead of reporting a click) and `SetActivationPolicy`.
fn status_item() -> Scenario {
    Scenario::new("status-item", || {
        let clicks = signal(String::from("none"));
        App::new()
            .window(Window::new("Status", move || {
                Column::new()
                    .padding(16.0)
                    .child(Text::dynamic(move || format!("status {}", clicks.get())))
                    .into()
            }))
            .activation_policy(ActivationPolicy::Accessory)
            .status_item(move || {
                StatusItem::new("Conformance")
                    .icon(Icon::Bolt)
                    .tooltip("Conformance status item")
                    .on_click(move |button| clicks.set(format!("{button:?}")))
            })
            .status_item(move || {
                StatusItem::new("Conformance menu")
                    .icon(Icon::Bolt)
                    .on_click(move |_| clicks.set(String::from("a click on a menu")))
                    .menu(Menu::new("").item(MenuItem::new("Ping", || {})))
            })
    })
    .click_status_item("Conformance", PointerButton::Primary)
    .expect_shown("status Primary")
    .click_status_item("Conformance menu", PointerButton::Primary)
    .expect_shown("status Primary")
}

/// `Reopen`: the app hears it, with whether a window is visible.
fn reopen() -> Scenario {
    Scenario::new("reopen", || {
        let seen = signal(String::from("none"));
        App::new()
            .window(Window::new("Reopen", move || {
                Column::new()
                    .padding(16.0)
                    .child(Text::dynamic(move || format!("reopen {}", seen.get())))
                    .into()
            }))
            .on_reopen(move |visible| seen.set(format!("{visible}")))
    })
    .simulate_reopen()
    .expect_shown("reopen true")
}

/// `QuitRequested`: the platform asks, the window refuses (it has unsaved
/// work), and the app keeps running.
fn quit_request() -> Scenario {
    Scenario::new("quit-request", || {
        window("Quit", || {
            let asked = signal(0u32);
            on_close_requested(move || {
                asked.update(|n| *n += 1);
                CloseDecision::Cancel
            });
            Column::new()
                .padding(16.0)
                .child(Text::dynamic(move || format!("asked {}", asked.get())))
                .into()
        })
    })
    .simulate_quit_request()
    .expect_shown("asked 1")
}

/// `SetClipboardText`, read back from the system clipboard.
fn clipboard() -> Scenario {
    Scenario::new("clipboard", || {
        window("Clipboard", || {
            Column::new()
                .padding(16.0)
                .child(Button::new("Copy").on_click(|| {
                    set_clipboard_text("aluminium conformance");
                }))
                .into()
        })
    })
    .click("Copy")
    .expect_clipboard(Some("aluminium conformance"))
}

/// `OpenUrl`, intercepted: a conformance run must never launch a browser,
/// so the driver records the URL instead (its `intercept_open_url` hook
/// comes first, and a driver without it fails there, before the click).
fn open_url_intercepted() -> Scenario {
    Scenario::new("open-url", || {
        window("Open URL", || {
            Column::new()
                .padding(16.0)
                .child(Button::new("Open").on_click(|| {
                    open_url("https://example.invalid/aluminium");
                }))
                .into()
        })
    })
    .intercept_open_url()
    .click("Open")
    .expect_opened_urls(&["https://example.invalid/aluminium"])
}

/// `ScrollToVisible`: a focus handle asks for its widget far down a
/// scroll view.
fn scroll_to_visible() -> Scenario {
    Scenario::new("scroll-to-visible", || {
        window("Scroll", || {
            let handle = FocusHandle::new();
            let h = handle.clone();
            Scroll::new(
                Column::new()
                    .padding(16.0)
                    .child(Button::new("Jump").on_click(move || h.scroll_to_visible()))
                    .child(Spacer::fixed(2000.0))
                    .child(Button::new("far").focus_handle(&handle)),
            )
            .into()
        })
    })
    .expect_scrolled_into_view("far", false)
    .click("Jump")
    // The far button is revealed, not just asked about.
    .expect_scrolled_into_view("far", true)
}

/// `ScrollBars` (wire 15, phase 5d-1): a scroll view with the classic bar
/// still scrolls a far widget into view, and a text area with overlay bars
/// takes text. Each shows the presentation it was given
/// ([`Field::ScrollBars`]), and the scroll view's follows a signal. A
/// backend is not asked about a presentation that it does not honour.
fn scroll_bars() -> Scenario {
    Scenario::new("scroll-bars", || {
        let bars = signal(ScrollBars::Classic);
        window("Scroll bars", move || {
            let handle = FocusHandle::new();
            let h = handle.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Overlay bars").on_click(move || bars.set(ScrollBars::Overlay)))
                .child(
                    TextArea::new()
                        .a11y_label("Notes")
                        .height(80.0)
                        .scroll_bars(ScrollBars::Overlay),
                )
                .child(
                    Scroll::new(
                        Column::new()
                            .padding(16.0)
                            .child(Button::new("Jump").on_click(move || h.scroll_to_visible()))
                            .child(Spacer::fixed(2000.0))
                            .child(Button::new("far").focus_handle(&handle)),
                    )
                    .scroll_bars(bars),
                )
                .into()
        })
    })
    .expect_field(
        Locator::nth(WidgetKind::Scroll, 0),
        Field::ScrollBars,
        Some("Classic"),
    )
    .expect_field(
        Locator::Label("Notes".into()),
        Field::ScrollBars,
        Some("Overlay"),
    )
    .expect_scrolled_into_view("far", false)
    .click("Jump")
    .expect_scrolled_into_view("far", true)
    .click("Overlay bars")
    .expect_field(
        Locator::nth(WidgetKind::Scroll, 0),
        Field::ScrollBars,
        Some("Overlay"),
    )
}

/// Tab in a multi-line text field (wire 25, W7-0): it leaves, and Shift-Tab
/// too, as in every other field. With `TextTabKey::InsertsTab` Tab types a
/// tab, and Shift-Tab stays and changes nothing. (Ctrl-Tab, which then
/// leaves, is the physical Control key, which a scenario cannot press: see
/// `cells-focus-escape`. The core's `text_tab_key.rs` and each backend's own
/// tests press it.)
fn text_area_tab() -> Scenario {
    use aluminium_core::protocol::TextTabKey;
    let area = |name: &str| Locator::Label(name.into());
    Scenario::new("text-area-tab", || {
        let notes = signal("kept".to_string());
        let code = signal(String::new());
        window("Tab", move || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(TextInput::new().a11y_label("Before").placeholder("before"))
                .child(TextArea::new().a11y_label("Notes").height(60.0).bind(notes))
                .child(
                    TextArea::new()
                        .a11y_label("Code")
                        .height(60.0)
                        .bind(code)
                        .tab_key(TextTabKey::InsertsTab),
                )
                .child(
                    Text::dynamic(move || format!("{:?} {:?}", notes.get(), code.get()))
                        .test_id("texts"),
                )
                .into()
        })
    })
    .focus(Locator::placeholder("before"))
    .key(Key::Tab)
    .expect_focused(area("Notes"), true)
    .key(Key::Tab)
    .expect_focused(area("Notes"), false)
    .expect_focused(area("Code"), true)
    .key(Key::Tab)
    .expect_focused(area("Code"), true)
    .expect(
        Locator::test_id("texts"),
        Expect::Text("\"kept\" \"\\t\"".into()),
    )
    .key_with(Key::Tab, Modifiers::SHIFT)
    .expect_focused(area("Code"), true)
    .expect(
        Locator::test_id("texts"),
        Expect::Text("\"kept\" \"\\t\"".into()),
    )
    .focus(area("Notes"))
    .key_with(Key::Tab, Modifiers::SHIFT)
    .expect_focused(Locator::placeholder("before"), true)
}

/// A popover anchored to a button far down a scrolled view opens at the
/// button on screen: the core reads the native scroll offset
/// (`NativeGeometry`), so the panel's frames match the reference's, which
/// scrolled the same way.
fn popover_in_scroll() -> Scenario {
    Scenario::new("popover-in-scroll", || {
        window("Scroll", || {
            let handle = FocusHandle::new();
            let (h, anchor) = (handle.clone(), handle.clone());
            Scroll::new(
                Column::new()
                    .padding(16.0)
                    .child(Button::new("Jump").on_click(move || h.scroll_to_visible()))
                    .child(Spacer::fixed(2000.0))
                    .child(Button::new("far").focus_handle(&handle).on_click(move || {
                        aluminium_core::Popover::new(|| {
                            Text::new("Details").test_id("details").into()
                        })
                        .anchor(&anchor)
                        .show();
                    })),
            )
            .into()
        })
    })
    .click("Jump")
    .expect_scrolled_into_view("far", true)
    .click("far")
    .expect_shown("Details")
}

/// A popover gives focus back to its anchor when it closes (phase 5b-7):
/// a field with a popover of its own, dismissed with Escape from a field
/// inside it. That Escape is not the Cancel button's of the window behind; the
/// next one is.
fn popover_focus_return() -> Scenario {
    Scenario::new("popover-focus-return", || {
        let cancels = signal(0);
        window("Popover focus", move || {
            let handle = FocusHandle::new();
            let anchor = handle.clone();
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(TextInput::new().placeholder("Query").focus_handle(&handle))
                .child(Button::new("Suggest").on_click(move || {
                    aluminium_core::Popover::new(|| {
                        TextInput::new().placeholder("Filter").autofocus().into()
                    })
                    .anchor(&anchor)
                    .show();
                }))
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(move || cancels.update(|n| *n += 1)),
                )
                .child(
                    Text::dynamic(move || format!("cancelled {}", cancels.get())).test_id("said"),
                )
                .into()
        })
    })
    .click("Suggest")
    .expect_focused(Locator::placeholder("Filter"), true)
    .key(Key::Escape)
    .expect_absent(Locator::placeholder("Filter"))
    .expect_focused(Locator::placeholder("Query"), true)
    .expect_text(Locator::test_id("said"), "cancelled 0")
    .key(Key::Escape)
    .expect_text(Locator::test_id("said"), "cancelled 1")
}

/// `AccessibilitySelected` and `AccessibilityRequired`, in the platform
/// accessibility tree.
fn accessibility_states() -> Scenario {
    Scenario::new("accessibility-states", || {
        window("Accessibility states", || {
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(Button::new("Row").a11y_selected(true))
                .child(TextInput::new().a11y_label("Name").a11y_required(true))
                .into()
        })
    })
    .a11y("selected and required")
}

/// A drawn tab bar in the platform accessibility tree: a named radio group
/// whose options are radio buttons, the current one selected, before and
/// after another is chosen.
fn tab_bar() -> Scenario {
    use aluminium_core::components::shell::{Tab, Tabs, TabsStyle};
    Scenario::new("tab-bar", || {
        window("Tab bar", || {
            Tabs::new(signal(0u8))
                .style(TabsStyle::Bar)
                .label("Sections")
                .tab(Tab::new(0, "One", || Text::new("first page")))
                .tab(Tab::new(1, "Two", || Text::new("second page")))
                .into()
        })
    })
    .a11y("the first tab selected")
    .click(Locator::Label("Two".into()))
    .expect_shown("second page")
    .a11y("the second tab selected")
}

/// `Backdrop`: a section background (a grid cell behind the cells over
/// it) stays below the card laid over it, which takes the pointer press
/// (the card reports presses; the backdrop does not).
fn backdrop() -> Scenario {
    Scenario::new("backdrop", || {
        window("Backdrop", || {
            let clicks = signal(0u32);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    aluminium_core::components::layout::Grid::new().row([
                        aluminium_core::components::layout::GridItem::new(
                            Surface::new()
                                .width(200.0)
                                .height(80.0)
                                .background(Rgba::rgb(220, 220, 220))
                                .test_id("section"),
                        )
                        .behind(),
                        aluminium_core::components::layout::GridItem::new(
                            Surface::new()
                                .width(120.0)
                                .height(40.0)
                                .a11y_label("Card")
                                .test_id("card")
                                .on_pointer_events(PointerMask::PRESS, move |e| {
                                    if e.phase == PointerPhase::Down {
                                        clicks.update(|n| *n += 1);
                                    }
                                }),
                        ),
                    ]),
                )
                .child(Text::dynamic(move || {
                    format!("card presses {}", clicks.get())
                }))
                .into()
        })
    })
    .snapshot("backdrop below the card")
    // The card's centre, over the section, read from the card's frame
    // (where the row puts the card is the layout's business, not this
    // scenario's: #45 moves it to the top of its cell).
    .pointer_click(Locator::test_id("card"))
    .expect_shown("card presses 1")
}

/// A pointer aimed at a button its scroll view scrolled into view lands
/// in view: where the platform shows it, the scroll offset counted, not
/// where it would be unscrolled (below the window). The reference keeps no
/// scroll offset and its presses cannot reach scrolled content, so this
/// checks the aim, not a press.
fn pointer_scrolled() -> Scenario {
    Scenario::new("pointer-scrolled", || {
        window("Scrolled pointer", || {
            let handle = FocusHandle::new();
            let h = handle.clone();
            Scroll::new(
                Column::new()
                    .padding(16.0)
                    .child(Button::new("Jump").on_click(move || h.scroll_to_visible()))
                    .child(Spacer::fixed(2000.0))
                    .child(Button::new("far").focus_handle(&handle)),
            )
            .into()
        })
    })
    .expect_pointer_in_view("Jump")
    .click("Jump")
    .expect_pointer_in_view("far")
}

/// A pad in a split view's second pane pressed with the pointer: the
/// press lands in that pane (past the first pane and the divider), not at
/// the same offset in the first.
fn pointer_split_pane() -> Scenario {
    Scenario::new("pointer-split-pane", || {
        App::new().window(
            Window::new("Split pointer", || {
                let presses = signal(0u32);
                SplitView::new()
                    .pane(
                        Pane::new(Text::new("left pane"))
                            .size(200.0)
                            .limits(150.0, 400.0),
                    )
                    .pane(
                        Pane::new(
                            Column::new()
                                .child(
                                    Surface::new()
                                        .width(120.0)
                                        .height(40.0)
                                        .background(Rgba::rgb(220, 220, 220))
                                        .a11y_label("Right pad")
                                        .test_id("right")
                                        .on_pointer_events(PointerMask::PRESS, move |e| {
                                            if e.phase == PointerPhase::Down {
                                                presses.update(|n| *n += 1);
                                            }
                                        }),
                                )
                                .child(Text::dynamic(move || {
                                    format!("right presses {}", presses.get())
                                })),
                        )
                        .limits(200.0, f32::INFINITY),
                    )
                    .into()
            })
            .size(600.0, 300.0),
        )
    })
    .pointer_click(Locator::test_id("right"))
    .expect_shown("right presses 1")
}

/// `SetMenuItemState`: a menu bar item follows its enabled signal.
fn menu_item_state() -> Scenario {
    Scenario::new("menu-item-state", || {
        let enabled = signal(false);
        let synced = signal(0u32);
        App::new()
            .window(Window::new("Menu state", move || {
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(Button::new("Enable").on_click(move || enabled.set(true)))
                    .child(Text::dynamic(move || format!("synced {}", synced.get())))
                    .into()
            }))
            .menu_bar(move || {
                MenuBar::new().menu(Menu::new("File").item(
                    MenuItem::new("Sync", move || synced.update(|n| *n += 1)).enabled(enabled),
                ))
            })
    })
    .click("Enable")
    .choose_menu_item(&["File", "Sync"])
    .expect_shown("synced 1")
}

/// `CloseContextMenu`: building the menu rebuilds the view that owns it,
/// which takes the open menu down.
fn context_menu_closed_by_rebuild() -> Scenario {
    Scenario::new("context-menu-closed", || {
        window("Context closed", || {
            let generation = signal(0u32);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(aluminium_core::view::Dyn::new(move || {
                    let n = generation.get();
                    Surface::new()
                        .height(40.0)
                        .test_id("card")
                        .a11y_label(format!("Card {n}"))
                        .context_menu(move || {
                            generation.update(|g| *g += 1);
                            Menu::new("").item(MenuItem::new("Rename", || {}))
                        })
                        .into()
                }))
                .child(Text::dynamic(move || {
                    format!("generation {}", generation.get())
                }))
                .into()
        })
    })
    .respond_to_next_context_menu(None)
    .secondary_click(Locator::test_id("card"), 10.0, 12.0)
    .expect_shown("generation 1")
}

/// Themed controls (a `Surface` carrying a control's role) in the platform
/// accessibility tree, by the themed Surface dump rules: the control's
/// role with the control's state (`checked`, `value=`, `selected=`), no
/// `focusable` (it is focusable as that control is), and the inert unnamed
/// group surfaces the controls are drawn with left out.
fn themed_accessibility() -> Scenario {
    Scenario::new("themed-accessibility", || {
        window("Themed", || {
            let on = signal(true);
            let volume = signal(0.25);
            ThemeScope::control_style(
                ControlStyle::Themed,
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(Button::new("Save"))
                    .child(Checkbox::new("Remember me").bind(on))
                    .child(Slider::new(0.0, 1.0).bind(volume).a11y_label("Volume")),
            )
            .into()
        })
    })
    .a11y("themed controls")
}

/// `Borderless` and `FieldChrome` (WS-2 Phase C2): a note's borderless
/// title and body, and a themed field (its chrome is marked), all still
/// editors that take typing and report it.
fn borderless_text() -> Scenario {
    Scenario::new("borderless-text", || {
        window("Note", || {
            let title = signal(String::new());
            let name = signal(String::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    TextInput::new()
                        .borderless()
                        .font_size(22.0)
                        .placeholder("Title")
                        .bind(title)
                        .control_style(ControlStyle::Native),
                )
                .child(TextArea::new().borderless().height(120.0))
                .child(ThemeScope::control_style(
                    ControlStyle::Themed,
                    TextInput::new().placeholder("Name").bind(name),
                ))
                .child(Text::dynamic(move || {
                    format!("title {} name {}", title.get(), name.get())
                }))
                .into()
        })
    })
    .snapshot("plain editors and a themed field")
    .type_text(Locator::placeholder("Title"), "Groceries")
    .type_text(Locator::placeholder("Name"), "Ada")
    .expect_text(
        Locator::nth(WidgetKind::Label, 0),
        "title Groceries name Ada",
    )
}

/// A `Select` drawn as a themed surface on every platform: choosing an
/// item is a press on its face, then the item in the platform menu that
/// opens. Located by its test id, then by its accessible name. The
/// disabled one refuses in the reference, so it is not chosen from.
fn themed_select() -> Scenario {
    Scenario::new("themed-select", || {
        window("Themed select", || {
            let fruit = signal(0usize);
            let size = signal(1usize);
            ThemeScope::control_style(
                ControlStyle::Themed,
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(
                        Select::new(["Apple", "Banana", "Cherry"])
                            .bind(fruit)
                            .test_id("fruit"),
                    )
                    .child(
                        Select::new(["Small", "Medium", "Large"])
                            .bind(size)
                            .a11y_label("Size"),
                    )
                    .child(Text::dynamic(move || {
                        format!("fruit {} size {}", fruit.get(), size.get())
                    })),
            )
            .into()
        })
    })
    .select(Locator::test_id("fruit"), 2)
    .expect_shown("Cherry")
    .expect_shown("fruit 2 size 1")
    .select(Locator::Label("Size".into()), 0)
    .expect_shown("fruit 2 size 0")
    // The item already chosen: the menu opens on it and nothing changes.
    .select(Locator::test_id("fruit"), 2)
    .expect_shown("fruit 2 size 0")
}

/// 16 October 2024, in the week the date scenarios show. A month in the
/// past, so today's outline is never in it.
fn october(day: u8) -> Date {
    Date::new(2024, 10, day).expect("a day of October")
}

/// The date scenarios' window: a picker of `value` labelled "Due" (test id
/// `due`) and the value as text. The locale
/// is fixed, so the machine's region does not change the segments.
fn date_window(picker: impl Fn(DatePicker) -> DatePicker + Clone + 'static) -> App {
    window("Dates", move || {
        let value = signal(october(16));
        let picker = picker.clone();
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .align(Align::Start)
            .child(picker(
                DatePicker::new(value)
                    .locale(CalendarLocale::default())
                    .a11y_label("Due")
                    .test_id("due"),
            ))
            .child(Text::dynamic(move || format!("due {}", value.get())))
            .into()
    })
}

/// A drawn date field: digits fill a segment and go on to the next, arrows
/// step it and move between segments, each through a real key press.
fn date_field_step() -> Scenario {
    Scenario::new("date-field-step", || date_window(|p| p))
        .expect_shown("due 2024-10-16")
        .focus(Locator::test_id("due.day"))
        .key(Key::ArrowUp)
        .expect_shown("due 2024-10-17")
        .key(Key::ArrowLeft)
        .expect_focused(Locator::test_id("due.month"), true)
        .key(Key::ArrowDown)
        .expect_shown("due 2024-09-17")
        .key(Key::Character('1'))
        .key(Key::Character('2'))
        .expect_focused(Locator::test_id("due.day"), true)
        .expect_shown("due 2024-12-17")
        .a11y("a date field")
}

/// Limits: a typed day past the last one is put back to it on Return, and a weekend cannot be chosen in the calendar.
fn date_limits() -> Scenario {
    Scenario::new("date-limits", || {
        date_window(|p| {
            p.range(october(7)..=october(25))
                .disabled_days(DisabledDays::Weekdays(vec![
                    Weekday::Saturday,
                    Weekday::Sunday,
                ]))
        })
    })
    .focus(Locator::test_id("due.day"))
    .key(Key::Character('3'))
    .key(Key::Character('0'))
    .expect_shown("due 2024-10-16")
    .key(Key::Enter)
    .expect_shown("due 2024-10-25")
    .pointer_click(Locator::test_id("due.open"))
    .pointer_click(Locator::test_id("due.2024-10-19"))
    .expect_shown("due 2024-10-25")
    .pointer_click(Locator::test_id("due.2024-10-18"))
    .expect_shown("due 2024-10-18")
}

/// The pop-up calendar: opened with a click, moved with the keys, a day
/// chosen with Return and with a click; choosing closes it.
fn date_calendar_choose() -> Scenario {
    Scenario::new("date-calendar-choose", || date_window(|p| p))
        // The first click in a window that is not key only makes it so on
        // macOS.
        .focus(Locator::test_id("due.day"))
        .pointer_click(Locator::test_id("due.open"))
        .expect_focused(Locator::test_id("due.2024-10-16"), true)
        .a11y("an open calendar")
        .key(Key::ArrowDown)
        .key(Key::ArrowRight)
        .expect_focused(Locator::test_id("due.2024-10-24"), true)
        .key(Key::Enter)
        .expect_shown("due 2024-10-24")
        .expect_absent(Locator::test_id("due.2024-10-24"))
        .pointer_click(Locator::test_id("due.open"))
        .key(Key::PageDown)
        .pointer_click(Locator::test_id("due.2024-11-05"))
        .expect_shown("due 2024-11-05")
        .expect_absent(Locator::test_id("due.2024-11-05"))
        .pointer_click(Locator::test_id("due.open"))
        .key(Key::ArrowRight)
        .key(Key::Escape)
        .expect_shown("due 2024-11-05")
}

/// The colour scenarios' window: a picker labelled "Tint" (test id
/// `tint`), and its colour in quarters of a channel ("400" is red): where a
/// click on the middle of a part lands is the same to a pixel, not to a
/// 255th. It is drawn on every platform.
fn color_window(picker: impl Fn(ColorPicker) -> ColorPicker + Clone + 'static) -> App {
    window("Colours", color_page(picker))
}

fn color_page(picker: impl Fn(ColorPicker) -> ColorPicker + Clone + 'static) -> impl Fn() -> View {
    move || {
        let value = signal(Rgba::rgb(255, 0, 0));
        let picker = picker.clone();
        let quarters = |c: u8| (f32::from(c) / 64.0).round();
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .align(Align::Start)
            .child(picker(
                ColorPicker::new(value)
                    .control_style(ControlStyle::Themed)
                    .a11y_label("Tint")
                    .test_id("tint"),
            ))
            .child(Text::dynamic(move || {
                let Rgba { r, g, b, .. } = value.get();
                format!("tint {}{}{}", quarters(r), quarters(g), quarters(b))
            }))
            .into()
    }
}

/// The drawn colour picker's flyout: opened with a click, changed with
/// clicks on its parts, taken back with Escape; a hex code typed, and
/// Return, which closes it and keeps the colour.
fn color_picker_flyout() -> Scenario {
    Scenario::new("color-picker-flyout", || color_window(|p| p))
        .expect_shown("tint 400")
        // The first click in a window that is not key only makes it so on
        // macOS.
        .focus(Locator::test_id("tint"))
        .pointer_click(Locator::test_id("tint"))
        .expect_focused(Locator::test_id("tint.saturation"), true)
        .a11y("an open panel")
        // The middle of the hue and of the square, wherever the platform's
        // heights put them.
        .pointer_click(Locator::test_id("tint.hue"))
        .expect_focused(Locator::test_id("tint.hue"), true)
        .expect_shown("tint 044")
        .pointer_click(Locator::test_id("tint.square"))
        .expect_shown("tint 122")
        .key(Key::Escape)
        .expect_shown("tint 400")
        .expect_absent(Locator::test_id("tint.hue"))
        .expect_focused(Locator::test_id("tint"), true)
        .key(Key::Space)
        .focus(Locator::test_id("tint.hex"))
        .type_text(Locator::test_id("tint.hex"), "#0F0")
        .expect_shown("tint 400")
        .focus(Locator::test_id("tint.hue"))
        .expect_shown("tint 040")
        .key(Key::Home)
        .expect_shown("tint 400")
        .key(Key::Enter)
        .expect_absent(Locator::test_id("tint.hue"))
        .expect_shown("tint 400")
}

/// A drag on the square of a panel in the page goes on outside it and
/// stops at its edges, and a capture taken away keeps the colour.
fn color_picker_drag() -> Scenario {
    let primary = PointerPress::new(PointerButton::Primary);
    Scenario::new("color-picker-drag", || {
        color_window(|p| p.style(ColorPickerStyle::Inline))
    })
    .focus(Locator::test_id("tint.hue"))
    .key(Key::End)
    .pointer_down(60.0, 60.0, primary)
    .pointer_move(300.0, 220.0)
    .expect_shown("tint 000")
    .pointer_move(300.0, 4.0)
    .expect_shown("tint 400")
    .pointer_move(4.0, 4.0)
    .expect_shown("tint 444")
    .pointer_up(4.0, 4.0, primary)
    .pointer_move(300.0, 4.0)
    .expect_shown("tint 444")
    .pointer_down(60.0, 60.0, primary)
    .pointer_move(300.0, 4.0)
    .pointer_cancel()
    .pointer_move(4.0, 220.0)
    .expect_shown("tint 400")
    // The user lets go in the end.
    .pointer_up(4.0, 220.0, primary)
    .expect_shown("tint 400")
}

/// A window too low for the colour picker's flyout, which scrolls: to what
/// the focus goes to, and not under a pointer that presses and drags. At
/// the end of it the square shows only its lower part.
fn color_picker_low_window() -> Scenario {
    let primary = PointerPress::new(PointerButton::Primary);
    let hex = || Locator::test_id("tint.hex");
    let app = || App::new().window(Window::new("Colours", color_page(|p| p)).size(420.0, 240.0));
    Scenario::new("color-picker-low-window", app)
        .focus(Locator::test_id("tint"))
        .pointer_click(Locator::test_id("tint"))
        .expect_focused(Locator::test_id("tint.saturation"), true)
        .expect_scrolled_into_view(hex(), false)
        .focus(hex())
        .expect_scrolled_into_view(hex(), true)
        .pointer_down(100.0, 84.0, primary)
        .expect_focused(Locator::test_id("tint.saturation"), true)
        .expect_scrolled_into_view(hex(), true)
        .pointer_move(200.0, 230.0)
        .expect_scrolled_into_view(hex(), true)
        .expect_shown("tint 000")
        .pointer_move(150.0, 84.0)
        .expect_scrolled_into_view(hex(), true)
        .pointer_up(150.0, 84.0, primary)
        .expect_scrolled_into_view(hex(), true)
        .focus(Locator::test_id("tint.hue"))
        .expect_scrolled_into_view(Locator::test_id("tint.hue"), true)
        .key(Key::Escape)
        .expect_absent(Locator::test_id("tint.hue"))
        .expect_shown("tint 400")
}

/// An optional date: a button while it is empty, a field once it has a
/// value, and empty again.
fn date_optional() -> Scenario {
    Scenario::new("date-optional", || {
        window("Optional date", || {
            let value = signal(None::<Date>);
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .align(Align::Start)
                .child(
                    DatePicker::optional(value)
                        .empty_label("No reminder")
                        // The day an empty one starts from is today, put
                        // within the limits: a fixed day.
                        .range(october(16)..=october(16))
                        .locale(CalendarLocale::default())
                        .a11y_label("Reminder")
                        .test_id("due"),
                )
                .child(Text::dynamic(move || match value.get() {
                    Some(date) => format!("due {date}"),
                    None => "never".into(),
                }))
                .into()
        })
    })
    .expect_shown("never")
    .a11y("an empty date")
    .click(Locator::test_id("due.empty"))
    .expect_shown("due 2024-10-16")
    .pointer_click(Locator::test_id("due.clear"))
    .expect_shown("never")
}

// W6-K3: the pickers the platform has, by its own control, and the drawn ones
// elsewhere. The reference declares the capabilities AppKit has; the app must
// hear the same from both (`Scenario::choose_date`, `Scenario::choose_color`).

fn native_pickers(scenario: Scenario) -> Scenario {
    scenario.with_capabilities(|c| {
        c.date_picker = true;
        c.calendar = true;
        c.calendar_limits = true;
        c.color_well = true;
        c.color_live = true;
    })
}

/// Every change an app hears, in order, as one line of text.
#[derive(Clone, Copy)]
struct Heard(Signal<String>);

impl Heard {
    fn new() -> Self {
        Self(signal("heard".to_owned()))
    }

    fn add(self, what: impl std::fmt::Display) {
        self.0.update(|all| {
            all.push(' ');
            all.push_str(&what.to_string());
        });
    }

    fn view(self) -> Text {
        Text::dynamic(move || self.0.get())
    }
}

/// A date field and a calendar in the page, both with limits. Each choice is
/// heard once, the one that is shown already not at all, and what the app
/// sets itself neither.
fn date_native_choose() -> Scenario {
    native_pickers(Scenario::new("date-native-choose", || {
        window("Dates", || {
            let (due, start) = (signal(october(16)), signal(october(16)));
            let heard = Heard::new();
            let log = move |name: &'static str| {
                move |date: Option<Date>| {
                    heard.add(format!("{name}{}", date.map_or(0, |date| date.day)));
                }
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .align(Align::Start)
                .child(
                    DatePicker::new(due)
                        .range(october(7)..=october(25))
                        .on_change(log("due"))
                        .a11y_label("Due")
                        .test_id("due"),
                )
                .child(
                    DatePicker::new(start)
                        .range(october(7)..=october(25))
                        .style(DatePickerStyle::Calendar)
                        .on_change(log("start"))
                        .a11y_label("Start")
                        .test_id("start"),
                )
                .child(Button::new("Ninth").on_click(move || {
                    due.set(october(9));
                    start.set(october(9));
                }))
                .child(heard.view())
                .into()
        })
    }))
    .choose_date(Locator::test_id("due"), october(17))
    .expect_shown("heard due17")
    .choose_date(Locator::test_id("due"), october(17))
    .expect_shown("heard due17")
    .choose_date(Locator::test_id("start"), october(25))
    .expect_shown("heard due17 start25")
    .click("Ninth")
    .expect_shown("heard due17 start25")
    .choose_date(Locator::test_id("due"), october(7))
    .choose_date(Locator::test_id("start"), october(9))
    .expect_shown("heard due17 start25 due7")
}

/// An optional date by the platform's picker: empty, today, chosen, empty.
fn date_native_optional() -> Scenario {
    native_pickers(Scenario::new("date-native-optional", || {
        window("Optional date", || {
            let (value, heard) = (signal(None::<Date>), Heard::new());
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .align(Align::Start)
                .child(
                    DatePicker::optional(value)
                        .empty_label("No reminder")
                        // Today, put within the limits: a fixed day.
                        .range(october(16)..=october(18))
                        .on_change(move |date| match date {
                            Some(date) => heard.add(date.day),
                            None => heard.add("none"),
                        })
                        .a11y_label("Reminder")
                        .test_id("due"),
                )
                .child(heard.view())
                .into()
        })
    }))
    .click(Locator::test_id("due.empty"))
    .expect_shown("heard 18")
    .choose_date(Locator::test_id("due"), october(17))
    .expect_shown("heard 18 17")
    .click(Locator::test_id("due.clear"))
    .expect_shown("heard 18 17 none")
    .expect_absent(Locator::test_id("due.clear"))
    .click(Locator::test_id("due.empty"))
    .expect_shown("heard 18 17 none 18")
}

/// The app of the native colour scenarios.
fn native_colors(alpha: bool) -> App {
    window("Colours", move || {
        let (value, heard) = (signal(Rgba::rgb(255, 0, 0)), Heard::new());
        let hex = |Rgba { r, g, b, a }: Rgba| format!("{r:02X}{g:02X}{b:02X}{a:02X}");
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .align(Align::Start)
            .child(
                ColorPicker::new(value)
                    .alpha(alpha)
                    // The typed code of a drawn one is heard once.
                    .update(ColorUpdate::OnCommit)
                    .on_change(move |color| heard.add(hex(color)))
                    .a11y_label("Tint")
                    .test_id("tint"),
            )
            .child(Button::new("White").on_click(move || value.set(Rgba::rgb(255, 255, 255))))
            .child(Text::dynamic(move || format!("tint {}", hex(value.get()))))
            .child(heard.view())
            .into()
    })
}

/// The platform's colour well: a colour chosen in its panel is heard once,
/// the app's own not at all, and a well without an opacity stays opaque.
fn color_well_set() -> Scenario {
    native_pickers(Scenario::new("color-well-set", || native_colors(false)))
        .choose_color(Locator::test_id("tint"), Rgba::rgb(0x33, 0x66, 0x99))
        .expect_shown("tint 336699FF")
        .expect_shown("heard 336699FF")
        .click("White")
        .expect_shown("tint FFFFFFFF")
        .choose_color(Locator::test_id("tint"), Rgba::rgb(0, 0x80, 0))
        .expect_shown("tint 008000FF")
        .expect_shown("heard 336699FF 008000FF")
}

/// The same with an opacity.
fn color_well_alpha() -> Scenario {
    let faint = |r, g, b| Rgba {
        a: 0x80,
        ..Rgba::rgb(r, g, b)
    };
    native_pickers(Scenario::new("color-well-alpha", || native_colors(true)))
        .choose_color(Locator::test_id("tint"), faint(0, 0, 255))
        .expect_shown("tint 0000FF80")
        .choose_color(Locator::test_id("tint"), Rgba::rgb(0, 0, 255))
        .expect_shown("heard 0000FF80 0000FFFF")
}

// ---------------------------------------------------------------------------
// W6-D: the cell grid (WAVE6.md §6.4, §6.9)

/// The program behind the cell scenarios' console, as a shell would be: a
/// `$ ` prompt, what is typed echoed after it, Return a new prompt, a paste
/// written out. Every input is also listed in the window's `log` text.
#[derive(Clone)]
struct StandInShell {
    handle: aluminium_core::cells::CellGridHandle,
    /// Where the next character goes.
    at: Rc<std::cell::Cell<(u16, u16)>>,
}

impl StandInShell {
    fn new(handle: &aluminium_core::cells::CellGridHandle) -> Self {
        let shell = Self {
            handle: handle.clone(),
            at: Rc::default(),
        };
        shell.write("$ ");
        shell
    }

    fn write(&self, text: &str) {
        let (row, mut column) = self.at.get();
        self.handle.update(|f| {
            column = f.put(row, column, text, CellStyle::new()).end();
            f.cursor(Some(CellCursor::new(row, column)));
        });
        self.at.set((row, column));
    }

    fn new_line(&self) {
        let (mut row, _) = self.at.get();
        self.handle.update(|f| {
            let rows = f.size().rows;
            if row + 1 < rows {
                row += 1;
            } else {
                f.scroll(0..rows, 1);
            }
        });
        self.at.set((row, 0));
    }

    fn input(&self, input: CellInput, log: Signal<String>) {
        let entry = match &input {
            CellInput::Text(t) => format!("text:{t}"),
            CellInput::Paste(t) => format!("paste:{t}"),
            CellInput::Key { key, modifiers } if modifiers.is_empty() => format!("{key:?}"),
            CellInput::Key { key, modifiers } => format!("{modifiers:?}+{key:?}"),
            // The focus reports and the pointer are not what these are about.
            _ => return,
        };
        log.update(|l| {
            l.push(' ');
            l.push_str(&entry);
        });
        match input {
            CellInput::Text(t) | CellInput::Paste(t) => self.write(&t),
            CellInput::Key {
                key: Key::Enter, ..
            } => {
                self.new_line();
                self.write("$ ");
            }
            _ => {}
        }
    }
}

/// The cell scenarios' window: a 40 × 6 console (test id `console`) with a
/// 100-line history and a stand-in shell; a console that passes
/// Primary-Shift-V on to the window (`passing`); a read-only grid
/// (`viewer`); a default and a cancel button, a button whose shortcut is
/// Primary-Shift-V; and texts with what the program got (`log`), the
/// buttons' presses (`pressed`) and the console's size (`size`).
fn cells_window(console: impl Fn(CellGrid) -> CellGrid + Clone + 'static) -> App {
    use aluminium_core::cells::{CellGridHandle, GridSize, History};
    App::new().window(
        Window::new("Console", move || {
            let log = signal(String::from("log"));
            let pressed = signal(String::new());
            let size = signal(String::new());
            let widest = signal(None::<u16>);
            // The console has six rows; the other two need only two.
            let grid = |handle: &CellGridHandle, id: &str, rows: u16| {
                CellGrid::new(handle)
                    .label(id)
                    .test_id(id)
                    .size(GridSize::Fixed { columns: 40, rows })
                    .history(History::Lines(100))
                    // The platform's blink is steady under reduced motion,
                    // which a native target reads from its desktop (CI's
                    // macOS runner has it on) and the headless reference
                    // does not: blink whatever the environment says.
                    .cursor_blink(aluminium_core::cells::CursorBlink::Always)
            };
            let handle = CellGridHandle::new();
            let shell = StandInShell::new(&handle);
            let passing = CellGridHandle::new();
            let passing_shell = StandInShell::new(&passing);
            let viewer = CellGridHandle::new();
            viewer.update(|f| {
                f.put(0, 0, "read only", CellStyle::new());
            });
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .align(Align::Start)
                .child(Text::dynamic(move || log.get()).test_id("log"))
                .child(
                    Text::dynamic(move || format!("pressed {}", pressed.get())).test_id("pressed"),
                )
                .child(Text::dynamic(move || format!("size {}", size.get())).test_id("size"))
                .child(
                    console(grid(&handle, "console", 6))
                        .on_input(move |i| shell.input(i, log))
                        .on_resize(move |d| {
                            // The first size the program hears, then whether
                            // a later one is narrower.
                            let first = widest.get().unwrap_or(d.columns);
                            widest.set(Some(first));
                            size.set(
                                if d.columns < first {
                                    "narrower"
                                } else {
                                    "wide"
                                }
                                .into(),
                            );
                        }),
                )
                .child(
                    grid(&passing, "passing", 2)
                        .on_input(move |i| passing_shell.input(i, log))
                        .pass_through([Shortcut::new(
                            Key::Character('v'),
                            Modifiers::PRIMARY | Modifiers::SHIFT,
                        )]),
                )
                .child(grid(&viewer, "viewer", 2))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(
                            Button::new("Cancel")
                                .role(ButtonRole::Cancel)
                                .on_click(move || pressed.update(|p| p.push('C'))),
                        )
                        .child(
                            Button::new("OK")
                                .role(ButtonRole::Default)
                                .on_click(move || pressed.update(|p| p.push('O'))),
                        )
                        .child(
                            Button::new("Special")
                                .shortcut(Shortcut::new(
                                    Key::Character('v'),
                                    Modifiers::PRIMARY | Modifiers::SHIFT,
                                ))
                                .on_click(move || pressed.update(|p| p.push('V'))),
                        ),
                )
                .into()
        })
        // Under 600 points: CI's macOS runner caps a taller window.
        .size(520.0, 560.0),
    )
}

/// The console's rows as `expect_cell_rows` reads them: 40 columns, the
/// screen's 6 rows and the one below it, blanks as spaces, a wide
/// character (the CJK of these scenarios) once for its two columns.
fn console_rows(lines: &[&str]) -> Vec<String> {
    (0..7)
        .map(|r| {
            let line = lines.get(r).copied().unwrap_or("");
            let width: usize = line
                .chars()
                .map(|c| if c as u32 >= 0x2E80 { 2 } else { 1 })
                .sum();
            format!("{line}{}", " ".repeat(40 - width))
        })
        .collect()
}

fn expect_console(scenario: Scenario, lines: &[&str]) -> Scenario {
    let rows = console_rows(lines);
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    scenario.expect_cell_rows(Locator::test_id("console"), &rows)
}

/// A frame for the grid to take the program's output (`WAVE6.md` §6.7: one
/// patch a frame).
const FRAME_WAIT: u64 = 50;

/// Typing: what is typed reaches the program once, as text, and what the
/// program writes back is on screen and in the text a screen reader reads.
fn cells_type() -> Scenario {
    let s = Scenario::new("cells-type", || cells_window(|g| g));
    let s = expect_console(s, &["$"])
        .focus(Locator::test_id("console"))
        .type_text(Locator::test_id("console"), "ls")
        .expect(Locator::test_id("log"), Expect::Text("log text:ls".into()))
        .wait(FRAME_WAIT);
    expect_console(s, &["$ ls"])
        .key(Key::Enter)
        .expect(
            Locator::test_id("log"),
            Expect::Text("log text:ls Enter".into()),
        )
        .wait(FRAME_WAIT)
        .expect_cell_text(Locator::test_id("console"), "$ ls\n$")
}

/// §6.4's table: Return, Escape and Tab are the program's, so no button
/// fires; a shortcut in `.pass_through` (Primary-Shift-V, which is the
/// grid's paste on Linux and Windows) goes on to the window; a read-only
/// grid passes Return and Escape on to the default and cancel buttons.
/// (Shift-Page Up: `cells-scroll-history`; Ctrl-Tab: `cells-focus-escape`.
/// Where Primary-Shift-V goes without `.pass_through` depends on the
/// keyboard's platform, which the reference targets fix at macOS: the
/// core's tests cover both, `aluminium-core/tests/wave6_grid.rs`.)
fn cells_keys() -> Scenario {
    let special = Modifiers::PRIMARY | Modifiers::SHIFT;
    Scenario::new("cells-keys", || cells_window(|g| g))
        .focus(Locator::test_id("console"))
        .key(Key::Enter)
        .key(Key::Escape)
        .key(Key::Tab)
        .expect(
            Locator::test_id("log"),
            Expect::Text("log Enter Escape Tab".into()),
        )
        .expect(Locator::test_id("pressed"), Expect::Text("pressed ".into()))
        .focus(Locator::test_id("passing"))
        .key_with(Key::Character('v'), special)
        .expect(
            Locator::test_id("log"),
            Expect::Text("log Enter Escape Tab".into()),
        )
        .expect(
            Locator::test_id("pressed"),
            Expect::Text("pressed V".into()),
        )
        .focus(Locator::test_id("viewer"))
        .key(Key::Enter)
        .expect(
            Locator::test_id("pressed"),
            Expect::Text("pressed VO".into()),
        )
        .key(Key::Escape)
        .expect(
            Locator::test_id("pressed"),
            Expect::Text("pressed VOC".into()),
        )
}

/// The input method: marked text reaches the program only when committed,
/// once; a cancelled composition reaches it not at all.
fn cells_compose() -> Scenario {
    let s = Scenario::new("cells-compose", || cells_window(|g| g))
        .focus(Locator::test_id("console"))
        .compose(Locator::test_id("console"), "にほ")
        .expect(Locator::test_id("log"), Expect::Text("log".into()))
        .wait(FRAME_WAIT);
    let s = expect_console(s, &["$"])
        .commit_composition(Locator::test_id("console"), "日本")
        .expect(
            Locator::test_id("log"),
            Expect::Text("log text:日本".into()),
        )
        .wait(FRAME_WAIT);
    expect_console(s, &["$ 日本"])
        .compose(Locator::test_id("console"), "ご")
        .cancel_composition(Locator::test_id("console"))
        .expect(
            Locator::test_id("log"),
            Expect::Text("log text:日本".into()),
        )
}

/// Select All and Copy from the context menu put the grid's text, without
/// trailing blanks, on the clipboard.
fn cells_select_copy() -> Scenario {
    let s = Scenario::new("cells-select-copy", || cells_window(|g| g));
    expect_console(s, &["$"])
        .focus(Locator::test_id("console"))
        .type_text(Locator::test_id("console"), "echo hi")
        .wait(FRAME_WAIT)
        .respond_to_next_context_menu(Some(&["Select All"]))
        .secondary_click(Locator::test_id("console"), 20.0, 10.0)
        .wait(FRAME_WAIT)
        .respond_to_next_context_menu(Some(&["Copy"]))
        .secondary_click(Locator::test_id("console"), 20.0, 10.0)
        .wait(FRAME_WAIT)
        .expect_clipboard(Some("$ echo hi"))
}

/// Output scrolls into the history; Shift-Page Up shows it and Shift-End
/// comes back, the program hearing neither.
fn cells_scroll_history() -> Scenario {
    let s = Scenario::new("cells-scroll-history", || cells_window(|g| g));
    let mut s = expect_console(s, &["$"]).focus(Locator::test_id("console"));
    for n in 0..8 {
        s = s
            .type_text(Locator::test_id("console"), format!("{n}"))
            .key(Key::Enter)
            .wait(FRAME_WAIT);
    }
    let end = ["$ 3", "$ 4", "$ 5", "$ 6", "$ 7", "$"];
    let s = expect_console(s, &end)
        .key_with(Key::PageUp, Modifiers::SHIFT)
        .wait(FRAME_WAIT);
    // The history holds three lines: a page up stops at the first.
    let s = expect_console(s, &["$ 0", "$ 1", "$ 2", "$ 3", "$ 4", "$ 5", "$ 6"])
        .key_with(Key::End, Modifiers::SHIFT)
        .wait(FRAME_WAIT);
    expect_console(s, &end).expect(
        Locator::test_id("log"),
        Expect::Text(
            "log text:0 Enter text:1 Enter text:2 Enter text:3 Enter text:4 Enter text:5 \
             Enter text:6 Enter text:7 Enter"
                .into(),
        ),
    )
}

/// A grid that fits its space tells the program its size, and again when
/// the window makes it narrower.
fn cells_resize() -> Scenario {
    use aluminium_core::cells::GridSize;
    Scenario::new("cells-resize", || {
        cells_window(|g| g.size(GridSize::Fit).height(120.0).width_percent(100.0))
    })
    .wait(FRAME_WAIT)
    .expect(Locator::test_id("size"), Expect::Text("size wide".into()))
    .resize(300.0, 480.0)
    .wait(FRAME_WAIT)
    .expect(
        Locator::test_id("size"),
        Expect::Text("size narrower".into()),
    )
}

/// Paste from the context menu: the clipboard's text reaches the program
/// once, as a paste.
fn cells_paste() -> Scenario {
    let s = Scenario::new("cells-paste", || cells_window(|g| g));
    expect_console(s, &["$"])
        .focus(Locator::test_id("console"))
        .type_text(Locator::test_id("console"), "abc")
        .wait(FRAME_WAIT)
        .respond_to_next_context_menu(Some(&["Select All"]))
        .secondary_click(Locator::test_id("console"), 20.0, 10.0)
        .wait(FRAME_WAIT)
        .respond_to_next_context_menu(Some(&["Copy"]))
        .secondary_click(Locator::test_id("console"), 20.0, 10.0)
        .wait(FRAME_WAIT)
        .respond_to_next_context_menu(Some(&["Paste"]))
        .secondary_click(Locator::test_id("console"), 20.0, 10.0)
        .wait(FRAME_WAIT)
        .expect(
            Locator::test_id("log"),
            Expect::Text("log text:abc paste:$ abc".into()),
        )
}

/// §6.4 step 2, the focus escape: with `.tab_key(TabKey::MovesFocus)`, Tab
/// leaves the grid for the next control and Shift-Tab for the previous one
/// (round to the last), and the program hears neither. (That Tab is
/// otherwise the program's: `cells-keys`. Ctrl-Tab, which leaves every
/// grid, is the physical Control key on every platform, which a scenario
/// cannot press: the reference targets read a test's Control as the
/// host's primary modifier, Command on their macOS keyboard when the host
/// is not a Mac. The core's tests press it on every host,
/// `aluminium-core/tests/wave6_grid.rs`.)
fn cells_focus_escape() -> Scenario {
    use aluminium_core::cells::TabKey;
    let s = Scenario::new("cells-focus-escape", || {
        cells_window(|g| g.tab_key(TabKey::MovesFocus))
    });
    expect_console(s, &["$"])
        .focus(Locator::test_id("console"))
        .key(Key::Tab)
        .expect_focused(Locator::test_id("console"), false)
        .expect_focused(Locator::test_id("passing"), true)
        .focus(Locator::test_id("console"))
        .key_with(Key::Tab, Modifiers::SHIFT)
        .expect_focused(Locator::test_id("console"), false)
        .expect_focused(Locator::text("Special"), true)
        .expect(Locator::test_id("log"), Expect::Text("log".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scenarios whose steps go by what the platform has of its own: the
    /// heights of controls and rows, who has Return, and what a click gives the
    /// focus.
    #[test]
    fn what_goes_by_the_platform_passes_on_each_ones_metrics() {
        use crate::{DriverTarget, HeadlessDriver};
        use aluminium_core::Platform;
        for name in [
            "modal-dialog",
            "color-picker-flyout",
            "table-sort",
            "radio-click-focus",
            "segment-click-focus",
            "radio-press-cut-bottom",
            "radio-press-cut-top",
        ] {
            let all = scenarios();
            let scenario = all.iter().find(|s| s.name == name).expect(name);
            for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
                let capabilities = scenario.reference_capabilities();
                let driver = HeadlessDriver::on_platform(scenario.app(), capabilities, platform);
                let mut target = DriverTarget::new(driver, scenario.app());
                if let Err(e) = crate::scenario::run(scenario, &mut target) {
                    panic!("{name} on {platform:?}: {e}");
                }
            }
        }
    }

    #[test]
    fn unsupported_navigation_downloads_fail_on_the_result_label() {
        for scenario in [web_download(), web_download_limit()] {
            let mut caps = aluminium_core::headless::headless_capabilities();
            caps.web_downloads = false;
            caps.web_navigation_downloads = false;
            let mut target = crate::HeadlessTarget::with_capabilities(scenario.app(), caps);
            let failure = crate::scenario::run(&scenario, &mut target).unwrap_err();
            assert_eq!(failure.step, 1);
            assert_eq!(failure.kind, FailureKind::Expectation);
            assert!(failure.message.contains("waiting"), "{failure}");
        }
    }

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

    fn entry(step: usize, kind: &str) -> ExpectedFailure {
        ExpectedFailure {
            cause: Cause::Step {
                step,
                kind: FailureKind::parse(kind).unwrap(),
            },
            reason: "r (owner WS-7)".into(),
            owners: vec!["WS-7".into()],
        }
    }

    fn failed(step: usize, kind: &str) -> Outcome {
        Outcome::Failed(Failure {
            cause: Cause::Step {
                step,
                kind: FailureKind::parse(kind).unwrap(),
            },
            message: format!("failed at {step}"),
        })
    }

    /// An app that a backend refuses is listed with the whole message, in the
    /// list of WinUI alone, and matches no crash or hang that says the same.
    #[test]
    fn a_refused_start() {
        let line = "fonts: start \"no: Mono — \"x\" of Label; y\" — no fonts yet (owner WS-5)";
        let list = ExpectedFailures::parse_with_starts(line).unwrap();
        let why = "no: Mono — \"x\" of Label; y";
        let entry = &list.entries["fonts"];
        assert_eq!(entry.cause, Cause::Start(why.into()));
        assert_eq!(entry.failure(), format!("start \"{why}\""));
        let refused = ExpectedFailures::parse(line).unwrap_err();
        assert!(refused.contains("only winui.txt"), "{refused}");
        for bad in [
            "a: start — x (owner WS-5)",
            "a: start no — x (owner WS-5)",
            "a: start \"\" — x (owner WS-5)",
            "a: start \"no\" (owner WS-5)",
            "a: start \"no\" — (owner WS-5)",
            "a: start \"no\" — x",
        ] {
            assert!(ExpectedFailures::parse_with_starts(bad).is_err(), "{bad}");
        }
        assert!(Failure::start(why).matches(entry));
        for other in [
            Failure::start("no: Mono"),
            Failure::start(format!("{why}; z")),
            Failure::process(why, why),
            Failure::process("start", why),
        ] {
            assert!(!other.matches(entry), "{other:?}");
        }
        for platform in PLATFORMS {
            let starts = platform_list(platform).unwrap().entries.into_values();
            let starts = starts.filter(|e| matches!(e.cause, Cause::Start(_)));
            assert!(platform == WINUI || starts.count() == 0, "{platform}");
        }
    }

    #[test]
    fn list_format() {
        let list = ExpectedFailures::parse(
            "# c\n\nform: step 3 missing-hook a11y_tree — no dump (yet) (owner WS-4)\n\
             b: step 0 mismatch #1.frame,#2.text — two fields (owner WS-1, WS-2C)\n",
        )
        .unwrap();
        assert_eq!(list.entries["form"], {
            let mut e = entry(3, "missing-hook a11y_tree");
            e.reason = "no dump (yet) (owner WS-4)".into();
            e.owners = vec!["WS-4".into()];
            e
        });
        assert_eq!(list.entries["b"].owners, ["WS-1", "WS-2C"]);
        assert_eq!(
            list.by_owner(),
            [
                ("WS-1", vec!["b"]),
                ("WS-2C", vec!["b"]),
                ("WS-4", vec!["form"])
            ]
            .into()
        );
        assert_eq!(
            list.entries["b"].failure(),
            "step 0 mismatch #1.frame,#2.text"
        );
        for bad in [
            "form",
            "form:",
            "form: no reason yet",
            "two words: step 1 expectation — x",
            "form: step 1 expectation —",
            "form: 1 expectation — x",
            "form: step one expectation — x",
            "form: step 1 — x",
            "form: step 1 crashed — x",
            "form: step 1 other — x",
            "form: step 1 missing-hook — x",
            "form: step 1 expectation extra — x",
            "form: step 1 mismatch #2.text,#1.frame — unsorted",
            "form: step 1 mismatch text — no subject",
            "form: step 1 mismatch focus-log.text — not an id",
            "a: step 1 expectation — x\na: step 2 expectation — y",
        ] {
            // With an owner, so each is refused for its own fault.
            let bad: Vec<String> = bad.lines().map(|l| format!("{l} (owner WS-7)")).collect();
            let bad = bad.join("\n");
            assert!(ExpectedFailures::parse(&bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn an_entry_without_an_owner_is_refused() {
        for (reason, ok) in [
            ("no dump (owner WS-4)", true),
            ("no dump (owner WS-4, WS-7)", true),
            ("no dump (owner HOST-5)", true),
            ("no dump (owner HOST-)", false),
            ("no dump (owner HOST-5, unplanned)", true),
            ("no dump", false),
            ("no dump, WS-4", false),
            ("no dump (owner)", false),
            ("no dump (owner )", false),
            ("no dump (owner WS-)", false),
            ("no dump (owner somebody)", false),
            ("no dump (owner WS-4, wave 4)", false),
            ("no dump (owner WS-4).", false),
            ("(owner WS-4)", false),
        ] {
            let list =
                ExpectedFailures::parse(&format!("form: step 3 missing-hook a11y_tree — {reason}"));
            assert_eq!(list.is_ok(), ok, "{reason:?}: {list:?}");
        }
        let error = ExpectedFailures::parse("form: step 3 expectation — no dump").unwrap_err();
        assert!(
            error.contains("line 1") && error.contains("owner"),
            "{error}"
        );
    }

    #[test]
    fn one_file_lists_scenarios_and_visual_scenes() {
        let list = ExpectedFailures::parse(
            "form: step 3 expectation — x (owner WS-4)\n\
             visual/notes.search: step 1 missing-hook type_in_toolbar_search — y (owner WS-6)\n",
        )
        .unwrap();
        let names = |list: ExpectedFailures| list.entries.into_keys().collect::<Vec<_>>();
        assert_eq!(names(list.clone().scenarios()), ["form"]);
        assert_eq!(names(list.scenes()), ["notes.search"]);
    }

    #[test]
    fn the_failure_kinds_round_trip() {
        for text in [
            "missing-hook a11y_tree",
            "missing-readback tooltip",
            "mismatch #3.frame",
            "mismatch #2.hidden,#2.text,window1.size",
            "expectation",
            "a11y-mismatch 5c1e0f6d2b9a8e47",
            "refused",
            "other",
        ] {
            assert_eq!(FailureKind::parse(text).unwrap().to_string(), text);
        }
        assert!(!FailureKind::Other.listable());
        for bad in [
            "a11y-mismatch",
            "a11y-mismatch 5C1E0F6D2B9A8E47",
            "a11y-mismatch 5c1e",
        ] {
            assert!(FailureKind::parse(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn an_a11y_entry_accepts_only_its_differences() {
        let missing = "window \"Shapes\": children are [], expected [image \"Triangle\"]";
        let renamed = "window \"Shapes\" > button \"Go\" #0: name is None, expected Some(\"Go\")";
        let message = |lines: &[&str]| {
            format!(
                "{} from the reference:\n{}\nplatform:\nwindow \"Shapes\"\nreference:\n",
                crate::driver::A11Y_DIFFERS,
                lines.join("\n")
            )
        };
        let print = FailureKind::a11y_fingerprint(&[missing]);
        assert_eq!(
            FailureKind::of_message(&message(&[missing])),
            FailureKind::A11yMismatch(print.clone())
        );
        let listed = ExpectedFailures {
            entries: [("s".to_string(), entry(1, &format!("a11y-mismatch {print}")))].into(),
        };
        let names = vec!["s".to_string()];
        let judge = |lines: &[&str]| {
            let kind = FailureKind::of_message(&message(lines));
            let outcome = Outcome::Failed(Failure {
                cause: Cause::Step { step: 1, kind },
                message: message(lines),
            });
            verdict("macos", vec![("s".into(), outcome)], &listed, &names)
        };
        let same = judge(&[missing]);
        assert!(same.passed(), "{same}");
        assert!(same.to_string().contains(missing), "{same}");
        // One more difference, or another one, is another failure.
        assert!(!judge(&[missing, renamed]).passed());
        assert!(!judge(&[renamed]).passed());
    }

    #[test]
    fn verdict_rules() {
        let list = ExpectedFailures {
            entries: [
                ("b", entry(1, "missing-hook a11y_tree")),
                ("c", entry(1, "missing-hook a11y_tree")),
                ("e", entry(2, "missing-hook a11y_tree")),
                ("f", entry(2, "missing-hook a11y_tree")),
                ("g", entry(2, "missing-hook a11y_tree")),
                ("gone", entry(0, "expectation")),
            ]
            .into_iter()
            .map(|(n, e)| (n.to_string(), e))
            .collect(),
        };
        let names: Vec<String> = ["a", "b", "c", "d", "e", "f", "g"]
            .map(String::from)
            .to_vec();
        let v = verdict(
            "macos",
            vec![
                ("a".into(), Outcome::Passed),
                ("b".into(), failed(1, "missing-hook a11y_tree")),
                ("c".into(), Outcome::Passed),
                ("d".into(), failed(0, "expectation")),
                // Listed, but failed at an earlier step.
                ("e".into(), failed(1, "missing-hook a11y_tree")),
                // Listed, but failed differently at the listed step.
                ("f".into(), failed(2, "a11y-mismatch 5c1e0f6d2b9a8e47")),
                // Listed, but the process crashed.
                (
                    "g".into(),
                    Outcome::Failed(Failure::process("crashed (exit code 42)", "")),
                ),
            ],
            &list,
            &names,
        );
        assert!(!v.passed());
        let judgement = |name: &str| &v.judgements.iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(*judgement("a"), Judgement::Passed);
        assert!(matches!(judgement("b"), Judgement::ExpectedFailure { .. }));
        assert!(matches!(judgement("c"), Judgement::UnexpectedPass { .. }));
        for name in ["d", "e", "f", "g"] {
            assert!(
                matches!(judgement(name), Judgement::Failed { .. }),
                "{name}: {:?}",
                judgement(name)
            );
        }
        assert_eq!(v.stale_entries, ["gone"]);
        let text = v.to_string();
        assert!(text.contains("expected failures of WS-7: b\n"), "{text}");
        assert!(text
            .contains("UNEXPECTED PASS: remove it from tests/conformance/expected-fail/macos.txt"));
        assert!(text.contains("lists \"gone\", which is not a scenario"));
        assert!(text.contains(
            "lists `step 2 missing-hook a11y_tree`, but it failed with \
             `step 2 a11y-mismatch 5c1e0f6d2b9a8e47`"
        ));
        assert!(text.contains("FAILED (process failure: crashed (exit code 42))"));

        let ok = verdict(
            "linux",
            vec![("b".into(), failed(1, "missing-hook a11y_tree"))],
            &ExpectedFailures {
                entries: [("b".to_string(), entry(1, "missing-hook a11y_tree"))].into(),
            },
            &names,
        );
        assert!(ok.passed(), "{ok}");
    }

    /// Every list's entries name real scenarios with a specific failure.
    #[test]
    fn the_checked_in_lists_parse() {
        let names = scenario_names();
        for platform in PLATFORMS {
            let list = expected_failures(platform).unwrap();
            assert!(list.unknown(&names).is_empty(), "{platform}");
        }
    }
}
