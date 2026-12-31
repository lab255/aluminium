//! A picker's state and behaviour, shared by its field and its calendar.

use super::super::dispatch::{reader, Common};
use super::super::flyout;
use super::super::state::{Machine, Model};
use super::model::{Entry, Limits, Part};
use super::{calendar, field, locale, native, DateCommit, DatePickerProps, DatePickerStyle};
use crate::metrics::{CalendarLocale, HourCycle};
use crate::protocol::{ControlSize, Date, DateParts, DateStyle, DateTime, Size, TextStyle, Time};
use crate::reactive::{batch, effect, memo, on_cleanup, signal, untrack, Memo, Signal};
use crate::theme::{use_theme, TextRole, ThemeHandle};
use crate::timer::IntervalHandle;
use crate::view::{FocusHandle, FocusOnClose, OverlayHandle, Reactive, View};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// How long the focus may be on nothing before the picker counts as left.
/// Backends report a move as a loss and then a gain, with nothing between
/// them; the next turn of the main loop knows where the focus went.
const LEAVE_MS: u64 = 1;

/// Where in the picker the keyboard focus is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Spot {
    Segment(Part),
    /// One of its buttons.
    Button,
    /// The calendar in the page.
    Calendar,
    /// A native picker, of these parts.
    Native(DateParts),
}

/// What a picker leaves the one an ancestor's rebuild puts in its place,
/// where that keeps the widget with the keyboard focus.
pub(super) struct Draft {
    /// The picker it is of.
    of: Weak<Picker>,
    /// What it edits ([`Picker::edits`]): the draft is for no other.
    edits: (Model, u64),
    /// What the app had and asked for: where any of it is another now, the
    /// app's value stands.
    known: Option<DateTime>,
    limits: Limits,
    format: Format,
    entry: Entry,
    unsent: Option<DateTime>,
    /// The day the calendar's keyboard focus is on.
    cursor: Date,
}

/// What a picker with an open calendar leaves the one that goes on with it.
struct Left {
    draft: Draft,
    /// See [`Picker::opened_from`].
    from: Spot,
}

/// Which parts a value has, in which order, and its clock.
#[derive(PartialEq, Eq)]
struct Format {
    /// The focus stays at its place in the field, which another order makes
    /// another part's.
    order: Vec<Part>,
    date: bool,
    time: bool,
    seconds: bool,
    optional: bool,
    twelve: bool,
}

/// One mounted picker.
pub(super) struct Picker {
    pub theme: ThemeHandle,
    pub machine: Machine,
    pub size: ControlSize,
    pub has_date: bool,
    pub has_time: bool,
    pub seconds: bool,
    pub optional: bool,
    pub week_numbers: bool,
    /// Whether the calendar is in the page rather than popped up.
    pub inline: bool,
    pub platform: crate::theme::Platform,
    /// Whether the app gave it limits.
    pub limited: bool,
    /// What the user is editing.
    pub entry: Signal<Entry>,
    /// The day the calendar's keyboard focus is on; its month is the one
    /// shown.
    pub cursor: Signal<Date>,
    pub focus: Signal<Option<Spot>>,
    /// Whether the value is `None`.
    pub empty: Memo<bool>,
    pub limits: Rc<dyn Fn() -> Limits>,
    /// The locale, with the app's own first day of the week.
    pub locale: Memo<Rc<CalendarLocale>>,
    pub empty_label: Option<Rc<dyn Fn() -> String>>,
    /// The whole picker's surface: the pop-up calendar's anchor.
    pub anchor: FocusHandle,
    /// The segments now shown, and the first widget to focus.
    pub segments: RefCell<Vec<(Part, FocusHandle)>>,
    /// The app's handle.
    pub handle: FocusHandle,
    /// The button that opens the calendar.
    pub opener: FocusHandle,
    /// The picker's width, 0 while it or anything around it is hidden.
    pub width: Signal<f32>,
    pub test_id: Option<String>,
    /// Bumped as a native picker reports a value: it shows that value, and
    /// has to hear the picker's again where that is another.
    heard: Signal<()>,
    model: Model,
    /// See [`Model::subjects`].
    subjects: Rc<Cell<u64>>,
    source: Rc<dyn Fn() -> Option<DateTime>>,
    /// Sets the app's signal; [`Picker::write`] is what calls it.
    store: Rc<dyn Fn(Option<DateTime>)>,
    on_change: Option<Rc<dyn Fn(Option<DateTime>)>>,
    commit: DateCommit,
    closes_on_choice: bool,
    popup: RefCell<Option<OverlayHandle>>,
    /// Where the focus goes back to as the calendar closes.
    opened_from: Cell<Spot>,
    /// A settled value not written yet (`DateCommit::OnEnd`).
    unsent: Cell<Option<DateTime>>,
    /// The value this picker last wrote, to tell its own write from the
    /// app's.
    written: Cell<Option<DateTime>>,
    /// The app's value, as this picker last heard.
    known: Cell<Option<DateTime>>,
    /// The limits as the user last changed something.
    limits_then: RefCell<Limits>,
    /// And the parts of its field, in order.
    order_then: RefCell<Vec<Part>>,
    /// The day a rebuild went back to: its month is no news.
    pub restored: Cell<Option<Date>>,
    leaving: RefCell<Option<IntervalHandle>>,
    /// Unmounted: its signals can no longer be read. What was queued before
    /// asks this first.
    gone: Cell<bool>,
}

