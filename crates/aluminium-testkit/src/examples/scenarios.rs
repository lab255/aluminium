//! One scenario per Rust example. The scenarios use only locators and
//! actions a native driver also supports, so WS-7 Phase B can replay them
//! against each backend.

use super::Example;
use crate::scenario::{AlertResponse, Expect, Locator, Scenario};
use aluminium_core::{Key, WidgetKind as K};

/// The scenario for `example`: its bespoke one, or, for an example nobody
/// has written one for yet, [`default_scenario`]. A new example is
/// therefore covered (init stream, initial tree, layout) as soon as it
/// exists; a bespoke scenario adds interaction coverage.
pub fn scenario(example: Example) -> Scenario {
    bespoke_scenario(example).unwrap_or_else(|| default_scenario(example))
}

/// The scenario for an example without a bespoke one: snapshot the
/// initial tree. Its mutation golden then holds the full init stream.
pub fn default_scenario(example: Example) -> Scenario {
    Scenario::new(example.name, move || example.app()).snapshot("initial")
}

/// The hand-written scenario for `example`, if there is one.
pub fn bespoke_scenario(example: Example) -> Option<Scenario> {
    let s = Scenario::new(example.name, move || example.app());
    let label = |i| Locator::nth(K::Label, i);
    let input = |i| Locator::nth(K::TextInput, i);
    let display = || Locator::test_id("display");
    Some(match example.name {
        "counter-rs" => s
            .expect("Reset", Expect::Enabled(false))
            .click("+1")
            .click("+1")
            .expect_text(label(0), "2")
            .expect("Reset", Expect::Enabled(true))
            .click("−1")
            .expect_text(label(0), "1")
            .snapshot("count-1")
            // The same commands from the menu bar.
            .choose_menu_item(&["Count", "Increment"])
            .expect_text(label(0), "2")
            .choose_menu_item(&["Count", "Reset"])
            .expect_text(label(0), "0")
            .expect("Reset", Expect::Enabled(false)),
        // The keys are themed buttons (clickable surfaces) with test ids;
        // the display is a label with one.
        "calc-rs" => s
            .click(key("7"))
            .click(key("+"))
            .click(key("5"))
            .click(key("="))
            .expect_text(display(), "12")
            .click(key("×"))
            .expect_text(Locator::test_id("pending"), "12 ×")
            .click(key("2"))
            .click(key("="))
            .expect_text(display(), "24")
            .click(key("÷"))
            .click(key("0"))
            .click(key("="))
            .expect_text(display(), "Error")
            .snapshot("divide-by-zero")
            .click(key("C"))
            .expect_text(display(), "0"),
        // Coral is #FF7F50; web safe snaps it to #FF6666; red at 0 is a
        // custom mix.
        "colors-rs" => s
            .click("Coral")
            .expect_shown("#FF7F50")
            .snapshot("coral")
            .toggle(Locator::nth(K::Switch, 0))
            .expect(Locator::nth(K::Switch, 0), Expect::Checked(true))
            .expect_shown("#FF6666")
            .set_value(Locator::nth(K::Slider, 0), 0.0)
            .expect_shown("#006666")
            .snapshot("web-safe-custom"),
        // The list is the window's first surface; the keyboard selects in
        // it (Home: the first row, John Doe, sorted by surname).
        "crud-rs" => s
            .expect_shown("No Contact Selected")
            .type_text(Locator::placeholder("Filter by surname"), "Muster")
            .expect_absent("John Doe")
            .snapshot("filtered")
            .type_text(Locator::placeholder("Filter by surname"), "")
            .click("New Contact")
            .type_text(Locator::placeholder("Name"), "Ada")
            .type_text(Locator::placeholder("Surname"), "Lovelace")
            .expect("Create", Expect::Enabled(true))
            .click("Create")
            .expect("Create", Expect::Enabled(false))
            .snapshot("created")
            .focus(Locator::nth(K::Surface, 0))
            .key(Key::Home)
            .expect_text(Locator::placeholder("Name"), "John")
            // A filter that hides the selected contact leaves the editor
            // with no contact, not a new-contact draft of it (which Create
            // would duplicate).
            .type_text(Locator::placeholder("Filter by surname"), "Muster")
            .expect_shown("No Contact Selected")
            .expect_absent("Create")
            .type_text(Locator::placeholder("Filter by surname"), "")
            .focus(Locator::nth(K::Surface, 0))
            .key(Key::Home)
            .expect_text(Locator::placeholder("Name"), "John")
            .expect("Delete…", Expect::Enabled(true))
            // Escape answers the confirmation with Cancel: the contact
            // stays, and Delete… is usable again.
            .respond_to_next_alert(AlertResponse::Key(Key::Escape))
            .click("Delete…")
            .expect_shown("John Doe")
            .expect("Delete…", Expect::Enabled(true))
            // Delete deletes, on every backend.
            .respond_to_next_alert(AlertResponse::Button(0))
            .click("Delete…")
            .expect_absent("John Doe")
            .expect_shown("No Contact Selected")
            .snapshot("deleted")
            // Last, as not every driver can type into an alert: the
            // destructive button is never the default, so Return leaves
            // the confirmation up (Delete… waits for its answer, and the
            // contact stays); Escape then answers it with Cancel.
            .focus(Locator::nth(K::Surface, 0))
            .key(Key::Home)
            .expect_text(Locator::placeholder("Name"), "Emil")
            .respond_to_next_alert(AlertResponse::Key(Key::Enter))
            .click("Delete…")
            .expect("Delete…", Expect::Enabled(false))
            .expect_shown("Emil Hans")
            .respond_to_next_alert(AlertResponse::Key(Key::Escape))
            .expect("Delete…", Expect::Enabled(true))
            .expect_shown("Emil Hans"),
        // The rebuilt gallery (WS-11 C1): a sidebar app opening on its
        // Controls page, whose cells are found by test id. The other pages
        // are not reached here: a sidebar row selects on a pointer press or
        // a key, which the recorder does not model on themed list rows, so
        // gallery-rs's own tests (shell, a11y, polish) drive every page.
        "gallery-rs" => s
            .expect_shown("Buttons")
            .toggle(Locator::test_id("controls.checkbox-off.rest"))
            .expect(
                Locator::test_id("controls.checkbox-off.rest"),
                Expect::Checked(true),
            )
            .type_text(Locator::test_id("controls.text-field.rest"), "Ada")
            .expect_text(Locator::test_id("controls.text-field.rest"), "Ada")
            .set_value(Locator::test_id("controls.slider.rest"), 0.8)
            .select(Locator::test_id("controls.select.rest"), 2)
            .snapshot("controls")
            .choose_menu_item(&["View", "Dark"])
            .snapshot("dark")
            // Below 600 pt the sidebar collapses and the page is kept.
            // 400 pt tall is the gallery's minimum. The toggle that shows
            // the sidebar again is the shell toolbar's item (WS-10B2),
            // which a scenario does not find.
            .resize(480.0, 400.0)
            .expect_shown("Buttons")
            .snapshot("compact"),
        "temperature-rs" => s
            .type_text(input(0), "100")
            .expect_text(input(1), "212")
            .type_text(input(1), "32")
            .expect_text(input(0), "0")
            .click("−40°")
            .snapshot("minus-forty")
            .type_text(input(0), "abc")
            .expect_shown("Not a number. Fahrenheit keeps its last value.")
            .expect_text(input(1), "-40")
            .snapshot("invalid"),
        // The cells are clickable surfaces with test ids, row-major.
        "tictactoe-rs" => s
            .click(cell(0))
            .click(cell(3))
            .click(cell(1))
            .click(cell(4))
            .click(cell(2))
            .expect_shown("X wins")
            .snapshot("x-wins")
            .click("New Round")
            .expect_shown("O to move")
            .expect_absent("X wins"),
        // The kit playground (WS-11 Phase C4): the window is the platform
        // default, so the preset picker is a native pop-up; the parameter
        // form's controls carry `kit.<key>` test ids. Sorbet, then a custom
        // accent (the kit becomes Custom), then dark, then back to
        // Aluminium.
        "theme-rs" => s
            // The 1100x720 default does not fit a 1024x768 CI display
            // (macOS runners clamp it to 1024x594 of content, Windows to
            // 1028x720). 960x560 is above the 720x520 minimum and fits.
            .resize(960.0, 560.0)
            .snapshot("aluminium")
            .select(Locator::test_id("kit.preset"), 2)
            .expect(Locator::test_id("kit.name"), Expect::Text("Sorbet".into()))
            .snapshot("sorbet")
            .type_text(Locator::test_id("kit.accent"), "#D6336C")
            .expect(Locator::test_id("kit.preset"), Expect::Selected(5))
            .focus(Locator::test_id("kit.appearance"))
            .key(Key::End)
            .snapshot("custom-dark")
            .select(Locator::test_id("kit.preset"), 0)
            .expect(
                Locator::test_id("kit.name"),
                Expect::Text("Aluminium".into()),
            )
            .snapshot("aluminium-dark"),
        "todo-rs" => s
            .expect_shown("Nothing to Do")
            .type_text(Locator::placeholder("What needs doing?"), "Buy milk")
            .submit(Locator::placeholder("What needs doing?"))
            .type_text(Locator::placeholder("What needs doing?"), "Walk")
            .click("Add")
            .snapshot("two-todos")
            .toggle(Locator::nth(K::Checkbox, 0))
            .expect(Locator::nth(K::Checkbox, 0), Expect::Checked(true))
            .click("Clear Completed")
            .expect_absent("Buy milk")
            .expect_shown("Cleared 1 completed todo")
            .snapshot("cleared")
            .click("Undo")
            .expect_shown("Buy milk")
            .expect_absent("Cleared 1 completed todo"),
        _ => return None,
    })
}

