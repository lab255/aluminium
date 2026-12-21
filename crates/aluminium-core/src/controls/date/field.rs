//! The field: a segment per part of the date and time in the locale's
//! order, in a text field's chrome, with the button that opens the
//! calendar. An empty optional picker is a button in its place.

use super::super::button::{label_text, text_role};
use super::super::dispatch::Common;
use super::super::field::FieldInvalid;
use super::super::shell::{Activate, Keys, Shell};
use super::super::state::{control_cap, Flags, Painter};
use super::locale::{digit, order, CalendarWords};
use super::model::{Part, Typed};
use super::state::{adjustable, Picker, Spot};
use crate::components::layout::{Grid, GridCollapse, GridColumn, GridItem};
use crate::metrics::HourCycle;
use crate::protocol::{
    AccessibilityRange, AccessibilityRole, Icon, Key, Modifiers, PointerButton, PointerMask,
    PointerPhase, Prop, Stroke, TextAlign,
};
use crate::reactive::{memo, untrack};
use crate::style::{Align, Dim, Edges, Justify, Style};
use crate::theme::{ColorToken, ComponentStyle, Length, Platform, Space, Theme};
use crate::view::{
    Button, Dyn, Element, ElementBuilder, FocusHandle, Row, Surface, Text, View, ViewNode,
};
use std::rc::Rc;

/// The picker in a field, or its button while it is empty.
pub(super) fn build(p: &Rc<Picker>, common: Common) -> View {
    let q = p.clone();
    let parts = move || {
        let mut parts = if q.has_date {
            date_parts(&q)
        } else {
            Vec::new()
        };
        if q.has_time {
            parts.extend(time_parts(&q));
        }
        parts
    };
    let body = body(p, parts, {
        let p = p.clone();
        move || {
            let mut buttons = Vec::new();
            if p.optional {
                buttons.push(clear_button(&p, true));
            }
            if p.has_date {
                buttons.push(open_button(&p));
            }
            buttons
        }
    });
    let mut root = group(p, common, body);
    chrome(p, &mut root);
    root.into()
}

/// The picker's outer surface: the one group assistive technology finds,
/// named by the app or by a [`Field`](crate::components::content::Field)
/// around it, and described by the whole value. A click on it that is not
/// on one of its parts focuses the first.
pub(super) fn group(p: &Rc<Picker>, mut common: Common, content: View) -> Surface {
    let q = p.clone();
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Group)
        .focusable(false)
        .focus_handle(&p.anchor)
        .on_click(move || {
            if q.is_enabled() && q.focus.get_untracked().is_none() {
                q.handle.focus_if_mounted();
            }
        })
        .child(content);
    common.interaction.focus_handle = Some(p.anchor.clone());
    let el = surface.el_mut();
    el.style = std::mem::take(&mut common.style);
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || q.machine.is_enabled());
    if let Some(label) = common.a11y_label.take() {
        el.push_reactive(label, Prop::AccessibilityLabel);
    }
    let q = p.clone();
    el.push_dynamic(Prop::AccessibilityHelp, move || q.spoken());
    common.apply_props(el);
    el.interaction.help_is_value = true;
    surface
}

/// Paint `surface` as a text field, following the picker's state; unpainted
/// while the picker is empty, when the button in it stands alone.
pub(super) fn chrome(p: &Rc<Picker>, surface: &mut Surface) {
    let (size, empty) = (p.size, p.empty);
    let invalid = crate::reactive::use_context::<FieldInvalid>();
    let q = p.clone();
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(move |t: &Theme| {
            if empty.get() {
                return ComponentStyle::default();
            }
            let mut style = t.components.text_field;
            if invalid
                .as_ref()
                .is_some_and(|FieldInvalid(invalid)| invalid())
            {
                let error = t.components.field_error;
                style.rest = error.or(style.rest);
                style.hover = error.or(style.hover);
                style.pressed = error.or(style.pressed);
            }
            style
        }),
        flags: Rc::new(move || Flags {
            hovered: q.machine.hovered.get(),
            // A button has a ring of its own.
            focused: !empty.get() && matches!(q.focus.get(), Some(Spot::Segment(_))),
            enabled: q.machine.is_enabled(),
            ..Flags::default()
        }),
        cap: control_cap(size),
    };
    let m = p.machine.clone();
    let el = surface.el_mut();
    el.handlers.on_hover = Some(Rc::new(move |hovered| m.hover(hovered, &None)));
    painter.paint(el, true);
    el.style.control_size = size;
    el.style.align_items = Some(Align::Stretch);
    el.style.justify_content = Some(Justify::Center);
    let theme = p.theme.clone();
    let has_buttons = p.has_date || p.optional;
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        let empty = empty.get();
        theme.with(|t| {
            style.min_height = Dim::Px(t.metrics.control_height(size));
            style.padding = if empty {
                Edges::default()
            } else {
                let inset = inset(t);
                let field = t.components.text_field.rest.padding;
                let mut padding = field.map_or(Edges::default(), |p| p.resolve(t));
                padding.top = inset;
                padding.bottom = inset;
                if has_buttons {
                    padding.right = inset;
                }
                padding
            };
        });
    }));
}

