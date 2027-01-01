//! After a dialog, a field has the focus again as it had it: what was
//! selected, and the caret, so that the next letter does not replace all.

use std::cell::RefCell;

use aluminium_core::components::shell::{Alert, AlertAction, Dialog, DialogHandle};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::AlertBehavior;
use aluminium_core::{open_file_dialog, FileDialogOptions, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2_app_kit::{NSAccessibility, NSTextInputClient, NSTextView, NSWindow};
use objc2_foundation::NSRange;

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "dialog_focus::a_field_has_its_selection_after_a_dialog",
        after_a_dialog,
    ),
    (
        "dialog_focus::a_number_and_a_dialogs_field_have_it_too",
        number_and_nested,
    ),
    (
        "dialog_focus::a_field_has_its_selection_after_a_popover",
        after_a_popover,
    ),
    (
        "dialog_focus::where_the_user_or_the_app_goes_appkit_selects",
        elsewhere,
    ),
    (
        "dialog_focus::a_text_set_meanwhile_has_the_caret_at_its_end",
        another_text,
    ),
    (
        "dialog_focus::undo_and_a_composition_are_as_they_were",
        undo_and_composition,
    ),
];

const KINDS: [WidgetKind; 3] = [
    WidgetKind::TextInput,
    WidgetKind::SecureInput,
    WidgetKind::TextArea,
];
/// What opens, and the ways it closes.
const OPENS: [(&str, &[&str]); 6] = [
    ("Form", &["Escape", "Return", "button", "app"]),
    ("Question", &["Escape", "Return", "button", "app"]),
    ("Form twice", &["Escape"]),
    ("Alert", &["Escape", "Return", "button"]),
    ("App alert", &["Escape", "button"]),
    ("File", &["itself"]),
];

/// The key of the menu item with which the app closes its dialogs.
const CLOSE: Key = Key::F(9);

thread_local! {
    static OPEN: RefCell<Vec<DialogHandle>> = const { RefCell::new(Vec::new()) };
}

fn actions(dialog: Dialog) -> Dialog {
    let dialog = dialog.action(AlertAction::default("Ok"));
    dialog.action(AlertAction::cancel())
}

fn open(what: &str) {
    let form = || actions(Dialog::new("Form", TextInput::new));
    let keep = |handle| OPEN.with(|open| open.borrow_mut().push(handle));
    match what {
        "Form" => keep(form().show()),
        "Question" => keep(actions(Dialog::new("Sure?", || Text::new("Really"))).show()),
        "Form twice" => {
            keep(form().show());
            keep(form().show());
        }
        "File" => open_file_dialog(FileDialogOptions::default(), |_| ()),
        alert => {
            let blocks = match alert {
                "Alert" => AlertBehavior::Block,
                _ => AlertBehavior::BlockApp,
            };
            let alert = Alert::new("Sure?").behavior(blocks);
            let alert = alert.action(AlertAction::default("Ok"));
            alert.action(AlertAction::cancel()).show();
        }
    }
}

struct Form {
    driver: MacosTestDriver,
    window: Retained<NSWindow>,
    field: WidgetId,
    value: Signal<String>,
}

fn form(kind: WidgetKind) -> Form {
    let value = signal(String::new());
    let content = move || {
        let field: View = match kind {
            WidgetKind::TextInput => TextInput::new().bind(value).into(),
            WidgetKind::SecureInput => SecureInput::new().bind(value).into(),
            _ => TextArea::new().bind(value).height(60.0).into(),
        };
        let all = Column::new().child(field);
        let opens = OPENS.iter().enumerate();
        opens
            .fold(all, |all, (n, (what, _))| {
                let key = Shortcut::new(Key::F(n as u8 + 2), Modifiers::NONE);
                let button = Button::new(format!("Open {what}"));
                all.child(button.shortcut(key).on_click(move || open(what)))
            })
            .into()
    };
    let bar = || {
        let close = MenuItem::new("Close", || {
            for dialog in OPEN.take() {
                dialog.close();
            }
        });
        let close = close.shortcut(Shortcut::new(CLOSE, Modifiers::NONE));
        MenuBar::new().menu(Menu::new("Test").item(close))
    };
    let window = Window::new("Fields", content).size(500.0, 480.0);
    let app = App::new().window(window).menu_bar(bar);
    let mut driver = driver(app);
    let window = make_key(&mut driver, WindowId(1));
    let field = only(&driver, kind);
    Form {
        driver,
        window,
        field,
        value,
    }
}

