//! `DatePicker` (`NSDatePicker`) and `ColorWell` (`NSColorWell` with the
//! system's colour panel), wave 6 (W6-K3).
//!
//! Both controls remember what the core was last told, or told them, and
//! report only what differs: AppKit sends their actions for clicks that
//! change nothing as well, and not at all for an arrow key in a calendar.
//! A change made while an alert blocks the window is put back
//! ([`put_back`]).
//!
//! # Dates
//!
//! A protocol date has no time zone. The picker shows it on the Gregorian
//! calendar in a zone fixed at the user's current offset from UTC: "today"
//! is the user's, and no hour is missing or doubled where their clocks
//! change. Values go through that calendar both ways, so the day shown is
//! the day meant in any year. The text follows the system's locale, again
//! when it changes ([`Shared::follow_locale`]).
//!
//! `NSDatePicker` moves a value outside its limits onto them without
//! saying so. The app may show such a value: the native limits are widened
//! to have it, and the core keeps the user to the real ones.
//!
//! A field's calendar opens over it as it is clicked, in a window of
//! AppKit's. It would stay open as the field is disabled, so it is closed
//! then ([`AluDatePicker::set_enabled`]); hiding or removing the field
//! closes it.
//!
//! # The colour panel
//!
//! There is one panel for the app, and it writes to the active well. A
//! session is the time a well is active. While the user drags in the panel
//! each colour is on its way (`committed: false`, for a `Live` well only),
//! and AppKit does not say when they let go: a timer looks for it, and
//! commits then. A session that ends with a colour on its way commits it,
//! before the next well's begins. A well that is disabled or hidden, or
//! goes, takes the panel down with it, so the panel never writes to one
//! that cannot answer; one that has gone reports nothing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    ColorUpdate, Date, DateParts, DateStyle, DateTime, Event, Prop, Rgba, Time, WidgetId,
};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSColorPanel, NSColorWell, NSControl, NSControlSize, NSDatePicker,
    NSDatePickerElementFlags, NSDatePickerStyle, NSEvent, NSEventType, NSFont, NSView, NSWindow,
};
use objc2_foundation::{
    NSCalendar, NSCalendarIdentifierGregorian, NSCalendarUnit, NSDate, NSDateComponents,
    NSObjectProtocol, NSRect, NSRunLoop, NSRunLoopCommonModes, NSTimeZone, NSTimer,
};

use super::app::Shared;
use super::widget::{NativeWidget, WidgetEntry};

/// How often a drag in the colour panel is looked at for its end, in
/// seconds.
const RELEASE_CHECK: f64 = 0.03;

// ---- the date picker -----------------------------------------------------

pub(super) struct DateIvars {
    id: WidgetId,
    /// The value the core knows: the app's, or the user's as reported.
    shown: Cell<DateTime>,
    limits: Cell<(Option<DateTime>, Option<DateTime>)>,
}

define_class!(
    // SAFETY: NSDatePicker has no subclassing requirements beyond its
    // designated initializer; `AluDatePicker` has no `Drop` impl.
    #[unsafe(super(NSDatePicker, NSControl, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumDatePicker"]
    #[ivars = DateIvars]
    /// A date picker that reports every change the user makes.
    pub(super) struct AluDatePicker;

    impl AluDatePicker {
        // A calendar's arrow keys change its value and send no action.
        // SAFETY: the signature matches `NSResponder`'s `keyDown:`.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // SAFETY: AppKit's own handling of the same event.
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
            self.send_change();
        }

        // SAFETY: the signature matches `NSResponder`'s `mouseDown:`.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            // SAFETY: as above.
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
            self.send_change();
        }
    }
);

impl AluDatePicker {
    fn new(mtm: MainThreadMarker, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DateIvars {
            id,
            shown: Cell::new(DateTime::UNIX_EPOCH),
            limits: Cell::new((None, None)),
        });
        // SAFETY: the designated initializer, on an allocated instance
        // with ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// What the native control holds.
    fn value(&self) -> DateTime {
        let calendar = self.calendar().unwrap_or_else(gregorian);
        read_date(&calendar, &self.dateValue()).unwrap_or(self.ivars().shown.get())
    }

