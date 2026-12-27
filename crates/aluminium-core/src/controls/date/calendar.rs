//! The month calendar: a header with the month and two chevrons, the names
//! of the week's days, and six weeks of days. Its widgets are made once:
//! another month patches their text.

use super::super::dispatch::Common;
use super::super::flyout;
use super::super::shell::{when_focus_kept, Keys};
use super::super::state::{Machine, Painter};
use super::field;
use super::locale::{week_start, CalendarWords};
use super::model::{Limits, YEARS};
use super::state::{now, Picker, Spot};
use crate::components::layout::{Grid, GridColumn, GridItem};
use crate::protocol::{
    AccessibilityRole, ButtonRole, Date, Icon, Key, Modifiers, PointerMask, PointerPhase, Prop,
    TextAlign,
};
use crate::reactive::{effect, memo, on_cleanup, signal, untrack, Memo, Signal};
use crate::style::{Align, Dim, Justify, Style};
use crate::theme::{
    ColorToken, ComponentStyle, FocusRingStyle, Length, MetricToken, Space, TextRole, Theme,
};
use crate::view::overlay::key_surface;
use crate::view::{Column, Dyn, ElementBuilder, FocusHandle, Row, Surface, Text, View};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const DAYS: usize = 7;
/// Always six, so that a calendar is as tall in every month.
const WEEKS: usize = 6;

/// The calendar in the page, above a field for the time when the picker
/// has one, or the button it is while it is empty.
pub(super) fn in_page(p: &Rc<Picker>, common: Common) -> View {
    let q = p.clone();
    let body = Dyn::new(move || {
        if q.empty.get() {
            q.handle.set_action(None);
            return field::empty_button(&q);
        }
        let mut column = Column::new()
            .gap(Space::Related)
            .align(Align::Start)
            .child(build(&q, Shown::InPage));
        let mut under = Vec::<View>::new();
        if q.has_time {
            under.push(time_field(&q));
        }
        if q.optional {
            under.push(field::clear_button(&q, false));
        }
        if !under.is_empty() {
            column = column.child(
                Row::new()
                    .gap(Space::Related)
                    .align(Align::Center)
                    .children(under),
            );
        }
        column.into()
    });
    field::group(p, common, body.into()).into()
}

/// The time's segments in a chrome of their own, under the calendar.
pub(super) fn time_field(p: &Rc<Picker>) -> View {
    let q = p.clone();
    let mut surface = Surface::new().child(field::body(p, move || field::time_parts(&q), Vec::new));
    field::chrome(p, &mut surface);
    surface.into()
}

/// What a mounted calendar shares between its days.
struct Month {
    p: Rc<Picker>,
    /// The first day of the month shown.
    first: Memo<Date>,
    /// The day in the first cell: the start of `first`'s week.
    start: Memo<Date>,
    today: Memo<Date>,
    /// Set as the user points at a day, to read the clock again.
    looked: Signal<()>,
    /// The user asks for more contrast, or the theme does.
    high: Memo<bool>,
    chosen: Memo<Option<Date>>,
    limits: Memo<Limits>,
    /// The cell the keyboard focus is on.
    focused: Signal<Option<usize>>,
    cells: Vec<FocusHandle>,
    popup: bool,
}

