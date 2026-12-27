//! The platform's own date picker: which options it can take, and the
//! widgets one picker is made of.
//!
//! The picker's state ([`Picker`]) is the drawn one's. A native control
//! shows [`Picker::shown`] and gives [`Picker::native_changed`] what the
//! user chose; limits, commit and what the app hears are the state's, so
//! they are the same in both.

use super::super::dispatch::Common;
use super::super::{resolve_tier_for, ControlKind, ControlNeeds, Tier};
use super::state::{Picker, Spot};
use super::{calendar, field, DateCommit, DatePickerProps, DatePickerStyle};
use crate::protocol::{Capabilities, DateParts, DateStyle, DateTime, Prop};
use crate::style::{Align, Dim, Style};
use crate::theme::{ControlStyle, Space};
use crate::view::{
    Column, Dyn, Element, ElementKind, PartHandlers, PickerChanged, PickerHandlers, Reactive, Row,
    View, ViewNode,
};
use std::rc::Rc;

/// The native control that does all `props` ask for on a backend with
/// `caps`: the table of `WAVE6.md` §4.3. `None`: the core draws the picker.
/// Whether the app or its theme wants a drawn one is [`tier`]'s.
pub(super) fn style_for(props: &DatePickerProps, caps: &Capabilities) -> Option<DateStyle> {
    let in_page = props.has_date() && props.style == DatePickerStyle::Calendar;
    let limited = is_set(&props.min) || is_set(&props.max);
    let own_days = match &props.disabled_days {
        Reactive::Static(days) => !days.is_empty(),
        Reactive::Dynamic(_) => true,
    };
    // Native pickers follow the system only, and block no single day.
    if own_days || props.first_weekday.is_some() || props.locale.is_some() || props.week_numbers {
        return None;
    }
    if limited && !caps.calendar_limits {
        return None;
    }
    if in_page {
        return caps.calendar.then_some(DateStyle::Calendar);
    }
    // A native field's calendar closes as the platform has it. One in the
    // page closes never.
    if props.closes_on_choice.is_some() {
        return None;
    }
    // A native field does not say that its overlay closed or that Return
    // ended the edit.
    let ends = props.commit == DateCommit::OnEnd;
    // `DateParts` has no date with a time and its seconds.
    let seconds = props.has_date() && props.has_time() && props.seconds;
    (caps.date_picker && !ends && !seconds).then_some(DateStyle::Field)
}

/// Whether the app gave a limit.
pub(super) fn is_set(limit: &Reactive<Option<DateTime>>) -> bool {
    !matches!(limit, Reactive::Static(None))
}

/// The tier of a picker a native control could show.
pub(super) fn tier(
    explicit: Option<ControlStyle>,
    theme: ControlStyle,
    caps: &Capabilities,
) -> Tier {
    let needs = ControlNeeds::default();
    resolve_tier_for(ControlKind::DatePicker, needs, explicit, theme, caps)
}

/// The picker as the platform's: one widget, or two for a calendar with a
/// time, with a button beside them that empties an optional one. While that
/// is empty it is the button the drawn picker is.
pub(super) fn build(p: &Rc<Picker>, style: DateStyle, mut common: Common) -> View {
    let in_page = style == DateStyle::Calendar;
    if !p.optional && !(in_page && p.has_time) {
        let mut el = widget(p, own_parts(p, in_page), style);
        el.style = std::mem::take(&mut common.style);
        if let Some(label) = common.a11y_label.take() {
            el.push_reactive(label, Prop::AccessibilityLabel);
        }
        common.apply_props(&mut el);
        el.interaction.focus_handle = Some(p.handle.clone());
        el.interaction.shown_width = Some(p.width);
        return finish(p, el, style);
    }
    let q = p.clone();
    let body = Dyn::new(move || {
        if q.empty.get() {
            return field::empty_button(&q);
        }
        let mut beside = Vec::<View>::new();
        if in_page && q.has_time {
            beside.push(time_beside(&q));
        }
        if q.optional {
            beside.push(field::clear_button(&q, false));
        }
        let mut el = widget(&q, own_parts(&q, in_page), style);
        el.interaction.focus_handle = Some(q.handle.clone());
        name_part(&q, &mut el, style);
        let picker = finish(&q, el, style);
        let row = Row::new().gap(Space::Related).align(Align::Center);
        if in_page {
            Column::new()
                .gap(Space::Related)
                .align(Align::Start)
                .child(picker)
                .child(row.children(beside))
                .into()
        } else {
            row.child(picker).children(beside).into()
        }
    });
    field::group(p, common, body.into()).into()
}

