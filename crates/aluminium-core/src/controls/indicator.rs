//! Themed checkbox, switch and radio group: controls drawn as an
//! indicator (a box, a track, circles) beside their text.

use super::button::label_text;
use super::dispatch::{reader, take_value, Common};
use super::glyphs;
use super::shell::{press_takes_focus, Keys, Shell};
use super::state::{painted_background, Flags, Machine, Painter};
use crate::protocol::{
    AccessibilityRole, Appearance, ColorValue, ControlSize, Key, Prop, Rgba, Stroke, SystemColor,
};
use crate::reactive::{effect, signal, untrack, Signal};
use crate::style::{Align, Dim};
use crate::theme::kit::color_space::{composite, contrast_ratio};
use crate::theme::{use_theme, Color, ColorToken, ComponentStyle, Space, Theme, ThemeHandle};
use crate::view::{
    Dyn, Element, ElementBuilder, FocusHandle, Reactive, Row, Shape, Spacer, Surface, Text, View,
};
use std::rc::Rc;

/// The stroke width of a glyph drawn in an indicator, as a multiple of
/// the theme's hairline border width (`MetricToken::BorderWidth`): a
/// check mark is drawn at twice a border's weight.
const GLYPH_WEIGHT: f32 = 2.0;

/// A themed checkbox's or switch's props.
#[non_exhaustive]
pub struct ToggleProps {
    /// The visible text beside the indicator (a checkbox's label), also the
    /// accessible name. A switch has none.
    pub label: Option<Reactive<String>>,
    /// Whether it is on. The control shows a user's flip at once, as a
    /// native one does, and follows the value when it changes.
    pub checked: Reactive<bool>,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
}

/// A themed radio group's props.
#[non_exhaustive]
pub struct RadioProps {
    pub items: Reactive<Vec<String>>,
    /// The selected index, clamped to the items.
    pub selected: Reactive<usize>,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
}

/// What a toggle reports when the user flips it: the write-back of a
/// `bind`, then the app's handler, as the runtime does for a native one.
struct ToggleEvents {
    writeback: Option<Rc<dyn Fn(bool)>>,
    on_toggle: Option<Rc<dyn Fn(bool)>>,
}

fn bool_prop(el: &mut Element, sample: Prop) -> Option<Reactive<bool>> {
    take_value(el, sample, |p| match p {
        Prop::Checked(v) | Prop::Enabled(v) => Some(v),
        _ => None,
    })
}

fn toggle_parts(el: &mut Element, labelled: bool) -> (ToggleProps, ToggleEvents, Common) {
    let common = Common::take(el);
    let label = labelled
        .then(|| {
            take_value(el, Prop::Text(String::new()), |p| match p {
                Prop::Text(s) => Some(s),
                _ => None,
            })
        })
        .flatten();
    let props = ToggleProps {
        label,
        checked: bool_prop(el, Prop::Checked(false)).unwrap_or(Reactive::Static(false)),
        size: common.style.control_size,
        enabled: bool_prop(el, Prop::Enabled(true)).unwrap_or(Reactive::Static(true)),
    };
    let events = ToggleEvents {
        writeback: el.handlers.toggle_writeback.take(),
        on_toggle: el.handlers.on_toggle.take(),
    };
    (props, events, common)
}

/// A themed checkbox from a [`Checkbox`](crate::view::Checkbox) builder's
/// element.
pub(super) fn checkbox_from_element(mut el: Element) -> View {
    let (props, events, common) = toggle_parts(&mut el, true);
    toggle(props, events, common, false)
}

/// A themed switch from a [`Switch`](crate::view::Switch) builder's
/// element.
pub(super) fn switch_from_element(mut el: Element) -> View {
    let (props, events, common) = toggle_parts(&mut el, false);
    toggle(props, events, common, true)
}

/// A local copy of a controlled value: it starts at the source's value,
/// follows the source whenever it changes, and takes the user's changes
/// at once (the source may or may not take them).
pub(super) fn mirror<T: Clone + PartialEq + 'static>(source: Reactive<T>) -> Signal<T> {
    match source {
        Reactive::Static(v) => signal(v),
        Reactive::Dynamic(f) => {
            let local = signal(untrack(|| f()));
            effect(move || {
                let v = f();
                if untrack(|| local.get()) != v {
                    local.set(v);
                }
            });
            local
        }
    }
}