/// Run `f` at each midnight of the core's clock while the calendar is
/// shown: one timer at a time, for the next midnight, cancelled with the
/// calendar. After `reset`, which it tracks, the next one is another.
fn at_midnight(reset: impl Fn() + 'static, f: impl Fn() + 'static) {
    type Next = Rc<RefCell<Option<crate::timer::IntervalHandle>>>;
    fn schedule(next: &Next, f: &Rc<dyn Fn()>) {
        let time = now().time;
        let seconds =
            u64::from(time.hour) * 3600 + u64::from(time.minute) * 60 + u64::from(time.second);
        let ms = (24 * 3600 - seconds.min(24 * 3600 - 1)) * 1000;
        if cfg!(debug_assertions) {
            crate::headless::detached::note_until_midnight(ms);
        }
        let (again, g) = (Rc::downgrade(next), f.clone());
        let timer = crate::timer::try_interval(ms, move || {
            let Some(next) = again.upgrade() else {
                return;
            };
            // Once: the next midnight is a day on, or less if the clock
            // moved.
            next.borrow_mut().take();
            g();
            schedule(&next, &g);
        });
        // Housekeeping, not the app's work: an app's tests still go idle
        // with a calendar on screen.
        let timer = timer.ok();
        if let Some(timer) = &timer {
            timer.set_background(true);
        }
        *next.borrow_mut() = timer;
    }
    let next: Next = Rc::new(RefCell::new(None));
    let f: Rc<dyn Fn()> = Rc::new(f);
    let of = next.clone();
    effect(move || {
        reset();
        untrack(|| schedule(&of, &f));
    });
    on_cleanup(move || {
        next.borrow_mut().take();
    });
}

/// How a day looks and reads, but for the pointer and the focus.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    chosen: bool,
    today: bool,
    /// Of the month before or after.
    outside: bool,
    available: bool,
}

/// The width of a calendar with the room it would have, and near enough
/// its height (tracked).
pub(super) fn size(p: &Picker) -> (f32, f32) {
    let side = day_side(p);
    let columns = if p.week_numbers { DAYS + 1 } else { DAYS };
    let width = (side * columns as f32).max(header_width(p, side));
    // The header, the days' names and the weeks.
    (width, side * (WEEKS + 2) as f32)
}

/// Where a calendar is built.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shown {
    InPage,
    /// In a flyout, which opens with it.
    Opened,
    /// In a flyout, over the calendar of the picker before this one, which
    /// had the keyboard focus or not.
    GoesOn {
        focused: bool,
    },
}

pub(super) fn build(p: &Rc<Picker>, shown: Shown) -> View {
    let popup = shown != Shown::InPage;
    let q = p.clone();
    let first = memo(move || {
        let cursor = q.cursor.get();
        Date { day: 1, ..cursor }
    });
    let q = p.clone();
    let start = memo(move || week_start(first.get(), q.locale.with(|l| l.first_weekday)));
    // Read again with each key, click and move of the pointer over a day,
    // at midnight by the core's clock, as a calendar outlives a day, and
    // when the backend reports that the clock was set.
    let looked = signal(());
    let system = crate::view::presentation::use_calendar_locale();
    let clock_set = system.clone();
    let q = p.clone();
    let today = memo(move || {
        q.cursor.get();
        looked.get();
        system();
        now().date
    });
    at_midnight(move || drop(clock_set()), move || looked.set(()));
    let q = p.clone();
    let chosen = memo(move || (!q.empty.get()).then(|| q.shown().date));
    let limits = p.limits.clone();
    let month = Rc::new(Month {
        p: p.clone(),
        first,
        start,
        today,
        looked,
        high: {
            let theme = p.theme.clone();
            memo(move || {
                let increase = theme.increase_contrast();
                theme.with(|t| t.resolves_high(increase))
            })
        },
        chosen,
        limits: memo(move || limits()),
        focused: signal(None),
        cells: (0..WEEKS * DAYS).map(|_| FocusHandle::new()).collect(),
        popup,
    });
    follow_cursor(&month);
    follow_rebuild(&month);

    let side = {
        let q = p.clone();
        memo(move || day_side(&q))
    };
    let title = {
        let (q, paint) = (p.clone(), p.clone());
        Text::dynamic(move || q.locale.with(|l| l.month_and_year(first.get())))
            .text_style(TextRole::Headline)
            .dynamic_color(move || foreground(&paint, ColorToken::Label))
            .a11y_hidden(true)
            // As wide in every month.
            .grow()
    };
    let mut header = Row::new()
        .align(Align::Center)
        .padding(crate::theme::Insets::from((Space::Xxs, 0.0)))
        .child(title);
    header.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.min_height = Dim::Px(side.get());
    }));

    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Calendar)
        .align(Align::Stretch)
        // The days first and the chevrons after them, though they stand
        // above: one Tab stop for the days, then the chevrons.
        .child(header)
        .child(grid(&month, side))
        .child(chevron(&month, side, -1))
        .child(chevron(&month, side, 1));
    if popup && flyout::takes_return() {
        // Return chooses from anywhere in the calendar, and does not reach
        // the default button of the window beneath.
        let m = month.clone();
        surface = surface.child(key_surface(ButtonRole::Default, move || m.choose_cursor()));
    }
    let q = p.clone();
    let el = surface.el_mut();
    el.push_dynamic(Prop::AccessibilityLabel, move || {
        q.locale.with(|l| l.month_and_year(first.get()))
    });
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || q.machine.is_enabled());
    if let Some(id) = p.id("calendar") {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    let q = p.clone();
    // Popped up, it has the flyout's width.
    if !popup {
        el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            style.width = Dim::Px(size(&q).0);
            style.max_width = Dim::Percent(100.0);
        }));
    }

    if popup {
        // After the panel's own request for the focus, so that it wins.
        let m = month.clone();
        crate::runtime::after_batch(move || {
            let focuses = match shown {
                Shown::GoesOn { focused } => focused && m.p.lost_focus(),
                _ => true,
            };
            if focuses {
                m.focus_cursor();
            }
        });
    } else {
        let m = month.clone();
        p.handle.set_action(Some(Rc::new(move || m.focus_cursor())));
        let handle = p.handle.clone();
        crate::reactive::on_cleanup(move || handle.set_action(None));
    }
    surface.into()
}