/// The parts the picker's first widget shows: a calendar never has the time.
fn own_parts(p: &Picker, in_page: bool) -> DateParts {
    match (p.has_date, p.has_time) {
        (true, true) if !in_page => DateParts::DateAndTime,
        (true, _) => DateParts::Date,
        (false, _) if p.seconds => DateParts::TimeWithSeconds,
        (false, _) => DateParts::Time,
    }
}

/// The time of a calendar in the page: a native field where the backend has
/// one that does what the picker's needs.
fn time_beside(p: &Rc<Picker>) -> View {
    let native = super::super::dispatch::current_capabilities().date_picker;
    if !native || p.commits_at_end() {
        return calendar::time_field(p);
    }
    let parts = match p.seconds {
        true => DateParts::TimeWithSeconds,
        false => DateParts::Time,
    };
    let mut el = widget(p, parts, DateStyle::Field);
    let handle = crate::view::FocusHandle::new();
    el.interaction.focus_handle = Some(handle);
    let q = p.clone();
    el.push_dynamic(Prop::AccessibilityLabel, move || {
        q.locale.with(|l| l.words.time.clone())
    });
    if let Some(id) = p.id("time") {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    finish(p, el, DateStyle::Field)
}

/// What the first widget is called inside the picker's group.
fn name_part(p: &Rc<Picker>, el: &mut Element, style: DateStyle) {
    let q = p.clone();
    el.push_dynamic(Prop::AccessibilityLabel, move || {
        q.locale.with(|l| l.words.date.clone())
    });
    let id = match style {
        DateStyle::Calendar => "calendar",
        _ => "field",
    };
    if let Some(id) = p.id(id) {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
}

/// A native picker of `parts`, following the state.
fn widget(p: &Rc<Picker>, parts: DateParts, style: DateStyle) -> Element {
    let mut el = Element::new(ElementKind::DatePicker);
    el.push_static_prop(Prop::DateParts(parts));
    el.push_static_prop(Prop::DateStyle(style));
    el.push_static_prop(Prop::ControlSize(p.size));
    let q = p.clone();
    el.push_dyn_prop(
        Prop::DateValue(DateTime::UNIX_EPOCH),
        Rc::new(move || Prop::DateValue(q.native_value())),
    );
    if p.limited {
        let q = p.clone();
        el.push_dyn_prop(
            Prop::DateLimits {
                min: None,
                max: None,
            },
            Rc::new(move || {
                let (min, max) = (q.limits)().bounds(q.shown());
                Prop::DateLimits { min, max }
            }),
        );
    }
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || q.machine.is_enabled());
    let q = p.clone();
    let (date, time) = (has_date(parts), has_time(parts));
    el.push_dynamic(Prop::Text, move || q.spoken_parts(date, time));
    let q = p.clone();
    el.handlers.part = Some(Rc::new(PartHandlers::Picker(PickerHandlers {
        model: p.model(),
        changed: PickerChanged::Date(Rc::new(move |value| {
            q.native_changed(date, time, value);
        })),
    })));
    let (q, spot) = (p.clone(), Spot::Native(parts));
    el.handlers.on_focus = Some(Rc::new(move |focused| q.focus_moved(spot, focused)));
    // Return, which goes on to the default button all the same.
    let q = p.clone();
    el.handlers.on_submit = Some(Rc::new(move || q.finish()));
    el
}

fn has_date(parts: DateParts) -> bool {
    matches!(parts, DateParts::Date | DateParts::DateAndTime)
}

fn has_time(parts: DateParts) -> bool {
    !matches!(parts, DateParts::Date)
}

/// Size `el`, and take up what a rebuild around the picker kept.
fn finish(p: &Rc<Picker>, mut el: Element, style: DateStyle) -> View {
    let parts = el.props.iter().find_map(|prop| match prop {
        Prop::DateParts(parts) => Some(*parts),
        _ => None,
    });
    let parts = parts.expect("a native picker has parts");
    if let Some(handle) = &el.interaction.focus_handle {
        p.follow_kept_focus(handle, Spot::Native(parts));
    }
    el.style.control_size = p.size;
    let q = p.clone();
    el.interaction.restyle = Some(Rc::new(move |s: &mut Style| {
        // As wide as the system's language writes it: again when that
        // changes.
        q.locale.with(|_| ());
        let size = q.native_size(parts, style);
        if s.width == Dim::Auto {
            s.width = Dim::Px(size.width);
        }
        if s.min_width == Dim::Auto {
            s.min_width = Dim::Px(size.width);
        }
        if s.height == Dim::Auto {
            s.height = Dim::Px(size.height);
        }
    }));
    View {
        place: None,
        node: ViewNode::Element(Box::new(el)),
    }
}
