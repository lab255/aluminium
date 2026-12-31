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
//! the day meant. The text follows the system's locale, and the zone the
//! user's, again when either changes ([`Shared::follow_locale`]).
//!
//! The protocol's calendar is Gregorian in every year. Foundation's becomes
//! the Julian one before 15 October 1582, with other days under the same
//! names, and has no public way not to. So a picker goes no further back
//! than that day: it shows it for an earlier date, which the app keeps
//! until the user chooses another ([`displayed`]). The same goes for a date
//! past the last Foundation has, in the year 506713.
//!
//! `NSDatePicker` moves a value outside its limits onto them without
//! saying so. The app may show such a value: the native limits are widened
//! to have it, and the core keeps the user to the real ones.
//!
//! A field's calendar opens over it as it is clicked, in a window of
//! AppKit's. Dismiss it before disabling the field or hiding it or an
//! ancestor ([`close_calendar_in`]). Removing the field closes it too.
//!
//! No mouse method may be overridden here: AppKit draws the stepper of such
//! a subclass 4pt outside the frame.
//!
//! # The colour panel
//!
//! There is one panel for the app, and it writes to the active well: one of
//! ours at a time, also where AppKit would have several. A session is the
//! time a well is active. While the user drags in the panel each colour is
//! on its way (`committed: false`, for a `Live` well only), and AppKit does
//! not say when they let go: a timer looks for it, and commits then. A
//! session that ends with a colour on its way commits it, before the next
//! well's begins. One the well can no longer answer for, as it is disabled,
//! hidden or gone or an alert blocks it, is dropped, and the well shows the
//! app's again.
//!
//! The app may answer a colour with another, or with the one it had. That
//! is written back once the panel is done with its own action, and hears of
//! nothing; the choice still ends with one final colour, the app's.
//!
//! A well that is disabled or hidden, or goes, takes the panel down with
//! it, so the panel never writes to one that cannot answer. The app may use
//! the panel itself: it stays if it was there before, and has its settings
//! back once no well of ours is active ([`PanelState`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::Weak;

use aluminium_core::protocol::{
    ColorUpdate, Date, DateParts, DateStyle, DateTime, Event, Prop, Rgba, Time, WidgetId,
};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSColorPanel, NSColorWell, NSControl, NSControlSize, NSDatePicker,
    NSDatePickerElementFlags, NSDatePickerStyle, NSEvent, NSEventMask, NSEventType, NSFont,
    NSUserInterfaceLayoutDirection, NSView, NSWindow,
};
use objc2_foundation::{
    ns_string, NSCalendar, NSCalendarIdentifierGregorian, NSCalendarUnit, NSDate, NSDateComponents,
    NSObjectProtocol, NSProcessInfo, NSRect, NSRunLoop, NSRunLoopCommonModes, NSTimeZone, NSTimer,
};

use super::app::Shared;
use super::widget::{NativeWidget, WidgetEntry};

/// How often a drag in the colour panel is looked at for its end, in
/// seconds.
const RELEASE_CHECK: f64 = 0.03;

/// The events of a drag, once the button is down.
const DRAG: NSEventMask = NSEventMask(NSEventMask::LeftMouseDragged.0 | NSEventMask::LeftMouseUp.0);

// ---- the date picker -----------------------------------------------------

/// How much extra space the native view needs outside the layout slot.
#[derive(Clone, Copy, Default)]
pub(super) struct FieldOutsets {
    pub(super) left: f64,
    right: f64,
}

impl FieldOutsets {
    fn regular(rtl: bool) -> Self {
        let (left, right) = if rtl { (4.0, 1.0) } else { (1.0, 4.0) };
        Self { left, right }
    }

    fn frame_in(self, mut slot: NSRect) -> NSRect {
        slot.origin.x -= self.left;
        slot.size.width += self.left + self.right;
        slot
    }

    /// Recover the layout slot from the native frame, or the part of
    /// the view's local bounds that corresponds to that slot.
    pub(super) fn slot(self, mut rect: NSRect) -> NSRect {
        rect.origin.x += self.left;
        rect.size.width -= self.left + self.right;
        rect
    }
}