/// A colour of the calendar's own text, dimmed with the picker.
fn foreground(p: &Picker, color: ColorToken) -> ColorToken {
    match p.machine.is_enabled() {
        true => color,
        false => ColorToken::TertiaryLabel,
    }
}

/// The side of a day: the larger of what a pointer can hit and the widest
/// day's number with room around it.
fn day_side(p: &Picker) -> f32 {
    let number = p.digits_width(2, TextRole::Body) + p.label_chrome();
    p.theme.with(|t| {
        let room = Length::Space(Space::Xs, 1.0).resolve(t);
        t.layout.min_hit_target.max(number + room).ceil()
    })
}

/// The width of the header with the widest month's name, so that the
/// calendar is as wide in every month.
fn header_width(p: &Picker, side: f32) -> f32 {
    let year = p.cursor.with(|d| d.year);
    let title = p.locale.with(|l| {
        (1..=12)
            .map(|month| Date {
                year,
                month,
                day: 1,
            })
            .map(|date| p.text_width(&l.month_and_year(date), TextRole::Headline))
            .fold(0.0, f32::max)
    });
    let insets = p
        .theme
        .with(|t| 2.0 * Length::Space(Space::Xxs, 1.0).resolve(t));
    (title + p.label_chrome() + insets + 2.0 * side).ceil()
}

/// Keep the focus on the cursor's day, and say when the month changes.
fn follow_cursor(month: &Rc<Month>) {
    let m = month.clone();
    let shown = Cell::new(None);
    effect(move || {
        let cursor = m.p.cursor.get();
        let start = m.start.get();
        untrack(|| {
            let first = m.first.get();
            let turned = shown.replace(Some(first)).is_some_and(|old| old != first);
            let restored = m.p.restored.take() == Some(cursor);
            if turned && !restored {
                crate::view::chrome::announce(m.p.locale.with(|l| l.month_and_year(first)));
            }
            let index = index_of(cursor, start);
            // The keyboard's place in the calendar moves with the cursor,
            // whoever moved it.
            if m.focused.get().is_some_and(|at| Some(at) != index) {
                m.focus_cursor();
            }
        });
    });
}

