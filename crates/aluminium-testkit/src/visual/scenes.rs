//! The visual scene registry: what `tests/visual.rs` captures of each
//! example (`DESIGN_SYSTEM.md` §8.1, §9.2).
//!
//! Every Rust example (`examples/*-rs` and `examples/showcase-*`, discovered by the test kit's
//! `build.rs` into [`crate::examples::ALL`]) is captured in its initial
//! window, in light and dark: scenes `<example>.light` and
//! `<example>.dark`, where `<example>` is the short name (`counter`). A
//! new example is therefore captured with no change anywhere.
//!
//! Named states are added in **one file per example**,
//! `tests/visual/scenes/<example>.scenes`, read when the harness runs
//! (no rebuild, no CI or harness change). Each `scene <name>` block drives
//! the freshly started example to a state; it is captured as
//! `<example>.<name>.light` and `<example>.<name>.dark`:
//!
//! ```text
//! # tests/visual/scenes/counter.scenes
//! scene count-2
//!   click "+1"
//!   click "+1"
//!   expect-shown "Count: 2"
//! ```
//!
//! Steps, one per line (indentation is free; `#` starts a comment line):
//!
//! | Step | Does |
//! |---|---|
//! | `click L` | press a button (or any clickable) |
//! | `toggle L` | toggle a checkbox or switch |
//! | `type L "text"` | replace an input's text |
//! | `submit L` | press Enter in an input |
//! | `set L 42.5` | set a slider's or number input's value |
//! | `select L 2` | choose item 2 (from 0) of a select or radio group; a themed select is pressed and the item chosen from the menu it opens |
//! | `spin L up` / `spin L down` | step a number input |
//! | `focus L` | focus a widget |
//! | `hover L` | put the pointer over a widget |
//! | `press X Y` | press the primary pointer button at X,Y (window points) and hold it, so a themed control there is captured pressed |
//! | `key Name` | press a key: `Enter`, `Tab`, `Space`, `Escape`, `Backspace`, `Delete`, `ArrowUp` (…`Down`, `Left`, `Right`), `Home`, `End`, `PageUp`, `PageDown`, `F1`…`F24`, or one character; with modifiers before it, joined by `+`: `primary` (⌘ on macOS, Ctrl elsewhere), `shift`, `alt`, `control`, `meta` (`key primary+shift+f`) |
//! | `menu "Title" … "Item"` | choose a menu bar item by its path |
//! | `toolbar-search "text"` | type into the window's toolbar search field; `toolbar-search "Placeholder" "text"` picks the field by its placeholder |
//! | `context-menu L "Item" …` | open L's context menu (a secondary click 4pt inside its top-left corner) and choose the item by its path; with no path, dismiss it; `context-menu L hold` leaves it open, so the capture shows it |
//! | `click-row L` | press and release the pointer at L's centre: a list row, by its title (rows take pointer events, not clicks) |
//! | `alert N` / `alert dismiss` / `alert hold` | answer the next alert with its button N (from 0, as the app lists them), close it, or leave it up unanswered (so a later `expect-alert` and the capture see it); give it before the step that opens the alert |
//! | `resize W H` | resize the window's content to W×H points |
//! | `scale N` | move the window to a display of backing scale N (`2`, `1.5`); where the platform cannot render at N (a 1x display on macOS) only the layout follows. A window the platform makes smaller to keep it on screen is followed by the reference |
//! | `high-contrast` | hold the environment at increased contrast (the capture's other settings kept: reduced motion, no accent); what Aluminium draws turns high contrast, native controls follow only where the platform reads the simulated setting |
//! | `continuous-motion` | not a step: the scene shows something that never stops (a spinner), so it is captured in motion; without it, a window that does not come to rest is `NOT CAPTURED`. Before the first `scene` line it declares this of the example's initial window |
//! | `without-gradients` | not a step: the backend has no `shape_gradients`, so what draws one falls back. Headless only: a native backend has what it has, so name every platform in `headless-only` too |
//! | `headless-only "why" macos windows linux` | not a step: on the platforms named (one or more), the scene is captured headless only. A native run there reports it `skipped`, with the reason, and neither captures nor compares it. For a scene a native backend cannot take yet (a 10,000-row table where the platform composes every row, which hangs rather than failing at a step, so no expected-failure entry can hold it); the work that lifts it removes its platform from the line |
//! | `capture-newest-window` | not a step: the capture is of the window opened last and still open, not of the main window (a Settings window, which GNOME shows as a dialog in the main window instead) |
//! | `wait MS` | let MS milliseconds pass |
//! | `expect-shown "text"` | fail unless some widget shows exactly this text |
//! | `expect-hidden "text"` | fail unless widgets show exactly this text and all of them are hidden (the rows of a collapsed sidebar, which stay mounted) |
//! | `expect-captured "text"` | fail unless the window the capture takes shows exactly this text: says which window that is, where `expect-shown` accepts any |
//! | `expect-at-most W H` | fail unless the content of the window the capture takes is at most W×H points |
//! | `expect-alert "Title"` | fail unless the window shows an alert with this title (an alert is no widget: hold it with `alert hold`) |
//! | `expect-context-menu "Item" …` | fail unless the window shows a context menu with exactly these top-level items (a submenu as `"Title ▸"`; hold it with `context-menu L hold`) |
//! | `expect-absent L` | fail if L matches anything |
//!
//! A locator `L` is `"text"` (the widget showing this text: a label, a
//! button's title, an input's value), `placeholder "text"`, `id name`
//! (a `.test_id()`), `label "name"` (the accessible name, `.a11y_label()`:
//! a themed control or list showing no text of its own), `role default` /
//! `role cancel` / `role destructive` (a dialog's button by its role), or `Kind#n` (the n-th widget of a kind, from 0:
//! `Button#3`, `TextInput#0`, `Slider#1`). Expectations make a scene
//! fail loudly (`NOT CAPTURED`) when the example no longer reaches the
//! state, rather than quietly capturing the wrong thing.

use crate::examples::{self, Example};
use crate::scenario::{AlertResponse, Locator, PointerPress, Scenario};
use aluminium_core::{Key, Modifiers, WidgetKind};
use std::path::{Path, PathBuf};

/// One scene of an example: its initial window (`state: None`) or a
/// named state reached by `steps`.
#[derive(Clone, Debug)]
pub struct Scene {
    pub example: &'static str,
    pub state: Option<String>,
    pub steps: Vec<SceneStep>,
}

