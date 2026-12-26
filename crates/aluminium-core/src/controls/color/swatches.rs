//! Swatches: colours to choose from, under the panel or by themselves.

use super::super::dispatch::Common;
use super::super::glyphs;
use super::super::shell::{when_focus_kept, Shell};
use super::super::state::{Machine, Painter};
use super::model::opaque;
use super::panel::{carrier, closes, root};
use super::state::{Choice, Picker};
use crate::protocol::{AccessibilityRole, Key, PointerPhase, Prop, Rgba, Stroke};
use crate::reactive::{memo, signal, untrack, Memo, Signal};
use crate::style::{Align, Dim, Edges, Justify, Style};
use crate::theme::kit::color_space::contrast_ratio;
use crate::theme::{push_dynamic_color_prop, ColorToken, MetricToken, StateStyle, Theme};
use crate::view::{Column, Dyn, ElementBuilder, FocusHandle, Row, Shape, Surface, View};
use std::rc::Rc;

/// A colour with the edge a swatch has.
pub(super) fn chip(p: &Rc<Picker>, color: Memo<Rgba>) -> Surface {
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.swatch),
        flags: Rc::new(Default::default),
        cap: None,
    };
    let mut chip = Surface::new().focusable(false).a11y_hidden(true);
    let el = chip.el_mut();
    painter.paint(el, false);
    let q = p.clone();
    push_dynamic_color_prop(el, move || q.edge(), Prop::BorderColor);
    let q = p.clone();
    push_dynamic_color_prop(el, move || q.tint(color.get()), Prop::Background);
    chip
}

/// The swatches by themselves, in the page.
pub(super) fn in_page(p: &Rc<Picker>, common: Common) -> View {
    let q = p.clone();
    let rows = Dyn::new(move || grid(&q, &q.handle, false));
    let mut surface = root(p, common, AccessibilityRole::RadioGroup).child(rows);
    let el = surface.el_mut();
    let q = p.clone();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        if style.width == Dim::Auto {
            style.width = Dim::Px(width(&q));
        }
        style.max_width = Dim::Percent(100.0);
    }));
    surface.into()
}

/// The width of the swatches where they have all the room they want
/// (tracked).
pub(super) fn width(p: &Picker) -> f32 {
    p.palette.with(Vec::len).min(p.units()) as f32 * p.unit()
}

/// The palette under a panel, or beside a native well.
pub(super) fn palette(p: &Rc<Picker>, popup: bool) -> View {
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::RadioGroup)
        .a11y_label(p.strings.swatches.clone())
        .child(grid(p, &FocusHandle::new(), popup));
    if let Some(id) = p.id("swatches") {
        surface = surface.test_id(id);
    }
    surface.into()
}

/// The swatches, as many in a row as there is room for. `handle` focuses
/// the one that is the Tab stop: one of them is, the chosen one until the
/// arrow keys go on from it.
fn grid(p: &Rc<Picker>, handle: &FocusHandle, popup: bool) -> View {
    let choices = p.palette.get();
    let count = choices.len();
    let chosen = {
        let (q, choices) = (p.clone(), choices.clone());
        memo(move || {
            let (now, alpha) = (q.rgba.get(), q.alpha.get());
            choices.iter().position(|c| match alpha {
                true => c.color == now,
                false => opaque(c.color) == now,
            })
        })
    };
    let at = signal(None::<usize>);
    let stop = memo(move || {
        at.get()
            .or(chosen.get())
            .unwrap_or(0)
            .min(count.saturating_sub(1))
    });
    let handles: Rc<Vec<FocusHandle>> = Rc::new((0..count).map(|_| FocusHandle::new()).collect());
    let to = handles.clone();
    handle.set_action(Some(Rc::new(move || {
        if let Some(handle) = stop.try_get().and_then(|i| to.get(i)) {
            handle.focus_if_mounted();
        }
    })));
    let bound = handle.clone();
    crate::reactive::on_cleanup(move || bound.set_action(None));

    let width = signal(f32::INFINITY);
    let q = p.clone();
    let columns = memo(move || {
        let fit = match width.get() {
            // Hidden: as it will be shown.
            w if w <= 0.0 => f32::INFINITY,
            w => (w / q.unit() + 0.01).floor(),
        };
        q.units().min(fit.max(1.0) as usize)
    });
    let group = Group {
        p: p.clone(),
        chosen,
        at,
        stop,
        columns,
        handles,
        popup,
    };
    let rows = Dyn::new(move || {
        let mut column = Column::new().align(Align::Start);
        let across = columns.get();
        for (r, line) in choices.chunks(across).enumerate() {
            let cells = line.iter().enumerate();
            column = column.child(
                Row::new().children(cells.map(|(i, c)| group.swatch(r * across + i, c.clone()))),
            );
        }
        column.into()
    });
    let mut all = Column::new().align(Align::Stretch).child(rows);
    all.el_mut().interaction.shown_width = Some(width);
    all.into()
}

/// What the swatches of one grid share.
struct Group {
    p: Rc<Picker>,
    chosen: Memo<Option<usize>>,
    /// Where the arrow keys have taken the focus.
    at: Signal<Option<usize>>,
    stop: Memo<usize>,
    columns: Memo<usize>,
    handles: Rc<Vec<FocusHandle>>,
    popup: bool,
}