/// A glyph shape `size(theme)` points square (following the theme),
/// stroked in `painter`'s foreground.
pub(super) fn glyph(
    path: crate::protocol::ShapePath,
    size: fn(&Theme) -> f32,
    painter: &Painter,
) -> Shape {
    let p = painter.clone();
    let mut shape = Shape::new(path).no_fill();
    super::shell::sized(shape.el_mut(), move |t| (Some(size(t)), Some(size(t))));
    shape.dynamic_stroke(move || {
        let weight = p.theme.with(|t| t.metrics.border_width * GLYPH_WEIGHT);
        Some(Stroke::new(p.theme.resolve(p.foreground()), weight))
    })
}

/// The colour of an on switch's thumb or a selected radio button's dot,
/// which the style gives as `color` (white in the shared table), on
/// `fill`, the colour the part under it paints now
/// ([`painted_background`]). See [`pick_mark`].
fn mark_on_accent(
    handle: &ThemeHandle,
    theme: &Theme,
    color: Option<Color>,
    fill: Option<Color>,
) -> Option<Color> {
    let high = theme.resolves_high(handle.increase_contrast());
    pick_mark(theme, handle.appearance(), high, color, fill)
}

/// A switch's knob or a radio button's dot that stands out on `fill`, the
/// colour the part under it paints (`None`: it paints nothing, and the
/// window shows through).
///
/// * A system fill is the platform's, and only the platform knows its live
///   value (a user's accent, a contrast theme, Windows in light mode under
///   an app asking for more contrast). The mark is then the platform's own
///   text colour for that fill, which the OS keeps readable in every
///   palette: `TextOnAccent` on the accent, `SelectedContentText` on a
///   selection, `Label` on a window or control background. A system fill
///   with no such pair (a separator or text colour used as a fill) keeps
///   the style's colour: a known limit.
/// * A literal fill is measured, composited over the theme's window
///   background when translucent. The style's own colour stays where it
///   reads at 3:1 (a kit's white knob on its accent, on a fill the app made
///   dark); otherwise the mark is the first literal colour of `OnAccent`,
///   `Label`, white and black that does. White or black always does. The
///   core does not know the surface a control sits on, so a translucent
///   fill over a surface other than the window is measured over the window:
///   a known limit.
///
/// A platform preset's marks are its platform's and are left as they are.
pub(super) fn pick_mark(
    theme: &Theme,
    appearance: Appearance,
    high: bool,
    color: Option<Color>,
    fill: Option<Color>,
) -> Option<Color> {
    let color = color?;
    if theme.native_palette.is_some() {
        return Some(color);
    }
    let literal = |c: Color| match theme.resolve_with(c, appearance, high) {
        ColorValue::Rgba(rgba) => Some(rgba),
        ColorValue::System(_) => None,
    };
    let base = match appearance {
        Appearance::Dark => Rgba::rgb(0, 0, 0),
        _ => Rgba::rgb(255, 255, 255),
    };
    let window = match theme.resolve_with(ColorToken::WindowBackground, appearance, high) {
        ColorValue::Rgba(window) => composite(window, base),
        ColorValue::System(s) => return Some(system_pair(s).map_or(color, Color::System)),
    };
    let under = match fill.map(|f| theme.resolve_with(f, appearance, high)) {
        None => window,
        Some(ColorValue::Rgba(fill)) => composite(fill, window),
        Some(ColorValue::System(s)) => return Some(system_pair(s).map_or(color, Color::System)),
    };
    let ratio = |mark: Rgba| contrast_ratio(composite(mark, under), under);
    let candidates = [
        color,
        ColorToken::OnAccent.into(),
        ColorToken::Label.into(),
        Color::Rgba(Rgba::rgb(255, 255, 255)),
        Color::Rgba(Rgba::rgb(0, 0, 0)),
    ];
    let picked = candidates
        .into_iter()
        .find(|&mark| literal(mark).is_some_and(|m| ratio(m) >= 3.0));
    Some(picked.unwrap_or(color))
}

/// The platform's text colour for a system fill, which it keeps readable on
/// that fill in every palette and contrast theme.
fn system_pair(fill: SystemColor) -> Option<SystemColor> {
    match fill {
        SystemColor::Accent => Some(SystemColor::TextOnAccent),
        SystemColor::SelectedContentBackground => Some(SystemColor::SelectedContentText),
        SystemColor::WindowBackground | SystemColor::ControlBackground => Some(SystemColor::Label),
        _ => None,
    }
}