/// The outsets applied to the current native frame.
pub(super) fn field_outsets(view: &NSView) -> FieldOutsets {
    if any_date_picker_made() {
        if let Some(field) = view.downcast_ref::<AluDatePicker>() {
            return field.ivars().outsets.get();
        }
    }
    FieldOutsets::default()
}

pub(super) struct DateIvars {
    outsets: Cell<FieldOutsets>,
    id: WidgetId,
    /// The value the core knows: the app's, or the user's as reported.
    shown: Cell<DateTime>,
    limits: Cell<(Option<DateTime>, Option<DateTime>)>,
}

struct CalendarClick {
    panel: objc2::rc::Weak<NSWindow>,
    field: objc2::rc::Weak<AluDatePicker>,
}

thread_local! {
    static CALENDAR_CLICK: RefCell<Option<CalendarClick>> = const { RefCell::new(None) };
    static DATE_PICKER_MADE: Cell<bool> = const { Cell::new(false) };
}

/// Whether there ever was a date picker. That its class is there does not
/// say so: looking whether an object is one ([`put_back`]) registers it.
fn any_date_picker_made() -> bool {
    DATE_PICKER_MADE.get()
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
        // AppKit can change this independently of the core's layout.
        // SAFETY: overrides NSView's setter with the same signature.
        #[unsafe(method(setUserInterfaceLayoutDirection:))]
        fn set_direction(&self, direction: NSUserInterfaceLayoutDirection) {
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), setUserInterfaceLayoutDirection: direction] };
            self.refresh_frame();
        }

        // A calendar's arrow keys change its value and send no action.
        // SAFETY: the signature matches `NSResponder`'s `keyDown:`.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // SAFETY: AppKit's own handling of the same event.
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
            self.send_change();
        }
    }
);