/// One parsed step (see the module docs for the syntax).
#[derive(Clone, PartialEq, Debug)]
pub enum SceneStep {
    Click(Locator),
    Toggle(Locator),
    Type(Locator, String),
    Submit(Locator),
    Set(Locator, f64),
    Select(Locator, usize),
    Spin(Locator, bool),
    Focus(Locator),
    Hover(Locator),
    Key(Key),
    Resize(f32, f32),
    KeyWith(Key, Modifiers),
    Menu(Vec<String>),
    /// The search field's placeholder (`""`: the window's only one), and
    /// the text.
    ToolbarSearch(String, String),
    ContextMenu(Locator, Option<Vec<String>>),
    /// Open L's context menu and leave it up (`context-menu L hold`).
    ContextMenuHold(Locator),
    ClickRow(Locator),
    Alert(AlertResponse),
    /// The primary button pressed at a window point and held.
    Press(f32, f32),
    /// Move the window to a display of this backing scale.
    Scale(f32),
    /// Hold the environment at increased contrast
    /// ([`high_contrast_environment`]).
    HighContrast,
    Wait(u64),
    /// The scene never comes to rest ([`Scenario::continuous_motion`]).
    ContinuousMotion,
    /// Capture the window opened last ([`Scenario::capture_newest_window`]).
    CaptureNewestWindow,
    /// Captured headless only on these platforms
    /// ([`crate::conformance::CAPTURED_PLATFORMS`]), for this reason
    /// ([`Scene::headless_only`]).
    HeadlessOnly(String, Vec<String>),
    /// Without `Capabilities::shape_gradients`, headless.
    WithoutGradients,
    ExpectShown(String),
    ExpectHidden(String),
    ExpectCaptured(String),
    ExpectAtMost(f32, f32),
    ExpectAlert(String),
    ExpectContextMenu(Vec<String>),
    /// `expect-cell-line <locator> "<line>"`: some visible line of a cell
    /// grid, without its trailing blanks ([`Step::ExpectCellLine`](crate::Step::ExpectCellLine)).
    ExpectCellLine(Locator, String),
    ExpectAbsent(Locator),
}

impl Scene {
    /// The scene's name before the appearance: `counter` or
    /// `counter.count-2`.
    pub fn name(&self) -> String {
        let short = self.example.strip_suffix("-rs").unwrap_or(self.example);
        match &self.state {
            None => short.to_string(),
            Some(state) => format!("{short}.{state}"),
        }
    }

    /// Why the scene is captured headless only on `platform` (`macos`,
    /// `windows`, `linux`: `headless-only "why" <platform>…`), or `None`:
    /// it is captured natively there too.
    pub fn headless_only(&self, platform: &str) -> Option<&str> {
        self.steps.iter().find_map(|step| match step {
            SceneStep::HeadlessOnly(why, platforms) if platforms.iter().any(|p| p == platform) => {
                Some(why.as_str())
            }
            _ => None,
        })
    }

    /// The scenario: start the example (timers frozen, as for every
    /// example snapshot), then run the steps. The caller adds the
    /// appearance and the capture.
    pub fn scenario(&self) -> Scenario {
        examples::freeze_timers();
        let example = Example::named(self.example);
        apply(
            Scenario::new(self.name(), move || example.app()),
            &self.steps,
        )
    }
}

/// `tests/visual/scenes` in the repository.
pub fn registry_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/visual/scenes")
}

/// Every example's scenes: its initial window, then the states in
/// [`registry_dir`]`/<example>.scenes`, if that file exists.
pub fn all() -> Result<Vec<Scene>, String> {
    load(&registry_dir(), examples::ALL.iter().map(|e| e.name))
}

/// Every scene name the visual run knows, which an expected-failure entry
/// may name: each scene of [`all`] and the polish `settings` scene, with
/// and without its appearance.
pub fn names() -> Result<Vec<String>, String> {
    let mut names = vec!["settings".to_string(), "settings.light".to_string()];
    for scene in all()? {
        let name = scene.name();
        names.extend([format!("{name}.light"), format!("{name}.dark"), name]);
    }
    Ok(names)
}

/// [`all`] over `dir` and the examples named `examples` (package names,
/// `counter-rs`). An error names the file and line: a malformed file, a
/// file for no example, a duplicate scene.
pub fn load(
    dir: &Path,
    examples: impl IntoIterator<Item = &'static str> + Clone,
) -> Result<Vec<Scene>, String> {
    let shorts: Vec<&str> = examples
        .clone()
        .into_iter()
        .map(|e| e.strip_suffix("-rs").unwrap_or(e))
        .collect();
    // A file for an example that does not exist is a mistake (a typo, or
    // a renamed example) that would otherwise silently capture nothing.
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(short) = name.strip_suffix(".scenes") {
                if !shorts.contains(&short) {
                    return Err(format!(
                        "{}: no example {short}-rs (examples: {})",
                        entry.path().display(),
                        shorts.join(", ")
                    ));
                }
            } else if !name.starts_with('.') && !name.ends_with(".md") {
                return Err(format!(
                    "{}: scene files are named <example>.scenes",
                    entry.path().display()
                ));
            }
        }
    }
    let mut all = Vec::new();
    for example in examples {
        let short = example.strip_suffix("-rs").unwrap_or(example);
        let path = dir.join(format!("{short}.scenes"));
        let (initial, states) = match std::fs::read_to_string(&path) {
            Ok(text) => parse_file(&text).map_err(|e| format!("{}:{e}", path.display()))?,
            Err(_) => Default::default(),
        };
        all.push(Scene {
            example,
            state: None,
            steps: initial,
        });
        for (state, steps) in states {
            all.push(Scene {
                example,
                state: Some(state),
                steps,
            });
        }
    }
    Ok(all)
}

/// Parse one `.scenes` file into its named states, in order. An error
/// starts with the line number.
pub fn parse(text: &str) -> Result<Vec<(String, Vec<SceneStep>)>, String> {
    parse_file(text).map(|(_, states)| states)
}

/// A scene file: what it declares of the initial window, and [`parse`]'s
/// named states.
type SceneFile = (Vec<SceneStep>, Vec<(String, Vec<SceneStep>)>);

fn parse_file(text: &str) -> Result<SceneFile, String> {
    let mut initial = Vec::new();
    let mut states: Vec<(String, Vec<SceneStep>)> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let at = |e: String| format!("{}: {e}", index + 1);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let words = tokenize(trimmed).map_err(at)?;
        let mut words = words.into_iter();
        let head = words.next().expect("a non-empty line has a word");
        if head.quoted {
            return Err(at(format!("expected a step, found {:?}", head.text)));
        }
        if head.text == "scene" {
            let name = words
                .next()
                .filter(|w| !w.quoted)
                .ok_or_else(|| at("`scene` needs a name".into()))?
                .text;
            let ok = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !ok || matches!(name.as_str(), "light" | "dark") {
                return Err(at(format!(
                    "scene name {name:?}: lower-case letters, digits and `-`, \
                     not `light` or `dark`"
                )));
            }
            if states.iter().any(|(n, _)| *n == name) {
                return Err(at(format!("scene {name:?} is defined twice")));
            }
            if words.next().is_some() {
                return Err(at("`scene` takes one name".into()));
            }
            states.push((name, Vec::new()));
            continue;
        }
        let rest: Vec<Word> = words.collect();
        let steps = match states.last_mut() {
            Some((_, steps)) => steps,
            // The initial window takes no steps, only the declaration.
            None if head.text == "continuous-motion" => &mut initial,
            None => {
                return Err(at(format!(
                    "`{}` before any `scene <name>` line",
                    head.text
                )))
            }
        };
        steps.push(step(&head.text, &rest).map_err(at)?);
    }
    Ok((initial, states))
}