fn toggle(props: ToggleProps, events: ToggleEvents, common: Common, switch: bool) -> View {
    let theme = use_theme();
    let machine = Machine::new(reader(props.enabled));
    let checked = mirror(props.checked);
    let m = machine.clone();
    let flags = Rc::new(move || m.flags(checked.get()));
    let indicator = Painter {
        theme: theme.clone(),
        pick: if switch {
            Rc::new(|t: &Theme| t.components.switch)
        } else {
            Rc::new(|t: &Theme| t.components.checkbox)
        },
        flags: flags.clone(),
        cap: None,
    };
    let pick: fn(&Theme) -> ComponentStyle = if switch {
        |t| t.components.switch
    } else {
        |t| t.components.checkbox
    };
    let mut part = Surface::new().a11y_hidden(true);
    super::shell::part(part.el_mut(), pick);
    indicator.paint(part.el_mut(), super::state::rings_itself());
    let part = if switch {
        fn thumb_style(t: &Theme) -> ComponentStyle {
            // The thumb of an on switch takes the track's foreground.
            let mut thumb = t.components.switch_thumb;
            if thumb.selected.background.is_none() {
                thumb.selected.background = t.components.switch.rest.foreground;
            }
            thumb
        }
        let thumb = Painter {
            theme: theme.clone(),
            pick: {
                let handle = theme.clone();
                let track = indicator.clone();
                Rc::new(move |t: &Theme| {
                    let mut thumb = thumb_style(t);
                    // On the colour the track paints when on, which is
                    // when the knob takes this colour.
                    let fill = track.selected_background_in(t);
                    let on = &mut thumb.selected.background;
                    *on = mark_on_accent(&handle, t, *on, fill);
                    thumb
                })
            },
            flags,
            cap: None,
        };
        let mut knob = Surface::new();
        super::shell::part(knob.el_mut(), thumb_style);
        thumb.paint(knob.el_mut(), false);
        // The thumb sits at the leading end when off and the trailing end
        // when on: the spacer on the other side takes the free space. It
        // is inset from the track by half their height difference.
        let mut track = Row::new().grow().align(Align::Center);
        track.el_mut().style.set_sizer(|t, style| {
            let track = t.components.switch.rest.resolved_size(t).1.unwrap_or(0.0);
            let thumb = thumb_style(t).rest.resolved_size(t).1.unwrap_or(0.0);
            style.padding = crate::style::Edges::all(((track - thumb) / 2.0).max(0.0));
        });
        part.child(
            track
                .child(Spacer::new().hidden(move || !checked.get()))
                .child(knob)
                .child(Spacer::new().hidden(move || checked.get())),
        )
    } else {
        part.align(Align::Center)
            .justify(crate::style::Justify::Center)
            .child(
                glyph(
                    glyphs::check(),
                    |t| t.components.checkbox.rest.resolved_size(t).1.unwrap_or(0.0),
                    &indicator,
                )
                .hidden(move || !checked.get()),
            )
    };
    let mut content: Vec<View> = vec![part.into()];
    let label = props.label.map(reader);
    if let Some(label) = &label {
        let label = label.clone();
        let m = machine.clone();
        let text = label_text(Text::dynamic(move || label()), props.size, &common.font)
            .dynamic_color(move || {
                if m.is_enabled() {
                    crate::theme::ColorToken::Label
                } else {
                    crate::theme::ColorToken::TertiaryLabel
                }
            })
            .a11y_hidden(true);
        content.push(text.into());
    }
    let ToggleEvents {
        writeback,
        on_toggle,
    } = events;
    let flip = Rc::new(move || {
        let value = !checked.get_untracked();
        checked.set(value);
        if let Some(f) = &writeback {
            f(value);
        }
        if let Some(f) = &on_toggle {
            f(value);
        }
    });
    let shell = Shell {
        role: if switch {
            AccessibilityRole::Switch
        } else {
            AccessibilityRole::Checkbox
        },
        machine,
        common,
        name: label,
        activate: Some(flip),
        keys: None,
        drag: None,
    };
    let row = Row::new()
        .gap(Space::Related)
        .align(Align::Center)
        .children(content);
    let mut surface = shell.build(vec![row.into()], None, false);
    surface
        .el_mut()
        .push_dynamic(Prop::Checked, move || checked.get());
    if surface.el_mut().style.align_items == Some(Align::Center) {
        // A checkbox's text starts at the leading edge, like a native one.
        surface.el_mut().style.align_items = Some(Align::Start);
    }
    if switch {
        // As wide as its own track, which a theme sizes, not as the native
        // switch it stands in for: a wider track would be cut off. The
        // app's own width wins.
        let style = &mut surface.el_mut().style;
        let (width, min_width) = (style.width, style.min_width);
        if width == Dim::Auto {
            style.set_sizer(move |t, style| {
                if let Some(track) = t.components.switch.rest.resolved_size(t).0 {
                    style.width = Dim::Px(track);
                    if min_width == Dim::Auto {
                        style.min_width = Dim::Px(track);
                    }
                }
            });
        }
    }
    surface.into()
}