/// Build the picker in the scope being mounted: the platform's own in
/// `native` style, or drawn.
pub(super) fn build(
    props: DatePickerProps,
    native: Option<DateStyle>,
    model: Model,
    mut common: Common,
    test_id: Option<String>,
    write: Rc<dyn Fn(Option<DateTime>)>,
    on_change: Option<Rc<dyn Fn(Option<DateTime>)>>,
) -> View {
    let (has_date, has_time) = (props.has_date(), props.has_time());
    let seconds = props.seconds || props.parts == DateParts::TimeWithSeconds;
    let inline = has_date && props.style == DatePickerStyle::Calendar;
    let source = reader(props.value);
    let limited = native::is_set(&props.min) || native::is_set(&props.max);
    let limits: Rc<dyn Fn() -> Limits> = {
        let (min, max) = (reader(props.min), reader(props.max));
        let disabled = reader(props.disabled_days);
        Rc::new(move || Limits {
            min: min(),
            max: max(),
            disabled: disabled(),
            time_only: !has_date,
        })
    };
    let locale = {
        let own: Rc<dyn Fn() -> Rc<CalendarLocale>> = match props.locale {
            Some(Reactive::Static(l)) => {
                let l = Rc::new(l);
                Rc::new(move || l.clone())
            }
            Some(Reactive::Dynamic(f)) => Rc::new(move || Rc::new(f())),
            None => crate::view::presentation::use_calendar_locale(),
        };
        let first = props.first_weekday;
        memo(move || match first {
            Some(day) => {
                let mut locale = (*own()).clone();
                locale.first_weekday = day;
                Rc::new(locale)
            }
            None => own(),
        })
    };
    let twelve = untrack(|| locale.get().hour_cycle == HourCycle::H12);
    let known = untrack(|| source());
    let start = known.unwrap_or_else(now);
    let entry = Entry::new(start, twelve);
    let cursor = signal(entry.whole().date);
    let entry = signal(entry);
    let empty = {
        let (source, optional) = (source.clone(), props.optional);
        memo(move || optional && source().is_none())
    };
    let handle = common.interaction.focus_handle.take().unwrap_or_default();
    let autofocus = std::mem::take(&mut common.interaction.autofocus);
    let picker = Rc::new(Picker {
        theme: use_theme(),
        machine: Machine::new(reader(props.enabled)),
        size: props.size,
        has_date,
        has_time,
        seconds,
        optional: props.optional,
        week_numbers: props.week_numbers,
        inline,
        platform: crate::runtime::with_current_host(|host, _, _| host.platform())
            .unwrap_or(crate::theme::Platform::MacOS),
        limited,
        entry,
        cursor,
        focus: signal(None),
        empty,
        limits,
        locale,
        empty_label: props.empty_label.map(reader),
        anchor: FocusHandle::new(),
        segments: RefCell::default(),
        handle: handle.clone(),
        opener: FocusHandle::new(),
        width: signal(f32::INFINITY),
        test_id,
        heard: signal(()),
        model,
        subjects: model.subjects(),
        source,
        store: write,
        on_change,
        commit: props.commit,
        closes_on_choice: props.closes_on_choice.unwrap_or(!has_time),
        popup: RefCell::default(),
        opened_from: Cell::new(Spot::Button),
        unsent: Cell::new(None),
        written: Cell::new(None),
        known: Cell::new(known),
        limits_then: RefCell::default(),
        order_then: RefCell::default(),
        restored: Cell::new(None),
        leaving: RefCell::default(),
        gone: Cell::new(false),
    });
    picker.note_terms();
    picker.follow_app();
    let p = Rc::downgrade(&picker);
    model.on_another(move || {
        if let Some(p) = p.upgrade() {
            p.cancel();
        }
    });
    let view = match native {
        Some(style) => native::build(&picker, style, common),
        None if inline => calendar::in_page(&picker, common),
        None => field::build(&picker, common),
    };
    if native.is_none() && has_date {
        let p = picker.clone();
        crate::runtime::after_batch(move || p.go_on_open());
    }
    if autofocus {
        handle.focus();
    }
    view
}