    /// The app's value, or a refused change's undoing.
    fn show(&self, value: DateTime) {
        self.ivars().shown.set(value);
        self.apply_limits();
        // Setting the value it has would end the typing of a part.
        if self.value() != value {
            let calendar = self.calendar().unwrap_or_else(gregorian);
            if let Some(date) = ns_date(&calendar, value) {
                self.setDateValue(&date);
            }
        }
    }

    /// Limit the native control to the app's limits, or to the app's value
    /// where that is outside them (see the module docs).
    fn apply_limits(&self) {
        let ivars = self.ivars();
        let shown = ivars.shown.get();
        let (min, max) = ivars.limits.get();
        let calendar = self.calendar().unwrap_or_else(gregorian);
        let date = |at: Option<DateTime>| at.and_then(|at| ns_date(&calendar, at));
        self.setMinDate(date(min.map(|min| min.min(shown))).as_deref());
        self.setMaxDate(date(max.map(|max| max.max(shown))).as_deref());
    }

    /// Send the action if the user has changed the value.
    fn send_change(&self) {
        if self.value() != self.ivars().shown.get() {
            // SAFETY: sending a control's own action to its own target is
            // what its own handling does.
            unsafe { self.sendAction_to(self.action(), self.target().as_deref()) };
        }
    }

    /// The user's change, once.
    fn take_change(&self) -> Option<Event> {
        let value = self.value();
        (self.ivars().shown.replace(value) != value).then_some(Event::DateChanged {
            id: self.ivars().id,
            value,
        })
    }

    /// Follow the system's locale, clock and time zone as they are now.
    fn follow_locale(&self) {
        let shown = self.ivars().shown.get();
        let locale = super::locale::system();
        let calendar = gregorian();
        calendar.setLocale(Some(&locale));
        self.setLocale(Some(&locale));
        self.setTimeZone(Some(&calendar.timeZone()));
        self.setCalendar(Some(&calendar));
        self.show(shown);
    }

    /// Whether it is a calendar in the page.
    pub(super) fn is_calendar(&self) -> bool {
        self.datePickerStyle() == NSDatePickerStyle::ClockAndCalendar
    }

    /// Whether the field's calendar is open over it.
    pub(super) fn is_open(&self) -> bool {
        self.overlay().is_some()
    }

    /// The window of the calendar that is open over the field: the one that
    /// covers it.
    fn overlay(&self) -> Option<Retained<NSWindow>> {
        let window = self.window()?;
        let field = window.convertRectToScreen(self.convertRect_toView(self.bounds(), None));
        window.childWindows()?.iter().find(|child| {
            let over = child.frame();
            is_overlay(child)
                && over.origin.x <= field.origin.x
                && over.origin.y <= field.origin.y
                && over.max().x >= field.max().x
                && over.max().y >= field.max().y
        })
    }

    /// Whether the calendar over the field has the window's focus.
    pub(super) fn has_focused_overlay(&self) -> bool {
        let responder = self.window().and_then(|window| window.firstResponder());
        let view = responder.and_then(|r| r.downcast::<NSView>().ok());
        match (view.and_then(|view| view.window()), self.overlay()) {
            (Some(window), Some(overlay)) => std::ptr::eq(&*window, &*overlay),
            _ => false,
        }
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        if !enabled && self.is_open() {
            // Disabling the field does not close its calendar; the focus
            // leaving it does, and so does hiding it. It loses the focus
            // either way, which must not go on to the next control.
            if let Some(window) = self.window() {
                window.makeFirstResponder(None);
            }
            if self.is_open() {
                let hidden = self.isHidden();
                self.setHidden(true);
                self.setHidden(hidden);
            }
        }
        self.setEnabled(enabled);
    }

    /// Choose `value` as the user does, for the test driver.
    pub(super) fn choose(&self, value: DateTime) {
        let calendar = self.calendar().unwrap_or_else(gregorian);
        if let Some(date) = ns_date(&calendar, value) {
            self.setDateValue(&date);
        }
        self.send_change();
    }
}

/// The date field whose open calendar `window` is. AppKit gives the focus to
/// a picker of its own in there, which stands for the field.
pub(super) fn field_under(
    window: &NSWindow,
    widgets: &HashMap<WidgetId, WidgetEntry>,
) -> Option<WidgetId> {
    if !is_overlay(window) {
        return None;
    }
    widgets.iter().find_map(|(&id, entry)| {
        let NativeWidget::DatePicker(picker) = &entry.widget else {
            return None;
        };
        let overlay = picker.overlay()?;
        std::ptr::eq(&*overlay, window).then_some(id)
    })
}