/// What the chrome keeps clear of its edge, above and below its parts.
fn inset(t: &Theme) -> f32 {
    Length::Space(Space::Xxs, 1.0).resolve(t)
}

/// What the picker holds: segments and `buttons`, or a button while it is
/// empty. Built again when the parts change places (another locale).
pub(super) fn body(
    p: &Rc<Picker>,
    parts: impl Fn() -> Vec<Piece> + 'static,
    buttons: impl Fn() -> Vec<View> + 'static,
) -> View {
    let p = p.clone();
    let pieces = {
        let empty = p.empty;
        memo(move || if empty.get() { Vec::new() } else { parts() })
    };
    Dyn::new(move || {
        let pieces = pieces.get();
        p.segments.borrow_mut().clear();
        if p.empty.get() {
            return empty_button(&p);
        }
        // The segment the focus was in keeps it in its new place.
        if let Some(Spot::Segment(part)) = p.focus.get_untracked() {
            let q = p.clone();
            crate::runtime::after_batch(move || {
                let found = q
                    .segments
                    .borrow()
                    .iter()
                    .find(|(at, _)| *at == part)
                    .map(|(_, handle)| handle.clone());
                if let Some(handle) = found.filter(|h| !h.is_focused()) {
                    handle.focus();
                }
            });
        }
        Row::new()
            .gap(Space::Related)
            .align(Align::Center)
            .grow()
            .child(segments(&p, &pieces))
            .children(buttons())
            .into()
    })
    .into()
}

/// What stands in a row of segments.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Piece {
    Part(Part),
    /// Text between parts.
    Text(String),
    /// Between the date and the time: where a narrow field breaks.
    Break,
}

fn date_parts(p: &Picker) -> Vec<Piece> {
    let (parts, separator) = p
        .locale
        .with(|l| (order(l.date_order), l.date_separator.to_string()));
    let between = || Piece::Text(separator.clone());
    let [a, b, c] = parts.map(Piece::Part);
    vec![a, between(), b, between(), c]
}

/// The time's pieces, after a break where there is a date before them.
pub(super) fn time_parts(p: &Picker) -> Vec<Piece> {
    let twelve = p.locale.with(|l| l.hour_cycle == HourCycle::H12);
    let mut pieces = Vec::new();
    if p.has_date && !p.inline {
        pieces.push(Piece::Break);
    }
    pieces.push(Piece::Part(Part::Hour));
    pieces.push(Piece::Text(":".into()));
    pieces.push(Piece::Part(Part::Minute));
    if p.seconds {
        pieces.push(Piece::Text(":".into()));
        pieces.push(Piece::Part(Part::Second));
    }
    if twelve {
        pieces.push(Piece::Part(Part::Period));
    }
    pieces
}