impl AluDatePicker {
    fn new(mtm: MainThreadMarker, id: WidgetId) -> Retained<Self> {
        DATE_PICKER_MADE.set(true);
        let this = Self::alloc(mtm).set_ivars(DateIvars {
            outsets: Cell::default(),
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
        let value = displayed(value);
        // Setting the value it has would end the typing of a part.
        if self.value() != value {
            let calendar = self.calendar().unwrap_or_else(gregorian);
            if let Some(date) = ns_date(&calendar, value) {
                self.setDateValue(&date);
            }
        }
    }

    /// Limit the native control to the app's limits, or to the app's value
    /// where that is outside them, and to the days it can show (see the
    /// module docs).
    fn apply_limits(&self) {
        let ivars = self.ivars();
        let shown = displayed(ivars.shown.get());
        let (min, max) = ivars.limits.get();
        let earliest = DateTime::new(EARLIEST, DateTime::UNIX_EPOCH.time);
        let min = min.map_or(earliest, |min| min.max(earliest));
        // One past the last date is no limit, and Foundation has none.
        let max = max.filter(|max| max.date <= LATEST);
        let max = max.map(|max| max.max(earliest));
        let calendar = self.calendar().unwrap_or_else(gregorian);
        let date = |at: Option<DateTime>| at.and_then(|at| ns_date(&calendar, at));
        self.setMinDate(date(Some(min.min(shown))).as_deref());
        self.setMaxDate(date(max.map(|max| max.max(shown))).as_deref());
    }

    /// Send the action if the user has changed the value.
    fn send_change(&self) {
        if self.value() != displayed(self.ivars().shown.get()) {
            // SAFETY: sending a control's own action to its own target is
            // what its own handling does.
            unsafe { self.sendAction_to(self.action(), self.target().as_deref()) };
        }
    }

    /// The user's change, once.
    fn take_change(&self) -> Option<Event> {
        let mut value = self.value();
        let shown = self.ivars().shown.get();
        let was = displayed(shown);
        if value == was {
            return None;
        }
        // Another time on a day it cannot show is on that day.
        if value.date == was.date {
            value.date = shown.date;
        }
        self.ivars().shown.set(value);
        Some(Event::DateChanged {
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
        // Another day is today, maybe with nothing else changed.
        NSView::setNeedsDisplay(self, true);
    }

    /// Whether it is a calendar in the page.
    pub(super) fn is_calendar(&self) -> bool {
        self.datePickerStyle() == NSDatePickerStyle::ClockAndCalendar
    }

    /// On macOS 26 a regular field draws its leading border at the
    /// frame and its stepper 4 pt inside the trailing edge. A text field
    /// extends 1 pt past its frame. Small and mini have no measurements
    /// on that system, so leave their native frames alone.
    pub(super) fn frame_in(&self, slot: NSRect) -> NSRect {
        let outsets = if slot.size.width > 0.0
            && !self.is_calendar()
            && self.controlSize() == NSControlSize::Regular
            && NSProcessInfo::processInfo()
                .operatingSystemVersion()
                .majorVersion
                == 26
        {
            FieldOutsets::regular(
                self.userInterfaceLayoutDirection() == NSUserInterfaceLayoutDirection::RightToLeft,
            )
        } else {
            FieldOutsets::default()
        };
        self.ivars().outsets.set(outsets);
        outsets.frame_in(slot)
    }

    /// A kept picker can change its drawing without a new SetFrame.
    /// Undo the old outsets before computing the new ones.
    pub(super) fn refresh_frame(&self) {
        let frame = self.frame();
        let slot = self.ivars().outsets.get().slot(frame);
        let adjusted = self.frame_in(slot);
        if adjusted != frame {
            self.setFrame(adjusted);
        }
    }

    /// AppKit can intercept Escape in the event queue. If it reaches
    /// the window, dismiss the panel here. On macOS 26 AppKit's cancel
    /// leaves NSApp.keyWindow pointing at a window whose isKeyWindow
    /// stays false, and the next click cannot reopen the calendar.
    pub(super) fn escape_calendar(&self) -> bool {
        let Some(window) = close_calendar_in(self) else {
            return false;
        };
        window.makeFirstResponder(Some(self));
        true
    }

    pub(super) fn is_open(&self) -> bool {
        calendar_in(self).is_some()
    }

    /// Remember the field under the opening click. AppKit can move the
    /// calendar above a field at the screen edge, and the same panel can
    /// cover several fields. Neither window nor field is kept alive here.
    fn owner(window: &NSWindow, overlay: &NSWindow) -> Option<Retained<Self>> {
        let event = NSApplication::sharedApplication(window.mtm()).currentEvent();
        let click = event.filter(|event| {
            matches!(
                event.r#type(),
                NSEventType::LeftMouseDown | NSEventType::LeftMouseUp
            ) && event.windowNumber() == window.windowNumber()
        });
        if click.is_none() {
            if let Some(field) = CALENDAR_CLICK.with_borrow(|last| {
                let last = last.as_ref()?;
                let panel = last.panel.load()?;
                if !std::ptr::eq(&*panel, overlay) {
                    return None;
                }
                let field = last.field.load()?;
                let parent = field.window()?;
                std::ptr::eq(&*parent, window).then_some(field)
            }) {
                return Some(field);
            }
        }
        // Without a click, use the nearest matching corners. The panel
        // can be narrower than its field and open in either direction.
        let panel = overlay.frame();
        let mut nearest: Option<(f64, Retained<Self>)> = None;
        // Widget trees mount under the content view. Toolbar items are
        // buttons, search fields and spaces, never widget subtrees.
        let mut views = vec![window.contentView()?];
        while let Some(view) = views.pop() {
            let Some(field) = view.downcast_ref::<Self>() else {
                views.extend(view.subviews().iter());
                continue;
            };
            if field.is_calendar()
                || !field.isEnabled()
                || field.isHiddenOrHasHiddenAncestor()
                || !field
                    .datePickerElements()
                    .contains(NSDatePickerElementFlags::YearMonthDay)
            {
                continue;
            }
            let bounds = field.convertRect_toView(field.bounds(), None);
            if click
                .as_ref()
                .is_some_and(|e| field.mouse_inRect(e.locationInWindow(), bounds))
            {
                CALENDAR_CLICK.set(Some(CalendarClick {
                    panel: objc2::rc::Weak::new(overlay),
                    field: objc2::rc::Weak::new(field),
                }));
                return Some(field.retain());
            }
            let rect = window.convertRectToScreen(bounds);
            let left = (rect.origin.x - panel.origin.x).abs();
            let right = (rect.max().x - panel.max().x).abs();
            let top = (rect.max().y - panel.max().y).abs();
            let bottom = (rect.origin.y - panel.origin.y).abs();
            let distance = top.min(bottom) + left.min(right);
            if nearest.as_ref().is_none_or(|(least, _)| distance < *least) {
                nearest = Some((distance, field.retain()));
            }
        }
        nearest.map(|(_, field)| field)
    }

    /// Whether the calendar over the field has the window's focus.
    pub(super) fn has_focused_overlay(&self) -> bool {
        let responder = self.window().and_then(|window| window.firstResponder());
        let view = responder.and_then(|r| r.downcast::<NSView>().ok());
        match (view.and_then(|view| view.window()), calendar_in(self)) {
            (Some(window), Some(overlay)) => std::ptr::eq(&*window, &*overlay),
            _ => false,
        }
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        if !enabled {
            close_calendar_in(self);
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

/// The calendar owned by this field or by a field inside this view.
/// Look up the owner while the field is still visible and enabled.
fn calendar_in(view: &NSView) -> Option<Retained<NSWindow>> {
    if !any_date_picker_made() {
        return None;
    }
    let window = view.window()?;
    let panel = window.childWindows()?.iter().find(|w| is_overlay(w))?;
    let field = AluDatePicker::owner(&window, &panel)?;
    field.isDescendantOf(view).then_some(panel)
}

/// On macOS 26 hiding the field or moving focus can leave its calendar
/// visible. Ordering the panel out returns focus to the field. Clear it
/// before disabling or hiding, or the next click may not reopen it.
pub(super) fn close_calendar_in(view: &NSView) -> Option<Retained<NSWindow>> {
    let panel = calendar_in(view)?;
    let window = panel.parentWindow()?;
    panel.orderOut(None);
    window.makeFirstResponder(None);
    Some(window)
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
    let parent = window.parentWindow()?;
    let field = AluDatePicker::owner(&parent, window)?;
    let id = field.ivars().id;
    let entry = widgets.get(&id)?;
    std::ptr::eq(entry.view(), &*field as &NSView).then_some(id)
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

/// The first day `NSCalendar` has as the protocol does.
const EARLIEST: Date = match Date::new(1582, 10, 15) {
    Ok(date) => date,
    Err(_) => panic!("a date"),
};

/// The last day `NSCalendar` has whole in every time zone. It ends two days
/// later, and has a wrong date or none for what comes after.
const LATEST: Date = match Date::new(506_713, 2, 5) {
    Ok(date) => date,
    Err(_) => panic!("a date"),
};

/// What a picker shows for `value`: the nearest day it can.
fn displayed(value: DateTime) -> DateTime {
    DateTime::new(value.date.clamp(EARLIEST, LATEST), value.time)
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
    /// The colour the core knows: the app's, or the user's as reported.
    known: Cell<Rgba>,
    /// The colour last put in the well, or taken from it.
    seen: Cell<Rgba>,
    alpha: Cell<bool>,
    update: Cell<ColorUpdate>,
    /// The last colour of the drag going on.
    chosen: Cell<Option<Rgba>>,
    /// `chosen` is on its way: the core does not have it.
    going: Cell<bool>,
    /// The core heard of a colour that was not final, and of no final one
    /// since.
    owed: Cell<bool>,
    /// The press ([`PRESSES`]) during which a modal surface came over the
    /// well: the rest of its drag is no choice, also when the surface has gone
    /// again.
    over: Cell<Option<u64>>,
    /// The well's colour is being set from here: no choice of the user's.
    writing: Cell<bool>,
    /// The panel may still be in its own action: what the well should show
    /// waits for the next turn of the run loop.
    handling: Cell<bool>,
    /// Looks for the end of the drag.
    release: RefCell<Option<Retained<NSTimer>>>,
    /// The test driver holds the pointer down.
    held: Cell<bool>,
    /// What was reported, for the test driver.
    told: RefCell<Vec<(Rgba, bool)>>,
}

/// The app's colour panel as it was before a well of ours took it.
#[derive(Clone, Copy)]
struct PanelState {
    visible: bool,
    continuous: bool,
    shows_alpha: bool,
}

thread_local! {
    /// While a well of ours is active.
    static PANEL_BEFORE: Cell<Option<PanelState>> = const { Cell::new(None) };
    /// A well is being activated: it takes the panel from the one that was.
    static TAKING_OVER: Cell<bool> = const { Cell::new(false) };
    /// How often the pointer's first button went down in the app, since a well
    /// was first active: the panel says nothing of a press that changes no
    /// colour.
    static PRESSES: Cell<u64> = const { Cell::new(0) };
    static COUNTS_PRESSES: Cell<bool> = const { Cell::new(false) };
}

/// Count the presses of the pointer's first button from now on.
fn count_presses() {
    if COUNTS_PRESSES.replace(true) {
        return;
    }
    let block = RcBlock::new(|event: NonNull<NSEvent>| {
        PRESSES.set(PRESSES.get() + 1);
        event.as_ptr()
    });
    // SAFETY: the block returns the event it was given, as the API requires.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown, &block)
    };
    // For as long as the app runs: it is one for all wells, and only counts.
    std::mem::forget(monitor);
}

/// Remember how the panel is, for [`give_panel_back`].
fn take_panel(mtm: MainThreadMarker) {
    if PANEL_BEFORE.get().is_none() {
        // Made here, it is as a new one is.
        let there = NSColorPanel::sharedColorPanelExists(mtm);
        let panel = NSColorPanel::sharedColorPanel(mtm);
        PANEL_BEFORE.set(Some(PanelState {
            visible: there && panel.isVisible(),
            continuous: panel.isContinuous(),
            shows_alpha: panel.showsAlpha(),
        }));
    }
}

/// No well of ours is active any more: the panel's settings are the app's.
/// Returns whether it was visible before.
fn give_panel_back(mtm: MainThreadMarker) -> bool {
    let Some(before) = PANEL_BEFORE.take() else {
        return false;
    };
    let panel = NSColorPanel::sharedColorPanel(mtm);
    panel.setContinuous(before.continuous);
    panel.setShowsAlpha(before.shows_alpha);
    before.visible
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
        fn activate_well(&self, _exclusive: bool) {
            // An assistive app can press what is disabled or hidden.
            if !self.isEnabled() || self.isHiddenOrHasHiddenAncestor() || self.refused() {
                return;
            }
            let mtm = self.mtm();
            take_panel(mtm);
            count_presses();
            let outer = TAKING_OVER.replace(true);
            // Always the only one: a colour chosen is one well's.
            // SAFETY: AppKit's own handling of the same call.
            let _: () = unsafe { msg_send![super(self), activate: true] };
            TAKING_OVER.set(outer);
            let panel = NSColorPanel::sharedColorPanel(mtm);
            // Off, it would not report at all, not even as a drag ends.
            panel.setContinuous(true);
            panel.setShowsAlpha(self.ivars().alpha.get());
            // The app heard of the last well's colour meanwhile.
            if !self.isEnabled() || self.isHiddenOrHasHiddenAncestor() {
                self.close_panel();
            }
        }

        // SAFETY: the signature matches `NSColorWell`'s `deactivate`.
        #[unsafe(method(deactivate))]
        fn deactivate_well(&self) {
            self.let_go();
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
            known: Cell::new(Rgba::rgb(0, 0, 0)),
            seen: Cell::new(Rgba::rgb(0, 0, 0)),
            alpha: Cell::new(false),
            update: Cell::new(ColorUpdate::Live),
            chosen: Cell::new(None),
            going: Cell::new(false),
            owed: Cell::new(false),
            over: Cell::new(None),
            writing: Cell::new(false),
            handling: Cell::new(false),
            release: RefCell::new(None),
            held: Cell::new(false),
            told: RefCell::default(),
        });
        // SAFETY: the designated initializer, on an allocated instance
        // with ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// The app's colour. A drag that goes on starts again from it.
    fn show(&self, color: Rgba) {
        self.ivars().known.set(color);
        self.ivars().going.set(false);
        // Written later where the panel is busy, or it would go on to write
        // its own over it.
        if !self.ivars().handling.get() || !self.isActive() {
            self.write();
        }
    }

    /// Show the colour the core knows. Nobody chose it: it is not heard of,
    /// though the panel sends its action, and may bring back a rounded one.
    fn write(&self) {
        let ivars = self.ivars();
        let color = self.without_alpha(ivars.known.get());
        let outer = ivars.writing.replace(true);
        if self.value() != Some(color) {
            self.setColor(&super::color::srgb(ivars.known.get()));
        }
        ivars.writing.set(outer);
        ivars.seen.set(self.value().unwrap_or(color));
    }

    /// The colour the native well has.
    fn value(&self) -> Option<Rgba> {
        super::environment::rgba(&self.color()).map(|color| self.without_alpha(color))
    }

    /// `color` as the well can have it.
    fn without_alpha(&self, color: Rgba) -> Rgba {
        match self.ivars().alpha.get() {
            true => color,
            false => Rgba { a: 255, ..color },
        }
    }

    fn set_alpha(&self, alpha: bool) {
        self.ivars().alpha.set(alpha);
        if super::availability::responds(self, sel!(setSupportsAlpha:)) {
            self.setSupportsAlpha(alpha);
        }
        // Set without it, the app's colour became opaque.
        self.write();
        if self.isActive() {
            NSColorPanel::sharedColorPanel(self.mtm()).setShowsAlpha(alpha);
        }
    }

    /// The panel wrote a colour to the well: what to report of it.
    fn take_change(&self) -> Option<Event> {
        let ivars = self.ivars();
        let color = self.value()?;
        if ivars.writing.get() || ivars.seen.replace(color) == color {
            return None;
        }
        self.write_later();
        if self.is_over() {
            return None;
        }
        if !self.in_drag() {
            self.drop_timer();
            self.forget_choice();
            ivars.known.set(color);
            return Some(self.event(color, true));
        }
        self.watch_release();
        // The pointer is still where it was as the app answered.
        if ivars.chosen.replace(Some(color)) == Some(color) {
            return None;
        }
        if ivars.update.get() != ColorUpdate::Live {
            ivars.going.set(true);
            return None;
        }
        ivars.known.set(color);
        ivars.owed.set(true);
        Some(self.event(color, false))
    }

    /// Its action was refused: back to what it had.
    fn put_back(&self) {
        if !self.ivars().writing.get() {
            self.ivars().going.set(false);
            self.write_later();
        }
    }

    /// Once the panel's own action is over, show the colour the core knows,
    /// unless a choice is on its way.
    fn write_later(&self) {
        if self.ivars().handling.replace(true) {
            return;
        }
        let well = objc2::rc::Weak::from_retained(&self.retain());
        let block = RcBlock::new(move |_: NonNull<NSTimer>| {
            let Some(well) = well.load() else { return };
            if well.ivars().handling.replace(false) && !well.ivars().going.get() {
                well.write();
            }
        });
        // SAFETY: as in `watch_release`; the timer goes once it has fired.
        unsafe {
            let timer = NSTimer::timerWithTimeInterval_repeats_block(0.0, false, &block);
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        }
    }

    /// Drop what is on its way.
    fn forget_choice(&self) {
        self.ivars().chosen.set(None);
        self.ivars().going.set(false);
        self.ivars().owed.set(false);
    }

    fn event(&self, color: Rgba, committed: bool) -> Event {
        let shared = self.ivars().shared.upgrade();
        if shared.is_some_and(|shared| shared.state.borrow().test_driver) {
            self.ivars().told.borrow_mut().push((color, committed));
        }
        Event::ColorChanged {
            id: self.ivars().id,
            color,
            committed,
        }
    }

    /// A modal surface has come over the well: a drag in the panel ends.
    pub(super) fn end_choice(&self) {
        // (Pressed and not moved yet, it has given no colour.)
        if self.ivars().release.borrow().is_some() || self.is_held() {
            self.ivars().over.set(Some(PRESSES.get()));
            self.forget_choice();
            self.watch_release();
        }
    }

    /// Whether the last press is one that a modal surface has ended.
    fn has_ended(&self) -> bool {
        self.ivars().over.get() == Some(PRESSES.get())
    }

    /// Whether the colour the panel has now is of a drag that is over: until
    /// another press, or once the button is up and the drag's last event done.
    fn is_over(&self) -> bool {
        use NSEventType as T;
        if !self.has_ended() {
            return false;
        }
        let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
        match event.map(|event| event.r#type()) {
            Some(T::LeftMouseDown | T::LeftMouseDragged | T::LeftMouseUp) => true,
            _ => self.is_held(),
        }
    }

    /// Whether the user is choosing: the pointer is down in the panel. That
    /// the button is up does not say it is over: a busy app has the last
    /// events of the drag still to come, and each would be a choice.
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

    /// A tracking loop can take only drags and releases. A later move,
    /// key or press then waits in the queue without becoming current.
    /// Never infer a lost release from how long the pointer has been still.
    fn release_was_lost(&self) -> bool {
        if self.is_held() {
            return false;
        }
        let app = NSApplication::sharedApplication(self.mtm());
        // AppKit returns only the first match. An old key still in the
        // queue must not conceal a pointer move after the drag.
        let Some(current) = app.currentEvent() else {
            return false;
        };
        let later = [
            NSEventMask::MouseMoved,
            NSEventMask::KeyDown,
            NSEventMask::LeftMouseDown,
        ]
        .into_iter()
        .any(|mask| {
            self.peek(mask)
                .is_some_and(|event| event.timestamp() >= current.timestamp())
        });
        // A busy app may still have the end of this drag to process.
        later && !self.has_to_come(DRAG) && !self.is_held()
    }

    /// Whether an event of `mask` waits for the app.
    fn has_to_come(&self, mask: NSEventMask) -> bool {
        self.peek(mask).is_some()
    }

    /// The first event of `mask` that waits for the app.
    fn peek(&self, mask: NSEventMask) -> Option<Retained<NSEvent>> {
        // Peeking runs the run loop. Use an expired deadline and a private
        // mode so we don't run the app's timers or tracking callbacks.
        NSApplication::sharedApplication(self.mtm()).nextEventMatchingMask_untilDate_inMode_dequeue(
            mask,
            Some(&NSDate::distantPast()),
            ns_string!("AluminiumColorWellPoll"),
            false,
        )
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
            // SAFETY: the timer is alive while its block runs.
            let timer = unsafe { timer.as_ref() };
            let Some(well) = well.load() else {
                return timer.invalidate();
            };
            let goes_on = well.in_drag() && !well.release_was_lost();
            // (Of an earlier press, it is nothing to wait for: what is queued
            // may be of the next one.)
            if well.has_ended() {
                // The app may have its last events still to come.
                if goes_on || well.has_to_come(DRAG) {
                    return;
                }
                well.ivars().over.set(None);
            }
            if well.can_answer() && goes_on {
                return;
            }
            // A nested call may have dropped this choice and started a
            // different one. Only this timer's choice may be settled here.
            // settle checks again for an alert blocking the well.
            if timer.isValid() {
                well.settle();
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

    /// The choice is over: report the colour that was on its way, or the
    /// app's own answer as the final one.
    fn settle(&self) {
        let ivars = self.ivars();
        let color = match (ivars.going.get(), ivars.owed.get()) {
            (true, _) => ivars.chosen.get(),
            (false, true) => Some(ivars.known.get()),
            (false, false) => None,
        };
        let (Some(color), Some(shared)) = (color, ivars.shared.upgrade()) else {
            self.drop_timer();
            return self.forget_choice();
        };
        if !self.can_answer() {
            self.drop_timer();
            self.forget_choice();
            return self.write();
        }
        if shared.state.borrow().applying {
            // The core hears nothing now: look again, at all of this.
            return self.watch_release();
        }
        self.drop_timer();
        self.forget_choice();
        ivars.known.set(color);
        shared.dispatch(self.event(color, true));
    }

    /// Whether the user may choose a colour for it now.
    fn can_answer(&self) -> bool {
        self.isEnabled()
            && !self.isHiddenOrHasHiddenAncestor()
            && self.ivars().shared.upgrade().is_some()
            && !self.refused()
    }

    /// Whether an alert blocks its window, or it is behind a modal surface.
    fn refused(&self) -> bool {
        let shared = self.ivars().shared.upgrade();
        shared.is_some_and(|s| s.is_blocked(self.window()) || s.refuse_change(self))
    }

    /// The session is over: the panel closed, or is another's, or the well
    /// goes. Returns whether the panel was there before the session.
    fn let_go(&self) -> bool {
        let was_active = self.isActive();
        // SAFETY: AppKit's own handling of the same call.
        let _: () = unsafe { msg_send![super(self), deactivate] };
        self.settle();
        // What waits for the core still is shown until it answers.
        if self.ivars().handling.replace(false) && !self.ivars().going.get() {
            self.write();
        }
        was_active && !TAKING_OVER.get() && give_panel_back(self.mtm())
    }

    /// End the session without a choice, and take the panel down unless it
    /// was the app's: it would write to nothing.
    fn close_panel(&self) {
        self.drop_timer();
        self.forget_choice();
        if self.isActive() {
            let was_there = self.let_go();
            if !was_there {
                NSColorPanel::sharedColorPanel(self.mtm()).orderOut(None);
            }
        }
        self.write();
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
        self.close_panel();
    }

    /// The colours reported since the last look and whether each was final,
    /// for the test driver.
    pub(super) fn take_told(&self) -> Vec<(Rgba, bool)> {
        self.ivars().told.take()
    }

    /// Choose `color` in the panel as the user does, for the test driver;
    /// not `committed`: the pointer is still down.
    pub(super) fn choose(&self, color: Rgba, committed: bool) {
        if !self.isActive() {
            self.activate(true);
        }
        if !self.ivars().held.get() {
            self.press_panel(true);
        }
        // (The last colour of a drag that is over comes before its release.)
        let over = self.has_ended();
        self.ivars().held.set(!committed || over);
        NSColorPanel::sharedColorPanel(self.mtm()).setColor(&super::color::srgb(color));
        self.ivars().held.set(!committed);
        if committed {
            self.settle();
        }
    }

    /// Press where the panel's colour is, or let go there, which chooses
    /// none; for the test driver.
    pub(super) fn press_panel(&self, down: bool) {
        self.ivars().held.set(down);
        let kind = match down {
            true => NSEventType::LeftMouseDown,
            false => NSEventType::LeftMouseUp,
        };
        // The press is of no window, so that no control of the panel follows
        // the pointer itself. (It does not come from the queue: AppKit's menu
        // bar takes such a press there for its own.)
        let window = match down {
            true => 0,
            false => NSColorPanel::sharedColorPanel(self.mtm()).windowNumber(),
        };
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            objc2_foundation::NSPoint::ZERO,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            window,
            None,
            0,
            1,
            1.0,
        );
        let event = event.expect("an event");
        let app = NSApplication::sharedApplication(self.mtm());
        match down {
            true => app.sendEvent(&event),
            // The app's current event until there is another.
            false => app.postEvent_atStart(&event, true),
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
            Prop::DateStyle(style) => {
                picker.setDatePickerStyle(picker_style(*style));
                picker.refresh_frame();
            }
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
        well.put_back();
    } else {
        return false;
    }
    true
}

impl Shared {
    /// Retain the picker across calls into AppKit that can re-enter focus handling.
    pub(super) fn date_picker(&self, id: WidgetId) -> Option<Retained<AluDatePicker>> {
        match &self.state.borrow().widgets.get(&id)?.widget {
            NativeWidget::DatePicker(picker) => Some(picker.clone()),
            _ => None,
        }
    }

    /// The system's locale, clock or time zone changed, or the day did: the
    /// native pickers write dates its way from now on, and today is another
    /// day.
    pub(super) fn follow_locale(&self) {
        if let Some(metrics) = &self.metrics {
            metrics.cache.clear_dates();
        }
        if !any_date_picker_made() {
            return;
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

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::runtime::{AnyClass, NSObject};

    #[test]
    fn a_date_fields_extra_drawing_space_stays_out_of_its_layout_slot() {
        use objc2_foundation::{NSPoint, NSSize};
        for x in [0.0, 16.0] {
            let slot = NSRect::new(NSPoint::new(x, 16.0), NSSize::new(102.0, 26.0));
            for (rtl, left) in [(false, 1.0), (true, 4.0)] {
                let outsets = FieldOutsets::regular(rtl);
                let frame = outsets.frame_in(slot);
                assert_eq!(frame.origin.x, x - left);
                assert_eq!(frame.size.width, 107.0);
                assert_eq!(outsets.slot(frame), slot);
                let bounds = NSRect::new(NSPoint::ZERO, frame.size);
                assert_eq!(
                    outsets.slot(bounds),
                    NSRect::new(NSPoint::new(left, 0.0), slot.size)
                );
            }
            assert_eq!(FieldOutsets::default().frame_in(slot), slot);
        }
    }

    #[test]
    fn another_controls_refused_action_makes_no_date_picker() {
        assert!(!put_back(&NSObject::new()));
        assert!(AnyClass::get(c"AluminiumDatePicker").is_some());
        assert!(!any_date_picker_made(), "there is none to look for");
    }
}