/// The wall-clock time now, as the backend has it.
pub(super) fn now() -> DateTime {
    crate::runtime::with_current_host(|host, _, _| host.metrics())
        .map_or(DateTime::UNIX_EPOCH, |metrics| metrics.local_now())
}

impl Picker {
    /// Follow what the app changes: the value, the clock's hours, whether
    /// the picker, with what is around it, is enabled and shown.
    fn follow_app(self: &Rc<Self>) {
        let p = self.clone();
        let first = Cell::new(true);
        effect(move || {
            let value = (p.source)();
            // What the picker is built with is in place already.
            if !first.replace(false) {
                untrack(|| p.app_changed(value));
            }
        });
        // A new clock changes what is typed and shown, and not the edit.
        let p = self.clone();
        let twelve = memo({
            let p = self.clone();
            move || p.is_twelve()
        });
        effect(move || {
            let twelve = twelve.get();
            if untrack(|| p.entry.with(|e| e.is_twelve() != twelve)) {
                p.entry.update(|e| e.set_twelve(twelve));
            }
        });

        let p = self.clone();
        let usable = memo(move || p.width.get() > 0.0 && p.machine.is_enabled());
        let p = self.clone();
        effect(move || {
            if !usable.get() {
                untrack(|| p.cancel());
            }
        });

        // The calendar goes with the picker, unless another takes its place:
        // nothing would take a choice.
        let weak = Rc::downgrade(self);
        on_cleanup(move || {
            if let Some(p) = weak.upgrade() {
                p.gone.set(true);
                p.leaving.borrow_mut().take();
                let popup = p.popup.borrow_mut().take();
                match (popup, p.draft()) {
                    (Some(popup), Some(draft)) => popup.leave(Rc::new(Left {
                        draft,
                        from: p.opened_from.get(),
                    })),
                    (Some(popup), None) => popup.close(),
                    (None, _) => {}
                }
            }
        });
    }

    fn is_twelve(&self) -> bool {
        self.locale.with(|l| l.hour_cycle == HourCycle::H12)
    }

    /// The app's signal changed, or this picker wrote it.
    fn app_changed(&self, value: Option<DateTime>) {
        self.known.set(value);
        let own = self.written.take();
        let Some(value) = value else {
            self.unsent.set(None);
            self.close_popup();
            if !self.optional {
                self.show(now());
            }
            return;
        };
        if own == Some(value) {
            return;
        }
        self.unsent.set(None);
        self.show(value);
    }