fn segments(p: &Rc<Picker>, pieces: &[Piece]) -> View {
    let mut runs = vec![Row::new().align(Align::Center)];
    for piece in pieces {
        let run = runs.pop().expect("there is always a run");
        let run = match piece {
            Piece::Break => {
                runs.push(run);
                Row::new().align(Align::Center)
            }
            Piece::Part(part) => run.child(segment(p, *part)),
            Piece::Text(text) => run.child(separator(p, text.clone())),
        };
        runs.push(run);
    }
    if runs.len() == 1 {
        return runs.remove(0).grow().into();
    }
    // Side by side, or the time under the date where they do not fit.
    let mut grid: View = Grid::new()
        .columns(runs.iter().map(|_| GridColumn::fit()))
        .collapse(GridCollapse::Stack)
        .row_gap(Space::Xxs)
        .column_gap(Space::Related)
        .align(Align::Center)
        .row(runs.into_iter().map(GridItem::new))
        .into();
    if let ViewNode::Element(el) = &mut grid.node {
        el.style.flex_grow = 1.0;
        el.style.flex_shrink = 1.0;
        // Narrower than its columns, so that it can tell to stack them.
        el.style.min_width = Dim::Px(0.0);
    }
    grid
}

/// What stands clear on either side of a separator, in points.
const CLEAR: f32 = 2.0;

/// Text between segments, in the field's own colour.
fn separator(p: &Rc<Picker>, text: String) -> View {
    let q = p.clone();
    let mut label = label_text(Text::new(text.clone()), p.size, &Style::default())
        .dynamic_color(move || match q.machine.is_enabled() {
            true => ColorToken::SecondaryLabel,
            false => ColorToken::TertiaryLabel,
        })
        .a11y_hidden(true);
    // AppKit's and GTK's labels keep their text clear of their edges. A
    // Win32 label draws it from its leading edge: without this it would
    // touch the segment before it.
    if p.label_chrome() < 2.0 * CLEAR - 0.5 {
        label = label.align_text(TextAlign::Center);
        let q = p.clone();
        label.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            let width = q.text_width(&text, text_role(q.size));
            style.min_width = Dim::Px((width + 2.0 * CLEAR).ceil());
        }));
    }
    label.into()
}

fn segment(p: &Rc<Picker>, part: Part) -> View {
    // The app's handle is the first segment's.
    let handle = match p.segments.borrow().is_empty() {
        true => p.handle.clone(),
        false => FocusHandle::new(),
    };
    p.segments.borrow_mut().push((part, handle.clone()));

    let q = p.clone();
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.calendar_day),
        // The segment being edited is marked as a selection is.
        flags: Rc::new(move || Flags {
            selected: q.machine.is_enabled() && q.focus.get() == Some(Spot::Segment(part)),
            enabled: q.machine.is_enabled(),
            ..Flags::default()
        }),
        cap: None,
    };
    let (q, paint) = (p.clone(), painter.clone());
    let text = label_text(
        Text::dynamic(move || shown_text(&q, part)),
        p.size,
        &Style::default(),
    )
    .align_text(TextAlign::Center)
    .dynamic_color(move || paint.foreground())
    .a11y_hidden(true);

    let (focus, keys, press) = (p.clone(), p.clone(), p.clone());
    let (key_handle, press_handle) = (handle.clone(), handle.clone());
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::SpinButton)
        .align(Align::Stretch)
        .justify(Justify::Center)
        .focus_handle(&handle)
        .on_focus(move |focused| focus.focus_moved(Spot::Segment(part), focused))
        .on_key_press(move |key, modifiers| {
            keys.is_enabled() && key_pressed(&keys, part, &key_handle, key, modifiers)
        })
        // Not a click: Space and Return are not this surface's to take.
        .on_pointer_events(PointerMask::PRESS, move |event| {
            if event.phase == PointerPhase::Down
                && event.button == Some(PointerButton::Primary)
                && press.is_enabled()
            {
                press_handle.focus();
            }
        })
        .child(text);
    let el = surface.el_mut();
    painter.paint(el, false);
    for prop in [Prop::Enabled as fn(bool) -> Prop, Prop::Focusable] {
        let q = p.clone();
        el.push_dynamic(prop, move || q.machine.is_enabled());
    }
    let q = p.clone();
    el.push_dynamic(Prop::AccessibilityLabel, move || {
        q.locale.with(|l| {
            let words = &l.words;
            match part {
                Part::Year => &words.year,
                Part::Month => &words.month,
                Part::Day => &words.day,
                Part::Hour => &words.hour,
                Part::Minute => &words.minute,
                Part::Second => &words.second,
                Part::Period => &words.day_period,
            }
            .clone()
        })
    });
    if adjustable() {
        let q = p.clone();
        el.push_dyn_prop(
            Prop::AccessibilityRange(None),
            Rc::new(move || Prop::AccessibilityRange(Some(Box::new(range(&q, part))))),
        );
        let q = p.clone();
        el.handlers.on_adjust = Some(Rc::new(move |value| {
            if q.is_enabled() {
                q.edit(|e| e.set(part, value.round() as i32));
            }
        }));
    } else {
        // The number as a themed number field gives its own, which these
        // backends read back; and in words ("October") beside the name.
        let q = p.clone();
        el.push_dynamic(Prop::Value, move || range(&q, part).value);
        let q = p.clone();
        el.push_dynamic(
            |(min, max)| Prop::Range { min, max },
            move || {
                let range = range(&q, part);
                (range.min, range.max)
            },
        );
        let q = p.clone();
        el.push_dynamic(Prop::AccessibilityHelp, move || spoken_part(&q, part));
    }
    if let Some(id) = p.id(match part {
        Part::Year => "year",
        Part::Month => "month",
        Part::Day => "day",
        Part::Hour => "hour",
        Part::Minute => "minute",
        Part::Second => "second",
        Part::Period => "period",
    }) {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    // As wide as the widest thing it shows, so that the field does not
    // move under the user.
    let q = p.clone();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        let role = text_role(q.size);
        let widest = match part {
            Part::Period => q.locale.with(|l| {
                l.names
                    .day_periods
                    .iter()
                    .map(|text| q.text_width(text, role))
                    .fold(q.text_width("––", role), f32::max)
            }),
            _ => {
                let width = if part == Part::Year { 4 } else { 2 };
                q.digits_width(width, role)
                    .max(q.text_width(&"–".repeat(width), role))
            }
        };
        q.theme.with(|t| {
            // The label adds its own.
            let side = Length::Space(Space::Xxs, 0.5).resolve(t);
            style.padding.left = side;
            style.padding.right = side;
            style.min_width = Dim::Px((widest + q.label_chrome() + 2.0 * side).ceil());
            // All of the field's height is the part's to click.
            let height = t.metrics.control_height(q.size) - 2.0 * inset(t);
            style.min_height = Dim::Px(height);
        });
    }));
    surface.into()
}

