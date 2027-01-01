//! Once a menu of the window has closed, typing goes on where it was.

use crate::harness::Case;
use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::protocol::MenuRole;
use aluminium_core::view::WebView;
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
const WAIT: Duration = Duration::from_secs(20);

pub const CASES: &[Case] = &[
    ("typing_goes_on_after_a_menu", typing_goes_on),
    (
        "typing_goes_on_after_a_context_menu",
        typing_goes_on_after_context,
    ),
    ("a_menu_command_may_move_the_focus", a_command_moves_it),
    ("a_dialog_over_an_open_menu_has_the_focus", a_dialog_over_it),
    ("a_choice_in_a_select_leaves_it_the_focus", a_select),
    ("no_focus_before_a_menu_is_none_after", none_before),
    ("the_next_menu_keeps_the_focus", the_next_menu),
];

struct Menus {
    driver: GtkTestDriver,
    first: WidgetId,
    second: WidgetId,
    /// What the items and the grid's program heard.
    heard: Rc<RefCell<Vec<String>>>,
}

/// Two fields, a grid and, where there are pages, one with a field; and two
/// menus.
fn menus() -> Menus {
    let heard: Rc<RefCell<Vec<String>>> = Rc::default();
    let (chosen, program) = (heard.clone(), heard.clone());
    let other = FocusHandle::new();
    let (bound, anchor) = (other.clone(), other.clone());
    let window = move || {
        let size = GridSize::Fixed {
            columns: 20,
            rows: 3,
        };
        let program = program.clone();
        let grid = CellGrid::new(&CellGridHandle::new())
            .label("console")
            .size(size)
            .on_input(move |input| {
                if let CellInput::Text(text) = input {
                    program.borrow_mut().push(format!("grid {text}"));
                }
            });
        let item = || MenuItem::new("Do", || ());
        let here = Text::new("Here").context_menu(move || Menu::new("Here").item(item()));
        let all = Column::new()
            .child(here)
            .child(TextInput::new())
            .child(TextInput::new().focus_handle(&bound))
            .child(grid)
            .child(Select::new(["One", "Two"]))
            .child(Button::new("Ask").on_click(ask));
        if !cfg!(feature = "webkit") {
            return all.into();
        }
        let page = "data:text/html,<input id=f style='width:200px;height:30px'>";
        all.child(WebView::new(page).height(100.0)).into()
    };
    let app = App::new()
        .window(Window::new("Focus", window).size(480.0, 420.0))
        .menu_bar(move || {
            let (chosen, other) = (chosen.clone(), other.clone());
            let mark = MenuItem::new("Mark", move || chosen.borrow_mut().push("mark".into()));
            let edit = Menu::new("Edit").item(mark);
            let edit = edit.item(MenuItem::role(MenuRole::SelectAll));
            let ask = MenuItem::new("Ask", ask);
            let go = Menu::new("Go").item(MenuItem::new("Other", move || other.focus()));
            let at = anchor.clone();
            let panel = MenuItem::new("Panel", move || {
                let panel = Popover::new(|| TextInput::new().into());
                panel.anchor(&at).show();
            });
            MenuBar::new().menu(edit).menu(go.item(ask).item(panel))
        });
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let fields = of(&driver, WidgetKind::TextInput);
    let (first, second) = (fields[0], fields[1]);
    for field in [first, second] {
        driver.perform(field, NativeAction::SetText("abcd".into()));
    }
    Menus {
        driver,
        first,
        second,
        heard,
    }
}

/// Open a dialog with a field.
fn ask() {
    let dialog = Dialog::new("Name", TextInput::new);
    dialog.action(AlertAction::cancel()).show();
}

fn of(driver: &GtkTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    let all = driver.widgets().into_iter().filter(|(_, k)| *k == kind);
    all.map(|(id, _)| id).collect()
}

impl Menus {
    fn focus(&self) -> Option<gtk4::Widget> {
        gtk4::prelude::RootExt::focus(&self.driver.window(MAIN).expect("the window"))
    }

    fn press(&mut self, x: f32, y: f32) {
        let press = PointerPress::new(PointerButton::Primary);
        self.driver.pointer_down(MAIN, x, y, press).expect("down");
        self.driver.pointer_up(MAIN, x, y, press).expect("up");
        self.driver.pump(SETTLE);
    }