// ---------------------------------------------------------------------------
// Radio group

/// A themed radio group from a [`RadioGroup`](crate::view::RadioGroup)
/// builder's element.
pub(super) fn radio_from_element(mut el: Element) -> View {
    let common = Common::take(&mut el);
    let props = RadioProps {
        items: items_prop(&mut el),
        selected: selected_prop(&mut el),
        size: common.style.control_size,
        enabled: bool_prop(&mut el, Prop::Enabled(true)).unwrap_or(Reactive::Static(true)),
    };
    let events = ChoiceEvents::take(&mut el);
    radio(props, events, common)
}

pub(super) fn items_prop(el: &mut Element) -> Reactive<Vec<String>> {
    take_value(el, Prop::Items(Vec::new()), |p| match p {
        Prop::Items(v) => Some(v),
        _ => None,
    })
    .unwrap_or(Reactive::Static(Vec::new()))
}

pub(super) fn selected_prop(el: &mut Element) -> Reactive<usize> {
    take_value(el, Prop::Selected(0), |p| match p {
        Prop::Selected(v) => Some(v),
        _ => None,
    })
    .unwrap_or(Reactive::Static(0))
}

/// What a choice reports when the user picks an option.
pub(super) struct ChoiceEvents {
    writeback: Option<Rc<dyn Fn(usize)>>,
    on_select: Option<Rc<dyn Fn(usize)>>,
}

impl ChoiceEvents {
    pub fn take(el: &mut Element) -> Self {
        ChoiceEvents {
            writeback: el.handlers.select_writeback.take(),
            on_select: el.handlers.on_select.take(),
        }
    }

    pub fn new(on_select: Option<Rc<dyn Fn(usize)>>, writeback: Option<Rc<dyn Fn(usize)>>) -> Self {
        ChoiceEvents {
            writeback,
            on_select,
        }
    }
}

/// The selection model shared by radio groups, selects and segmented
/// controls: the items, the selected index (a mirror of the source,
/// clamped to the items), and picking.
#[derive(Clone)]
pub(super) struct Choice {
    pub items: Rc<dyn Fn() -> Vec<String>>,
    pub selected: Signal<usize>,
    pick: Rc<dyn Fn(usize)>,
}

impl Choice {
    pub fn new(
        items: Reactive<Vec<String>>,
        selected: Reactive<usize>,
        events: ChoiceEvents,
    ) -> Self {
        let items = reader(items);
        let selected = mirror(selected);
        let ChoiceEvents {
            writeback,
            on_select,
        } = events;
        let count = items.clone();
        let pick = Rc::new(move |index: usize| {
            let len = untrack(|| count().len());
            // Like a native control: only a change, to an existing item,
            // is reported.
            if index >= len || index == selected.get_untracked() {
                return;
            }
            selected.set(index);
            if let Some(f) = &writeback {
                f(index);
            }
            if let Some(f) = &on_select {
                f(index);
            }
        });
        Choice {
            items,
            selected,
            pick,
        }
    }

    /// The selected index, clamped to the items (tracked).
    pub fn current(&self) -> usize {
        let len = (self.items)().len();
        self.selected.get().min(len.saturating_sub(1))
    }

    /// The user picked `index`.
    pub fn pick(&self, index: usize) {
        (self.pick)(index)
    }

    /// Arrow keys move the selection; Home and End go to the ends.
    pub fn keys(&self) -> Keys {
        let choice = self.clone();
        Rc::new(move |key, modifiers| {
            if !modifiers.is_empty() {
                return false;
            }
            let len = untrack(|| (choice.items)().len());
            if len == 0 {
                return false;
            }
            let current = untrack(|| choice.current());
            let next = match key {
                Key::ArrowDown | Key::ArrowRight => (current + 1).min(len - 1),
                Key::ArrowUp | Key::ArrowLeft => current.saturating_sub(1),
                Key::Home => 0,
                Key::End => len - 1,
                _ => return false,
            };
            choice.pick(next);
            true
        })
    }

    /// Put the selection on the control's surface as its accessibility
    /// value: the items and the selected index.
    pub fn expose(&self, el: &mut Element) {
        let items = self.items.clone();
        el.push_dynamic(Prop::Items, move || items());
        let choice = self.clone();
        el.push_dynamic(Prop::Selected, move || choice.current());
    }
}