/// Leave what the user is doing with the day that has the focus, and take
/// over what the calendar left that this one is built in place of. The days
/// ask afterwards which of them has the focus.
fn follow_rebuild(month: &Rc<Month>) {
    let m = month.clone();
    on_cleanup(move || {
        let focused = untrack(|| m.focused.try_get()).flatten();
        if let Some(handle) = focused.and_then(|i| m.cells.get(i)) {
            m.p.leave_draft(handle);
        }
    });
    let m = month.clone();
    crate::runtime::after_batch(move || {
        for handle in &m.cells {
            let draft = handle.take_carried();
            if handle.is_focused() && !m.p.is_gone() {
                m.p.go_on_with(draft);
            }
        }
    });
}

/// The cell `date` is in, in a calendar from `start`.
fn index_of(date: Date, start: Date) -> Option<usize> {
    (0..WEEKS * DAYS).find(|i| start.add_days(*i as i64) == Some(date))
}

impl Month {
    /// Focus the cursor's day. Queued as the calendar opens, so the
    /// calendar and its picker may be gone by now.
    fn focus_cursor(&self) {
        let (cursor, start) = untrack(|| (self.p.cursor.try_get(), self.start.try_get()));
        let index = cursor
            .zip(start)
            .and_then(|(cursor, start)| index_of(cursor, start));
        if let Some(handle) = index.and_then(|i| self.cells.get(i)) {
            handle.focus();
        }
    }

    /// Move the cursor to `to`, where the calendar goes that far. From a
    /// year the app set beyond it, to the nearest day it has.
    fn go(&self, to: Option<Date>) {
        let within = |d: &Date| (YEARS.0..=YEARS.1).contains(&d.year);
        let to = match self.p.cursor.get_untracked() {
            at if within(&at) => to.filter(within),
            at if at.year < YEARS.0 => Date::new(YEARS.0, 1, 1).ok(),
            _ => Date::new(YEARS.1, 12, 31).ok(),
        };
        if let Some(to) = to {
            self.p.note_terms();
            self.p.cursor.set(to);
        }
    }

    fn choose_cursor(&self) {
        self.p.choose(self.p.cursor.get_untracked());
    }

    fn key(&self, key: Key, modifiers: Modifiers) -> bool {
        let cursor = self.p.cursor.get_untracked();
        let months = |n: i32| match () {
            _ if modifiers.is_empty() => Some(n),
            _ if modifiers == Modifiers::SHIFT => Some(12 * n),
            _ => None,
        };
        let to = match key {
            Key::PageUp | Key::PageDown => match months(if key == Key::PageUp { -1 } else { 1 }) {
                Some(months) => cursor.add_months(months),
                None => return false,
            },
            _ if !modifiers.is_empty() => return false,
            Key::ArrowLeft => cursor.add_days(-1),
            Key::ArrowRight => cursor.add_days(1),
            Key::ArrowUp => cursor.add_days(-(DAYS as i64)),
            Key::ArrowDown => cursor.add_days(DAYS as i64),
            Key::Home | Key::End => {
                let first = self.p.locale.get_untracked().first_weekday;
                let start = week_start(cursor, first);
                match key {
                    Key::Home => Some(start),
                    _ => start.add_days(DAYS as i64 - 1),
                }
            }
            Key::Enter => {
                self.choose_cursor();
                return true;
            }
            Key::Escape if self.popup => {
                self.p.dismiss();
                return true;
            }
            _ => return false,
        };
        self.go(to);
        true
    }
}