    fn choose(&mut self, path: &[&str]) {
        self.driver.choose_menu_item(MAIN, path).expect("the menu");
        self.driver.pump(SETTLE);
    }

    fn typed(&mut self, text: &str) {
        self.driver.type_text(MAIN, text);
        self.driver.pump(SETTLE);
    }

    fn text(&self, field: WidgetId) -> String {
        let field = self.driver.snapshot(field).expect("the field");
        field.text.unwrap_or_default()
    }

    /// Focus the first field, with "bc" of its "abcd" selected.
    fn focus_first(&mut self) {
        let field = self.first;
        self.driver
            .perform(field, NativeAction::SetText("abcd".into()));
        self.driver.perform(field, NativeAction::Focus);
        self.driver.pump(SETTLE);
        let focus = self.focus().and_downcast::<gtk4::Text>();
        focus.expect("the field's text").select_region(1, 3);
    }

    /// Choose an item, or close the menu in another way.
    fn close(&mut self, how: &str) {
        match how {
            "Escape" => {
                self.choose(&["Edit"]);
                // libadwaita's menus are one within another.
                for _ in 0..2 {
                    self.driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
                    self.driver.pump(SETTLE);
                }
            }
            "a press outside" => {
                self.choose(&["Edit"]);
                self.press(470.0, 350.0);
            }
            item => self.choose(&["Edit", item]),
        }
    }
}

/// However the menu closes: the next letter arrives in the field, whose
/// selection is as it was, the grid and the page.
fn typing_goes_on() {
    let mut w = menus();
    for how in ["Mark", "Select All", "Escape", "a press outside"] {
        w.focus_first();
        w.close(how);
        w.typed("x");
        let want = if how == "Select All" { "x" } else { "axd" };
        assert_eq!(w.text(w.first), want, "the field after {how}");

        let grid = of(&w.driver, WidgetKind::CellGrid)[0];
        w.driver.perform(grid, NativeAction::Focus);
        w.driver.pump(SETTLE);
        w.heard.borrow_mut().clear();
        w.close(how);
        w.typed("x");
        let heard = w.heard.take();
        assert_eq!(heard.last().unwrap(), "grid x", "the grid after {how}");

        for page in of(&w.driver, WidgetKind::WebView) {
            let at = w.driver.frame(page).expect("the page");
            w.press(at.x + 30.0, at.y + 20.0);
            let mut read = |script: &str| w.driver.evaluate_js(page, script, WAIT);
            read("document.getElementById('f').value = ''").expect("the page");
            w.close(how);
            w.typed("x");
            let text = w
                .driver
                .evaluate_js(page, "document.getElementById('f').value", WAIT);
            assert_eq!(text.as_deref(), Ok("x"), "the page after {how}");
        }
    }
}

/// As much for a context menu of something that takes no focus.
fn typing_goes_on_after_context() {
    let mut w = menus();
    let label = of(&w.driver, WidgetKind::Label)[0];
    for choose in [true, false] {
        w.focus_first();
        w.driver.secondary_click(label).expect("the click");
        w.driver.pump(SETTLE);
        assert!(w.driver.context_menu().is_some(), "the menu is open");
        let closed = match choose {
            true => w.driver.choose_context_menu_item(&["Do"]),
            false => w.driver.dismiss_context_menu(),
        };
        closed.expect("the menu");
        w.driver.pump(SETTLE);
        w.typed("x");
        assert_eq!(w.text(w.first), "axd", "an item chosen: {choose}");
    }
}

