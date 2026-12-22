//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.
//!
//! Widget behaviour: bindings, events and the no-echo rules for each control.

mod common;
use common::*;

#[test]
fn counter_clicks_update_label() {
    let mut ui = app(|| {
        let count = signal(0);
        Column::new()
            .child(Text::dynamic(move || format!("Count: {}", count.get())))
            .child(Button::new("+1").on_click(move || count.update(|c| *c += 1)))
            .into()
    });
    assert!(ui.has_text("Count: 0"));
    ui.click("+1");
    assert!(ui.has_text("Count: 1"), "texts: {:?}", ui.texts());
    ui.click("+1");
    assert!(ui.has_text("Count: 2"));
}

#[test]
fn controlled_input_round_trip() {
    let text = signal(String::new());
    let mut ui = app(move || {
        Column::new()
            .child(TextInput::new().bind(text).placeholder("type here"))
            .child(Text::dynamic(move || format!("you typed: {}", text.get())))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "hello");
    assert!(ui.has_text("you typed: hello"), "texts: {:?}", ui.texts());
    // The input widget itself must NOT have received an echo SetProp (the
    // fake's text was set by type_text; an echo with the same value is
    // suppressed by the core, so this stays as typed).
    assert_eq!(ui.widget(input).text, "hello");
}

#[test]
fn checkbox_two_way_binding() {
    let on = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(Checkbox::new("enable").bind(on))
            .child(Text::dynamic(move || {
                if on.get() { "ON" } else { "OFF" }.to_string()
            }))
            .into()
    });
    assert!(ui.has_text("OFF"));
    ui.toggle("enable");
    assert!(ui.has_text("ON"));
    ui.toggle("enable");
    assert!(ui.has_text("OFF"));
}

#[test]
fn slider_reports_values() {
    let value = signal(0.0f64);
    let mut ui = app(move || {
        Column::new()
            .child(Slider::new(0.0, 100.0).bind(value))
            .child(Text::dynamic(move || format!("v={}", value.get() as i64)))
            .into()
    });
    let slider = ui.only(WidgetKind::Slider);
    ui.set_slider(slider, 42.0);
    assert!(ui.has_text("v=42"), "texts: {:?}", ui.texts());
}

#[test]
fn button_enabled_binding() {
    let count = signal(0);
    let mut ui = app(move || {
        Column::new()
            .child(Text::dynamic(move || format!("n={}", count.get())))
            .child(Button::new("inc").on_click(move || count.update(|c| *c += 1)))
            .child(
                Button::new("reset")
                    .on_click(move || count.set(0))
                    .enabled(move || count.get() != 0),
            )
            .into()
    });
    let reset = ui.find_by_text("reset").unwrap();
    assert!(!ui.widget(reset).enabled);
    ui.click("inc");
    assert!(ui.widget(reset).enabled);
    ui.click("reset");
    assert!(ui.has_text("n=0"));
    assert!(!ui.widget(reset).enabled);
}