/// Whether `window` is the calendar AppKit opens over a date field.
fn is_overlay(window: &NSWindow) -> bool {
    window.isVisible()
        && window
            .class()
            .name()
            .to_bytes()
            .ends_with(b"DatePickerOverlayPanel")
}

/// The Gregorian calendar in a zone fixed at the user's offset from UTC now.
fn gregorian() -> Retained<NSCalendar> {
    // SAFETY: a constant string Foundation exports.
    let identifier = unsafe { NSCalendarIdentifierGregorian };
    let calendar =
        NSCalendar::calendarWithIdentifier(identifier).expect("Foundation has this calendar");
    let offset = NSTimeZone::localTimeZone().secondsFromGMT();
    calendar.setTimeZone(&NSTimeZone::timeZoneForSecondsFromGMT(offset));
    calendar
}

/// `at` on `calendar`.
fn ns_date(calendar: &NSCalendar, at: DateTime) -> Option<Retained<NSDate>> {
    let parts = NSDateComponents::new();
    // The year before 1 AD is 1 BC.
    let (era, year) = match at.date.year {
        year @ 1.. => (1, year as isize),
        year => (0, 1 - year as isize),
    };
    parts.setEra(era);
    parts.setYear(year);
    parts.setMonth(at.date.month as isize);
    parts.setDay(at.date.day as isize);
    parts.setHour(at.time.hour as isize);
    parts.setMinute(at.time.minute as isize);
    parts.setSecond(at.time.second as isize);
    calendar.dateFromComponents(&parts)
}

/// `date` on `calendar`; `None` for one the protocol has no value for.
fn read_date(calendar: &NSCalendar, date: &NSDate) -> Option<DateTime> {
    let units = NSCalendarUnit::Era
        | NSCalendarUnit::Year
        | NSCalendarUnit::Month
        | NSCalendarUnit::Day
        | NSCalendarUnit::Hour
        | NSCalendarUnit::Minute
        | NSCalendarUnit::Second;
    let parts = calendar.components_fromDate(units, date);
    let year = match parts.era() {
        0 => 1 - parts.year(),
        _ => parts.year(),
    };
    let byte = |part: isize| u8::try_from(part).ok();
    let day = Date::new(
        i32::try_from(year).ok()?,
        byte(parts.month())?,
        byte(parts.day())?,
    );
    let time = Time::new(
        byte(parts.hour())?,
        byte(parts.minute())?,
        byte(parts.second())?,
    );
    Some(DateTime::new(day.ok()?, time.ok()?))
}

fn elements(parts: DateParts) -> NSDatePickerElementFlags {
    use NSDatePickerElementFlags as Flags;
    match parts {
        DateParts::Date => Flags::YearMonthDay,
        DateParts::Time => Flags::HourMinute,
        DateParts::TimeWithSeconds => Flags::HourMinuteSecond,
        DateParts::DateAndTime => Flags::YearMonthDay | Flags::HourMinute,
        other => {
            aluminium_core::unhandled!("appkit", "DateParts", &other);
            Flags::YearMonthDay
        }
    }
}

fn picker_style(style: DateStyle) -> NSDatePickerStyle {
    match style {
        DateStyle::Field => NSDatePickerStyle::TextFieldAndStepper,
        DateStyle::Calendar => NSDatePickerStyle::ClockAndCalendar,
        other => {
            aluminium_core::unhandled!("appkit", "DateStyle", &other);
            NSDatePickerStyle::TextFieldAndStepper
        }
    }
}

pub(super) fn create_date_picker(
    mtm: MainThreadMarker,
    id: WidgetId,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let picker = AluDatePicker::new(mtm, id);
    picker.setDatePickerStyle(NSDatePickerStyle::TextFieldAndStepper);
    picker.setDatePickerElements(NSDatePickerElementFlags::YearMonthDay);
    picker.setPresentsCalendarOverlay(true);
    picker.follow_locale();
    // SAFETY: `aluAction:` is defined on `AluDelegate` (the target), taking
    // a single object argument.
    unsafe {
        picker.setTarget(Some(target));
        picker.setAction(action);
    }
    NativeWidget::DatePicker(picker)
}