fn radio(props: RadioProps, events: ChoiceEvents, mut common: Common) -> View {
    let theme = use_theme();
    let machine = Machine::new(reader(props.enabled));
    let choice = Choice::new(props.items, props.selected, events);
    let size = props.size;
    // The app's font (`.font_size(..)` and the like) is the rows' text's.
    let font = Rc::new(common.font.clone());
    let group = &mut common.interaction.focus_handle;
    let group = group.get_or_insert_with(FocusHandle::new).clone();
    let group = press_takes_focus().then_some(group);
    let rows = {
        let choice = choice.clone();
        let machine = machine.clone();
        let theme = theme.clone();
        Dyn::new(move || {
            let items = (choice.items)();
            let mut column = crate::view::Column::new().gap(Space::Related);
            for (index, item) in items.into_iter().enumerate() {
                column = column.child(radio_row(
                    &theme, &machine, &choice, &group, index, item, size, &font,
                ));
            }
            column.into()
        })
    };
    let shell = Shell {
        role: AccessibilityRole::RadioGroup,
        machine,
        common,
        name: None,
        activate: None,
        keys: Some(choice.keys()),
        drag: None,
    };
    let mut surface = shell.build(vec![rows.into()], None, false);
    choice.expose(surface.el_mut());
    let style = &mut surface.el_mut().style;
    if style.align_items == Some(Align::Center) {
        style.align_items = Some(Align::Start);
    }
    surface.into()
}

/// One radio button: its circle and its text. A press on it gives `group`, if any,
/// the focus, and a click picks it. It is part of the group's one accessibility
/// element.
#[allow(clippy::too_many_arguments)]
fn radio_row(
    theme: &ThemeHandle,
    machine: &Machine,
    choice: &Choice,
    group: &Option<FocusHandle>,
    index: usize,
    item: String,
    size: ControlSize,
    font: &super::dispatch::Font,
) -> View {
    let m = machine.clone();
    let c = choice.clone();
    let on = move || c.current() == index;
    // Each row has its own hover and press; enabled and focus are the
    // group's.
    let own = Machine::new(machine.enabled.clone());
    let flags = {
        let on = on.clone();
        let m = m.clone();
        let own = own.clone();
        Rc::new(move || {
            let mut flags = m.flags(on());
            // Only the selected button shows the group's focus.
            flags.focused &= flags.selected;
            flags.hovered = own.hovered.get();
            flags.pressed = own.pressed.get();
            flags
        })
    };
    let circle = Painter {
        theme: theme.clone(),
        pick: {
            let handle = theme.clone();
            let flags = flags.clone();
            Rc::new(move |t: &Theme| {
                // The dot is drawn in the foreground; the selected circle
                // keeps its accent fill. The dot, shown only when the
                // button is selected, is chosen against the colour the
                // circle paints then.
                let mut radio = t.components.radio;
                let on = Flags {
                    selected: true,
                    ..flags()
                };
                let fill = painted_background(&radio, on, t);
                let dot = &mut radio.rest.foreground;
                *dot = mark_on_accent(&handle, t, *dot, fill);
                radio
            })
        },
        flags,
        cap: None,
    };
    let mut dot_surface = Surface::new()
        .align(Align::Center)
        .justify(crate::style::Justify::Center);
    super::shell::part(dot_surface.el_mut(), |t| t.components.radio);
    circle.paint(dot_surface.el_mut(), super::state::rings_itself());
    let dot = {
        let p = circle.clone();
        let on = on.clone();
        let mut dot = Shape::new(glyphs::dot())
            .dynamic_fill(move || p.foreground())
            .hidden(move || !on());
        super::shell::sized(dot.el_mut(), |t| {
            let h = t.components.radio.rest.resolved_size(t).1;
            (h, h)
        });
        dot
    };
    let m2 = machine.clone();
    let text = label_text(Text::new(item), size, font).dynamic_color(move || {
        if m2.is_enabled() {
            crate::theme::ColorToken::Label
        } else {
            crate::theme::ColorToken::TertiaryLabel
        }
    });
    let c = choice.clone();
    let enabled = machine.enabled.clone();
    let hover = own.clone();
    let group = group.clone();
    Surface::new()
        .focusable(false)
        .a11y_hidden(true)
        .on_hover(move |h| hover.hover(h, &None))
        .on_pointer_events(crate::protocol::PointerMask::PRESS, move |e| {
            if e.button == Some(crate::protocol::PointerButton::Primary) {
                own.pointer(&e);
                if e.phase == crate::protocol::PointerPhase::Down && own.is_enabled() {
                    if let Some(group) = &group {
                        group.focus();
                    }
                }
            }
        })
        .on_click(move || {
            if enabled() {
                c.pick(index)
            }
        })
        .child(
            Row::new()
                .gap(Space::Related)
                .align(Align::Center)
                .child(dot_surface.child(dot))
                .child(text),
        )
        .into()
}