/// The names of the week's days, then the days.
fn grid(month: &Rc<Month>, side: Memo<f32>) -> View {
    let number = {
        let q = month.p.clone();
        memo(move || number_width(&q, side.get()))
    };
    let weeks = month.p.week_numbers;
    let columns = if weeks { DAYS + 1 } else { DAYS };
    let mut grid = Grid::new()
        .columns((0..columns).map(|_| GridColumn::fill().align(Align::Center)))
        .align(Align::Center)
        .gap(0.0);

    let mut headings = Vec::<GridItem>::new();
    if weeks {
        headings.push(GridItem::new(Row::new()));
    }
    let narrow = {
        let p = month.p.clone();
        memo(move || headings_are_narrow(&p, side.get()))
    };
    headings.extend((0..DAYS).map(|i| GridItem::new(heading(month, narrow, i))));
    grid = grid.row(headings);

    for week in 0..WEEKS {
        let mut row = Vec::<GridItem>::new();
        if weeks {
            row.push(GridItem::new(week_number(month, week)));
        }
        row.extend((0..DAYS).map(|i| GridItem::new(day(month, side, number, week * DAYS + i))));
        grid = grid.row(row);
    }
    grid.into()
}

const HEADING: TextRole = TextRole::Caption;

/// Whether the days' abbreviations are too wide for the columns, which are
/// a day wide: one letter each then, as macOS has them.
fn headings_are_narrow(p: &Picker, side: f32) -> bool {
    p.locale.with(|l| {
        l.names
            .short_weekdays
            .iter()
            .any(|name| p.text_width(name, HEADING) + p.label_chrome() > side)
    })
}

/// One letter for each of `names`: the first, or the last where they all
/// begin alike (周一, 周二).
fn narrow(names: &[String; DAYS], day: usize) -> String {
    let first = names[0].chars().next();
    let alike = names.iter().all(|n| n.chars().next() == first);
    let letter = match alike {
        true => names[day].chars().last(),
        false => names[day].chars().next(),
    };
    letter.map_or(String::new(), |c| c.to_uppercase().collect())
}

fn heading(month: &Rc<Month>, narrow_names: Memo<bool>, column: usize) -> Text {
    let (p, q, paint) = (month.p.clone(), month.p.clone(), month.p.clone());
    let index = move |p: &Picker| {
        p.locale
            .with(|l| (l.first_weekday as usize + column) % DAYS)
    };
    Text::dynamic(move || {
        let day = index(&p);
        p.locale.with(|l| match narrow_names.get() {
            true => narrow(&l.names.short_weekdays, day),
            false => l.names.short_weekdays[day].clone(),
        })
    })
    .text_style(HEADING)
    .align_text(TextAlign::Center)
    .dynamic_color(move || foreground(&paint, ColorToken::SecondaryLabel))
    .a11y_label(move || {
        let day = index(&q);
        q.locale.with(|l| l.names.weekdays[day].clone())
    })
}

/// The number of the week in row `week`: that of its Thursday, which ISO
/// 8601 numbers weeks by whatever day the row starts on.
fn week_number(month: &Rc<Month>, week: usize) -> Text {
    let start = month.start;
    let number = move || {
        let thursday = (0..DAYS as i64)
            .filter_map(|i| start.get().add_days(week as i64 * DAYS as i64 + i))
            .find(|d| d.weekday() == crate::metrics::Weekday::Thursday);
        thursday.map_or(String::new(), |d| d.iso_week().to_string())
    };
    let (p, paint) = (month.p.clone(), month.p.clone());
    Text::dynamic(number)
        .text_style(HEADING)
        .align_text(TextAlign::Center)
        .dynamic_color(move || foreground(&paint, ColorToken::SecondaryLabel))
        .a11y_label(move || format!("{} {}", p.locale.with(|l| l.words.week.clone()), number()))
}