/// The size a date picker needs to show any date, in the system's language.
pub(super) fn date_picker_size(
    mtm: MainThreadMarker,
    parts: DateParts,
    style: DateStyle,
    size: NSControlSize,
) -> (f32, f32) {
    let picker = NSDatePicker::new(mtm);
    let locale = super::locale::system();
    let calendar = gregorian();
    calendar.setLocale(Some(&locale));
    picker.setLocale(Some(&locale));
    picker.setTimeZone(Some(&calendar.timeZone()));
    picker.setCalendar(Some(&calendar));
    picker.setDatePickerStyle(picker_style(style));
    picker.setDatePickerElements(elements(parts));
    picker.setControlSize(size);
    picker.setFont(Some(&NSFont::systemFontOfSize(NSFont::systemFontSize())));
    let late = Date::new(2028, 12, 28).and_then(|date| Ok((date, Time::new(20, 58, 58)?)));
    if let Ok((date, time)) = late {
        if let Some(date) = ns_date(&calendar, DateTime::new(date, time)) {
            picker.setDateValue(&date);
        }
    }
    let fit = picker.fittingSize();
    (fit.width.ceil() as f32, fit.height.ceil() as f32)
}

// ---- the colour well -----------------------------------------------------

pub(super) struct WellIvars {
    shared: Weak<Shared>,
    id: WidgetId,
    /// The colour the core knows, or that is on its way to it.
    shown: Cell<Rgba>,
    alpha: Cell<bool>,
    update: Cell<ColorUpdate>,
    /// A colour of a drag that is not over yet.
    going: Cell<Option<Rgba>>,
    /// Looks for the end of the drag.
    release: RefCell<Option<Retained<NSTimer>>>,
    /// The test driver holds the pointer down.
    held: Cell<bool>,
}

define_class!(
    // SAFETY: NSColorWell has no subclassing requirements beyond its
    // designated initializer; `AluColorWell` has no `Drop` impl.
    #[unsafe(super(NSColorWell, NSControl, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumColorWell"]
    #[ivars = WellIvars]
    /// A colour well that knows when a choice in the panel is over.
    pub(super) struct AluColorWell;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluColorWell {}

    impl AluColorWell {
        // SAFETY: the signature matches `NSColorWell`'s `activate:`.
        #[unsafe(method(activate:))]
        fn activate_well(&self, exclusive: bool) {
            // An assistive app can press what is disabled or hidden.
            if !self.isEnabled() || self.isHiddenOrHasHiddenAncestor() {
                return;
            }
            // SAFETY: AppKit's own handling of the same call.
            let _: () = unsafe { msg_send![super(self), activate: exclusive] };
            let panel = NSColorPanel::sharedColorPanel(self.mtm());
            // Off, it would not report at all, not even as a drag ends.
            panel.setContinuous(true);
            panel.setShowsAlpha(self.ivars().alpha.get());
        }

        // SAFETY: the signature matches `NSColorWell`'s `deactivate`.
        #[unsafe(method(deactivate))]
        fn deactivate_well(&self) {
            // SAFETY: AppKit's own handling of the same call.
            let _: () = unsafe { msg_send![super(self), deactivate] };
            self.settle();
        }

        // Itself or anything around it. Runs as it loses its window, too.
        // SAFETY: the signature matches `NSView`'s `viewDidHide`.
        #[unsafe(method(viewDidHide))]
        fn did_hide(&self) {
            // SAFETY: AppKit's own handling of the same call.
            let _: () = unsafe { msg_send![super(self), viewDidHide] };
            self.close_panel();
        }
    }
);