    /// Edit `value` from now on.
    fn show(&self, value: DateTime) {
        let entry = Entry::new(value, untrack(|| self.is_twelve()));
        self.cursor.set(entry.whole().date);
        self.entry.set(entry);
    }

    pub fn id(&self, part: &str) -> Option<String> {
        self.test_id.as_ref().map(|id| format!("{id}.{part}"))
    }

    pub fn is_enabled(&self) -> bool {
        untrack(|| self.machine.is_enabled())
    }

    fn limits_now(&self) -> Limits {
        untrack(|| (self.limits)())
    }

    /// The parts of the field, in order.
    fn order_now(&self) -> Vec<Part> {
        let locale = self.locale.get_untracked();
        let mut order = Vec::new();
        if self.has_date && !self.inline {
            order.extend(locale::parts(&locale.date_pieces()));
        }
        if self.has_time {
            order.extend(locale::parts(&locale.time_pieces(self.seconds)));
        }
        order
    }

    /// The user changes something: under the limits of now, in the field as
    /// it is now.
    pub fn note_terms(&self) {
        let limits = self.limits_now();
        *self.limits_then.borrow_mut() = limits;
        *self.order_then.borrow_mut() = self.order_now();
    }

    /// The value as it stands: what is being edited where that is a date,
    /// else the last one that was (tracked).
    pub fn shown(&self) -> DateTime {
        self.entry.with(|e| e.value().unwrap_or(e.whole()))
    }

    /// The value in words, for assistive technology (tracked).
    pub fn spoken(&self) -> String {
        self.spoken_parts(self.has_date, self.has_time)
    }

    /// Its date, its time or both in words (tracked).
    pub fn spoken_parts(&self, date: bool, time: bool) -> String {
        if self.empty.get() {
            return String::new();
        }
        let at = self.shown();
        self.locale
            .with(|l| l.describe(at, date, time, self.seconds))
    }

    // ---- a native picker -----------------------------------------------------

    pub fn model(&self) -> Model {
        self.model
    }

    /// What it edits, by which one that takes its place knows its own: also
    /// where a client's node stands for something else since.
    fn edits(&self) -> (Model, u64) {
        (self.model, self.subjects.get())
    }

    pub fn commits_at_end(&self) -> bool {
        self.commit == DateCommit::OnEnd
    }

    /// What a native picker shows (tracked).
    pub fn native_value(&self) -> DateTime {
        self.heard.get();
        self.shown()
    }

    /// The size of a native picker (tracks nothing).
    pub fn native_size(&self, parts: DateParts, style: DateStyle) -> Size {
        crate::runtime::with_current_host(|host, _, _| host.metrics())
            .map(|m| m.date_picker_size(parts, style, self.size))
            .unwrap_or_default()
    }

    /// The user made a native picker's date or time, or both, `value`'s.
    /// The same as if they had done it in the drawn one: the limits hold,
    /// and one that is disabled or hidden by now changes nothing.
    pub fn native_changed(&self, date: bool, time: bool, value: DateTime) {
        if self.gone.get() {
            return;
        }
        self.heard.set(());
        if !self.is_enabled() || self.width.get_untracked() <= 0.0 {
            return;
        }
        let was = untrack(|| self.shown());
        let mut at = was;
        if date {
            at.date = value.date;
        }
        if time {
            // The seconds are kept where they are not shown.
            let second = match self.seconds {
                true => value.time.second,
                false => was.time.second,
            };
            at.time = Time {
                second,
                ..value.time
            };
        }
        let limits = self.limits_now();
        let at = limits.clamp(at);
        // A click on what is chosen already, or a year no picker takes: the
        // control has it, and is given `was` again.
        if at == was || !limits.allows(at) {
            return;
        }
        self.edit(|e| {
            e.set_date(at.date);
            e.set_time(at.time);
        });
        // With no focus to leave, this was the end of it.
        if self.commits_at_end() && self.focus.get_untracked().is_none() {
            self.finish();
        }
    }

    // ---- editing -------------------------------------------------------------

