//! What a driver leaves behind on the display it shares with the next one.

use crate::harness::Case;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::{Key, PointerButton, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::gdk;
use gtk4::prelude::*;
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
/// Long enough for a held key to repeat.
const REPEATS: Duration = Duration::from_millis(1500);

pub const CASES: &[Case] = &[
    ("a_driver_lets_go_of_the_button", a_button),
    ("a_driver_lets_go_of_the_key", a_key),
];

/// A window with a field that has the focus.
fn driver() -> (GtkTestDriver, WidgetId) {
    let window = || Column::new().child(TextInput::new()).into();
    let app = App::new().window(Window::new("Left", window).size(200.0, 200.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let widgets = driver.widgets().into_iter();
    let mut fields = widgets.filter(|(_, kind)| *kind == WidgetKind::TextInput);
    let field = fields.next().expect("the field").0;
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    (driver, field)
}

/// Whether the display has the primary button down.
fn is_down(driver: &GtkTestDriver) -> bool {
    let surface = driver.window(MAIN).unwrap().surface().unwrap();
    let pointer = surface.display().default_seat().unwrap().pointer();
    let (_, _, state) = surface.device_position(&pointer.unwrap()).unwrap();
    state.contains(gdk::ModifierType::BUTTON1_MASK)
}

fn a_button() {
    let (mut first, _) = driver();
    let press = PointerPress::new(PointerButton::Primary);
    first.pointer_down(MAIN, 50.0, 150.0, press).unwrap();
    first.pump(SETTLE);
    assert!(is_down(&first));
    first.pointer_cancel(MAIN).unwrap();
    drop(first);
    assert!(!is_down(&driver().0), "the button is still down");
}

fn a_key() {
    let typed = |driver: &GtkTestDriver, field| {
        let native = driver.native_widget(field).unwrap();
        native.downcast::<gtk4::Editable>().unwrap().text()
    };
    let (mut first, field) = driver();
    first.hold_key(Key::Character('a'), true).unwrap();
    first.run_for(REPEATS);
    assert!(typed(&first, field).len() > 1, "a held key repeats");
    drop(first);
    let (mut next, field) = driver();
    next.run_for(REPEATS);
    assert_eq!(typed(&next, field), "", "the key is still down");
}