impl AluColorWell {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: WidgetId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WellIvars {
            shared,
            id,
            shown: Cell::new(Rgba::rgb(0, 0, 0)),
            alpha: Cell::new(false),
            update: Cell::new(ColorUpdate::Live),
            going: Cell::new(None),
            release: RefCell::new(None),
            held: Cell::new(false),
        });
        // SAFETY: the designated initializer, on an allocated instance
        // with ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// The app's colour, or a refused change's undoing. A drag that goes on
    /// starts again from it.
    fn show(&self, color: Rgba) {
        self.ivars().shown.set(color);
        self.ivars().going.set(None);
        if self.value() != Some(color) {
            self.setColor(&super::color::srgb(color));
        }
    }

    /// The colour the native well has.
    fn value(&self) -> Option<Rgba> {
        let mut color = super::environment::rgba(&self.color())?;
        if !self.ivars().alpha.get() {
            color.a = 255;
        }
        Some(color)
    }

    fn set_alpha(&self, alpha: bool) {
        self.ivars().alpha.set(alpha);
        if super::availability::responds(self, sel!(setSupportsAlpha:)) {
            self.setSupportsAlpha(alpha);
        }
        // Set without it, the app's colour became opaque.
        self.show(self.ivars().shown.get());
        if self.isActive() {
            NSColorPanel::sharedColorPanel(self.mtm()).setShowsAlpha(alpha);
        }
    }

    /// The panel wrote a colour to the well: what to report of it.
    fn take_change(&self) -> Option<Event> {
        let ivars = self.ivars();
        let color = self.value()?;
        if ivars.shown.replace(color) == color {
            return None;
        }
        if !self.in_drag() {
            self.drop_timer();
            ivars.going.set(None);
            return Some(self.event(color, true));
        }
        ivars.going.set(Some(color));
        self.watch_release();
        (ivars.update.get() == ColorUpdate::Live).then(|| self.event(color, false))
    }

    fn event(&self, color: Rgba, committed: bool) -> Event {
        Event::ColorChanged {
            id: self.ivars().id,
            color,
            committed,
        }
    }

    /// Whether the user is choosing: the pointer is down in the panel.
    fn in_drag(&self) -> bool {
        let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
        self.is_held()
            || event.is_some_and(|event| {
                matches!(
                    event.r#type(),
                    NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged
                )
            })
    }

    fn is_held(&self) -> bool {
        self.ivars().held.get() || NSEvent::pressedMouseButtons() & 1 != 0
    }

    /// Commit the colour once the pointer is let go of.
    fn watch_release(&self) {
        if self.ivars().release.borrow().is_some() {
            return;
        }
        let well = objc2::rc::Weak::from_retained(&self.retain());
        let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
            match well.load() {
                Some(well) if well.is_held() => {}
                Some(well) => well.settle(),
                // SAFETY: the timer is alive while its block runs.
                None => unsafe { timer.as_ref() }.invalidate(),
            }
        });
        // In the common modes: the panel tracks the pointer in a loop of
        // its own.
        // SAFETY: the block takes the timer, as the API requires; the mode
        // is Foundation's immutable common-modes constant.
        let timer = unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(RELEASE_CHECK, true, &block);
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        };
        *self.ivars().release.borrow_mut() = Some(timer);
    }

    fn drop_timer(&self) {
        let timer = self.ivars().release.borrow_mut().take();
        if let Some(timer) = timer {
            timer.invalidate();
        }
    }

    /// The choice is over: report the colour that was on its way.
    fn settle(&self) {
        self.drop_timer();
        let Some(color) = self.ivars().going.take() else {
            return;
        };
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        let event = self.event(color, true);
        if shared.state.borrow().applying {
            super::app_alert::report_when_idle(Rc::downgrade(&shared), Some(event));
        } else {
            shared.dispatch(event);
        }
    }

    /// End the session, and take the panel down: it would write to nothing.
    fn close_panel(&self) {
        if self.isActive() {
            self.deactivate();
            NSColorPanel::sharedColorPanel(self.mtm()).orderOut(None);
        }
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        self.setEnabled(enabled);
        if !enabled {
            self.close_panel();
        }
    }

    /// The widget is destroyed, or its window: what was on its way goes
    /// with it.
    pub(super) fn destroy(&self) {
        self.ivars().going.set(None);
        self.drop_timer();
        self.close_panel();
    }

    /// Choose `color` in the panel as the user does, for the test driver;
    /// not `committed`: the pointer is still down.
    pub(super) fn choose(&self, color: Rgba, committed: bool) {
        if !self.isActive() {
            self.activate(true);
        }
        self.ivars().held.set(!committed);
        NSColorPanel::sharedColorPanel(self.mtm()).setColor(&super::color::srgb(color));
        if committed {
            self.settle();
        }
    }
}