    /// Edit the entry, and write the value if it is one the user may
    /// choose and the picker writes at each change.
    pub fn edit<R>(&self, f: impl FnOnce(&mut Entry) -> R) -> R {
        self.note_terms();
        let limits = self.limits_then.borrow().clone();
        let mut out = None;
        let mut value = None;
        batch(|| {
            self.entry.update(|e| {
                out = Some(f(e));
                value = e.accept(&limits);
            });
            if let Some(value) = value {
                if self.has_date && self.popup.borrow().is_none() {
                    self.cursor.set(value.date);
                }
                if self.commit == DateCommit::OnChange {
                    self.write(Some(value));
                }
            }
        });
        out.expect("the entry was edited")
    }

    /// The user is done typing a number, but may go on in the picker.
    pub fn finish_typing(&self) {
        if self.entry.with_untracked(Entry::is_typing) {
            self.edit(Entry::finish_typing);
        }
    }

    /// Make a value of whatever is being edited, without writing it.
    fn settle(&self) {
        if !self.entry.with_untracked(Entry::is_edited) {
            return;
        }
        let limits = self.limits_now();
        let mut settled = None;
        self.entry.update(|e| settled = e.settle(&limits));
        match settled.filter(|value| limits.allows(*value)) {
            Some(value) => {
                if self.has_date {
                    self.cursor.set(value.date);
                }
                self.unsent.set(Some(value));
            }
            None => self.revert(),
        }
    }

    /// The editing is over: settle the value and write it.
    pub fn finish(&self) {
        if self.gone.get() {
            return;
        }
        batch(|| {
            self.settle();
            self.write_unsent();
        });
    }

    fn write_unsent(&self) {
        if let Some(value) = self.unsent.take() {
            self.write(Some(value));
        }
    }

    /// Write `value`, as every change the user makes is, and tell the app,
    /// unless it is what the app has. The limits are those of this moment:
    /// a value they do not allow, or no longer do, is dropped for the
    /// app's, and so is one of a picker that has since been disabled.
    fn write(&self, value: Option<DateTime>) {
        let limits = self.limits_now();
        if !self.is_enabled() || value.is_some_and(|value| !limits.allows(value)) {
            return self.revert();
        }
        if untrack(|| (self.source)()) == value {
            return;
        }
        self.written.set(value);
        // Now: a rebuild it leads to comes before the picker hears of it.
        self.known.set(value);
        (self.store)(value);
        if let Some(f) = &self.on_change {
            f(value);
        }
    }

    /// Drop what the user changed and the app does not have.
    fn revert(&self) {
        self.unsent.set(None);
        let kept = untrack(|| (self.source)());
        self.show(kept.unwrap_or_else(|| match self.optional {
            true => self.entry.with_untracked(Entry::whole),
            false => now(),
        }));
    }

    /// The day of an empty picker's button: today, within the limits, or
    /// the day nearest it that can be chosen, first looking ahead. With
    /// none within a year, the user finds one in the calendar.
    pub fn set_today(self: &Rc<Self>) {
        if !self.is_enabled() {
            return;
        }
        let limits = self.limits_now();
        let today = limits.clamp(now()).date;
        let near = |step: i64| {
            (0..=366)
                .filter_map(|n| today.add_days(n * step))
                .find(|d| limits.allows_day(*d))
        };
        let found = near(1).or_else(|| near(-1));
        batch(|| {
            self.show(DateTime::new(
                found.unwrap_or(today),
                crate::protocol::Time::default(),
            ));
            if found.is_some() {
                self.write(Some(self.entry.with_untracked(Entry::whole)));
            }
        });
        match found {
            Some(_) => self.focus_when_built(),
            None => self.open(Spot::Button),
        }
    }

    /// Empty an optional picker.
    pub fn clear(&self) {
        if !self.is_enabled() {
            return;
        }
        batch(|| {
            self.unsent.set(None);
            self.show(self.entry.with_untracked(Entry::whole));
            self.write(None);
        });
        self.focus_when_built();
    }