impl Form {
    fn key(&mut self, key: Key) {
        let pressed = self.driver.key_press(WindowId(1), key, Modifiers::NONE);
        pressed.expect("the key");
        self.driver.pump(SETTLE);
    }

    /// The text view that has the focus: a field's editor, or the area.
    fn editor(&self) -> Option<Retained<NSTextView>> {
        self.window.firstResponder()?.downcast::<NSTextView>().ok()
    }

    fn open(&mut self, what: &str, by: &str) {
        match by {
            "key" => {
                let n = OPENS.iter().position(|(w, _)| *w == what).unwrap();
                self.key(Key::F(n as u8 + 2));
            }
            _ => {
                // AppKit's buttons take no focus from a click.
                let button = find_text(&self.driver, &format!("Open {what}"));
                self.driver.perform(button, NativeAction::Click);
                self.driver.pump(SETTLE);
            }
        }
    }

    fn close(&mut self, what: &str, how: &str) {
        match how {
            // Armed before.
            _ if what.contains("lert") || what == "File" => {}
            "app" => self.key(CLOSE),
            "button" => {
                let ok = find_text(&self.driver, "Ok");
                self.driver.perform(ok, NativeAction::Click);
            }
            "Return" => self.key(Key::Enter),
            _ => {
                if what == "Form twice" {
                    self.key(Key::Escape);
                }
                self.key(Key::Escape);
            }
        }
        self.driver.pump(SETTLE);
        self.driver.pump(SETTLE);
    }

    fn arm(&mut self, what: &str, how: &str) {
        match (what, how) {
            ("File", _) => {
                let armed = self.driver.respond_to_next_file_dialog(None);
                armed.expect("the answer");
            }
            (alert, "Escape") if alert.contains("lert") => self.driver.respond_to_next_alert(None),
            (alert, "button") if alert.contains("lert") => {
                self.driver.respond_to_next_alert(Some(0));
            }
            (alert, _) if alert.contains("lert") => {
                self.driver.respond_to_next_alert_with_key(Key::Enter);
            }
            _ => {}
        }
    }
}

fn after_a_dialog() {
    let mut wrong = Vec::new();
    for kind in KINDS {
        let mut on = form(kind);
        for (what, ways) in OPENS {
            for (n, way) in ways.iter().enumerate() {
                // By either, which has no part in how it closes.
                let by = if n % 2 == 0 { "key" } else { "button" };
                for range in [NSRange::new(2, 4), NSRange::new(4, 0)] {
                    on.value.set("a kept text".into());
                    on.driver.pump(SETTLE);
                    on.driver.perform(on.field, NativeAction::Focus);
                    on.driver.pump(SETTLE);
                    on.editor()
                        .expect("the field's editor")
                        .setSelectedRange(range);
                    on.arm(what, way);
                    on.open(what, by);
                    on.close(what, way);
                    let after = on.editor().map(|editor| editor.selectedRange());
                    if after != Some(range) {
                        wrong.push(format!(
                            "{kind:?}, {what} by {by}, {way}: {range:?} -> {after:?}"
                        ));
                    }
                }
            }
        }
    }
    for line in &wrong {
        println!("WRONG {line}");
    }
    assert!(wrong.is_empty(), "{} wrong", wrong.len());
}

/// Fields by name, and what opens over them by key: F2 a dialog, F3 a dialog
/// with a field over what is there, F4 a popover at "first", F5 to F8
/// ask for "first", "second" and the popover's two, F9 closes the last.
struct Fields {
    driver: MacosTestDriver,
    window: Retained<NSWindow>,
    first: Signal<String>,
}

