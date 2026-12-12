//! `HeadlessUi` as the reference a native test driver is compared with:
//! a custom text measurer, and native actions performed with the same rules
//! as a driver, including keyboard focus.

mod common;
use aluminium_core::inspect::NativeAction;
use aluminium_core::{Size, TextMeasurer, TextStyle, WidgetId};
use common::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Every string measures 7pt per character by 20pt, so frames differ from
/// the heuristic's and show which measurer laid the window out.
struct WideMeasurer;
impl TextMeasurer for WideMeasurer {
    fn measure(&self, text: &str, _style: &TextStyle, _max_width: Option<f32>) -> Size {
        Size::new(text.chars().count() as f32 * 7.0, 20.0)
    }
}

fn label_app() -> App {
    App::new().window(Window::new("t", || {
        Column::new()
            .align(Align::Start)
            .child(Text::new("abcdefghij"))
            .into()
    }))
}

#[test]
fn with_measurer_lays_out_with_the_given_measurer() {
    let ui = HeadlessUi::with_measurer(label_app(), WideMeasurer);
    let label = ui.find_by_text("abcdefghij").unwrap();
    // 10 characters × 7pt, plus the label's 4pt horizontal chrome.
    assert_eq!(ui.widget(label).frame.width, 74.0);
    assert_eq!(ui.widget(label).frame.height, 20.0);

    let default = HeadlessUi::new(label_app());
    let label = default.find_by_text("abcdefghij").unwrap();
    assert_ne!(default.widget(label).frame.width, 74.0);
}

#[test]
fn with_measurer_measures_relayouts_too() {
    let calls = Rc::new(std::cell::Cell::new(0));
    let text = signal(String::from("a"));
    let mut ui = HeadlessUi::with_measurer(
        App::new().window(Window::new("t", move || {
            Column::new()
                .align(Align::Start)
                .child(Text::dynamic(move || text.get()))
                .into()
        })),
        CountingMeasurer(calls.clone()),
    );
    let initial = calls.get();
    assert!(initial > 0, "the initial layout used the measurer");
    text.set("a longer text".into());
    ui.flush();
    assert!(calls.get() > initial, "the relayout used it again");
}

/// A form whose focus handlers log `name+` and `name-`.
fn form(log: Rc<RefCell<Vec<String>>>) -> App {
    App::new().window(Window::new("form", move || {
        let entry = |name: &'static str| {
            let log = log.clone();
            move |focused: bool| {
                log.borrow_mut()
                    .push(format!("{name}{}", if focused { "+" } else { "-" }))
            }
        };
        Column::new()
            .child(
                TextInput::new()
                    .a11y_label("email")
                    .on_focus(entry("email")),
            )
            .child(
                NumberInput::new(0.0, 10.0)
                    .value(|| 1.0)
                    .a11y_label("count")
                    .on_focus(entry("count")),
            )
            .child(Button::new("Off").enabled(false).on_focus(entry("off")))
            .child(Text::new("label"))
            .into()
    }))
}

fn kind(ui: &HeadlessUi, kind: WidgetKind) -> WidgetId {
    ui.only(kind)
}

#[test]
fn perform_focus_uses_the_focus_model_and_snapshots_report_it() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = HeadlessUi::new(form(log.clone()));
    let email = kind(&ui, WidgetKind::TextInput);
    let count = kind(&ui, WidgetKind::NumberInput);

    ui.perform(email, &NativeAction::Focus).unwrap();
    ui.perform(email, &NativeAction::SetText("ada@example.com".into()))
        .unwrap();
    ui.perform(count, &NativeAction::Focus).unwrap();
    ui.perform(count, &NativeAction::Step(true)).unwrap();
    // Blur first, then focus; typing and stepping do not move focus.
    assert_eq!(*log.borrow(), ["email+", "email-", "count+"]);
    assert_eq!(ui.focused(), Some(count));
    assert!(ui.snapshot(count).unwrap().focused);
    assert!(!ui.snapshot(email).unwrap().focused);
    assert_eq!(ui.snapshot(count).unwrap().value, Some(2.0));
    assert_eq!(
        ui.snapshot(email).unwrap().text.as_deref(),
        Some("ada@example.com")
    );
}

#[test]
fn perform_refuses_disabled_and_unfocusable_targets_and_wrong_kinds() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut ui = HeadlessUi::new(form(log.clone()));
    let off = kind(&ui, WidgetKind::Button);
    let label = ui.find_by_text("label").unwrap();
    let email = kind(&ui, WidgetKind::TextInput);

    // Disabled: nothing happens, focus included.
    assert!(ui.perform(off, &NativeAction::Click).is_err());
    assert!(ui.perform(off, &NativeAction::Focus).is_err());
    // A label cannot take focus or be clicked.
    assert!(ui.perform(label, &NativeAction::Focus).is_err());
    assert!(ui.perform(label, &NativeAction::Click).is_err());
    assert!(ui.perform(email, &NativeAction::Toggle).is_err());
    assert!(ui.perform(WidgetId(999), &NativeAction::Click).is_err());
    assert!(log.borrow().is_empty());
    assert_eq!(ui.focused(), None);
    // Hovering a disabled widget is still possible.
    assert!(ui.perform(off, &NativeAction::Hover(true)).is_ok());
}

#[test]
fn perform_toggles_a_checkbox_by_id_even_when_labels_repeat() {
    let toggles = Rc::new(RefCell::new(Vec::new()));
    let t = toggles.clone();
    let mut ui = app(move || {
        let t2 = t.clone();
        let t3 = t.clone();
        Column::new()
            .child(Checkbox::new("Same").on_toggle(move |v| t2.borrow_mut().push((1, v))))
            .child(Checkbox::new("Same").on_toggle(move |v| t3.borrow_mut().push((2, v))))
            .into()
    });
    let mut boxes: Vec<WidgetId> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Checkbox)
        .map(|(id, _)| *id)
        .collect();
    boxes.sort();
    ui.perform(boxes[1], &NativeAction::Toggle).unwrap();
    assert_eq!(*toggles.borrow(), [(2, true)]);
    assert_eq!(ui.snapshot(boxes[1]).unwrap().checked, Some(true));
}