/// The day in cell `index`.
fn day(month: &Rc<Month>, side: Memo<f32>, number: Memo<f32>, index: usize) -> Surface {
    let p = &month.p;
    let (start, first, looked) = (month.start, month.first, month.looked);
    // `None` past the last day there is.
    let date = memo(move || start.get().add_days(index as i64));
    let look = {
        let m = month.clone();
        memo(move || {
            let date = date.get();
            Look {
                chosen: date.is_some() && m.chosen.get() == date,
                today: date == Some(m.today.get()),
                outside: date.is_some_and(|d| d.month != first.get().month),
                available: date.is_some_and(|d| m.limits.with(|l| l.allows_day(d))),
            }
        })
    };
    let machine = Machine::new({
        let q = p.clone();
        Rc::new(move || q.machine.is_enabled())
    });
    let m = machine.clone();
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(move |t: &Theme| day_style(t, look.get())),
        flags: Rc::new(move || {
            let look = look.get();
            let mut flags = m.flags(look.chosen);
            flags.enabled &= look.available;
            flags
        }),
        cap: None,
    };
    // The ring stays on a day that cannot be chosen.
    let ring = {
        let m = machine.clone();
        memo(move || m.focused.get() && m.is_enabled())
    };
    let paint = painter.clone();
    let mut text = Text::dynamic(move || date.get().map_or(String::new(), |d| d.day.to_string()))
        .text_style(TextRole::Body)
        .align_text(TextAlign::Center)
        .dynamic_color(move || paint.foreground())
        .a11y_hidden(true);

    text.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.width = Dim::Px(number.get());
        style.max_width = Dim::Percent(100.0);
    }));

    let handle = month.cells[index].clone();
    // The day the pointer went down on: a click is of the day the user
    // pressed, not of the one the app has put there since.
    let pressed = Rc::new(Cell::new(None::<Option<Date>>));

    let (hover, press, focus) = (machine.clone(), machine.clone(), machine.clone());
    let (on_focus, on_key, on_click) = (month.clone(), month.clone(), month.clone());
    let (down, click, key_down) = (pressed.clone(), pressed.clone(), pressed.clone());
    let (held, shown) = (pressed, handle.clone());
    let (kept, ring_of) = (month.clone(), machine.focused);
    when_focus_kept(&handle, move || {
        if !kept.p.is_gone() {
            kept.focused.set(Some(index));
            if !kept.popup {
                kept.p.focus_moved(Spot::Calendar, true);
            }
            // The rebuild kept the cell, which may be another day's by now:
            // the keyboard's place is a day.
            match date.get_untracked() == Some(kept.p.cursor.get_untracked()) {
                true => ring_of.set(true),
                false => kept.focus_cursor(),
            }
        }
    });
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Cell)
        .align(Align::Center)
        .justify(Justify::Center)
        .focus_handle(&handle)
        .on_hover(move |hovered| {
            looked.set(());
            hover.hover(hovered, &None)
        })
        .on_focus(move |focused| {
            focus.focus(focused, &None);
            let at = on_focus.focused;
            if focused {
                at.set(Some(index));
                // Not under a pointer that is held, which would then lie
                // on another day.
                if held.get().is_none() {
                    on_focus.p.reveal(&shown);
                }
            } else if at.get_untracked() == Some(index) {
                at.set(None);
            }
            if !on_focus.popup {
                on_focus.p.focus_moved(Spot::Calendar, focused);
            }
        })
        .on_pointer_events(PointerMask::PRESS, move |event| {
            press.pointer(&event);
            let side = side.get_untracked();
            let inside = (0.0..=side).contains(&event.x) && (0.0..=side).contains(&event.y);
            match event.phase {
                PointerPhase::Down => down.set(Some(date.get_untracked())),
                PointerPhase::Up if inside => {}
                _ => down.set(None),
            }
        })
        .on_key_press(move |key, modifiers| {
            key_down.set(None);
            on_key.p.is_enabled() && on_key.key(key, modifiers)
        })
        .on_click(move || {
            let now = date.get_untracked();
            if click.take().is_some_and(|then| then != now) {
                return;
            }
            let Some(date) = now.filter(|_| look.get_untracked().available) else {
                return;
            };
            on_click.p.choose(date);
            // The keyboard goes on from the day clicked.
            if !on_click.popup || on_click.p.is_open() {
                on_click.focus_cursor();
            }
        })
        .child(text)
        .child(struck_out(month, look, painter.clone()));
    let el = surface.el_mut();
    painter.paint(el, false);
    // The ring: a theme's own focused border, or, where the backend draws
    // none, one here. A backend's lies on the day's edge, over the outline
    // the day has for another reason (it is today, or chosen).
    let rings = super::super::state::rings_itself();
    let paint = painter.clone();
    let stroke = memo(move || {
        let authored = paint
            .theme
            .with(|t| (paint.pick)(t).focused.border.is_some());
        match ring.get() {
            true if authored => Stroke::Authored,
            true if rings => Stroke::Ring,
            _ => Stroke::Style,
        }
    });
    let paint = painter.clone();
    crate::theme::push_dynamic_color_prop(
        el,
        move || {
            let of_style = || paint.style().border.unwrap_or(super::super::state::CLEAR);
            match stroke.get() {
                Stroke::Authored => {
                    let own = paint.theme.with(|t| (paint.pick)(t).focused.border);
                    own.unwrap_or_else(of_style)
                }
                // The chosen day's outline and, on macOS, its fill have the
                // ring's own colour: there the ring is drawn in the text's,
                // which reads on both.
                Stroke::Ring if look.get().chosen && look.get().available => paint
                    .style()
                    .foreground
                    .unwrap_or(ColorToken::SelectedLabel.into()),
                Stroke::Ring => ColorToken::FocusRing.into(),
                Stroke::Style => of_style(),
            }
        },
        Prop::BorderColor,
    );
    let paint = painter;
    el.push_dynamic(Prop::BorderWidth, move || {
        let of_style = |t: &Theme| paint.style().border_width.map_or(0.0, |w| w.resolve(t));
        paint.theme.with(|t| match stroke.get() {
            Stroke::Authored => {
                let own = (paint.pick)(t).focused.border_width;
                own.map_or_else(|| of_style(t), |w| w.resolve(t))
            }
            Stroke::Ring if look.get().chosen => chosen_ring(t),
            Stroke::Ring => t.metrics.get(MetricToken::FocusRingWidth),
            Stroke::Style => of_style(t),
        })
    });
    // A day that cannot be chosen is disabled to assistive technology, and
    // the focus still passes over it.
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || {
        q.machine.is_enabled() && look.get().available
    });
    // One of the days is a Tab stop: the cursor's.
    let q = p.clone();
    el.push_dynamic(Prop::Focusable, move || {
        q.machine.is_enabled() && Some(q.cursor.get()) == date.get()
    });
    let q = p.clone();
    el.push_dynamic(Prop::AccessibilityLabel, move || {
        date.get()
            .map_or(String::new(), |d| q.locale.with(|l| l.long_date(d)))
    });
    el.push_dynamic(Prop::AccessibilitySelected, move || look.get().chosen);
    let q = p.clone();
    el.push_dynamic(Prop::AccessibilityHelp, move || {
        let look = look.get();
        q.locale.with(|l| {
            let said = [
                look.today.then_some(l.words.today.as_str()),
                (!look.available).then_some(l.words.unavailable.as_str()),
            ];
            said.into_iter().flatten().collect::<Vec<_>>().join(", ")
        })
    });
    if let Some(id) = p.test_id.clone() {
        el.push_dynamic(Prop::AccessibilityIdentifier, move || {
            date.get().map_or(String::new(), |d| format!("{id}.{d}"))
        });
    }
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.width = Dim::Px(side.get());
        // Squeezed rather than cut off, in a window too narrow for them.
        style.max_width = Dim::Percent(100.0);
        style.min_width = Dim::Px(0.0);
        style.height = Dim::Px(side.get());
    }));
    surface
}

