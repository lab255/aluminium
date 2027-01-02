//! A press on a part of a control that a scroll view does not show whole.

use crate::harness::Case;
use aluminium_core::controls::Segmented;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
/// As long as a slow click, and as a scroll that is animated.
const HELD: Duration = Duration::from_millis(600);
const ROWS: [&str; 6] = ["Row 1", "Row 2", "Row 3", "Row 4", "Row 5", "Row 6"];

pub const CASES: &[Case] = &[
    ("a_press_on_a_cut_radio_group", a_press_on_a_cut_group),
    ("a_press_on_a_cut_native_radio_group", a_native_one),
    ("a_press_on_a_segment_gives_the_focus", a_segment),
];

struct Page {
    driver: GtkTestDriver,
    group: WidgetId,
    handle: FocusHandle,
    field: WidgetId,
    picked: Rc<Cell<usize>>,
    /// From one row to the next.
    row: f32,
}

/// A group of six rows, whose first or last two a scroll view hides.
fn page(style: ControlStyle, top: bool, height: Option<f32>) -> Page {
    let (handle, field) = (FocusHandle::new(), FocusHandle::new());
    let picked = Rc::new(Cell::new(9));
    let (bound, before, told) = (handle.clone(), field.clone(), picked.clone());
    let row = height.map_or(10.0, |height| height / 6.0);
    let view = height.map_or(400.0, |height| height + 20.0);
    let window = move || {
        let told = told.clone();
        let group = RadioGroup::new(ROWS)
            .on_select(move |index| told.set(index))
            .control_style(style)
            .focus_handle(&bound);
        let space = || Surface::new().height(view - 4.0 * row);
        let page = match top {
            true => Column::new().child(group).child(space()),
            false => Column::new().child(space()).child(group),
        };
        Column::new()
            .child(Scroll::new(page).height(view))
            .child(TextInput::new().focus_handle(&before))
            .into()
    };
    let app = App::new().window(Window::new("Rows", window).size(300.0, 500.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    let field = field.widget().expect("the field");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    let group = handle.widget().expect("the group");
    let mut page = Page {
        driver,
        group,
        handle,
        field,
        picked,
        row,
    };
    if top {
        let end = page.scroll();
        end.set_value(end.upper());
        page.driver.pump(SETTLE);
    }
    page
}

impl Page {
    fn scroll(&self) -> gtk4::Adjustment {
        let group = self.driver.native_widget(self.group).expect("the group");
        let view = group.ancestor(gtk4::Viewport::static_type());
        let view = view
            .and_downcast::<gtk4::Viewport>()
            .expect("a scroll view");
        view.vadjustment().expect("its adjustment")
    }
}

/// A press picks the row it is on, and nothing moves under the pointer.
fn check(style: ControlStyle, top: bool) -> Page {
    let whole = page(style, false, None);
    let height = whole.driver.frame(whole.group).expect("its frame").height;
    drop(whole);
    let mut page = page(style, top, Some(height));
    let (row, view) = (page.row, height + 20.0);
    let before = page.scroll().value();
    assert_eq!(before > 0.0, top, "{style:?}: what is hidden");
    // The first row in sight, or the last.
    let (y, index) = match top {
        true => (row / 2.0, 2),
        false => (view - row / 2.0, 3),
    };
    let press = PointerPress::new(PointerButton::Primary);
    page.driver
        .pointer_down(MAIN, 10.0, y, press)
        .expect("down");
    page.driver.pump(HELD);
    let held = page.scroll().value();
    page.driver.pointer_up(MAIN, 10.0, y, press).expect("up");
    page.driver.pump(SETTLE);
    let after = (held, page.scroll().value(), page.picked.get());
    assert_eq!(after, (before, before, index), "{style:?}, top {top}");
    assert!(page.handle.is_focused(), "{style:?}, top {top}: no focus");
    page
}

/// The group has the focus then. The focus that the app or a key gives shows it all.
fn a_press_on_a_cut_group() {
    for (top, by_key) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut page = check(ControlStyle::Themed, top);
        let before = page.scroll().value();
        page.driver.perform(page.field, NativeAction::Focus);
        page.driver.pump(SETTLE);
        assert_eq!(
            page.scroll().value(),
            before,
            "the field is in no scroll view"
        );
        match by_key {
            true => page.driver.key_press(MAIN, Key::Tab, Modifiers::SHIFT),
            false => page.driver.perform(page.group, NativeAction::Focus),
        };
        page.driver.pump(HELD);
        assert!(page.handle.is_focused(), "top {top}, by key {by_key}");
        let moved = page.scroll().value() - before;
        assert!(
            if top { moved < 0.0 } else { moved > 0.0 },
            "top {top}, by key {by_key}: moved by {moved}"
        );
    }
}

/// GTK's own radio buttons do the same.
fn a_native_one() {
    for top in [false, true] {
        check(ControlStyle::Native, top);
    }
}

/// Of a drawn segmented control, which a scroll view cuts through.
fn a_segment() {
    let picked = Rc::new(Cell::new(9));
    let told = picked.clone();
    let window = move || {
        let told = told.clone();
        let control = Segmented::new(["One", "Two"]).on_select(move |index| told.set(index));
        let page = Column::new()
            .child(Surface::new().height(90.0))
            .child(control);
        Column::new()
            .child(Scroll::new(page).height(100.0))
            .child(TextInput::new())
            .into()
    };
    let app = App::new().window(Window::new("Segments", window).size(300.0, 300.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    // The scroll view round what has the focus.
    let around = |driver: &GtkTestDriver| {
        let widget = driver.native_widget(driver.focused()?)?;
        let view = widget.ancestor(gtk4::Viewport::static_type());
        view.and_downcast::<gtk4::Viewport>()
    };
    assert!(around(&driver).is_none());
    let press = PointerPress::new(PointerButton::Primary);
    driver.pointer_down(MAIN, 225.0, 96.0, press).expect("down");
    driver.pump(HELD);
    let view = around(&driver).expect("the control has no focus");
    let at = || view.vadjustment().expect("its adjustment").value();
    assert_eq!(at(), 0.0, "scrolled under the pointer");
    driver.pointer_up(MAIN, 225.0, 96.0, press).expect("up");
    driver.pump(SETTLE);
    assert_eq!((at(), picked.get()), (0.0, 1));
}