fn shown_text(p: &Picker, part: Part) -> String {
    p.locale
        .with(|l| p.entry.with(|e| e.text(part, &l.names.day_periods)))
}

/// A part's value as it is read out: a month by its name.
fn spoken_part(p: &Picker, part: Part) -> String {
    let number = p.entry.with(|e| e.number(part));
    match (part, number) {
        (Part::Month, Some(month @ 1..=12)) => p
            .locale
            .with(|l| l.names.standalone_months[month as usize - 1].clone()),
        (Part::Period, _) | (_, None) => shown_text(p, part),
        (_, Some(number)) => number.to_string(),
    }
}

fn range(p: &Picker, part: Part) -> AccessibilityRange {
    let (min, max) = p.entry.with(|e| e.step_range(part));
    let value = p.entry.with(|e| e.number(part)).unwrap_or(min);
    AccessibilityRange::new(value.into(), min.into(), max.into(), 1.0).text(spoken_part(p, part))
}

/// The keys of the segment `part`: whether it used `key`.
fn key_pressed(
    p: &Rc<Picker>,
    part: Part,
    handle: &FocusHandle,
    key: Key,
    modifiers: Modifiers,
) -> bool {
    if opens(p, key, modifiers) {
        p.open(handle);
        return true;
    }
    match key {
        Key::Tab if modifiers.is_empty() || modifiers == Modifiers::SHIFT => {
            let by = if modifiers.is_empty() { 1 } else { -1 };
            if p.move_from(part, by) {
                return true;
            }
            // Out of the segments: on to the buttons, or out of the
            // picker, and then what was typed is the value before
            // whatever takes the focus hears of it.
            p.finish_typing();
            if by < 0 || !(p.has_date || p.optional) {
                p.finish();
            }
            false
        }
        Key::Enter if modifiers.is_empty() => {
            // Not taken: the default button gets it, with the value set.
            p.finish();
            false
        }
        Key::Character(c) if modifiers.is_empty() || modifiers == Modifiers::SHIFT => {
            character(p, part, c)
        }
        _ if !modifiers.is_empty() => false,
        Key::ArrowUp | Key::ArrowDown => {
            let by = if key == Key::ArrowUp { 1 } else { -1 };
            p.edit(|e| e.step(part, by));
            true
        }
        Key::ArrowLeft | Key::ArrowRight => {
            p.move_from(part, if key == Key::ArrowRight { 1 } else { -1 });
            true
        }
        Key::Backspace | Key::Delete => {
            p.edit(|e| e.clear(part));
            true
        }
        _ => false,
    }
}