/// The line through a day that cannot be chosen, while the user asks for
/// more contrast: its colour alone would say so otherwise. Nothing is built
/// for it until then.
fn struck_out(month: &Rc<Month>, look: Memo<Look>, painter: Painter) -> View {
    let (p, high) = (month.p.clone(), month.high);
    let line = Dyn::new(move || {
        if !high.get() {
            return Column::new().into();
        }
        let (q, paint) = (p.clone(), painter.clone());
        let mut line = Surface::new()
            .focusable(false)
            .a11y_hidden(true)
            .hidden(move || look.get().available);
        let el = line.el_mut();
        el.handlers.polish_tag = Some(STRUCK_OUT);
        crate::theme::push_dynamic_color_prop(el, move || paint.foreground(), Prop::Background);
        el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            style.width = Dim::Px((q.digits_width(2, TextRole::Body) + q.label_chrome()).ceil());
            style.height = Dim::Px(q.theme.with(|t| t.metrics.get(MetricToken::FocusRingWidth)));
        }));
        line.into()
    });
    // Over the number, in the middle of the day.
    let mut over = Column::new()
        .align(Align::Center)
        .justify(Justify::Center)
        .child(line);
    over.el_mut().style.absolute = Some([Some(0.0); 4]);
    over.into()
}

/// Tags the line of [`struck_out`].
pub(super) const STRUCK_OUT: &str = "calendar.struck-out";