    /// Focus what takes the place of the button just pressed, once it is
    /// mounted.
    fn focus_when_built(&self) {
        let handle = self.handle.clone();
        crate::runtime::after_batch(move || handle.focus_if_mounted());
    }

    // ---- focus ---------------------------------------------------------------

    /// Unmounted.
    pub fn is_gone(&self) -> bool {
        self.gone.get()
    }

    /// A rebuild may keep the focused widget, now `spot`'s with `handle`:
    /// then the focus is there, and what the user was in the middle of goes
    /// on.
    pub fn follow_kept_focus(self: &Rc<Self>, handle: &FocusHandle, spot: Spot) {
        let (p, left) = (self.clone(), handle.clone());
        on_cleanup(move || p.leave_draft(&left));
        let (p, handle) = (self.clone(), handle.clone());
        crate::runtime::after_batch(move || {
            // Taken in any case: it is of this rebuild alone.
            let draft = handle.take_carried();
            if p.gone.get() || !handle.is_focused() {
                return;
            }
            p.go_on_with(draft);
            p.focus_moved(spot, true);
        });
    }

    /// Leave what the user is in the middle of with `handle`, for a picker
    /// that takes over its widget.
    pub fn leave_draft(self: &Rc<Self>, handle: &FocusHandle) {
        if let Some(draft) = self.draft() {
            handle.set_carried(Rc::new(draft));
        }
    }

    /// `None` once the picker's signals are gone: a calendar's parts can go
    /// after them.
    fn draft(self: &Rc<Self>) -> Option<Draft> {
        let now = untrack(|| self.entry.try_get().zip(self.cursor.try_get()));
        let (entry, cursor) = now?;
        Some(Draft {
            of: Rc::downgrade(self),
            edits: self.edits(),
            known: self.known.get(),
            limits: self.limits_then.borrow().clone(),
            format: self.format(&entry),
            entry,
            unsent: self.unsent.get(),
            cursor,
        })
    }

    fn format(&self, entry: &Entry) -> Format {
        Format {
            order: self.order_then.borrow().clone(),
            date: self.has_date,
            time: self.has_time,
            seconds: self.seconds,
            optional: self.optional,
            twelve: entry.is_twelve(),
        }
    }

    /// [`go_on`](Self::go_on) with what a handle carried.
    pub fn go_on_with(self: &Rc<Self>, draft: Option<Rc<dyn std::any::Any>>) {
        if let Some(draft) = draft.and_then(|draft| draft.downcast::<Draft>().ok()) {
            self.go_on(&draft);
        }
    }

    /// Go on with `draft`, if it is another picker's of the same model: a
    /// rebuild can put a picker of something else in this place.
    fn go_on(self: &Rc<Self>, draft: &Draft) {
        let own = Weak::ptr_eq(&draft.of, &Rc::downgrade(self));
        let same = draft.edits == self.edits() && draft.known == self.known.get();
        if own || !same || !self.is_enabled() {
            return;
        }
        let limits = self.limits_now();
        let limited = draft.limits != limits;
        let format = self.entry.with_untracked(|e| self.format(e));
        batch(|| {
            if !limited && draft.format == format {
                self.entry.set(draft.entry.clone());
                self.unsent.set(draft.unsent);
            }
            // The keyboard's day, and with it the month shown, stays unless
            // new limits rule it out: then it is the value's.
            if !limited || limits.allows_day(draft.cursor) {
                self.restored.set(Some(draft.cursor));
                self.cursor.set(draft.cursor);
            }
        });
    }