#[derive(Clone, Debug)]
struct Word {
    text: String,
    quoted: bool,
}

/// Split on whitespace; `"…"` is one word, with `\"` and `\\` escapes.
fn tokenize(line: &str) -> Result<Vec<Word>, String> {
    let mut words = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut text = String::new();
            loop {
                match chars.next() {
                    None => return Err("unterminated string".into()),
                    Some('"') => break,
                    Some('\\') => match chars.next() {
                        Some(e @ ('"' | '\\')) => text.push(e),
                        other => return Err(format!("unknown escape \\{}", other.unwrap_or(' '))),
                    },
                    Some(c) => text.push(c),
                }
            }
            words.push(Word { text, quoted: true });
        } else {
            let mut text = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                if c == '"' {
                    return Err(format!("a quote inside the word {text:?}"));
                }
                text.push(c);
                chars.next();
            }
            words.push(Word {
                text,
                quoted: false,
            });
        }
    }
    Ok(words)
}

/// `steps` added to `s`, as a scene file's block says.
pub fn apply(mut s: Scenario, steps: &[SceneStep]) -> Scenario {
    for step in steps {
        s = match step.clone() {
            SceneStep::Click(l) => s.click(l),
            SceneStep::Toggle(l) => s.toggle(l),
            SceneStep::Type(l, text) => s.type_text(l, text),
            SceneStep::Submit(l) => s.submit(l),
            SceneStep::Set(l, v) => s.set_value(l, v),
            SceneStep::Select(l, i) => s.select(l, i),
            SceneStep::Spin(l, up) => s.spin(l, up),
            SceneStep::Focus(l) => s.focus(l),
            SceneStep::Hover(l) => s.hover(l, true),
            SceneStep::Key(k) => s.key(k),
            SceneStep::KeyWith(k, m) => s.key_with(k, m),
            SceneStep::Menu(path) => {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                s.choose_menu_item(&path)
            }
            SceneStep::ToolbarSearch(placeholder, text) => {
                s.type_in_toolbar_search(&placeholder, &text)
            }
            SceneStep::ContextMenuHold(l) => {
                s.hold_next_context_menu().secondary_click(l, 4.0, 4.0)
            }
            SceneStep::ContextMenu(l, path) => {
                let path: Option<Vec<&str>> = path
                    .as_ref()
                    .map(|p| p.iter().map(String::as_str).collect());
                s.respond_to_next_context_menu(path.as_deref())
                    .secondary_click(l, 4.0, 4.0)
            }
            SceneStep::ClickRow(l) => s.pointer_click(l),
            SceneStep::Alert(response) => s.respond_to_next_alert(response),
            SceneStep::Resize(w, h) => s.resize(w, h),
            // To capture what is pressed.
            SceneStep::Press(x, y) => s.ends_pressed().pointer_down(
                x,
                y,
                PointerPress::new(aluminium_core::PointerButton::Primary),
            ),
            SceneStep::Wait(ms) => s.wait(ms),
            SceneStep::Scale(scale) => s.scale(scale),
            SceneStep::HighContrast => s.simulate_environment(high_contrast_environment()),
            SceneStep::ContinuousMotion => s.continuous_motion(),
            SceneStep::CaptureNewestWindow => s.capture_newest_window(),
            // The runner's to read (`Scene::headless_only`).
            SceneStep::HeadlessOnly(..) => s,
            SceneStep::WithoutGradients => s.with_capabilities(|c| c.shape_gradients = false),
            SceneStep::ExpectShown(text) => s.expect_shown(&text),
            SceneStep::ExpectHidden(text) => s.expect_hidden_text(&text),
            SceneStep::ExpectCaptured(text) => s.expect_captured(&text),
            SceneStep::ExpectAtMost(w, h) => s.expect_captured_at_most(w, h),
            SceneStep::ExpectAlert(title) => s.expect_alert(&title),
            SceneStep::ExpectContextMenu(items) => {
                let items: Vec<&str> = items.iter().map(String::as_str).collect();
                s.expect_context_menu(&items)
            }
            SceneStep::ExpectAbsent(l) => s.expect_absent(l),
            SceneStep::ExpectCellLine(l, line) => s.expect_cell_line(l, &line),
        };
    }
    s
}

/// The environment of a `high-contrast` step: a capture's steady one
/// ([`crate::native::steady_environment`]: reduced motion, no accent
/// override, text at 1x) with increased contrast.
pub fn high_contrast_environment() -> aluminium_core::Environment {
    let mut environment = crate::native::steady_environment();
    environment.increase_contrast = true;
    environment
}

/// The widget kinds a `Kind#n` locator may name.
const KINDS: &[WidgetKind] = &[
    WidgetKind::Label,
    WidgetKind::Button,
    WidgetKind::TextInput,
    WidgetKind::Checkbox,
    WidgetKind::Slider,
    WidgetKind::Scroll,
    WidgetKind::TextArea,
    WidgetKind::Image,
    WidgetKind::ProgressBar,
    WidgetKind::Select,
    WidgetKind::Switch,
    WidgetKind::RadioGroup,
    WidgetKind::NumberInput,
    WidgetKind::Divider,
    WidgetKind::Surface,
    WidgetKind::SecureInput,
    WidgetKind::Shape,
    WidgetKind::SplitView,
    WidgetKind::WebView,
    WidgetKind::LogView,
];

/// A locator at the front of `words`, and how many words it used.
fn locator(words: &[Word]) -> Result<(Locator, usize), String> {
    let first = words.first().ok_or("missing a locator")?;
    if first.quoted {
        return Ok((Locator::text(first.text.clone()), 1));
    }
    let quoted_arg = || {
        words
            .get(1)
            .filter(|w| w.quoted)
            .map(|w| w.text.clone())
            .ok_or_else(|| format!("`{}` needs a quoted string", first.text))
    };
    match first.text.as_str() {
        "placeholder" => Ok((Locator::placeholder(quoted_arg()?), 2)),
        "label" => Ok((Locator::Label(quoted_arg()?), 2)),
        "role" => {
            let role = match words.get(1).map(|w| w.text.as_str()) {
                Some("default") => aluminium_core::ButtonRole::Default,
                Some("cancel") => aluminium_core::ButtonRole::Cancel,
                Some("destructive") => aluminium_core::ButtonRole::Destructive,
                other => {
                    return Err(format!(
                        "`role` takes default, cancel or destructive, not {other:?}"
                    ))
                }
            };
            Ok((Locator::Role(role), 2))
        }
        "id" => {
            let id = words
                .get(1)
                .map(|w| w.text.clone())
                .ok_or("`id` needs a name")?;
            Ok((Locator::test_id(id), 2))
        }
        other => {
            let (kind, n) = other.split_once('#').ok_or_else(|| {
                format!(
                    "{other:?} is not a locator: \"text\", placeholder \"text\", \
                     id name, label \"name\", role default|cancel|destructive or Kind#n"
                )
            })?;
            let kind = KINDS
                .iter()
                .find(|k| format!("{k:?}") == kind)
                .ok_or_else(|| format!("no widget kind {kind:?}"))?;
            let n = n
                .parse::<usize>()
                .map_err(|_| format!("{other:?}: the index after # is a number"))?;
            Ok((Locator::nth(*kind, n), 1))
        }
    }
}