fn fields() -> Fields {
    thread_local!(static CLOSE_LAST: RefCell<Vec<Box<dyn Fn()>>> = const { RefCell::new(Vec::new()) });
    CLOSE_LAST.take();
    let first = signal("a kept text".to_string());
    let moves = signal(0);
    let asks: [FocusHandle; 4] = std::array::from_fn(|_| FocusHandle::new());
    let [at, second, ..] = asks.clone();
    let named =
        |name: &'static str, text: Signal<String>| TextInput::new().a11y_label(name).bind(text);
    let keep = |close: Box<dyn Fn()>| CLOSE_LAST.with(|all| all.borrow_mut().push(close));
    let dialog = move |name: &'static str| {
        // What the app does as the focus leaves is a batch of its own.
        let inside = move || {
            let field = named(name, signal("in a dialog".to_string()));
            field.on_focus(move |_| moves.update(|n| *n += 1))
        };
        let shown = actions(Dialog::new("Over", inside)).show();
        keep(Box::new(move || shown.close()));
    };
    let popover = move |asks: &[FocusHandle; 4]| {
        let [anchor, _, panel, more] = asks.clone();
        let inside = move || {
            let field = named("panel", signal("in a panel".to_string()));
            let other = named("more", signal("more".to_string()));
            let all = Column::new().child(field.focus_handle(&panel));
            all.child(other.focus_handle(&more)).into()
        };
        let shown = Popover::new(inside).anchor(&anchor).show();
        keep(Box::new(move || shown.close()));
    };
    let for_button = asks.clone();
    let content = move || {
        let of = |text: &str| signal(text.to_string());
        Column::new()
            .child(named("first", first).focus_handle(&at))
            .child(named("second", of("other")).focus_handle(&second))
            .child(NumberInput::new(0.0, 9999.0).value(|| 1234.0))
            .child(Text::dynamic(move || moves.get().to_string()))
            .child(Button::new("Dialog").on_click(move || dialog("one")))
            .child(Button::new("Popover").on_click({
                let asks = for_button.clone();
                move || popover(&asks)
            }))
            .into()
    };
    let bar = move || {
        let all = asks.clone();
        let item = |title: &str, key, act: Box<dyn Fn()>| {
            MenuItem::new(title, act).shortcut(Shortcut::new(Key::F(key), Modifiers::NONE))
        };
        let close = || {
            if let Some(close) = CLOSE_LAST.with(|all| all.borrow_mut().pop()) {
                close();
            }
        };
        let menu = Menu::new("Test")
            .item(item("Dialog", 2, Box::new(move || dialog("one"))))
            .item(item("Over it", 3, Box::new(move || dialog("two"))))
            .item(item("Popover", 4, Box::new(move || popover(&all))))
            .item(item("Close", 9, Box::new(close)));
        let menu = (5..).zip(asks.clone()).fold(menu, |menu, (key, field)| {
            menu.item(item("Ask", key, Box::new(move || field.focus())))
        });
        MenuBar::new().menu(menu)
    };
    let window = Window::new("Fields", content).size(500.0, 480.0);
    let mut driver = driver(App::new().window(window).menu_bar(bar));
    let window = make_key(&mut driver, WindowId(1));
    Fields {
        driver,
        window,
        first,
    }
}

impl Fields {
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let pressed = self.driver.key_press(WindowId(1), key, modifiers);
        pressed.expect("the key");
        self.driver.pump(SETTLE);
    }

    fn f(&mut self, n: u8) {
        self.key(Key::F(n), Modifiers::NONE);
    }

    fn named(&self, name: &str) -> WidgetId {
        let named = |id: &WidgetId| {
            let label = self
                .driver
                .input_view(*id)
                .and_then(|v| v.accessibilityLabel());
            label.is_some_and(|label| label.to_string() == name)
        };
        let all = self.driver.widget_ids();
        all.into_iter().find(named).expect("the field")
    }

    /// Give `id` the focus, and select `from` and `len` in it.
    fn select(&mut self, id: WidgetId, from: usize, len: usize) {
        self.driver.perform(id, NativeAction::Focus);
        self.driver.pump(SETTLE);
        self.editor().setSelectedRange(NSRange::new(from, len));
    }

    fn editor(&self) -> Retained<NSTextView> {
        let first = self.window.firstResponder().expect("the focus");
        first.downcast::<NSTextView>().expect("a field's editor")
    }

    /// What has the focus, and what is selected in it.
    #[track_caller]
    fn expect(&self, id: WidgetId, from: usize, len: usize) {
        assert!(self.driver.snapshot(id).expect("it").focused, "the focus");
        assert_eq!(self.editor().selectedRange(), NSRange::new(from, len));
    }
}

/// A number's text; and the field of a dialog behind a second one, while the
/// window's own waits behind both.
fn number_and_nested() {
    let mut on = fields();
    let number = only(&on.driver, WidgetKind::NumberInput);
    let first = on.named("first");
    for (field, from, len) in [(number, 1, 2), (first, 2, 4)] {
        on.select(field, from, len);
        on.f(2);
        let inside = on.named("one");
        on.select(inside, 3, 2);
        on.f(3);
        let over = on.named("two");
        on.select(over, 1, 1);
        on.key(Key::Escape, Modifiers::NONE);
        on.expect(inside, 3, 2);
        on.f(9);
        on.f(9);
        on.expect(field, from, len);
    }
}