/// The width of a day's number's label in a day `side` wide. It keeps
/// inside the day's outline: a Win32 label is a window of its own, and would
/// cover the outline's sides. It is one width for all numbers, so another
/// number moves nothing, and has room for the widest in a day too small for
/// both (macOS, whose labels cover nothing).
fn number_width(p: &Picker, side: f32) -> f32 {
    let widest = p.digits_width(2, TextRole::Body) + p.label_chrome();
    (side - 2.0 * p.theme.with(chosen_ring)).max(widest.ceil())
}

/// Whose border a day shows.
#[derive(Clone, Copy, PartialEq)]
enum Stroke {
    /// Its style's, focused or not.
    Style,
    /// What the theme gives a focused day.
    Authored,
    /// A focus ring, where the backend draws none.
    Ring,
}

/// The width of the chosen day's focus ring. A two-tone ring has its second
/// line inside the day's outline: in Fluent's dark mode, white over the
/// outline's light blue alone is too small a change to see.
fn chosen_ring(t: &Theme) -> f32 {
    let ring = t.metrics.get(MetricToken::FocusRingWidth);
    match t.metrics.focus_ring_style {
        FocusRingStyle::TwoTone => ring + t.metrics.get(MetricToken::BorderWidth),
        _ => ring,
    }
}

/// A day's style: today has an outline, and a day of another month reads
/// lighter.
fn day_style(t: &Theme, look: Look) -> ComponentStyle {
    let mut style = t.components.calendar_day;
    if look.outside {
        style.rest.foreground = Some(ColorToken::SecondaryLabel.into());
    }
    if look.today {
        style.rest = style
            .rest
            .border(ColorToken::Accent, MetricToken::BorderWidth);
    }
    style
}

/// The button to the month before (`by` -1) or after (1), at the header's
/// trailing edge.
fn chevron(month: &Rc<Month>, side: Memo<f32>, by: i32) -> Surface {
    let (icon, id, name): (_, _, fn(&CalendarWords) -> &String) = match by {
        -1 => (Icon::ChevronLeft, "previous", |w| &w.previous_month),
        _ => (Icon::ChevronRight, "next", |w| &w.next_month),
    };
    let m = month.clone();
    let keys: Option<Keys> = month.popup.then(|| {
        let m = month.clone();
        Rc::new(move |key, modifiers: Modifiers| {
            let closes = key == Key::Escape && modifiers.is_empty();
            if closes {
                m.p.dismiss();
            }
            closes
        }) as Keys
    });
    let button = field::IconButton {
        icon,
        id,
        name,
        side: Rc::new(move |_| side.get()),
        keys,
        handle: FocusHandle::new(),
        activate: Rc::new(move || m.go(m.p.cursor.get_untracked().add_months(by))),
    };
    let mut surface = field::icon_button(&month.p, button);
    let el = surface.el_mut();
    let sized = el.interaction.restyle.take();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        if let Some(sized) = &sized {
            sized(style);
        }
        let right = if by < 0 { side.get() } else { 0.0 };
        style.absolute = Some([None, Some(0.0), Some(right), None]);
    }));
    surface
}