    /// The focus came to `spot` or left it.
    pub fn focus_moved(self: &Rc<Self>, spot: Spot, focused: bool) {
        if focused {
            self.leaving.borrow_mut().take();
            self.focus.set(Some(spot));
            return;
        }
        if self.focus.get_untracked() == Some(spot) {
            self.focus.set(None);
        }
        self.finish_typing();
        if self.leaving.borrow().is_some() {
            return;
        }
        let p = Rc::downgrade(self);
        let timer = crate::timer::try_interval(LEAVE_MS, move || {
            let Some(p) = p.upgrade() else {
                return;
            };
            p.leaving.borrow_mut().take();
            if p.gone.get() {
                return;
            }
            if p.focus.get_untracked().is_none() && p.popup.borrow().is_none() {
                p.finish();
            }
        });
        match timer {
            Ok(timer) => *self.leaving.borrow_mut() = Some(timer),
            // Nowhere to wait: the app is going.
            Err(_) => self.finish(),
        }
    }

    /// Focus the segment `by` places after `part`; `false` when there is
    /// none.
    pub fn move_from(&self, part: Part, by: isize) -> bool {
        let segments = self.segments.borrow();
        let next = segments
            .iter()
            .position(|(p, _)| *p == part)
            .and_then(|i| i.checked_add_signed(by))
            .and_then(|i| segments.get(i));
        match next {
            Some((_, handle)) => {
                handle.focus();
                true
            }
            None => false,
        }
    }

    // ---- the pop-up calendar -------------------------------------------------

    /// Open the calendar; when it closes the focus goes back to `from`.
    /// An empty picker's, in the page too, opens with nothing chosen.
    pub fn open(self: &Rc<Self>, from: Spot) {
        let empty = self.empty.get_untracked();
        if !self.has_date
            || (self.inline && !empty)
            || !self.is_enabled()
            || self.popup.borrow().is_some()
        {
            return;
        }
        // The calendar shows a whole value. With `OnEnd` it is written
        // when the calendar closes.
        batch(|| {
            self.settle();
            if self.commit == DateCommit::OnChange {
                self.write_unsent();
            }
        });
        // The app may have answered that by disabling or removing the picker.
        if self.gone.get() || !self.is_enabled() {
            return;
        }
        self.cursor.set(untrack(|| self.shown()).date);
        self.opened_from.set(from);
        self.pop_up(None);
    }

    /// Go on with the calendar that the picker before this one had open, if
    /// this one has its widget and edits the same.
    fn go_on_open(self: &Rc<Self>) {
        if self.gone.get() {
            return;
        }
        let Some((popup, left)) = crate::view::overlay::left_to(&self.anchor) else {
            return;
        };
        let left = left.downcast::<Left>().ok();
        let left = left.filter(|left| left.draft.edits == self.edits());
        let usable = self.is_enabled() && self.width.get_untracked() > 0.0;
        let pops_up = !self.inline || self.empty.get_untracked();
        match left.filter(|_| usable && pops_up) {
            Some(left) => {
                self.go_on(&left.draft);
                self.opened_from.set(left.from);
                self.pop_up(Some(popup));
            }
            None => popup.close(),
        }
    }

    /// Show the calendar, in place of the one in `over` if there is one.
    fn pop_up(self: &Rc<Self>, over: Option<OverlayHandle>) {
        let shown = match &over {
            None => calendar::Shown::Opened,
            Some(over) => calendar::Shown::GoesOn {
                focused: over.has_focus(),
            },
        };
        let p = self.clone();
        let dismissed = Rc::downgrade(self);
        let q = self.clone();
        let popup = flyout::popover(
            &self.theme,
            &self.anchor,
            move || calendar::size(&q),
            move || calendar::build(&p, shown),
            over.as_ref(),
        )
        .focus_on_close(FocusOnClose::To(self.way_back(self.opened_from.get())))
        .on_dismiss(move || {
            if let Some(p) = dismissed.upgrade() {
                // Closed by the picker itself when it is taken already.
                if p.popup.borrow_mut().take().is_some() {
                    p.finish();
                }
            }
        })
        .show_over(over);
        if popup.is_open() {
            *self.popup.borrow_mut() = Some(popup);
        }
    }