/// `primary+shift`: modifiers joined by `+`.
fn modifiers(names: &str) -> Result<Modifiers, String> {
    names.split('+').try_fold(Modifiers::NONE, |all, name| {
        let m = match name {
            "primary" => Modifiers::PRIMARY,
            "shift" => Modifiers::SHIFT,
            "alt" | "option" => Modifiers::ALT,
            "control" | "ctrl" => Modifiers::CONTROL,
            "meta" | "cmd" | "command" => Modifiers::META,
            other => {
                return Err(format!(
                    "no modifier {other:?}: primary, shift, alt, control or meta"
                ))
            }
        };
        Ok(all | m)
    })
}

fn key(name: &str) -> Result<Key, String> {
    Ok(match name {
        "Enter" => Key::Enter,
        "Tab" => Key::Tab,
        "Space" => Key::Space,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "ArrowLeft" => Key::ArrowLeft,
        "ArrowRight" => Key::ArrowRight,
        "ArrowUp" => Key::ArrowUp,
        "ArrowDown" => Key::ArrowDown,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        f if f.starts_with('F') && f.len() > 1 => match f[1..].parse::<u8>() {
            Ok(n @ 1..=24) => Key::F(n),
            _ => return Err(format!("no key {f:?}")),
        },
        c if c.chars().count() == 1 => Key::Character(c.chars().next().unwrap()),
        other => return Err(format!("no key {other:?}")),
    })
}