/// Whether the key opens the calendar: Alt-Down, and F4 on Windows.
fn opens(p: &Picker, key: Key, modifiers: Modifiers) -> bool {
    p.has_date
        && !p.inline
        && match key {
            Key::ArrowDown => modifiers == Modifiers::ALT,
            Key::F(4) => modifiers.is_empty() && p.platform == Platform::Windows,
            _ => false,
        }
}

fn character(p: &Rc<Picker>, part: Part, c: char) -> bool {
    if part == Part::Period {
        let Some(period) = untrack(|| p.locale.with(|l| period_of(c, &l.names.day_periods))) else {
            return false;
        };
        p.edit(|e| e.set(Part::Period, period));
        return true;
    }
    if let Some(digit) = digit(c) {
        if p.edit(|e| e.digit(part, digit)) == Typed::Full {
            p.move_from(part, 1);
        }
        return true;
    }
    // The separator after a number goes on, as it reads: `5/`. By itself
    // it is not the picker's, so a second one does not skip a part.
    let separates = matches!(c, '/' | '-' | '.' | ':' | ',')
        || untrack(|| p.locale.with(|l| l.date_separator == c));
    if separates && p.entry.with_untracked(|e| e.is_typing()) {
        p.finish_typing();
        p.move_from(part, 1);
        return true;
    }
    false
}

/// The half of the day the letter `c` stands for: `a` and `p`, or the
/// first letters of the locale's own words where they differ.
fn period_of(c: char, periods: &[String; 2]) -> Option<i32> {
    let lower = |c: char| c.to_lowercase().next();
    let first = |s: &String| s.chars().next().and_then(lower);
    let (am, pm) = (first(&periods[0]), first(&periods[1]));
    let typed = lower(c);
    if am != pm {
        if typed == am {
            return Some(0);
        }
        if typed == pm {
            return Some(1);
        }
    }
    match typed {
        Some('a') => Some(0),
        Some('p') => Some(1),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Buttons

/// The button an empty picker is.
pub(super) fn empty_button(p: &Rc<Picker>) -> View {
    let (title, act, enabled) = (p.clone(), p.clone(), p.clone());
    let mut button = Button::dynamic(move || match &title.empty_label {
        Some(label) => label(),
        None => title.locale.with(|l| l.words.no_date.clone()),
    })
    .control_size(p.size)
    .enabled(move || enabled.machine.is_enabled())
    .focus_handle(&p.handle)
    .on_click(move || act.set_today());
    if let Some(id) = p.id("empty") {
        button = button.test_id(id);
    }
    Row::new().child(button).into()
}

/// An icon button of the picker.
pub(super) struct IconButton {
    pub icon: Icon,
    /// Its part of the test identifier.
    pub id: &'static str,
    /// Its accessible name, in the picker's language.
    pub name: fn(&CalendarWords) -> &String,
    /// Its width and height.
    pub side: Rc<dyn Fn(&Picker) -> f32>,
    pub keys: Option<Keys>,
    pub handle: FocusHandle,
    pub activate: Activate,
}

pub(super) fn icon_button(p: &Rc<Picker>, button: IconButton) -> Surface {
    let IconButton {
        icon,
        id,
        name,
        side,
        keys,
        handle,
        activate,
    } = button;
    let machine = super::super::state::Machine::new({
        let q = p.clone();
        Rc::new(move || q.machine.is_enabled())
    });
    let m = machine.clone();
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.toolbar_item),
        flags: Rc::new(move || m.flags(false)),
        cap: None,
    };
    let mut carrier = Element::new(crate::view::ElementKind::Surface);
    if let Some(id) = p.id(id) {
        carrier.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    carrier.interaction.focus_handle = Some(handle);
    let q = p.clone();
    carrier.handlers.on_focus = Some(Rc::new(move |focused| q.focus_moved(Spot::Button, focused)));
    let q = p.clone();
    let shell = Shell {
        role: AccessibilityRole::Button,
        machine,
        common: Common::take(&mut carrier),
        name: Some(Rc::new(move || q.locale.with(|l| name(&l.words).clone()))),
        activate: Some(activate),
        keys,
        drag: None,
    };
    let glyph = tinted_icon(p, icon, &painter);
    let mut surface = shell.build(vec![glyph], Some(&painter), true);
    let el = surface.el_mut();
    // Sized here, not as a push button's title would be.
    el.style.control_kind = None;
    el.style.flex_shrink = 0.0;
    let q = p.clone();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        let side = side(&q);
        style.width = Dim::Px(side);
        style.height = Dim::Px(side);
    }));
    surface
}