fn after_a_popover() {
    let mut on = fields();
    let first = on.named("first");
    for closes in ["Escape", "app"] {
        for (from, len) in [(2, 4), (4, 0)] {
            on.select(first, from, len);
            on.f(4);
            let panel = on.named("panel");
            on.select(panel, 3, 2);
            match closes {
                "Escape" => on.key(Key::Escape, Modifiers::NONE),
                _ => on.f(9),
            }
            on.expect(first, from, len);
        }
    }
}

/// A field the user or the app goes to has all selected, as AppKit does it;
/// also the one that a dialog, closed since, took the focus from.
fn elsewhere() {
    let mut on = fields();
    let (first, second) = (on.named("first"), on.named("second"));
    on.select(first, 2, 4);
    on.key(Key::Tab, Modifiers::NONE);
    on.expect(second, 0, 5);
    on.key(Key::Tab, Modifiers::SHIFT);
    on.expect(first, 0, 11);

    for over in [2, 4] {
        // The app asks for another meanwhile, or as soon as it has closed.
        on.select(first, 2, 4);
        on.f(over);
        let inside = on.named(if over == 2 { "one" } else { "panel" });
        on.select(inside, 1, 1);
        if over == 2 {
            on.f(6);
            on.f(9);
        } else {
            on.driver.perform(second, NativeAction::Focus);
            on.f(9);
        }
        on.expect(second, 0, 5);
        on.f(5);
        on.expect(first, 0, 11);
    }

    // From one field of the panel to the next.
    on.select(first, 2, 4);
    on.f(4);
    let panel = on.named("panel");
    on.select(panel, 1, 1);
    on.f(8);
    on.f(7);
    on.expect(panel, 0, 10);
    // To the window's by the user, and on from there.
    on.driver.perform(first, NativeAction::Focus);
    on.f(6);
    on.f(5);
    on.expect(first, 0, 11);
    on.f(9);

    // To and from the panel by the user: the field is where they left it.
    on.select(first, 2, 4);
    on.f(4);
    let panel = on.named("panel");
    on.select(panel, 1, 1);
    on.driver.perform(first, NativeAction::Focus);
    on.driver.pump(SETTLE);
    on.editor().setSelectedRange(NSRange::new(7, 1));
    on.f(9);
    on.expect(first, 7, 1);
}

fn another_text() {
    let mut on = fields();
    let first = on.named("first");
    for over in [2, 4] {
        on.first.set("a kept text".into());
        on.driver.pump(SETTLE);
        on.select(first, 2, 4);
        on.f(over);
        let inside = on.named(if over == 2 { "one" } else { "panel" });
        on.select(inside, 1, 1);
        on.first.set("another text".into());
        on.driver.pump(SETTLE);
        on.f(9);
        on.expect(first, 12, 0);
    }
}

/// What is written after is one edit, which Undo takes back to what was there.
/// A composition under way as the dialog comes is committed, its caret kept.
fn undo_and_composition() {
    let mut on = fields();
    let first = on.named("first");
    for over in [2, 4] {
        on.first.set("a kept text".into());
        on.driver.pump(SETTLE);
        on.select(first, 2, 4);
        on.f(over);
        on.f(9);
        on.expect(first, 2, 4);
        on.key(Key::Character('x'), Modifiers::NONE);
        assert_eq!(on.first.get_untracked(), "a x text");
        on.key(Key::Character('z'), Modifiers::PRIMARY);
        assert_eq!(on.first.get_untracked(), "a kept text");

        on.select(first, 11, 0);
        on.driver
            .compose_text(first, "a kept text\u{306b}")
            .unwrap();
        // By a button: the input method has the keys.
        let open = if over == 2 { "Dialog" } else { "Popover" };
        let open = find_text(&on.driver, open);
        on.driver.perform(open, NativeAction::Click);
        on.driver.pump(SETTLE);
        on.f(9);
        assert_eq!(on.driver.marked_text(first), None);
        assert_eq!(on.first.get_untracked(), "a kept text\u{306b}");
        on.expect(first, 12, 0);
    }
}