fn step(verb: &str, args: &[Word]) -> Result<SceneStep, String> {
    // A step on a locator, with what is left after it.
    let on = || -> Result<(Locator, &[Word]), String> {
        let (l, used) = locator(args)?;
        Ok((l, &args[used..]))
    };
    let none = |rest: &[Word]| -> Result<(), String> {
        match rest.first() {
            None => Ok(()),
            Some(w) => Err(format!("`{verb}`: unexpected {:?}", w.text)),
        }
    };
    let one = |rest: &[Word]| -> Result<String, String> {
        match rest {
            [w] => Ok(w.text.clone()),
            _ => Err(format!("`{verb}` takes one value after the locator")),
        }
    };
    let number = |text: &str| -> Result<f64, String> {
        text.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("`{verb}`: {text:?} is not a number"))
    };
    Ok(match verb {
        "click" | "toggle" | "submit" | "focus" | "hover" | "expect-absent" => {
            let (l, rest) = on()?;
            none(rest)?;
            match verb {
                "click" => SceneStep::Click(l),
                "toggle" => SceneStep::Toggle(l),
                "submit" => SceneStep::Submit(l),
                "focus" => SceneStep::Focus(l),
                "hover" => SceneStep::Hover(l),
                _ => SceneStep::ExpectAbsent(l),
            }
        }
        "type" => {
            let (l, rest) = on()?;
            match rest {
                [w] if w.quoted => SceneStep::Type(l, w.text.clone()),
                _ => return Err("`type` takes a locator and a quoted string".into()),
            }
        }
        "expect-cell-line" => {
            let (l, rest) = on()?;
            match rest {
                [w] if w.quoted => SceneStep::ExpectCellLine(l, w.text.clone()),
                _ => return Err("`expect-cell-line` takes a locator and a quoted line".into()),
            }
        }
        "set" => {
            let (l, rest) = on()?;
            SceneStep::Set(l, number(&one(rest)?)?)
        }
        "select" => {
            let (l, rest) = on()?;
            let i = one(rest)?;
            SceneStep::Select(
                l,
                i.parse()
                    .map_err(|_| format!("`select`: {i:?} is not an index"))?,
            )
        }
        "spin" => {
            let (l, rest) = on()?;
            match one(rest)?.as_str() {
                "up" => SceneStep::Spin(l, true),
                "down" => SceneStep::Spin(l, false),
                other => return Err(format!("`spin`: {other:?} is not up or down")),
            }
        }
        "key" => match args {
            [w] => match w
                .text
                .rsplit_once('+')
                .filter(|(m, k)| !m.is_empty() && !k.is_empty())
            {
                Some((mods, k)) => SceneStep::KeyWith(key(k)?, modifiers(mods)?),
                None => SceneStep::Key(key(&w.text)?),
            },
            _ => return Err("`key` takes one key name".into()),
        },
        "menu" => {
            if args.is_empty() || args.iter().any(|w| !w.quoted) {
                return Err("`menu` takes the item's path as quoted titles".into());
            }
            SceneStep::Menu(args.iter().map(|w| w.text.clone()).collect())
        }
        "toolbar-search" => match args {
            [t] if t.quoted => SceneStep::ToolbarSearch(String::new(), t.text.clone()),
            [p, t] if p.quoted && t.quoted => {
                SceneStep::ToolbarSearch(p.text.clone(), t.text.clone())
            }
            _ => return Err("`toolbar-search` takes \"text\", or \"placeholder\" \"text\"".into()),
        },
        "context-menu" => {
            let (l, rest) = on()?;
            if let [w] = rest {
                if w.text == "hold" && !w.quoted {
                    return Ok(SceneStep::ContextMenuHold(l));
                }
            }
            if rest.iter().any(|w| !w.quoted) {
                return Err("`context-menu`: the item's path is quoted titles".into());
            }
            let path = (!rest.is_empty()).then(|| rest.iter().map(|w| w.text.clone()).collect());
            SceneStep::ContextMenu(l, path)
        }
        "click-row" => {
            let (l, rest) = on()?;
            none(rest)?;
            SceneStep::ClickRow(l)
        }
        "alert" => match args {
            [w] if w.text == "dismiss" && !w.quoted => SceneStep::Alert(AlertResponse::Dismiss),
            [w] if w.text == "hold" && !w.quoted => SceneStep::Alert(AlertResponse::Hold),
            [w] => SceneStep::Alert(AlertResponse::Button(w.text.parse().map_err(|_| {
                format!(
                    "`alert`: {:?} is not a button index, dismiss or hold",
                    w.text
                )
            })?)),
            _ => return Err("`alert` takes a button index, dismiss or hold".into()),
        },
        "expect-at-most" => match args {
            [w, h] => SceneStep::ExpectAtMost(number(&w.text)? as f32, number(&h.text)? as f32),
            _ => return Err("`expect-at-most` takes a width and a height".into()),
        },
        "resize" => match args {
            [w, h] => SceneStep::Resize(number(&w.text)? as f32, number(&h.text)? as f32),
            _ => return Err("`resize` takes a width and a height".into()),
        },
        "press" => match args {
            [x, y] => SceneStep::Press(number(&x.text)? as f32, number(&y.text)? as f32),
            _ => return Err("`press` takes an x and a y in window points".into()),
        },
        "continuous-motion" => {
            none(args)?;
            SceneStep::ContinuousMotion
        }
        "high-contrast" => {
            none(args)?;
            SceneStep::HighContrast
        }
        "scale" => match args {
            [n] => {
                let scale = number(&n.text)? as f32;
                if !(1.0..=4.0).contains(&scale) {
                    return Err(format!(
                        "`scale`: {scale} is not a backing scale from 1 to 4"
                    ));
                }
                SceneStep::Scale(scale)
            }
            _ => return Err("`scale` takes a backing scale".into()),
        },
        "capture-newest-window" => {
            none(args)?;
            SceneStep::CaptureNewestWindow
        }
        "without-gradients" => {
            none(args)?;
            SceneStep::WithoutGradients
        }
        "headless-only" => match args {
            [why, platforms @ ..]
                if why.quoted && !why.text.trim().is_empty() && !platforms.is_empty() =>
            {
                let mut named = Vec::new();
                for p in platforms {
                    let known = crate::conformance::CAPTURED_PLATFORMS.contains(&p.text.as_str());
                    if p.quoted || !known || named.contains(&p.text) {
                        return Err(format!(
                            "`headless-only`: {:?} is not a platform once ({})",
                            p.text,
                            crate::conformance::CAPTURED_PLATFORMS.join(", ")
                        ));
                    }
                    named.push(p.text.clone());
                }
                SceneStep::HeadlessOnly(why.text.clone(), named)
            }
            _ => return Err("`headless-only` takes the reason, quoted, then the platforms".into()),
        },
        "wait" => match args {
            [ms] => SceneStep::Wait(
                ms.text
                    .parse()
                    .map_err(|_| format!("`wait`: {:?} is not milliseconds", ms.text))?,
            ),
            _ => return Err("`wait` takes milliseconds".into()),
        },
        "expect-shown" => match args {
            [w] if w.quoted => SceneStep::ExpectShown(w.text.clone()),
            _ => return Err("`expect-shown` takes a quoted string".into()),
        },
        "expect-hidden" => match args {
            [w] if w.quoted => SceneStep::ExpectHidden(w.text.clone()),
            _ => return Err("`expect-hidden` takes a quoted string".into()),
        },
        "expect-captured" => match args {
            [w] if w.quoted => SceneStep::ExpectCaptured(w.text.clone()),
            _ => return Err("`expect-captured` takes a quoted string".into()),
        },
        "expect-alert" => match args {
            [w] if w.quoted => SceneStep::ExpectAlert(w.text.clone()),
            _ => return Err("`expect-alert` takes a quoted title".into()),
        },
        "expect-context-menu" => match args {
            [] => return Err("`expect-context-menu` takes the menu's items, quoted".into()),
            items if items.iter().all(|w| w.quoted) => {
                SceneStep::ExpectContextMenu(items.iter().map(|w| w.text.clone()).collect())
            }
            _ => return Err("`expect-context-menu` takes quoted items".into()),
        },
        other => return Err(format!("unknown step `{other}`")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registry scene for a capture scene the examples supply
    /// (`examples::capture_scenes`, WS-11B): `<example>` is its
    /// `in-use` scene, `<example>-<state>` its `<state>` scene, and a scene
    /// with no steps is the example's initial window.
    fn registry_name(supplied: &crate::examples::CaptureScene) -> String {
        let (example, state) = supplied
            .name
            .split_once('-')
            .unwrap_or((supplied.name, "in-use"));
        if (supplied.scenario)().steps.is_empty() {
            example.to_string()
        } else {
            format!("{example}.{state}")
        }
    }

    /// Every capture scene WS-11B supplies for the rebuilt examples is in
    /// the registry, and reaches the same window: run headless, both end
    /// with the same tree.
    #[test]
    fn every_supplied_capture_scene_is_in_the_registry() {
        let registry = all().expect("the registry parses");
        for supplied in crate::examples::capture_scenes() {
            let want = registry_name(&supplied);
            let scene = registry
                .iter()
                .find(|s| s.name() == want)
                .unwrap_or_else(|| panic!("{}: no registry scene {want}", supplied.name));
            let end = |scenario: Scenario| {
                let mut target = crate::HeadlessTarget::new(scenario.app());
                crate::run(&scenario, &mut target)
                    .unwrap_or_else(|e| panic!("{}: {e}", scenario.name));
                crate::headless::tree_of(&target.ui).render()
            };
            assert_eq!(
                end(scene.scenario()),
                end((supplied.scenario)()),
                "{want} does not reach {}'s state",
                supplied.name
            );
        }
    }

    #[test]
    fn a_scene_file_parses_into_named_states() {
        let states = parse(
            "# comment\n\
             scene two-items\n  \
               type placeholder \"What needs doing?\" \"Buy \\\"milk\\\"\"\n  \
               submit placeholder \"What needs doing?\"\n  \
               click \"Add\"\n  \
               set Slider#0 255\n  \
               select id picker 2\n  \
               spin NumberInput#0 down\n  \
               key ArrowDown\n  key F12\n  key a\n  \
               resize 480 640\n  wait 100\n  press 20 30\n  \
               expect-shown \"Count: 2\"\n  expect-absent \"Buy milk\"\n\
             scene empty\n",
        )
        .unwrap();
        assert_eq!(states.len(), 2);
        let (name, steps) = &states[0];
        assert_eq!(name, "two-items");
        assert_eq!(
            steps[0],
            SceneStep::Type(
                Locator::placeholder("What needs doing?"),
                "Buy \"milk\"".into()
            )
        );
        assert_eq!(steps[2], SceneStep::Click(Locator::text("Add")));
        assert_eq!(
            steps[3],
            SceneStep::Set(Locator::nth(WidgetKind::Slider, 0), 255.0)
        );
        assert_eq!(steps[4], SceneStep::Select(Locator::test_id("picker"), 2));
        assert_eq!(
            steps[5],
            SceneStep::Spin(Locator::nth(WidgetKind::NumberInput, 0), false)
        );
        assert_eq!(steps[7], SceneStep::Key(Key::F(12)));
        assert_eq!(steps[8], SceneStep::Key(Key::Character('a')));
        assert_eq!(steps[9], SceneStep::Resize(480.0, 640.0));
        assert_eq!(steps[11], SceneStep::Press(20.0, 30.0));
        assert_eq!(steps.len(), 14);
        assert!(states[1].1.is_empty());
    }

    /// A held context menu's items, quoted; nothing else.
    #[test]
    fn expect_context_menu_takes_quoted_items() {
        let states = parse(
            "scene menu\n  context-menu id card hold\n  \
             expect-context-menu \"Rename\" \"Move to ▸\"\n",
        )
        .unwrap();
        assert_eq!(
            states[0].1[1],
            SceneStep::ExpectContextMenu(vec!["Rename".into(), "Move to ▸".into()])
        );
        for bad in ["expect-context-menu", "expect-context-menu Rename"] {
            assert!(parse(&format!("scene s\n  {bad}\n")).is_err(), "{bad}");
        }
    }

    /// A cell grid's line: a locator and one quoted line.
    #[test]
    fn expect_cell_line_takes_a_locator_and_a_quoted_line() {
        let states = parse("scene s\n  expect-cell-line id term \"gallery:~$\"\n").unwrap();
        assert_eq!(
            states[0].1[0],
            SceneStep::ExpectCellLine(Locator::test_id("term"), "gallery:~$".into())
        );
        for bad in [
            "expect-cell-line id term",
            "expect-cell-line id term prompt",
            "expect-cell-line \"prompt\"",
        ] {
            assert!(parse(&format!("scene s\n  {bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn mistakes_name_their_line() {
        for (text, want) in [
            ("click \"x\"", "1: `click` before any `scene"),
            ("scene a\nscene a", "2: scene \"a\" is defined twice"),
            ("scene Light", "1: scene name"),
            ("scene dark", "1: scene name"),
            ("scene a\n  clack \"x\"", "2: unknown step `clack`"),
            ("scene a\n  click Buton#1", "2: no widget kind \"Buton\""),
            ("scene a\n  click Button", "2: \"Button\" is not a locator"),
            ("scene a\n  click \"x", "2: unterminated string"),
            (
                "scene a\n  click \"x\" \"y\"",
                "2: `click`: unexpected \"y\"",
            ),
            (
                "scene a\n  set Slider#0 lots",
                "2: `set`: \"lots\" is not a number",
            ),
            ("scene a\n  key F25", "2: no key \"F25\""),
            ("scene a\n  type \"x\" unquoted", "2: `type` takes"),
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.starts_with(want), "{text:?}: {e}");
        }
    }

    #[test]
    fn every_example_gets_its_initial_window_and_its_files_states() {
        let dir = std::env::temp_dir().join(format!("alu-scenes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("counter.scenes"), "scene two\n  click \"+1\"\n").unwrap();
        let scenes = load(&dir, ["counter-rs", "todo-rs"]).unwrap();
        let names: Vec<String> = scenes.iter().map(Scene::name).collect();
        assert_eq!(names, ["counter", "counter.two", "todo"]);
        // A file for no example is refused, as is a stray file.
        std::fs::write(dir.join("countr.scenes"), "").unwrap();
        let e = load(&dir, ["counter-rs"]).unwrap_err();
        assert!(e.contains("no example countr-rs"), "{e}");
        std::fs::remove_file(dir.join("countr.scenes")).unwrap();
        std::fs::write(dir.join("counter.txt"), "").unwrap();
        assert!(load(&dir, ["counter-rs"]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The notes app's verbs parse into the steps they name.
    #[test]
    fn the_command_verbs_parse() {
        let states = parse(
            "scene commands\n  \
               key primary+shift+f\n  key +\n  \
               menu \"View\" \"Toggle Sidebar\"\n  \
               toolbar-search \"milk\"\n  toolbar-search \"Search\" \"eggs\"\n  \
               context-menu \"beta\" \"Delete\"\n  context-menu id row\n  \
               click-row \"beta\"\n  \
               alert 1\n  alert dismiss\n  click role cancel\n  focus label \"Folders\"\n",
        )
        .unwrap();
        let steps = &states[0].1;
        assert_eq!(
            steps[0],
            SceneStep::KeyWith(Key::Character('f'), Modifiers::PRIMARY | Modifiers::SHIFT)
        );
        assert_eq!(steps[1], SceneStep::Key(Key::Character('+')));
        assert_eq!(
            steps[2],
            SceneStep::Menu(vec!["View".into(), "Toggle Sidebar".into()])
        );
        assert_eq!(
            steps[3],
            SceneStep::ToolbarSearch(String::new(), "milk".into())
        );
        assert_eq!(
            steps[4],
            SceneStep::ToolbarSearch("Search".into(), "eggs".into())
        );
        assert_eq!(
            steps[5],
            SceneStep::ContextMenu(Locator::text("beta"), Some(vec!["Delete".into()]))
        );
        assert_eq!(
            steps[6],
            SceneStep::ContextMenu(Locator::test_id("row"), None)
        );
        assert_eq!(steps[7], SceneStep::ClickRow(Locator::text("beta")));
        assert_eq!(steps[8], SceneStep::Alert(AlertResponse::Button(1)));
        assert_eq!(steps[9], SceneStep::Alert(AlertResponse::Dismiss));
        assert_eq!(
            steps[10],
            SceneStep::Click(Locator::Role(aluminium_core::ButtonRole::Cancel))
        );
        assert_eq!(
            steps[11],
            SceneStep::Focus(Locator::Label("Folders".into()))
        );
        for bad in [
            "key hyper+f",
            "menu View",
            "toolbar-search milk",
            "context-menu \"beta\" Delete",
            "click-row",
            "alert maybe",
        ] {
            assert!(parse(&format!("scene x\n  {bad}\n")).is_err(), "{bad}");
        }
    }

    /// `without-gradients` takes the capability away from the headless
    /// backend, and no words.
    #[test]
    fn a_scene_without_gradients_has_no_gradients() {
        use aluminium_core::prelude::*;
        let gradients = |line: &str| {
            let steps = parse(&format!("scene s\n  {line}\n  wait 1\n")).unwrap();
            apply(Scenario::new("s", App::new), &steps[0].1)
                .reference_capabilities()
                .shape_gradients
        };
        assert!(gradients("wait 1"));
        assert!(!gradients("without-gradients"));
        assert!(parse("scene x\n  without-gradients now\n").is_err());

        // A runner that makes the scene's driver from its app alone is
        // told that the change is not there.
        use crate::{HeadlessDriver, TestDriverExt};
        for (line, right, wrong) in [("without-gradients", true, false), ("wait 1", true, true)] {
            let steps = parse(&format!("scene s\n  {line}\n  wait 1\n")).unwrap();
            let s = apply(Scenario::new("s", App::new), &steps[0].1);
            let of = |driver: HeadlessDriver| s.check_capabilities(driver.capabilities()).is_ok();
            assert_eq!(of(HeadlessDriver::for_scenario(&s)), right, "{line}");
            assert_eq!(of(HeadlessDriver::new(s.app())), wrong, "{line}");
        }
    }

    /// `context-menu L hold` leaves L's menu open, so the capture lists
    /// it; a later armed answer still closes it. Plain `context-menu L`
    /// dismisses it, so the capture shows no menu.
    #[test]
    fn a_held_context_menu_is_captured_open() {
        use crate::{run, HeadlessTarget};
        use aluminium_core::prelude::*;
        use aluminium_core::{Column, Menu, MenuItem, Text};
        fn app() -> App {
            let last = signal(String::from("none"));
            App::new().window(Window::new("Notes", move || {
                Column::new()
                    .child(Text::new("Recipes").context_menu(move || {
                        Menu::new("")
                            .item(MenuItem::new("Rename", move || last.set("rename".into())))
                            .item(MenuItem::new("Delete", || {}))
                    }))
                    .child(Text::dynamic(move || format!("last {}", last.get())))
                    .into()
            }))
        }
        let scene = |text: &str| {
            let steps = parse(&format!("scene s\n  {text}\n")).unwrap();
            apply(Scenario::new("s", app), &steps[0].1).capture("s")
        };
        let report = run(
            &scene("context-menu \"Recipes\" hold"),
            &mut HeadlessTarget::new(app()),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            report.captures[0]
                .layout
                .contains("context menu [\"Rename\", \"Delete\"]"),
            "{}",
            report.captures[0].layout
        );
        // The visual harness runs headless through a driver: the menu
        // reaches its capture too.
        let report = run(
            &scene("context-menu \"Recipes\" hold"),
            &mut crate::DriverTarget::new(crate::HeadlessDriver::new(app()), app()),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            report.captures[0]
                .layout
                .contains("context menu [\"Rename\", \"Delete\"]"),
            "{}",
            report.captures[0].layout
        );
        let report = run(
            &scene("context-menu \"Recipes\""),
            &mut HeadlessTarget::new(app()),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(!report.captures[0].layout.contains("context menu"));
        let answered = scene("context-menu \"Recipes\" hold")
            .respond_to_next_context_menu(Some(&["Rename"]))
            .key(aluminium_core::Key::Tab)
            .expect_shown("last rename");
        run(&answered, &mut HeadlessTarget::new(app())).unwrap_or_else(|e| panic!("{e}"));
    }

    /// `headless-only "why"` marks its scene with the reason, takes nothing
    /// else, and leaves the scenario's steps as they are.
    #[test]
    fn headless_only_marks_the_scene_with_its_reason() {
        let states = parse(
            "scene a\n  headless-only \"no native table yet\" macos linux\n  wait 1\nscene b\n  wait 1\n",
        )
        .unwrap();
        let scene = |(name, steps): &(String, Vec<SceneStep>)| Scene {
            example: "x-rs",
            state: Some(name.clone()),
            steps: steps.clone(),
        };
        assert_eq!(
            scene(&states[0]).headless_only("macos"),
            Some("no native table yet")
        );
        assert_eq!(
            scene(&states[0]).headless_only("linux"),
            Some("no native table yet")
        );
        assert_eq!(scene(&states[0]).headless_only("windows"), None);
        assert_eq!(scene(&states[1]).headless_only("macos"), None);
        let a = apply(Scenario::new("a", aluminium_core::App::new), &states[0].1);
        let b = apply(Scenario::new("b", aluminium_core::App::new), &states[1].1);
        assert_eq!(a.steps.len(), b.steps.len());
        for bad in [
            "headless-only",
            "headless-only \"why\"",
            "headless-only why macos",
            "headless-only \"\" macos",
            "headless-only \"a\" \"macos\"",
            "headless-only \"a\" ios",
            "headless-only \"a\" macos macos",
        ] {
            assert!(parse(&format!("scene a\n  {bad}\n")).is_err(), "{bad}");
        }
    }

    /// `continuous-motion` belongs to the scene it stands in, or, before the
    /// first, to the initial window, which takes nothing else.
    #[test]
    fn continuous_motion_is_declared_per_scene() {
        let dir = std::env::temp_dir().join(format!("alu-scenes-motion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let moving = |text: &str| {
            std::fs::write(dir.join("a.scenes"), text).unwrap();
            let scenes = load(&dir, ["a-rs"]).unwrap();
            let moves = |s: &Scene| s.steps.contains(&SceneStep::ContinuousMotion);
            scenes.iter().map(moves).collect::<Vec<_>>()
        };
        assert_eq!(
            moving("scene b\n  continuous-motion\nscene c\n  wait 1\n"),
            [false, true, false]
        );
        assert_eq!(
            moving("continuous-motion\nscene b\n  wait 1\n"),
            [true, false]
        );
        let _ = std::fs::remove_dir_all(&dir);
        let error = parse("wait 1\n").unwrap_err();
        assert!(error.contains("before any `scene"), "{error}");
        assert!(parse("scene b\n  continuous-motion 2\n").is_err());
    }

    /// `scale N` takes a backing scale from 1 to 4, and the window is laid
    /// out at it; `high-contrast` takes nothing, and the app sees increased
    /// contrast with the capture's other settings (reduced motion) kept.
    #[test]
    fn scale_and_high_contrast_steps() {
        use crate::{run, HeadlessTarget};
        use aluminium_core::prelude::*;
        assert_eq!(
            parse("scene s\n  scale 2\n  high-contrast\n").unwrap()[0].1,
            [SceneStep::Scale(2.0), SceneStep::HighContrast]
        );
        for bad in [
            "scale",
            "scale 0.5",
            "scale 9",
            "scale x",
            "scale 2 3",
            "high-contrast 1",
        ] {
            assert!(parse(&format!("scene s\n  {bad}\n")).is_err(), "{bad}");
        }
        fn app() -> App {
            App::new().window(Window::new("Main", || {
                let environment = use_environment();
                Column::new()
                    .child(Text::new("Always"))
                    .child(show(
                        move || environment().increase_contrast && environment().reduce_motion,
                        || Text::new("Contrast").into(),
                    ))
                    .into()
            }))
        }
        let layout = |text: &str| {
            let steps = parse(text).unwrap();
            let scenario = apply(Scenario::new("s", app), &steps[0].1).capture("s");
            let report = run(&scenario, &mut HeadlessTarget::new(app())).unwrap();
            report.captures[0].layout.clone()
        };
        assert!(!layout("scene s\n  wait 1\n").contains("Contrast"));
        assert!(layout("scene s\n  high-contrast\n").contains("Contrast"));
        let steps = parse("scene s\n  scale 2\n").unwrap();
        let mut target = HeadlessTarget::new(app());
        run(&apply(Scenario::new("s", app), &steps[0].1), &mut target).unwrap();
        assert_eq!(target.ui.windows[&aluminium_core::WindowId(1)].scale, 2.0);
    }

    /// `capture-newest-window` captures the window the scene opened; without
    /// it, or once that window is closed, the main one.
    #[test]
    fn a_scene_captures_the_window_it_opened() {
        use crate::{run, HeadlessTarget};
        use aluminium_core::prelude::*;
        use aluminium_core::runtime::{open_window, WindowHandle};
        use std::{cell::RefCell, rc::Rc};
        fn app() -> App {
            App::new().window(Window::new("Main", || {
                Button::new("Open")
                    .on_click(|| {
                        let opened: Rc<RefCell<Option<WindowHandle>>> = Rc::default();
                        let handle = opened.clone();
                        let window = Window::new("Second", move || {
                            let handle = handle.clone();
                            Button::new("Close")
                                .on_click(move || {
                                    if let Some(window) = handle.borrow().as_ref() {
                                        window.close();
                                    }
                                })
                                .into()
                        });
                        *opened.borrow_mut() = Some(open_window(window));
                    })
                    .into()
            }))
        }
        let layout = |text: &str| {
            let steps = parse(text).unwrap();
            let scenario = apply(Scenario::new("s", app), &steps[0].1).capture("s");
            let report = run(&scenario, &mut HeadlessTarget::new(app())).unwrap();
            report.captures[0].layout.clone()
        };
        let second = layout("scene s\n  capture-newest-window\n  click \"Open\"\n");
        assert!(second.contains("Second"), "{second}");
        for text in [
            "scene s\n  click \"Open\"\n",
            "scene s\n  capture-newest-window\n  click \"Open\"\n  click \"Close\"\n",
        ] {
            let main = layout(text);
            assert!(main.contains("Main"), "{main}");
        }
    }

    /// `alert hold` leaves the next alert up for `expect-alert` and the
    /// capture, which lists it; a later `alert N` answers it. Without the
    /// hold the alert is answered at once, so `expect-alert` fails.
    #[test]
    fn a_held_alert_is_expected_and_captured() {
        use crate::{run, HeadlessTarget, RecordingTarget};
        use aluminium_core::prelude::*;
        use aluminium_core::{show_alert, AlertButton, AlertOptions, Column, Text};
        fn app() -> App {
            let answer = signal(String::from("none"));
            App::new().window(Window::new("Settings", move || {
                Column::new()
                    .child(Button::new("Reset All Settings…").on_click(move || {
                        show_alert(
                            AlertOptions::new("Reset all settings?")
                                .button(AlertButton::new("Reset").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                            move |button| answer.set(format!("{button:?}")),
                        );
                    }))
                    .child(Text::dynamic(move || format!("answer {}", answer.get())))
                    .into()
            }))
        }
        let held = parse(
            "scene reset\n  alert hold\n  click \"Reset All Settings…\"\n  expect-alert \"Reset all settings?\"\n",
        )
        .unwrap();
        let scenario = apply(Scenario::new("reset", app), &held[0].1).capture("reset");
        let mut target = HeadlessTarget::new(app());
        let report = run(&scenario, &mut target).unwrap_or_else(|e| panic!("{e}"));
        assert!(
            report.captures[0]
                .layout
                .contains("alert \"Reset all settings?\""),
            "{}",
            report.captures[0].layout
        );
        let mut recorder = RecordingTarget::new(app());
        run(&scenario, &mut recorder).unwrap_or_else(|e| panic!("{e}"));
        // Answered later: the held alert completes with the armed button.
        let answered = apply(Scenario::new("reset", app), &held[0].1)
            .respond_to_next_alert(AlertResponse::Button(1))
            .key(aluminium_core::Key::Tab)
            .expect_shown("answer Some(1)");
        run(&answered, &mut HeadlessTarget::new(app())).unwrap_or_else(|e| panic!("{e}"));
        let unheld = parse(
            "scene reset\n  click \"Reset All Settings…\"\n  expect-alert \"Reset all settings?\"\n",
        )
        .unwrap();
        let scenario = apply(Scenario::new("reset", app), &unheld[0].1);
        let error = run(&scenario, &mut HeadlessTarget::new(app())).unwrap_err();
        assert!(error.message.contains("expected an alert"), "{error}");
    }

    /// The verbs do what they say on the headless reference: a shortcut
    /// with a modifier, a menu item, the toolbar's only search field, a
    /// list row's context menu, and a list row clicked by its title
    /// (rows take pointer events, so `click` on the title would not
    /// select it).
    #[test]
    fn the_command_verbs_drive_an_app() {
        use crate::{run, HeadlessTarget};
        use aluminium_core::prelude::*;
        fn app() -> App {
            let last = signal(String::from("none"));
            let selected = signal(None::<u32>);
            App::new()
                .window(
                    Window::new("Notes", move || {
                        Column::new()
                            .child(Text::dynamic(move || {
                                format!("last {} selected {:?}", last.get(), selected.get())
                            }))
                            .child(
                                Button::new("Keep editing")
                                    .role(ButtonRole::Cancel)
                                    .on_click(move || last.set("cancel".into())),
                            )
                            .child(
                                Button::new("Find")
                                    .shortcut(Shortcut::new(
                                        Key::Character('f'),
                                        Modifiers::PRIMARY | Modifiers::SHIFT,
                                    ))
                                    .on_click(move || last.set("find".into())),
                            )
                            .child(
                                List::new(
                                    || vec![(1u32, "alpha"), (2, "beta")],
                                    |row| row.0,
                                    |row| ListRow::new(row.1),
                                )
                                .label("Notes")
                                .selection(selected)
                                .context_menu(move |ids| {
                                    Menu::new("").item(MenuItem::new("Delete", move || {
                                        last.set(format!("delete {ids:?}"))
                                    }))
                                }),
                            )
                            .into()
                    })
                    .style(WindowStyle::Unified)
                    .size(400.0, 300.0)
                    .toolbar(move || {
                        Toolbar::new().item(
                            ToolbarItem::search("Search notes")
                                .on_change(move |t| last.set(format!("search {t}"))),
                        )
                    }),
                )
                .menu_bar(move || {
                    MenuBar::new().menu(
                        Menu::new("View").item(MenuItem::new("Toggle Sidebar", move || {
                            last.set("sidebar".into())
                        })),
                    )
                })
        }
        let steps = &parse(
            "scene notes\n  \
               key primary+shift+f\n  expect-shown \"last find selected None\"\n  \
               menu \"View\" \"Toggle Sidebar\"\n  expect-shown \"last sidebar selected None\"\n  \
               toolbar-search \"milk\"\n  expect-shown \"last search milk selected None\"\n  \
               click-row \"beta\"\n  expect-shown \"last search milk selected Some(2)\"\n  \
               context-menu \"alpha\" \"Delete\"\n  expect-shown \"last delete [1] selected Some(1)\"\n  \
               click role cancel\n  expect-shown \"last cancel selected Some(1)\"\n",
        )
        .unwrap()[0]
            .1;
        let scenario = apply(Scenario::new("notes", app), steps);
        run(&scenario, &mut HeadlessTarget::for_scenario(&scenario)).unwrap();
    }

    /// The committed registry parses, and names only real examples.
    #[test]
    fn the_committed_registry_loads() {
        let scenes = all().unwrap();
        for example in examples::ALL {
            assert!(
                scenes
                    .iter()
                    .any(|s| s.example == example.name && s.state.is_none()),
                "{} has no initial scene",
                example.name
            );
        }
    }
}