/// What the item does comes last: another field, a dialog, which gives the
/// focus back when it closes, or a panel.
fn a_command_moves_it() {
    let mut w = menus();
    w.focus_first();
    w.choose(&["Go", "Other"]);
    w.typed("x");
    assert_eq!(w.text(w.first), "abcd");
    assert!(w.text(w.second).contains('x'), "the field asked for");

    w.focus_first();
    w.choose(&["Go", "Ask"]);
    w.typed("y");
    assert_eq!(w.text(w.first), "abcd", "behind the dialog");
    let fields = of(&w.driver, WidgetKind::TextInput);
    assert_eq!(fields.len(), 3, "the dialog's too");
    assert_eq!(w.text(fields[2]), "y", "in the dialog");
    w.driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
    w.driver.pump(SETTLE);
    w.typed("x");
    assert!(w.text(w.first).contains('x'), "once it has closed");

    w.focus_first();
    w.choose(&["Go", "Panel"]);
    w.typed("y");
    assert_eq!(w.text(w.first), "abcd", "beside the panel");
    let fields = of(&w.driver, WidgetKind::TextInput);
    assert_eq!(fields.len(), 3, "the panel's too");
    let inside = w.driver.native_widget(fields[2]).expect("its field");
    let focus = w.focus().expect("the focus");
    assert!(inside.is_ancestor(&focus), "the panel has it: {focus:?}");
}

/// A dialog opened while a menu is open: once the menu has closed, the focus
/// is the dialog's, not the field's behind it.
fn a_dialog_over_it() {
    for context in [false, true] {
        let mut w = menus();
        w.focus_first();
        if context {
            let label = of(&w.driver, WidgetKind::Label)[0];
            w.driver.secondary_click(label).expect("the click");
            w.driver.pump(SETTLE);
        } else {
            w.choose(&["Edit"]);
        }
        let button = of(&w.driver, WidgetKind::Button)[0];
        w.driver.perform(button, NativeAction::Click);
        w.driver.pump(SETTLE);
        // Where the menu is still up, the keys are its own until it closes.
        w.typed("y");
        let inside = of(&w.driver, WidgetKind::TextInput)[2];
        if w.text(inside).is_empty() {
            w.driver.key_press(MAIN, Key::Escape, Modifiers::NONE);
            w.driver.pump(SETTLE);
            w.typed("y");
        }
        assert_eq!(w.text(inside), "y", "in it, context: {context}");
        assert_eq!(w.text(w.first), "abcd", "behind it, context: {context}");
    }
}

/// The list of a select is no menu: the focus stays with the select.
fn a_select() {
    let mut w = menus();
    w.focus_first();
    let select = of(&w.driver, WidgetKind::Select)[0];
    let select = w.driver.native_widget(select).expect("the select");
    let (across, down) = (select.width() as f32 / 2.0, select.height() as f32);
    for y in [down / 2.0, down * 1.7] {
        let moved = w.driver.pointer_move_over(&select, across, y);
        moved.expect("the pointer");
        for pressed in [true, false] {
            w.driver.pointer_button(1, pressed).expect("the button");
        }
        w.driver.pump(SETTLE);
        let focus = w.focus().expect("the focus");
        assert!(focus.is_ancestor(&select), "the select has it: {focus:?}");
    }
}

fn none_before() {
    let mut w = menus();
    let window = w.driver.window(MAIN).expect("the window");
    gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    w.driver.pump(SETTLE);
    for how in ["Mark", "Escape"] {
        w.close(how);
        assert_eq!(w.focus(), None, "after {how}");
    }
    assert_eq!(w.heard.take(), ["mark"]);
}

/// From one menu of the bar to the next: the keys stay with the menus.
fn the_next_menu() {
    let mut w = menus();
    w.focus_first();
    if cfg!(feature = "libadwaita") {
        // One menu, no bar.
        return;
    }
    w.choose(&["Edit"]);
    w.driver.key_press(MAIN, Key::ArrowRight, Modifiers::NONE);
    w.driver.pump(SETTLE);
    let focus = w.focus().expect("the focus");
    let bar = focus.ancestor(gtk4::PopoverMenuBar::static_type());
    assert!(bar.is_some(), "the focus left the bar: {focus:?}");
    for key in [Key::ArrowDown, Key::Enter] {
        w.driver.key_press(MAIN, key, Modifiers::NONE);
        w.driver.pump(SETTLE);
    }
    w.typed("x");
    let moved = w.text(w.second).contains('x') || of(&w.driver, WidgetKind::TextInput).len() == 3;
    assert!(moved, "no item of the second menu was chosen");
    assert_eq!(w.text(w.first), "abcd");
}
