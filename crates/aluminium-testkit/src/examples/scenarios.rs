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
        // The rebuilt gallery (WS-11 C1): a sidebar app. Pages are chosen
        // by clicking their sidebar row; cells are found by test id.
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
            .click("Forms")
            .type_text(Locator::test_id("forms.email.error"), "not-an-email")
            .expect_shown("Enter a valid email address.")
            .snapshot("forms-error")
            .click("Dialogs")
            .click(Locator::test_id("dialogs.dialog"))
            .expect_shown("New Project")
            .type_text(Locator::placeholder("Untitled"), "Atlas")
            .click("Create")
            .expect_text(Locator::test_id("dialogs.dialog.result"), "Created “Atlas”")
            .choose_menu_item(&["View", "Dark"])
            .click("Layout")
            .toggle(Locator::test_id("layout.metrics.toggle"))
            .snapshot("layout-metrics")
            // Below 600 pt the sidebar collapses and the page is kept.
            // 400 pt tall is the gallery's minimum.
            .resize(480.0, 400.0)
            .expect_shown("Show Sidebar")
            .snapshot("compact"),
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