/// `icon` at the body text's size, in `painter`'s foreground.
fn tinted_icon(p: &Rc<Picker>, icon: Icon, painter: &Painter) -> View {
    let size = {
        let q = p.clone();
        move || q.theme.type_style(text_role(q.size)).size
    };
    let base = crate::reactive::untrack(&size);
    // Built with a colour of no theme, whose stroke or tint is then
    // replaced by one that follows the button.
    let mut view: View = crate::view::icon(icon)
        .size(base)
        .color(crate::protocol::SystemColor::Label)
        .into();
    if let ViewNode::Element(el) = &mut view.node {
        let stroke = el.props.iter().find_map(|prop| match prop {
            Prop::Stroke(Some(stroke)) => Some(*stroke),
            _ => None,
        });
        let paint = painter.clone();
        match stroke {
            Some(stroke) => {
                let size = size.clone();
                el.push_dyn_prop(
                    Prop::Stroke(None),
                    Rc::new(move || {
                        Prop::Stroke(Some(Stroke {
                            color: paint.theme.resolve(paint.foreground()),
                            width: stroke.width * size() / base,
                            ..stroke
                        }))
                    }),
                );
            }
            None => {
                crate::theme::push_dynamic_color_prop(
                    el,
                    move || paint.foreground(),
                    Prop::ImageTint,
                );
                el.push_static_prop(Prop::AccessibilityHidden(true));
            }
        }
        el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            style.width = Dim::Px(size());
            style.height = Dim::Px(size());
        }));
    }
    view
}

/// The side of a button in the chrome: what the chrome leaves it, and at
/// least its icon, whose size follows the text's.
fn side_in_field(p: &Picker) -> f32 {
    let icon = p.theme.type_style(text_role(p.size)).size;
    p.theme.with(|t| {
        let left = t.metrics.control_height(p.size) - 2.0 * inset(t);
        left.max(icon + 2.0 * inset(t))
    })
}

fn open_button(p: &Rc<Picker>) -> View {
    let handle = FocusHandle::new();
    let (act, back) = (p.clone(), handle.clone());
    let (keys, keys_back) = (p.clone(), handle.clone());
    let button = IconButton {
        icon: Icon::Calendar,
        id: "open",
        name: |w| &w.open_calendar,
        side: Rc::new(side_in_field),
        keys: Some(Rc::new(move |key, modifiers| {
            let opens = opens(&keys, key, modifiers);
            if opens {
                keys.open(&keys_back);
            }
            opens
        })),
        handle,
        activate: Rc::new(move || act.open(&back)),
    };
    icon_button(p, button).into()
}

/// The button that empties an optional picker. `in_field` keeps it within
/// the chrome.
pub(super) fn clear_button(p: &Rc<Picker>, in_field: bool) -> View {
    let act = p.clone();
    let button = IconButton {
        icon: Icon::Close,
        id: "clear",
        name: |w| &w.clear_date,
        side: Rc::new(move |p| match in_field {
            true => side_in_field(p),
            false => p
                .theme
                .with(|t| t.metrics.control_height(p.size))
                .max(side_in_field(p)),
        }),
        keys: None,
        handle: FocusHandle::new(),
        activate: Rc::new(move || act.clear()),
    };
    icon_button(p, button).into()
}