impl Group {
    fn swatch(&self, index: usize, choice: Choice) -> View {
        let p = &self.p;
        let (chosen, at, stop, columns) = (self.chosen, self.at, self.stop, self.columns);
        let Choice { color, name } = choice;
        let machine = Machine::new({
            let q = p.clone();
            Rc::new(move || q.machine.is_enabled())
        });
        let selected = move || chosen.get() == Some(index);
        // The ring around the colour: nothing at rest, whose border is the
        // colour's own.
        let m = machine.clone();
        let ring = Painter {
            theme: p.theme.clone(),
            pick: Rc::new(|t: &Theme| {
                let mut style = t.components.swatch;
                style.rest = StateStyle {
                    border: None,
                    border_width: None,
                    ..style.rest
                };
                style
            }),
            flags: Rc::new(move || m.flags(selected())),
            cap: None,
        };

        let shown = memo(move || color);
        let mut chip = chip(p, shown).grow().align(Align::Center);
        chip.el_mut().style.justify_content = Some(Justify::Center);
        // A tick says which is chosen where the ring's colour cannot.
        let mut tick = Shape::new(glyphs::check()).hidden(move || !selected());
        super::super::shell::sized(tick.el_mut(), |t| {
            let side = Some(t.layout.min_hit_target * TICK.0);
            (side, side)
        });
        let q = p.clone();
        let tick = tick.dynamic_stroke(move || {
            let width = q.theme.with(|t| t.metrics.get(MetricToken::BorderWidth));
            Some(Stroke::new(q.tint(ink_on(color)), width * TICK.1))
        });
        chip = chip.child(tick);

        let spoken = {
            let names = p.strings.names.clone();
            name.unwrap_or_else(|| names.spoken(color))
        };
        let (act, handles) = (p.clone(), self.handles.clone());
        let (keys, group_handles, popup) = (p.clone(), self.handles.clone(), self.popup);
        let count = self.handles.len();
        let sized = p.clone();
        let handle = self.handles[index].clone();
        when_focus_kept(&handle, move || {
            let _ = at.try_set(Some(index));
        });
        let (pressed, clicked) = (handle.clone(), handle.clone());
        let mut carrier = carrier(p.id(&format!("swatch.{index}")), handle.clone());
        let q = p.clone();
        carrier.handlers.on_focus = Some(Rc::new(move |focused| {
            if focused {
                q.reveal(&handle);
            }
        }));
        let shell = Shell {
            role: AccessibilityRole::RadioButton,
            machine,
            common: Common::take(&mut carrier),
            name: Some(Rc::new(move || spoken.clone())),
            activate: Some(Rc::new(move || {
                let pressed = act.pressed.take();
                let here = |at| clicked.widget() == Some(at);
                if pressed.is_some_and(|(at, then)| here(at) && then != color) {
                    return;
                }
                at.set(Some(index));
                act.choose(color);
                handles[index].focus_if_mounted();
            })),
            keys: Some(Rc::new(move |key, modifiers| {
                if closes(&keys, key, modifiers, popup) {
                    return true;
                }
                if !modifiers.is_empty() {
                    return false;
                }
                let across = columns.get_untracked();
                let to = match key {
                    // Chosen already: on to the default button, which in a
                    // flyout is its own, whether or not Return presses a
                    // focused control.
                    Key::Enter if untrack(|| chosen.get()) == Some(index) => {
                        if popup {
                            keys.keep();
                        }
                        return popup;
                    }
                    Key::Enter => {
                        at.set(Some(index));
                        keys.choose(color);
                        return true;
                    }
                    Key::ArrowLeft => index.checked_sub(1),
                    Key::ArrowRight => Some(index + 1),
                    Key::ArrowUp => index.checked_sub(across),
                    Key::ArrowDown => Some(index + across),
                    Key::Home => Some(0),
                    Key::End => Some(count - 1),
                    _ => return false,
                };
                if let Some(to) = to.filter(|to| *to < count) {
                    at.set(Some(to));
                    group_handles[to].focus();
                }
                true
            })),
            drag: Some(Rc::new(move |event| {
                let side = untrack(|| sized.unit());
                let inside = (0.0..=side).contains(&event.x) && (0.0..=side).contains(&event.y);
                match event.phase {
                    PointerPhase::Down => {
                        sized.pressed.set(pressed.widget().map(|at| (at, color)));
                    }
                    PointerPhase::Move => {}
                    PointerPhase::Up if inside => {}
                    _ => sized.pressed.set(None),
                }
            })),
        };
        let mut surface = shell.build(vec![chip.into()], Some(&ring), false);
        let el = surface.el_mut();
        // The ring of the chosen one fades with the colours.
        let q = p.clone();
        push_dynamic_color_prop(
            el,
            move || match q.machine.is_enabled() {
                true => ring.style().border.unwrap_or(ColorToken::Separator.into()),
                false => ColorToken::TertiaryLabel.into(),
            },
            Prop::BorderColor,
        );
        el.style.align_items = Some(Align::Stretch);
        el.style.flex_shrink = 0.0;
        el.push_dynamic(Prop::AccessibilitySelected, selected);
        let q = p.clone();
        el.push_dynamic(Prop::Focusable, move || {
            q.machine.is_enabled() && stop.get() == index
        });
        let q = p.clone();
        el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            let side = q.unit();
            style.width = Dim::Px(side);
            style.height = Dim::Px(side);
            style.padding =
                Edges::all(q.theme.with(|t| t.metrics.get(MetricToken::FocusRingWidth)));
        }));
        surface.into()
    }
}

/// A tick's side in a swatch's, and its weight in border widths.
const TICK: (f32, f32) = (0.5, 2.0);

/// Black or white, whichever reads better on `color`.
fn ink_on(color: Rgba) -> Rgba {
    let (black, white) = (Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255));
    let color = opaque(color);
    match contrast_ratio(black, color) >= contrast_ratio(white, color) {
        true => black,
        false => white,
    }
}
