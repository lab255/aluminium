//! One scenario per Rust example. The scenarios use only locators and
//! actions a native driver also supports, so WS-7 Phase B can replay them
//! against each backend.

use super::Example;
use crate::scenario::{Expect, Locator, Scenario};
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
    let button = |i| Locator::nth(K::Button, i);
    let input = |i| Locator::nth(K::TextInput, i);
    Some(match example.name {
        "counter-rs" => s
            .expect("Reset", Expect::Enabled(false))
            .click("+1")
            .click("+1")
            .expect_text(label(0), "Count: 2")
            .expect("Reset", Expect::Enabled(true))
            .click("−1")
            .expect_text(label(0), "Count: 1")
            .snapshot("count-1")
            .click("Reset")
            .expect_text(label(0), "Count: 0")
            .expect("Reset", Expect::Enabled(false)),
        "calc-rs" => s
            .click("7")
            .click("+")
            .click("5")
            .click("=")
            .expect_text(label(0), "12")
            .click("×")
            .click("2")
            .click("=")
            .expect_text(label(0), "24")
            .click("÷")
            .click(button(17)) // the "0" key; the display also reads "0"
            .click("=")
            .snapshot("divide-by-zero")
            .click("C")
            .expect_text(label(0), "0"),
        "colors-rs" => s
            .click("Coral")
            .snapshot("coral")
            .toggle("Web safe")
            .expect("Web safe", Expect::Checked(true))
            .set_value(Locator::nth(K::Slider, 0), 255.0)
            .expect_text(label(1), "255")
            .snapshot("web-safe-red"),
        "crud-rs" => s
            .type_text(Locator::placeholder("Surname prefix"), "Muster")
            .expect_absent("   Doe, John")
            .snapshot("filtered")
            .type_text(Locator::placeholder("Surname prefix"), "")
            .type_text(Locator::placeholder("Name"), "Ada")
            .type_text(Locator::placeholder("Surname"), "Lovelace")
            .expect("Create", Expect::Enabled(true))
            .click("Create")
            .snapshot("created")
            .click("   Doe, John")
            .expect("Delete", Expect::Enabled(true))
            .click("Delete")
            .expect_absent("   Doe, John")
            .snapshot("deleted"),
        "gallery-rs" => s
            .click("Click me")
            .expect_shown("1 clicks")
            .toggle("I have read the fine print")
            .expect("Continue", Expect::Enabled(true))
            .type_text(Locator::placeholder("Type your name…"), "Ada")
            .submit(Locator::placeholder("Type your name…"))
            .expect_shown("Hello, Ada!")
            .expect_shown("Enter pressed 1 time(s)")
            .set_value(Locator::nth(K::Slider, 0), 80.0)
            .select(Locator::nth(K::Select, 0), 1)
            .toggle(Locator::nth(K::Switch, 0))
            .select(Locator::nth(K::RadioGroup, 0), 2)
            .spin(Locator::nth(K::NumberInput, 0), true)
            .snapshot("interacted")
            // Below 600 pt the sections stack. 640 pt tall fits a
            // 1024x768 CI display (macOS runners clamp a 700 pt window to
            // 677 pt of content).
            .resize(480.0, 640.0)
            .snapshot("stacked"),
        "temperature-rs" => s
            .type_text(input(0), "100")
            .expect_text(input(1), "212")
            .type_text(input(1), "32")
            .expect_text(input(0), "0")
            .click("-40°")
            .snapshot("minus-forty"),
        "tictactoe-rs" => s
            .click(button(0))
            .click(button(3))
            .click(button(1))
            .click(button(4))
            .click(button(2))
            .snapshot("x-wins")
            .click("New round")
            .expect_text(button(0), ""),
        // The pickers start on Aluminium, whose kit draws controls in the
        // themed tier, so they are themed pop-up buttons (a surface with
        // the PopUpButton role), picked from with the keyboard: arrows
        // step, Home and End jump. The accent swatch describes its
        // resolved colour: the rose accent is #D6336C in light and #FF78A0
        // in dark.
        "theme-rs" => s
            .snapshot("aluminium")
            // Aluminium (1) to Aluminium, rose (2).
            .focus(Locator::test_id("theme-picker"))
            .key(Key::ArrowDown)
            .expect_shown("#D6336C")
            .snapshot("rose")
            // Follow system (0) to Dark (2).
            .focus(Locator::test_id("appearance-picker"))
            .key(Key::End)
            .expect_shown("#FF78A0")
            .snapshot("rose-dark")
            // Back to System (0).
            .focus(Locator::test_id("theme-picker"))
            .key(Key::Home)
            .expect_absent("#FF78A0")
            .snapshot("system-dark"),
        "todo-rs" => s
            .type_text(Locator::placeholder("What needs doing?"), "Buy milk")
            .submit(Locator::placeholder("What needs doing?"))
            .type_text(Locator::placeholder("What needs doing?"), "Walk")
            .click("Add")
            .snapshot("two-todos")
            .toggle("Buy milk")
            .click("Clear completed")
            .expect_absent("Buy milk")
            .snapshot("cleared"),
        _ => return None,
    })
}