    /// A handle that focuses the part of the picker `from` names, wherever
    /// that then is: another locale builds the segments again, in its order.
    fn way_back(self: &Rc<Self>, from: Spot) -> FocusHandle {
        let back = FocusHandle::new();
        let p = Rc::downgrade(self);
        back.set_action(Some(Rc::new(move || {
            let Some(p) = p.upgrade().filter(|p| !p.gone.get()) else {
                return;
            };
            let segment = match from {
                Spot::Segment(part) => p.segment(part),
                _ if !p.empty.get_untracked() => Some(p.opener.clone()),
                _ => None,
            };
            // The first part, where there is no such part any more.
            segment.as_ref().unwrap_or(&p.handle).focus_if_mounted();
        })));
        back
    }

    /// The handle of the segment `part`, if it is shown.
    pub fn segment(&self, part: Part) -> Option<FocusHandle> {
        let segments = self.segments.borrow();
        let found = segments.iter().find(|(at, _)| *at == part);
        found.map(|(_, handle)| handle.clone())
    }

    /// Bring `part` of the popped-up calendar, which has the keyboard
    /// focus, into view where the window is too low for all of it.
    pub fn reveal(&self, part: &FocusHandle) {
        if self.is_open() {
            part.scroll_to_visible();
        }
    }

    /// The user closed the calendar without choosing.
    pub fn dismiss(&self) {
        self.close_popup();
        self.finish();
    }

    pub fn is_open(&self) -> bool {
        self.popup.borrow().is_some()
    }

    /// Whether what had the keyboard focus in the popped-up calendar is
    /// gone, and nothing asks for it.
    pub fn lost_focus(&self) -> bool {
        let popup = self.popup.borrow().clone();
        popup.is_some_and(|popup| popup.lost_focus())
    }

    fn close_popup(&self) {
        let popup = self.popup.borrow_mut().take();
        if let Some(popup) = popup {
            popup.close();
        }
    }

    /// The picker was disabled or hidden, or what it is in was: close the
    /// calendar and drop what was not written.
    fn cancel(&self) {
        let edited = self.entry.with_untracked(Entry::is_edited);
        if edited || self.unsent.get().is_some() || self.popup.borrow().is_some() {
            self.revert();
        }
        self.close_popup();
    }

    /// The user chose the day `date` in the calendar.
    pub fn choose(&self, date: Date) {
        let limits = self.limits_now();
        if !self.is_enabled() || !limits.allows_day(date) {
            return;
        }
        let empty = self.empty.get_untracked();
        batch(|| {
            self.cursor.set(date);
            self.edit(|e| {
                e.set_date(date);
                // On the first or last day the time may be past a limit.
                if let Some(value) = e.value().filter(|v| !limits.allows(*v)) {
                    e.set_time(limits.clamp(value).time);
                }
            });
        });
        // An empty picker in the page has a calendar there from now on.
        if self.popup.borrow().is_some() && (self.closes_on_choice || self.inline) {
            self.close_popup();
            self.finish();
        }
        if empty && self.popup.borrow().is_none() {
            self.focus_when_built();
        }
    }

    // ---- measuring -----------------------------------------------------------

    /// The width of `count` digits in `role`, whichever they are.
    pub fn digits_width(&self, count: usize, role: TextRole) -> f32 {
        ('0'..='9')
            .map(|c| self.text_width(&c.to_string().repeat(count), role))
            .fold(0.0, f32::max)
    }

    /// What a label adds to its text's width.
    pub fn label_chrome(&self) -> f32 {
        crate::runtime::with_current_host(|host, _, _| host.metrics()).map_or(0.0, |m| {
            m.control_metrics(crate::protocol::WidgetKind::Label, self.size)
                .chrome
                .width
        })
    }

    /// The width of `text` in `role` (tracks the theme).
    pub fn text_width(&self, text: &str, role: TextRole) -> f32 {
        let font = self.theme.type_style(role);
        let mut style = TextStyle::new(font.size).weight(font.weight);
        style.family = font.family;
        crate::runtime::with_current_host(|host, _, _| host.text_width(text, &style))
            // Between events, with no core to ask: a generous guess, which
            // the next build corrects.
            .unwrap_or(text.chars().count() as f32 * font.size * 0.65)
    }
}