/// Whether `window` is the shared colour panel, which belongs to the app
/// like its own windows.
pub(super) fn is_color_panel(window: &NSWindow, mtm: MainThreadMarker) -> bool {
    NSColorPanel::sharedColorPanelExists(mtm)
        && std::ptr::eq(
            Retained::as_ptr(&NSColorPanel::sharedColorPanel(mtm)).cast(),
            window,
        )
}

pub(super) fn create_color_well(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let well = AluColorWell::new(mtm, shared, id);
    well.show(Rgba::rgb(0, 0, 0));
    well.set_alpha(false);
    // SAFETY: as for the date picker.
    unsafe {
        well.setTarget(Some(target));
        well.setAction(action);
    }
    NativeWidget::ColorWell(well)
}

// ---- both ----------------------------------------------------------------

/// Apply a picker's own props, and the `Enabled` it handles itself; `false`
/// for any other widget or prop.
pub(super) fn apply_prop(entry: &WidgetEntry, prop: &Prop) -> bool {
    match (&entry.widget, prop) {
        (NativeWidget::DatePicker(picker), prop) => match prop {
            Prop::DateValue(value) => picker.show(*value),
            Prop::DateLimits { min, max } => {
                picker.ivars().limits.set((*min, *max));
                picker.apply_limits();
                // New limits move the value the control had.
                picker.show(picker.ivars().shown.get());
            }
            Prop::DateParts(parts) => picker.setDatePickerElements(elements(*parts)),
            Prop::DateStyle(style) => picker.setDatePickerStyle(picker_style(*style)),
            Prop::Enabled(enabled) => picker.set_enabled(*enabled),
            // AppKit gives the date itself as the value: these are its words.
            Prop::Text(words) => super::a11y::set_value_words(picker, words),
            _ => return false,
        },
        (NativeWidget::ColorWell(well), prop) => match prop {
            Prop::WellColor(color) => well.show(*color),
            Prop::WellAlpha(alpha) => well.set_alpha(*alpha),
            Prop::WellUpdate(update) => well.ivars().update.set(*update),
            Prop::Enabled(enabled) => well.set_enabled(*enabled),
            Prop::Text(words) => super::a11y::set_value_words(well, words),
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// The change a picker's action reports, if it is one.
pub(super) fn action(widget: &NativeWidget) -> Option<Event> {
    match widget {
        NativeWidget::DatePicker(picker) => picker.take_change(),
        NativeWidget::ColorWell(well) => well.take_change(),
        _ => None,
    }
}

/// Put the picker `sender`, whose action was refused, back; `false` when it
/// is none.
pub(super) fn put_back(sender: &AnyObject) -> bool {
    if let Some(picker) = sender.downcast_ref::<AluDatePicker>() {
        picker.show(picker.ivars().shown.get());
    } else if let Some(well) = sender.downcast_ref::<AluColorWell>() {
        well.show(well.ivars().shown.get());
    } else {
        return false;
    }
    true
}

impl Shared {
    /// The system's locale or clock changed: the native pickers write dates
    /// its way from now on.
    pub(super) fn follow_locale(&self) {
        if let Some(metrics) = &self.metrics {
            metrics.clear_dates();
        }
        let pickers: Vec<Retained<AluDatePicker>> = {
            let st = self.state.borrow();
            st.widgets
                .values()
                .filter_map(|entry| match &entry.widget {
                    NativeWidget::DatePicker(picker) => Some(picker.clone()),
                    _ => None,
                })
                .collect()
        };
        for picker in pickers {
            picker.follow_locale();
        }
    }

    /// The widgets of `window`, which closes, go with it.
    pub(super) fn close_color_panel_of(&self, window: &NSWindow) {
        let wells: Vec<Retained<AluColorWell>> = {
            let st = self.state.borrow();
            st.widgets
                .values()
                .filter_map(|entry| match &entry.widget {
                    NativeWidget::ColorWell(well) => Some(well.clone()),
                    _ => None,
                })
                .collect()
        };
        for well in wells {
            if well.window().is_some_and(|w| std::ptr::eq(&*w, window)) {
                well.destroy();
            }
        }
    }
}
