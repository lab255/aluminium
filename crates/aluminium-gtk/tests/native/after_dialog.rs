//! After a dialog or a popover, a field has the focus again as it had it: what was
//! selected, and the caret, so that the next letter does not replace all.

use crate::harness::Case;
use aluminium_core::components::shell::{Alert, AlertAction, Dialog, DialogHandle};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::view::{ModalOverlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{open_file_dialog, FileDialogOptions, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::time::{Duration, Instant};

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(40);
/// What opens, each with a key and a button, and the ways it closes.
const OPENS: [(&str, &[&str]); 9] = [
    ("Form", &["Escape", "Return", "button", "outside", "app"]),
    (
        "Question",
        &["Escape", "Return", "button", "outside", "app"],
    ),
    // Its field has a text, and all of that selected.
    ("Rename", &["Escape", "button"]),
    ("Form twice", &["Escape", "Return"]),
    ("Alert", &["Escape", "Return", "button"]),
    ("Panel", &["Escape", "outside", "app"]),
    ("Filled panel", &["Escape", "outside", "app"]),
    ("File", &["cancel"]),
    ("File scripted", &["itself"]),
];

thread_local! {
    static OPEN: RefCell<Vec<Box<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

pub const CASES: &[Case] = &[
    ("a_text_field_has_its_selection_after_a_dialog", || {
        after_a_dialog(WidgetKind::TextInput)
    }),
    ("a_password_field_has_its_selection_after_a_dialog", || {
        after_a_dialog(WidgetKind::SecureInput)
    }),
    ("a_text_area_has_its_selection_after_a_dialog", || {
        after_a_dialog(WidgetKind::TextArea)
    }),
    ("a_number_has_its_selection_after_a_dialog", a_number),
    (
        "a_dialog_that_gets_its_field_later_gives_the_selection_back",
        a_late_field,
    ),
    (
        "what_the_app_does_to_a_field_while_a_dialog_is_up",
        the_app_writes,
    ),
    (
        "the_app_may_move_the_focus_while_a_dialog_is_up",
        the_app_moves_it,
    ),
];

fn actions(dialog: Dialog) -> Dialog {
    let dialog = dialog.action(AlertAction::default("Ok"));
    dialog.action(AlertAction::cancel())
}

fn open(what: &str) {
    let form = || actions(Dialog::new("Form", TextInput::new));
    let keep = |dialog: DialogHandle| {
        OPEN.with(|open| open.borrow_mut().push(Box::new(move || dialog.close())))
    };
    let panel = |content: fn() -> View| {
        let shown = Popover::new(content).show();
        OPEN.with(|open| open.borrow_mut().push(Box::new(move || shown.close())))
    };
    match what {
        "Form" => keep(form().show()),
        "Panel" => panel(|| Text::new("Really").into()),
        "Filled panel" => panel(|| {
            let name = signal("a name".to_string());
            TextInput::new().bind(name).into()
        }),
        "Rename" => {
            let name = signal("a name".to_string());
            keep(actions(Dialog::new("Rename", move || TextInput::new().bind(name))).show())
        }
        "Question" => keep(actions(Dialog::new("Sure?", || Text::new("Really"))).show()),
        "Form twice" => {
            keep(form().show());
            keep(form().show());
        }
        "File" | "File scripted" => open_file_dialog(FileDialogOptions::default(), |_| ()),
        _ => {
            let alert = Alert::new("Sure?").action(AlertAction::default("Ok"));
            alert.action(AlertAction::cancel()).show();
        }
    }
}

struct Form {
    driver: GtkTestDriver,
    field: WidgetId,
    value: Signal<String>,
    /// A second field, with "other".
    other: FocusHandle,
}

fn form(kind: WidgetKind) -> Form {
    let value = signal(String::new());
    let other = FocusHandle::new();
    let bound = other.clone();
    let window = move || {
        let field: View = match kind {
            WidgetKind::TextInput => TextInput::new().bind(value).into(),
            WidgetKind::SecureInput => SecureInput::new().bind(value).into(),
            _ => TextArea::new().bind(value).height(60.0).into(),
        };
        let second = TextInput::new().bind(signal("other".to_string()));
        let all = Column::new().child(field);
        let all = all.child(second.focus_handle(&bound));
        let opens = OPENS.iter().map(|(what, _)| what);
        opens
            .fold(all, |all, what| {
                all.child(Button::new(*what).on_click(move || open(what)))
            })
            .into()
    };
    let app = App::new()
        .window(Window::new("Fields", window).size(500.0, 480.0))
        .menu_bar(|| {
            let key = |n: usize| Shortcut::new(Key::F(n as u8 + 2), Modifiers::NONE);
            let close = MenuItem::new("Close", || {
                for close in OPEN.take() {
                    close();
                }
            });
            let menu = Menu::new("Test").item(close.shortcut(key(OPENS.len())));
            let opens = OPENS.iter().enumerate();
            let menu = opens.fold(menu, |menu, (n, (what, _))| {
                menu.item(MenuItem::new(*what, move || open(what)).shortcut(key(n)))
            });
            MenuBar::new().menu(menu)
        });
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let field = of(&driver, kind)[0];
    Form {
        driver,
        field,
        value,
        other,
    }
}

fn of(driver: &GtkTestDriver, kind: WidgetKind) -> Vec<WidgetId> {
    let all = driver.widgets().into_iter().filter(|(_, k)| *k == kind);
    all.map(|(id, _)| id).collect()
}

impl Form {
    /// Pump until `done`, for some seconds at most; whether it is.
    fn until(&mut self, done: impl Fn(&Self) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while !done(self) && Instant::now() < end {
            self.driver.pump(Duration::from_millis(10));
        }
        done(self)
    }

    /// The field has the focus, and this of "a kept text" selected.
    fn start(&mut self, anchor: i32, caret: i32) {
        self.value.set("a kept text".into());
        self.driver.perform(self.field, NativeAction::Focus);
        assert!(self.until(|on| on.focused() == Some(on.view())));
        self.select(anchor, caret);
    }

    fn key(&mut self, key: Key) {
        self.driver.key_press(MAIN, key, Modifiers::NONE);
        self.driver.pump(SETTLE);
    }

    fn view(&self) -> gtk4::Widget {
        let root = self.driver.native_widget(self.field).expect("the field");
        let text = |w: &gtk4::Widget| w.is::<gtk4::Text>() || w.is::<gtk4::TextView>();
        crate::behind::find(&root, &text).expect("its text")
    }

    /// GTK's focus widget.
    fn focused(&self) -> Option<gtk4::Widget> {
        gtk4::prelude::RootExt::focus(&self.driver.window(MAIN).expect("the window"))
    }

    fn select(&self, anchor: i32, caret: i32) {
        let view = self.view();
        if let Some(text) = view.downcast_ref::<gtk4::Text>() {
            return text.select_region(anchor, caret);
        }
        let buffer = view.downcast_ref::<gtk4::TextView>().unwrap().buffer();
        buffer.select_range(
            &buffer.iter_at_offset(caret),
            &buffer.iter_at_offset(anchor),
        );
    }

    /// The selection's start and end, and the caret.
    fn selection(&self) -> (i32, i32, i32) {
        let view = self.view();
        if let Some(text) = view.downcast_ref::<gtk4::Text>() {
            let caret = text.position();
            let (start, end) = text.selection_bounds().unwrap_or((caret, caret));
            return (start, end, caret);
        }
        let buffer = view.downcast_ref::<gtk4::TextView>().unwrap().buffer();
        let caret = buffer.cursor_position();
        let bounds = buffer.selection_bounds();
        let (start, end) = bounds.map_or((caret, caret), |(a, b)| (a.offset(), b.offset()));
        (start, end, caret)
    }

    fn open(&mut self, what: &str, by: &str) {
        let n = OPENS.iter().position(|(w, _)| *w == what).unwrap();
        if what == "File scripted" {
            self.driver.respond_to_next_file_dialog(None).unwrap();
        }
        match by {
            "key" => self.key(Key::F(n as u8 + 2)),
            _ => {
                // Clicked by the driver, which leaves the focus alone.
                let button = of(&self.driver, WidgetKind::Button)[n];
                self.driver.perform(button, NativeAction::Click);
                self.driver.pump(SETTLE);
            }
        }
        if !what.starts_with("File") {
            // GTK's own alert is a window, over a field that keeps the focus.
            let window = what == "Alert" && cfg!(not(feature = "libadwaita"));
            let left = self.until(|on| match window {
                true => !on.driver.alerts().is_empty(),
                false => on.focused() != Some(on.view()),
            });
            assert!(left, "{what} does not take the focus");
        }
    }

    fn close(&mut self, what: &str, how: &str) {
        let alert = self.driver.alerts().first().map(|(id, ..)| *id);
        match (alert, how) {
            (Some(id), "Return") => self.driver.press_alert_key(id, Key::Enter).unwrap(),
            (Some(id), "button") => self.driver.respond_to_alert(id, Some(0)).unwrap(),
            (Some(id), _) => self.driver.respond_to_alert(id, None).unwrap(),
            (None, "cancel") => self.driver.cancel_file_dialogs(),
            (None, "itself") => {}
            (None, "outside") => {
                let press = PointerPress::new(PointerButton::Primary);
                self.driver.pointer_down(MAIN, 495.0, 475.0, press).unwrap();
                self.driver.pointer_up(MAIN, 495.0, 475.0, press).unwrap();
            }
            (None, "button") => {
                // The dialog's last, after those of the window.
                let button = *of(&self.driver, WidgetKind::Button).last().unwrap();
                self.driver.perform(button, NativeAction::Click);
            }
            (None, "app") => self.key(Key::F(OPENS.len() as u8 + 2)),
            (None, key) => {
                let key = if key == "Escape" {
                    Key::Escape
                } else {
                    Key::Enter
                };
                if what == "Form twice" {
                    self.key(key);
                }
                self.key(key);
            }
        }
        self.driver.pump(SETTLE);
    }
}

fn after_a_dialog(kind: WidgetKind) {
    let mut wrong = Vec::new();
    let mut on = form(kind);
    for (what, ways) in OPENS {
        for (n, way) in ways.iter().enumerate() {
            // By either, which has no part in how it closes.
            let by = if n % 2 == 0 { "key" } else { "button" };
            for (anchor, caret) in [(2, 6), (6, 2), (4, 4)] {
                if wrong.len() == 4 {
                    // Enough to see it, and each takes its time.
                    continue;
                }
                on.start(anchor, caret);
                let before = on.selection();
                on.open(what, by);
                on.close(what, way);
                let back =
                    on.until(|on| on.focused() == Some(on.view()) && on.selection() == before);
                let after = on.selection();
                if !back || after != before {
                    wrong.push(format!(
                        "{what} by {by}, {way}: {before:?} -> {after:?}, focus {back}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{kind:?}:\n{}", wrong.join("\n"));
}

/// A number's text too.
fn a_number() {
    let window = || {
        let number = NumberInput::new(0.0, 9999.0).value(|| 1234.0);
        let open = Button::new("Form").on_click(|| open("Form"));
        Column::new().child(number).child(open).into()
    };
    let app = App::new().window(Window::new("Number", window).size(500.0, 480.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let field = of(&driver, WidgetKind::NumberInput)[0];
    let mut on = Form {
        driver,
        field,
        value: signal(String::new()),
        other: FocusHandle::new(),
    };
    on.driver.perform(field, NativeAction::Focus);
    on.driver.pump(SETTLE);
    on.select(1, 3);
    on.open("Form", "button");
    on.key(Key::Escape);
    assert!(on.until(|on| on.focused() == Some(on.view())));
    assert_eq!(on.selection(), (1, 3, 3));
}

/// What the app asks for meanwhile has the focus after, as if it had asked
/// without a dialog; and the first field, asked for later, is nothing special.
fn the_app_moves_it() {
    for what in ["Form", "Question", "Alert", "Panel"] {
        let mut on = form(WidgetKind::TextInput);
        on.start(2, 6);
        on.open(what, "key");
        on.other.focus();
        on.driver.pump(SETTLE);
        on.close(what, if what == "Panel" { "app" } else { "Escape" });
        let other = of(&on.driver, WidgetKind::TextInput)[1];
        let first = std::mem::replace(&mut on.field, other);
        assert!(
            on.until(|on| on.focused() == Some(on.view())),
            "{what}: the other has it not"
        );
        assert_eq!(on.selection(), (0, 5, 5), "{what}: the other");
        on.field = first;
        on.driver.perform(first, NativeAction::Focus);
        on.driver.pump(SETTLE);
        assert_eq!(on.selection(), (0, 11, 11), "{what}: the first, later");
    }
    // Nothing over it: from field to field.
    let mut on = form(WidgetKind::TextInput);
    on.start(2, 6);
    on.other.focus();
    on.driver.flush();
    on.driver.pump(SETTLE);
    assert!(on.focused() != Some(on.view()));
    on.driver.perform(on.field, NativeAction::Focus);
    on.driver.pump(SETTLE);
    assert_eq!(on.selection(), (0, 11, 11), "from another");
}

/// Asked for meanwhile, it still has what it had selected; not where its text
/// is another one by then.
fn the_app_writes() {
    let mut on = form(WidgetKind::TextInput);
    on.field = of(&on.driver, WidgetKind::TextInput)[1];
    on.driver.perform(on.field, NativeAction::Focus);
    assert!(on.until(|on| on.focused() == Some(on.view())));
    on.select(1, 4);
    on.open("Rename", "key");
    on.other.focus();
    on.driver.pump(SETTLE);
    on.close("Rename", "Escape");
    let back = on.until(|on| on.focused() == Some(on.view()) && on.selection() == (1, 4, 4));
    assert!(back, "asked for: {:?}", on.selection());

    on.field = of(&on.driver, WidgetKind::TextInput)[0];
    on.start(2, 6);
    on.open("Rename", "key");
    on.value.set("another one".into());
    on.driver.pump(SETTLE);
    on.close("Rename", "Escape");
    assert!(on.until(|on| on.focused() == Some(on.view())));
    on.driver.pump(SETTLE);
    let (start, end, _) = on.selection();
    assert_eq!(start, end, "another text");
}

/// A surface with nothing that takes the focus, and then a field; and a popover
/// whose field gives way to another.
fn a_late_field() {
    for popover in [false, true] {
        late_field_in(popover);
    }
}

fn late_field_in(popover: bool) {
    thread_local!(static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) });
    let value = signal("a kept text".to_string());
    let ready = signal(false);
    // The popover's first, which gets the focus at once.
    let first = FocusHandle::new();
    let show = move || {
        let bound = first.clone();
        let inside = move || {
            let bound = bound.clone();
            let content = Dyn::new(move || -> View {
                match ready.get() {
                    true => TextInput::new().into(),
                    false if popover => TextInput::new().focus_handle(&bound).into(),
                    false => Text::new("Loading").into(),
                }
            });
            content.into()
        };
        let shown = match popover {
            true => {
                let shown = Popover::new(inside).show();
                first.focus();
                shown
            }
            false => ModalOverlay::new(OverlayPlacement::Center, inside).show(),
        };
        SHOWN.set(Some(shown));
    };
    let window = move || {
        let field = TextInput::new().bind(value);
        let open = Button::new("Open").on_click(show.clone());
        Column::new().child(field).child(open).into()
    };
    let app = App::new().window(Window::new("Late", window).size(500.0, 480.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let field = of(&driver, WidgetKind::TextInput)[0];
    let other = FocusHandle::new();
    let mut on = Form {
        driver,
        field,
        value,
        other,
    };
    on.start(2, 6);
    let open = of(&on.driver, WidgetKind::Button)[0];
    on.driver.perform(open, NativeAction::Click);
    on.driver.pump(SETTLE);
    assert_ne!(on.focused(), Some(on.view()), "behind");
    ready.set(true);
    on.driver.flush();
    on.driver.pump(SETTLE);
    let late = of(&on.driver, WidgetKind::TextInput);
    let late = *late.iter().find(|id| **id != field).expect("the field");
    on.driver.perform(late, NativeAction::Focus);
    on.driver.pump(SETTLE);
    assert_eq!(on.driver.focused(), Some(late));
    SHOWN.take().expect("shown").close();
    on.driver.flush();
    let back = on.until(|on| on.focused() == Some(on.view()) && on.selection() == (2, 6, 6));
    assert!(back, "popover {popover}: {:?}", on.selection());
}