#[test]
fn text_input_submit() {
    let items = signal(Vec::<String>::new());
    let draft = signal(String::new());
    let mut ui = app(move || {
        Column::new()
            .child(TextInput::new().bind(draft).on_submit(move || {
                let text = draft.get_untracked();
                if !text.is_empty() {
                    items.update(|v| v.push(text));
                    draft.set(String::new());
                }
            }))
            .child(list(
                move || items.get(),
                |_, s| Text::new(s.clone()).into(),
            ))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "buy milk");
    ui.submit(input);
    assert!(ui.has_text("buy milk"), "texts: {:?}", ui.texts());
    // Draft cleared → input must have received the empty-string SetProp.
    assert_eq!(ui.widget(input).text, "");
}

#[test]
fn text_changed_for_destroyed_widget_is_ignored() {
    let visible = signal(true);
    let text = signal(String::new());
    let mut ui = app(move || {
        Column::new()
            .child(show(
                move || visible.get(),
                move || TextInput::new().bind(text).into(),
            ))
            .child(Button::new("hide").on_click(move || visible.set(false)))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.click("hide");
    // The widget is gone; a straggler event must be a clean no-op.
    ui.resize(WindowId(1), 401.0, 300.0); // flush anything pending
    assert!(ui.widgets.values().all(|w| w.kind != WidgetKind::TextInput));
    // Drive the raw event — HeadlessUi::type_text asserts liveness.
    let caused = ui.deliver(Event::TextChanged {
        id: input,
        text: "straggler".into(),
    });
    assert_eq!(caused, 0);
    assert_eq!(text.get_untracked(), "");
}

#[test]
fn handler_after_bind_composes_with_writeback() {
    use std::cell::Cell;
    use std::rc::Rc;

    let text = signal(String::new());
    let on = signal(false);
    let heard_input = Rc::new(Cell::new(false));
    let heard_toggle = Rc::new(Cell::new(false));
    let hi = heard_input.clone();
    let ht = heard_toggle.clone();
    let mut ui = app(move || {
        let hi = hi.clone();
        let ht = ht.clone();
        Column::new()
            // Handler AFTER bind: both the signal write-back and the user
            // handler must fire.
            .child(TextInput::new().bind(text).on_input(move |_| hi.set(true)))
            .child(Checkbox::new("c").bind(on).on_toggle(move |_| ht.set(true)))
            .child(Text::dynamic(move || {
                format!("t={} o={}", text.get(), on.get())
            }))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "hi");
    ui.toggle("c");
    assert!(ui.has_text("t=hi o=true"), "texts: {:?}", ui.texts());
    assert!(heard_input.get(), "user on_input after bind was not called");
    assert!(
        heard_toggle.get(),
        "user on_toggle after bind was not called"
    );
}

#[test]
fn textarea_binds_and_suppresses_echo() {
    let mut ui = app(|| {
        let body = signal(String::from("draft"));
        Column::new()
            .child(TextArea::new().bind(body))
            .child(Text::dynamic(move || format!("len {}", body.get().len())))
            .into()
    });
    let area = ui.only(WidgetKind::TextArea);
    assert_eq!(ui.widget(area).text, "draft");
    assert!(ui.has_text("len 5"));
    // A user edit updates the signal (and the label), but the echo back into
    // the area is suppressed — no SetProp with equal text (the fake applier
    // records text plainly, so equality here means the edit stuck).
    ui.type_text(area, "line one\nline two");
    assert_eq!(ui.widget(area).text, "line one\nline two");
    assert!(ui.has_text("len 17"), "texts: {:?}", ui.texts());
}

#[test]
fn progress_bar_tracks_value_and_indeterminate() {
    let mut ui = app(|| {
        let done = signal(0.25_f64);
        let busy = signal(false);
        Column::new()
            .child(
                ProgressBar::new()
                    .value(move || done.get())
                    .indeterminate(move || busy.get()),
            )
            .child(Button::new("more").on_click(move || done.update(|d| *d += 0.25)))
            .child(Button::new("busy").on_click(move || busy.set(true)))
            .into()
    });
    let bar = ui.only(WidgetKind::ProgressBar);
    assert_eq!(ui.widget(bar).value, 0.25);
    assert_eq!((ui.widget(bar).min, ui.widget(bar).max), (0.0, 1.0));
    assert!(!ui.widget(bar).indeterminate);
    ui.click("more");
    assert_eq!(ui.widget(bar).value, 0.5);
    ui.click("busy");
    assert!(ui.widget(bar).indeterminate);
}

#[test]
fn select_binds_selection_both_ways() {
    let mut ui = app(|| {
        let choice = signal(1_usize);
        Column::new()
            .child(Select::new(["small", "medium", "large"]).bind(choice))
            .child(Text::dynamic(move || format!("choice {}", choice.get())))
            .into()
    });
    let select = ui.only(WidgetKind::Select);
    assert_eq!(ui.widget(select).items, vec!["small", "medium", "large"],);
    assert_eq!(ui.widget(select).selected, 1);
    assert!(ui.has_text("choice 1"));
    // User picks an option → signal updates → label updates.
    ui.select(select, 2);
    assert_eq!(ui.widget(select).selected, 2);
    assert!(ui.has_text("choice 2"), "texts: {:?}", ui.texts());
}

#[test]
fn select_dynamic_items_clamp_selection() {
    let mut ui = app(|| {
        let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        let shrink = move || items.set(vec!["only".to_string()]);
        Column::new()
            .child(Select::dynamic(move || items.get()).selected(|| 2))
            .child(Button::new("shrink").on_click(shrink))
            .into()
    });
    let select = ui.only(WidgetKind::Select);
    assert_eq!(ui.widget(select).selected, 2);
    // Items shrink under the selection: the reference applier clamps without
    // emitting SelectionChanged (a SelectionChanged here would re-enter the
    // core; nothing observes one).
    ui.click("shrink");
    assert_eq!(ui.widget(select).items, vec!["only"]);
    assert_eq!(ui.widget(select).selected, 0);
}

#[test]
fn switch_binds_toggle_both_ways() {
    let mut ui = app(|| {
        let on = signal(false);
        Column::new()
            .child(Switch::new().bind(on))
            .child(Text::dynamic(move || format!("on {}", on.get())))
            .child(Button::new("set").on_click(move || on.set(true)))
            .into()
    });
    let sw = ui.only(WidgetKind::Switch);
    assert!(!ui.widget(sw).checked);
    assert!(ui.has_text("on false"));
    // User flips → signal updates → label updates.
    ui.flip(sw);
    assert!(ui.widget(sw).checked);
    assert!(ui.has_text("on true"), "texts: {:?}", ui.texts());
    ui.flip(sw);
    assert!(!ui.widget(sw).checked);
    // Programmatic set reaches the widget (the reference applier records
    // the prop without emitting any Toggled).
    ui.click("set");
    assert!(ui.widget(sw).checked);
    assert!(ui.has_text("on true"));
}

#[test]
fn switch_programmatic_check_never_echoes() {
    let mut ui = app(|| {
        let on = signal(false);
        let toggles = signal(0);
        Column::new()
            .child(
                Switch::new()
                    .bind(on)
                    .on_toggle(move |_| toggles.update(|t| *t += 1)),
            )
            .child(Text::dynamic(move || format!("toggles {}", toggles.get())))
            .child(Button::new("on").on_click(move || on.set(true)))
            .into()
    });
    let sw = ui.only(WidgetKind::Switch);
    ui.click("on");
    assert!(ui.widget(sw).checked);
    assert!(
        ui.has_text("toggles 0"),
        "programmatic Checked must not fire on_toggle; texts: {:?}",
        ui.texts()
    );
    // A real user flip runs the write-back first, then the handler.
    ui.flip(sw);
    assert!(ui.has_text("toggles 1"), "texts: {:?}", ui.texts());
}

#[test]
fn radio_group_binds_selection_both_ways() {
    let mut ui = app(|| {
        let pick = signal(0_usize);
        Column::new()
            .child(RadioGroup::new(["red", "green", "blue"]).bind(pick))
            .child(Text::dynamic(move || format!("pick {}", pick.get())))
            .into()
    });
    let group = ui.only(WidgetKind::RadioGroup);
    assert_eq!(ui.widget(group).items, vec!["red", "green", "blue"]);
    assert_eq!(ui.widget(group).selected, 0);
    // User picks a radio button → signal updates → label updates.
    ui.select(group, 2);
    assert_eq!(ui.widget(group).selected, 2);
    assert!(ui.has_text("pick 2"), "texts: {:?}", ui.texts());
}

#[test]
fn radio_group_dynamic_items_clamp_selection() {
    let mut ui = app(|| {
        let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        let shrink = move || items.set(vec!["only".to_string()]);
        Column::new()
            .child(RadioGroup::dynamic(move || items.get()).selected(|| 2))
            .child(Button::new("shrink").on_click(shrink))
            .into()
    });
    let group = ui.only(WidgetKind::RadioGroup);
    assert_eq!(ui.widget(group).selected, 2);
    // Items shrink under the selection: the reference applier clamps without
    // emitting SelectionChanged — exactly the Select contract.
    ui.click("shrink");
    assert_eq!(ui.widget(group).items, vec!["only"]);
    assert_eq!(ui.widget(group).selected, 0);
}

#[test]
fn number_input_spins_and_clamps_to_range() {
    let mut ui = app(|| {
        let n = signal(9.5_f64);
        Column::new()
            .child(NumberInput::new(0.0, 10.0).step(0.5).bind(n))
            .child(Text::dynamic(move || format!("n {}", n.get())))
            .into()
    });
    let input = ui.only(WidgetKind::NumberInput);
    assert_eq!((ui.widget(input).min, ui.widget(input).max), (0.0, 10.0));
    assert_eq!(ui.widget(input).step, 0.5);
    assert_eq!(ui.widget(input).value, 9.5);
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("n 10"), "texts: {:?}", ui.texts());
    // At the top of the range an up-arrow changes nothing and emits nothing.
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 10.0);
    ui.spin(input, false);
    assert_eq!(ui.widget(input).value, 9.5);
    assert!(ui.has_text("n 9.5"), "texts: {:?}", ui.texts());
}

#[test]
fn number_input_commit_clamps_and_programmatic_never_echoes() {
    let mut ui = app(|| {
        let n = signal(5.0_f64);
        let changes = signal(0);
        Column::new()
            .child(
                NumberInput::new(0.0, 10.0)
                    .bind(n)
                    .on_change(move |_| changes.update(|c| *c += 1)),
            )
            .child(Text::dynamic(move || {
                format!("n {} changes {}", n.get(), changes.get())
            }))
            .child(Button::new("set").on_click(move || n.set(2.5)))
            .child(Button::new("big").on_click(move || n.set(50.0)))
            .into()
    });
    let input = ui.only(WidgetKind::NumberInput);
    // A typed commit beyond the range is clamped before it is emitted.
    ui.commit_number(input, 99.0);
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("n 10 changes 1"), "texts: {:?}", ui.texts());
    // Programmatic Value application updates the widget without emitting.
    ui.click("set");
    assert_eq!(ui.widget(input).value, 2.5);
    assert!(ui.has_text("n 2.5 changes 1"), "texts: {:?}", ui.texts());
    // An out-of-range programmatic value is clamped by the reference
    // applier — still silently (the signal keeps the raw value).
    ui.click("big");
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("n 50 changes 1"), "texts: {:?}", ui.texts());
}