/// A named state of an example's window, for a visual snapshot
/// (`DESIGN_SYSTEM.md` §9.2): its scenario drives the example there from
/// launch, using only steps a native driver supports. The visual runner
/// adds the appearance and the capture.
#[derive(Clone, Copy)]
pub struct CaptureScene {
    /// The scene's name, `<example>` or `<example>-<state>`.
    pub name: &'static str,
    /// Builds the scenario that reaches the state.
    pub scenario: fn() -> Scenario,
}

/// A calculator key, by its test id.
fn key(k: &str) -> Locator {
    Locator::test_id(format!("key-{k}"))
}

/// A tic-tac-toe cell, by its test id (row-major).
fn cell(i: usize) -> Locator {
    Locator::test_id(format!("cell-{i}"))
}

/// The todo entry field.
fn todo() -> Locator {
    Locator::placeholder("What needs doing?")
}

fn launch(name: &'static str, example: &'static str) -> Scenario {
    let example = Example::named(example);
    Scenario::new(name, move || example.app())
}

/// The capture scenes of the seven small examples (WS-11 Phase B), for the
/// visual snapshots to take in light and dark: each example as it opens or
/// in use, and the states its design calls for (an error, a result, an
/// empty list, the compact layout).
pub fn capture_scenes() -> Vec<CaptureScene> {
    vec![
        CaptureScene {
            name: "counter",
            scenario: || {
                launch("counter", "counter-rs")
                    .click("+1")
                    .click("+1")
                    .click("+1")
            },
        },
        CaptureScene {
            name: "temperature",
            scenario: || {
                launch("temperature", "temperature-rs")
                    .type_text(Locator::nth(K::TextInput, 0), "100")
            },
        },
        CaptureScene {
            name: "temperature-error",
            scenario: || {
                launch("temperature-error", "temperature-rs")
                    .click("−40°")
                    .type_text(Locator::nth(K::TextInput, 0), "abc")
            },
        },
        CaptureScene {
            name: "colors",
            scenario: || launch("colors", "colors-rs"),
        },
        CaptureScene {
            name: "calc",
            scenario: || {
                launch("calc", "calc-rs")
                    .click(key("7"))
                    .click(key("×"))
                    .click(key("6"))
            },
        },
        CaptureScene {
            name: "tictactoe",
            scenario: || {
                launch("tictactoe", "tictactoe-rs")
                    .click(cell(4))
                    .click(cell(0))
                    .click(cell(2))
            },
        },
        CaptureScene {
            name: "tictactoe-won",
            scenario: || {
                launch("tictactoe-won", "tictactoe-rs")
                    .click(cell(0))
                    .click(cell(3))
                    .click(cell(1))
                    .click(cell(4))
                    .click(cell(2))
            },
        },
        CaptureScene {
            name: "todo-empty",
            scenario: || launch("todo-empty", "todo-rs"),
        },
        CaptureScene {
            name: "todo",
            scenario: || {
                launch("todo", "todo-rs")
                    .type_text(todo(), "Buy milk")
                    .submit(todo())
                    .type_text(todo(), "Walk the dog")
                    .submit(todo())
                    .type_text(todo(), "Call the plumber")
                    .submit(todo())
                    .toggle(Locator::nth(K::Checkbox, 0))
            },
        },
        CaptureScene {
            name: "crud",
            scenario: || {
                launch("crud", "crud-rs")
                    .focus(Locator::nth(K::Surface, 0))
                    .key(Key::Home)
            },
        },
        CaptureScene {
            name: "crud-compact",
            // Below the compact breakpoint the list sits above the form.
            scenario: || launch("crud-compact", "crud-rs").resize(360.0, 440.0),
        },
    ]
}