/// A number input built with `max` below `min`, or with a bound that is
/// not a number, never panics, mounts, and keeps every value it takes
/// (typed, stepped or set by the app) at a number inside its range: an
/// empty range holds `min` alone; a NaN bound is no bound at all.
#[test]
fn a_number_input_with_an_empty_or_nan_range_never_panics() {
    for (min, max, want) in [
        (5.0, -3.0, (5.0, 5.0)),
        (f64::NAN, 2.0, (f64::MIN, 2.0)),
        (1.0, f64::NAN, (1.0, f64::MAX)),
        (f64::NAN, f64::NAN, (f64::MIN, f64::MAX)),
    ] {
        let mut ui = app(move || {
            let n = signal(0.0_f64);
            Column::new()
                .child(NumberInput::new(min, max).bind(n))
                .child(Button::new("set").on_click(move || n.set(7.0)))
                .into()
        });
        let input = ui.only(WidgetKind::NumberInput);
        let w = ui.widget(input);
        assert_eq!((w.min, w.max), want, "NumberInput::new({min}, {max})");
        for value in [-100.0, 0.0, 100.0, f64::NAN] {
            ui.commit_number(input, value);
            let v = ui.widget(input).value;
            assert!(
                !v.is_nan() && v >= want.0 && v <= want.1,
                "{min} {max}: {value} → {v}"
            );
        }
        ui.spin(input, true);
        ui.spin(input, false);
        ui.click("set");
        let v = ui.widget(input).value;
        assert!(
            !v.is_nan() && v >= want.0 && v <= want.1,
            "{min} {max}: set 7 → {v}"
        );
    }
}
