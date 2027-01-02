//! The line between the two halves of the backend: the **shell** (the loop,
//! the queue of events, the windows, the title and tool bars, menus, alerts,
//! the tray) and the **content** (what is inside a window: the widgets).
//!
//! The shell asks and tells the content through [`Content`], the content the
//! shell through [`Shell`]. Neither looks into the other. What both use and
//! neither owns (a font, a brush, a question to Windows about a handle) is
//! the floor: `kit.rs`, `window.rs`, `util.rs` and the like. Only handles,
//! messages, rectangles, ids and protocol values cross.
//!
//! The content is chosen when the session starts and stays until its end.
//! `Win32Content` (`content.rs`) draws the widgets with common controls and
//! its own painting.
//!
//! **When.** The calls come from the loop, or from the procedure of a window
//! of the shell's, inside whatever Windows is doing. Where one may come while
//! the content is in the middle of a change, it can answer [`InUse`]; what
//! the shell does then is said there.

use std::rc::Rc;

use aluminium_core::protocol::{
    Capabilities, ColorValue, DateTime, Event, Key, ModalToolbar, Modifiers, Mutation, Prop, Rgba,
    WidgetId, WindowId,
};
use aluminium_core::{AluError, DefaultMetrics, PlatformMetrics, UiCore};

use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_CLEAR, WM_COPY, WM_CUT, WM_PASTE, WM_UNDO,
};

/// The shell's half of a content's test driver.
pub use super::driver_shell::ShellDriver;
/// How the user's region writes dates, read from Windows each time.
pub use super::locale::current as calendar_locale;
pub use super::modals::Began;
use super::palette::Palette;
use super::state::Shared;
use super::util::key;
/// The colour of a focus ring without a keyline.
pub use crate::logic::{clamp_range, format_number, readable_on, step_number};
/// The contract's table of who takes a key, and the buttons one clicks: the
/// same for every content.
pub use crate::logic::{
    equivalent_button, focused_key, next_part, page_owns, role_button, FocusedKey, KeyButton,
};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::MSG;

/// The wall-clock time in the user's zone.
pub fn local_now() -> DateTime {
    super::locale::now().unwrap_or_else(|| DefaultMetrics.local_now())
}

/// What is inside the windows.
pub trait Content {
    /// How the content's own state is in use now. A message that Windows sends
    /// in the middle of a change finds the shell careful then. A content whose
    /// state no message can meet half changed says [`Held::Free`].
    fn held(&self) -> Held;

    // ----- The session and its windows ----------------------------------

    /// What the session can do, of what the shell offers and the content
    /// adds or strikes out. Once, before the core starts.
    fn capabilities(&self, offered: Capabilities) -> Capabilities;

    /// Window `window` was made; its content goes into `parent`. Before the
    /// window has its place, and while it is hidden.
    fn open(&self, window: WindowId, parent: HWND) -> Result<(), AluError>;

    /// The content of `window` has this place now, or still. Before the core
    /// hears of the size or the scale.
    fn place(&self, window: WindowId, place: Place);

    /// The frames and fonts of everything in `window` once more, from what
    /// the core last said: its scale changed, or its toolbar's height.
    fn refit(&self, window: WindowId);

    /// `window` looks different now: its palette ([`Shell::view`]), or the
    /// system's colours. The shell has done its title bar and its toolbar,
    /// and repaints all of it after this.
    fn appearance(&self, window: WindowId);

    /// `window` was activated, or deactivated: what the pointer holds in it
    /// ends then.
    fn active(&self, window: WindowId, active: bool);

    /// `window` moved on the screen.
    fn moved(&self, window: WindowId);

    /// `window` is about to be destroyed; its widgets are gone.
    fn close(&self, window: WindowId);

    /// The session ends, its windows still there: what else than windows the
    /// content holds of the system goes.
    fn stop(&self);

    /// The session has ended and its windows are gone.
    fn end(&self);

    // ----- A batch of the core's changes --------------------------------

    /// A batch is about to be applied.
    fn begin_batch(&self);

    /// Apply one that is about a widget. An error ends the session.
    fn apply(&self, mutation: Mutation) -> Result<(), AluError>;

    /// All are applied: do what waited for that. Returns the windows whose
    /// content changed. The toolbars and the caption buttons go over the
    /// content where the content says ([`Shell::strips_on_top`]).
    fn end_batch(&self) -> Result<Vec<WindowId>, AluError>;

    /// What the shell has over the content follows the batch now, and what it
    /// asks the focus for has not got it yet: what a dialog came over ends
    /// what it was doing.
    fn before_focus(&self);

    /// The batch has the focus where it asked: tell assistive technology.
    fn batch_told(&self);

    // ----- The queue ----------------------------------------------------

    /// `event`, queued at `began`, as the core gets it now that its turn has
    /// come; `None` when there is nothing to tell any more.
    fn telling(&self, began: Began, event: Event) -> Option<Event>;

    /// The queue is empty: what the content owes the core, as events to queue.
    /// What cannot wait for a turn of its own it tells through `turn`.
    fn idle(&self, turn: &Turn) -> Vec<Event>;

    /// The clock of the running animations.
    fn tick(&self);

    // ----- The keyboard -------------------------------------------------

    /// Whether an input method has marked text in the content, so that the
    /// key message `msg` of `window` is its. Asked for each key message, first.
    fn composing(&self, window: WindowId, msg: &MSG) -> bool;

    /// A message of the loop, before it is delivered. `window`: whose it is, if
    /// any's. `key`: the key it presses, if it presses one the protocol names
    /// and the toolbar left it.
    fn offer(&self, window: Option<WindowId>, msg: &MSG, key: Option<(Key, Modifiers)>) -> Offered;

    /// A key of [`Shell::emit_key`] that the app's handler left has its turn:
    /// whether `widget`, which it was for, takes it itself, before the steps of
    /// the window (Space presses it). It may have lost the focus meanwhile, by
    /// that handler too: the key does nothing to what has it now.
    fn declined(&self, widget: WidgetId, key: Key, modifiers: Modifiers) -> bool;

    /// No step took it either: do what the key does by itself in `widget`, which
    /// it was for (Tab moves the focus on from there). It is not sent into the
    /// system again.
    fn untaken(&self, widget: WidgetId, key: Key, modifiers: Modifiers);

    /// What in `window`, in reach of its modal surfaces, a key clicks.
    fn key_target(
        &self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
        step: KeyStep,
    ) -> Result<Option<WidgetId>, InUse>;

    /// A message nobody took is about to be delivered: whether the walk of
    /// the focus (Tab, the arrows in a group) takes it. `menu_has_it`: it is
    /// the key of the window's menu bar.
    fn walk(&self, window: WindowId, msg: &MSG, menu_has_it: bool) -> bool;

    // ----- The focus ----------------------------------------------------

    /// Once before each report of the focus: what a modal surface is over
    /// does not keep the keyboard, and has it again after.
    fn keep_in_reach(&self);

    /// Whether what had the focus in `window` is behind a modal surface: then
    /// the window has the focus itself when it is activated.
    fn holds(&self, window: WindowId) -> bool;

    /// `window` is active again, and [`holds`](Content::holds) says no:
    /// whether the content gave the focus back to what had it. Otherwise the
    /// shell gives it to the child window that had it, if that still shows.
    fn give_back(&self, window: WindowId) -> bool;

    /// The widget with the focus in `window`, which has the keyboard, for the
    /// core. `InUse`: nothing is reported in this turn.
    fn focused(&self, window: WindowId) -> Result<Option<WidgetId>, InUse>;

    /// Whether `widget` can have the focus: there, shown, enabled, and of a
    /// kind that takes it.
    fn can_focus(&self, widget: WidgetId) -> Result<bool, InUse>;

    /// Give `widget`, which can have it, the focus. Its window is active.
    fn focus(&self, widget: WidgetId) -> Focused;

    /// The focus comes from the toolbar (`from`) to the first or last stop of
    /// the content of `window`. Whether there is one.
    fn enter(&self, window: WindowId, at: Enter, from: HWND) -> bool;

    /// The core is about to hear that `widget` has the focus, or lost it.
    /// `by_pointer`: a press of the pointer moved it.
    fn focus_told(&self, widget: WidgetId, gained: bool, by_pointer: bool);

    /// The web page that has the keyboard, and gives it to a menu.
    fn lend(&self) -> Option<Lent>;

    /// Whether that page is still there to have it back.
    fn still_lent(&self, page: &Lent) -> bool;

    // ----- Questions ----------------------------------------------------

    /// The window `widget` is in; `None` for one that is not there.
    fn window_of(&self, widget: WidgetId) -> Result<Option<WindowId>, InUse>;

    /// The window that `hwnd`, a top-level window but none of the shell's,
    /// belongs to: a popup of the content's own.
    fn owns(&self, hwnd: HWND) -> Option<WindowId>;

    /// The modal surfaces shown in `window`. `InUse`: the toolbar takes
    /// nothing, and looks as it did.
    fn modal(&self, window: WindowId) -> Result<Modal, InUse>;

    /// Where `widget` is, for a menu of its.
    fn bounds(&self, widget: WidgetId) -> Result<Option<Bounds>, InUse>;

    /// A command of the Edit menu, for what has the focus.
    fn edit(&self, command: Edit);

    /// A message to a window of the shell's that is not the shell's: what a
    /// control tells its parent, the wheel, the cursor, the ground.
    fn window_message(
        &self,
        window: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT>;
}

/// What the core measures text and controls with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Measuring {
    /// The platform: the content gives the core its measurer and metrics.
    Platform,
    /// What the core has already.
    Given,
}

/// How a half of the state is in use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Held {
    Free,
    /// Someone reads it.
    Read,
    /// Someone changes it.
    Written,
}

/// The content is in the middle of a change, and cannot tell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InUse;

/// Where the content of a window is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    /// The client area without the menu bar and the toolbar, in pixels.
    pub rect: RECT,
    /// 96 for a scale of 1.
    pub dpi: u32,
}

/// What the content does with a message ([`Content::offer`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Offered {
    /// It used it: nothing more.
    Used,
    /// Not for the steps of the window: deliver it. `walk`: after
    /// [`Content::walk`].
    Pass { walk: bool },
    /// A key it leaves to the steps of the window (key equivalents, the
    /// menu's shortcuts, the default and cancel buttons).
    NotTaken(Deliver),
}

impl Offered {
    /// A key that nothing in the content has a use for. Return is dropped then
    /// where no step takes it: the dialog manager would click the focused push
    /// button with it, which the contract forbids.
    pub fn left(key: Key, modifiers: Modifiers) -> Self {
        Offered::NotTaken(match key == Key::Enter && modifiers.is_empty() {
            true => Deliver::Never,
            false => Deliver::After,
        })
    }
}

/// When a key that the content left is delivered to the control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deliver {
    /// After the steps, if none took it.
    After,
    /// Before them; a control uses it too. No step then if that opened or
    /// closed a dialog.
    Before,
    /// It is not.
    Never,
}

/// The steps in which a key clicks something ([`Content::key_target`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyStep {
    /// A key equivalent. Before the menu's shortcuts.
    Equivalent,
    /// What Return and Escape press. After them.
    Role,
}

/// What became of the focus ([`Content::focus`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focused {
    Moved,
    /// It has it once nothing is over it any more.
    SetAside,
    /// It cannot have it yet, as it is not loaded, say: the shell asks again
    /// in each later turn, until the focus moves otherwise. The content asks
    /// for that turn with [`Shell::later`].
    NotNow,
}

/// A key-down: of which key, and whether that was down already.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stroke {
    pub(super) key: VIRTUAL_KEY,
    pub(super) repeated: bool,
}

/// What is left to do for a key that waits for the core ([`Shell::emit_key`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rest {
    /// The steps of the window. The control had the key already.
    Steps,
    /// [`Content::declined`], the steps, and [`Content::untaken`].
    StepsThenUntaken,
    /// What the window does with a key of a web page's (`keyboard::page_key`),
    /// if the page can still have the focus.
    OfPage(Stroke),
}

/// Where the focus comes into the content ([`Content::enter`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Enter {
    /// By Tab, to the first stop.
    First,
    /// By Shift+Tab, to the last one.
    Last,
    /// By another key, to the first one: a table takes the keys to its rows then, and
    /// not to its header.
    Jump,
}

/// A web page whose keyboard a menu has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Lent {
    pub widget: WidgetId,
    /// The window to give the focus back to.
    pub hwnd: HWND,
}

/// The modal surfaces shown in a window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Modal {
    pub topmost: Option<WidgetId>,
    /// What they leave of the toolbar, together; `None` without one.
    pub toolbar: Option<ModalToolbar>,
}

/// Where a widget is ([`Content::bounds`]).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bounds {
    pub window: WindowId,
    /// On the screen, in pixels.
    pub rect: RECT,
    /// Whether the user can reach it: shown, and behind no modal surface.
    pub shows: bool,
}

/// The commands of the Edit menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    Undo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

impl Edit {
    /// The press with which a cell grid does the same: the core knows what a
    /// grid copies and whether it takes a paste. Ctrl+C could be the program's.
    pub fn in_cells(self) -> Option<(Key, Modifiers)> {
        let letter = match self {
            Edit::Copy => 'c',
            Edit::Paste => 'v',
            Edit::SelectAll => 'a',
            Edit::Undo | Edit::Cut | Edit::Delete => return None,
        };
        let with = Modifiers::CONTROL | Modifiers::SHIFT;
        Some((Key::Character(letter), with))
    }

    /// Send it to the control `to`, a window of this thread.
    pub(super) fn send(self, to: HWND) {
        let (msg, wparam, lparam) = match self {
            Edit::Undo => (WM_UNDO, 0, 0),
            Edit::Cut => (WM_CUT, 0, 0),
            Edit::Copy => (WM_COPY, 0, 0),
            Edit::Paste => (WM_PASTE, 0, 0),
            Edit::Delete => (WM_CLEAR, 0, 0),
            Edit::SelectAll => (EM_SETSEL, 0, -1),
        };
        // SAFETY: a plain message to a window of this thread.
        unsafe {
            SendMessageW(to, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
        }
    }
}

/// What of the shell's lies over the content.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Strips {
    /// The menu bars and toolbars.
    Bars,
    /// The buttons of a custom title bar.
    Captions,
}

/// A window as the content sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct View {
    pub hwnd: HWND,
    pub dpi: u32,
    /// The top of the content in the client area, in pixels.
    pub top: i32,
    pub(super) palette: Palette,
}

impl View {
    /// Whether the window is dark.
    pub fn is_dark(&self) -> bool {
        self.palette.is_dark()
    }

    /// The colour that a widget is told of, as this window has it: one of the
    /// system's may let through what is behind it.
    pub fn color(&self, color: ColorValue) -> Rgba {
        match color {
            ColorValue::System(system) => super::palette::system_rgba(system, self.palette),
            other => super::palette::resolve(other, self.palette),
        }
    }

    /// Whether it has the colours of a high contrast theme.
    pub fn is_high_contrast(&self) -> bool {
        self.palette == Palette::HighContrast
    }
}

/// The shell, for the content. From any turn, unless it says otherwise.
#[derive(Clone)]
pub struct Shell {
    pub(super) shared: Rc<Shared>,
}

impl Shell {
    pub(super) fn new(shared: Rc<Shared>) -> Self {
        Shell { shared }
    }

    /// Every call goes through here, but for the two that answer at any time
    /// ([`Shell::view`], [`Shell::window_at`]): none is made in the middle of a
    /// change of the content's half of the state ([`Shared::content`]).
    fn shared(&self) -> &Rc<Shared> {
        debug_assert!(
            self.shared.content_held() != Held::Written,
            "the shell is called in the middle of a change of the content's"
        );
        &self.shared
    }

    /// Queue `event`. It is told after what is being handled now.
    pub fn emit(&self, event: Event) {
        super::dispatch::queue_event(self.shared(), event);
    }

    /// Queue the key for `widget` that a handler of the content's marks as used,
    /// for the core to answer: `event`, if there is one to tell, and then
    /// `rest`. It keeps its place among the events. A dialog that comes before
    /// its turn ends it, but for the event. So does an `InUse` of
    /// [`Content::modal`], asked here and then: call it where the content can
    /// tell.
    pub fn emit_key(
        &self,
        window: WindowId,
        widget: WidgetId,
        event: Option<Event>,
        key: Key,
        modifiers: Modifiers,
        rest: Rest,
    ) {
        let (whose, key) = ((window, widget), (key, modifiers));
        let waiting = super::keyboard::Waiting::now(self.shared(), whose, event, key, rest);
        super::dispatch::queue_key(self.shared(), waiting);
    }

    /// The key that `msg` presses, with the modifiers held, unless an input method
    /// has it or the protocol has no name for it.
    pub(super) fn pressed_key(&self, msg: &MSG) -> Option<(Key, Modifiers)> {
        super::keyboard::pressed(msg)
    }

    /// A key comes to the page of `widget` in `window`, which has the focus.
    /// Whether the app has it, and the page does not get it: what it does
    /// waits in the queue then. `leaves`: it has a way out of the page, which
    /// [`Content::untaken`] goes if the key is for nothing else.
    pub(super) fn page_key(
        &self,
        window: WindowId,
        widget: WidgetId,
        pressed: (Key, Modifiers),
        stroke: Stroke,
        leaves: bool,
    ) -> bool {
        super::keyboard::page_key(self.shared(), (window, widget), pressed, stroke, leaves)
    }

    /// Ask for a turn, with nothing to tell.
    pub fn later(&self) {
        super::procs::wake_loop(self.shared());
    }

    /// Queue `event`, and tell the core all that is queued unless something
    /// is being told already or a [`Hold`] is there: then as [`Shell::emit`].
    ///
    /// Not for a content of another crate, whose handlers its toolkit calls
    /// from inside its own code: a handler of the app's would change the
    /// widgets there. It has [`Shell::emit`] and [`Shell::push`].
    pub(super) fn deliver_now(&self, event: Event) {
        super::dispatch::dispatch_event(self.shared(), event);
    }

    /// Queue `event` in the middle of a batch, whose end the loop comes to.
    pub fn push(&self, event: Event) {
        super::dispatch::push(self.shared(), event);
    }

    /// Tell the core now what is queued, and do what is due with the queue
    /// empty ([`Content::idle`]), unless something is being told already.
    /// Not for a content of another crate, as [`Shell::deliver_now`].
    pub(super) fn deliver_queued(&self) {
        super::dispatch::pump(self.shared());
    }

    /// Run `act` now, with which the content asks the core for what it needs to answer
    /// another program: the rows of a table that a screen reader goes to. `false`, and
    /// nothing was done, while something is being told or a [`Hold`] is there.
    ///
    /// Also for a content of another crate, if the call comes from the loop itself and
    /// nothing of the toolkit's is under way. No handler of the app's runs by it, unlike
    /// by [`Shell::deliver_queued`]: what is queued stays in the queue.
    pub fn between_turns(&self, act: impl FnOnce(&Turn)) -> bool {
        super::dispatch::between_turns(self.shared(), act)
    }

    /// Whether an event is being told or a batch applied.
    pub fn is_telling(&self) -> bool {
        self.shared().dispatching.get()
    }

    /// Nothing is told while the guard is there. For as long as Windows, or a
    /// handler of the content's, is in the middle of something: a message of
    /// the window's that comes in the meantime has its turn after.
    pub fn hold(&self) -> Hold {
        Hold::enter(self.shared())
    }

    /// While the guard is there the focus moves as by a press of the pointer,
    /// for [`Content::focus_told`].
    pub(super) fn by_pointer(&self) -> super::focus::PointerPress<'_> {
        super::focus::PointerPress::enter(self.shared(), true)
    }

    /// Whether the message being handled is a press of the pointer.
    pub fn is_by_pointer(&self) -> bool {
        self.shared().pointer_press.get()
    }

    /// Whether a test driver holds the timers: nothing blinks then.
    pub fn timers_held(&self) -> bool {
        self.shared().timers_held.get()
    }

    /// The clipboard's text, for `owner`, a window of this thread: the system's, or
    /// what a test driver has in its place. Empty if there is none.
    pub fn clipboard_text(&self, owner: HWND) -> String {
        let services = self.shared().appliance.services.borrow();
        if let Some(stub) = services.stub.as_ref() {
            return stub.clipboard.clone().unwrap_or_default();
        }
        drop(services);
        let text = super::clipboard::read_system_clipboard(owner);
        text.ok().flatten().unwrap_or_default()
    }

    /// The core, to ask it. Events go by [`Shell::emit`] and the others only,
    /// never by `handle_event`: they would pass by the queue, and what the
    /// core answers would not be applied.
    pub fn core(&self) -> &UiCore {
        &self.shared().core
    }

    /// Put the shell's own over the content of every window.
    pub fn strips_on_top(&self, which: Strips) {
        match which {
            Strips::Bars => super::command_bar::raise_bars(self.shared()),
            Strips::Captions => super::chrome::raise_captions(self.shared()),
        }
    }

    /// A modal surface came to `window`, which leaves `toolbar` of its
    /// toolbar. What the user did before it is not done after it.
    pub fn modal_came(&self, window: WindowId, toolbar: ModalToolbar) {
        self.shared().came.note(window, toolbar);
    }

    /// What the core takes `id` to show, where a write of its was held back
    /// for a value of the user's that is still in the queue.
    pub fn held_back(&self, id: WidgetId) -> Option<Prop> {
        self.shared.untold.borrow().owed(id).cloned()
    }

    /// The core hears `event` now, a step that was not in the queue as a value.
    pub fn stepped(&self, event: &Event) {
        self.shared.untold.borrow_mut().stepped(event);
    }

    /// Whether a modal surface came to `window` since `began`, gone again or
    /// not, or an alert or a file dialog that blocks it.
    pub fn came_since(&self, began: Began, window: WindowId) -> bool {
        began.is_over(&self.shared, window)
    }

    /// Whether the toolbar of `window`, and all that is asked for by the
    /// window's side, takes nothing: a modal surface covers it, or an alert
    /// or a file dialog.
    pub fn blocked(&self, window: WindowId) -> bool {
        super::command_bar::blocked(self.shared(), window)
    }

    /// Whether `hwnd` is the toolbar of a window or something in it: of which.
    pub fn strip_window(&self, hwnd: HWND) -> Option<WindowId> {
        super::command_bar::window_of(self.shared(), hwnd)
    }

    /// Whether an input method has marked text in a toolbar's field that has
    /// the focus.
    pub fn strip_composing(&self) -> bool {
        // SAFETY: a plain query.
        super::command_bar::composing_field(self.shared(), unsafe { GetFocus() })
    }

    /// Whether a menu has the keyboard of a web page ([`Content::lend`]).
    pub fn has_lent(&self) -> bool {
        super::drawn_menu::borrows_focus(self.shared())
            || super::drawn_menu_bar::borrows_focus(self.shared())
    }

    /// The user asks for a menu: queue `event`, with whether the keyboard did.
    /// The caller has asked [`Shell::blocked`].
    pub fn menu_asked(&self, event: Event, by_keyboard: bool) {
        super::dispatch::queue_menu(self.shared(), event, by_keyboard);
    }

    /// The same, and tell the core all that is queued. Not for a content of
    /// another crate, as [`Shell::deliver_now`]: the app opens its menu in it.
    pub(super) fn menu_asked_now(&self, event: Event, by_keyboard: bool) {
        self.menu_asked(event, by_keyboard);
        self.deliver_queued();
    }

    /// Start or stop the clock of the animations ([`Content::tick`]).
    pub fn clock(&self, runs: bool) {
        super::lifecycle::animation_clock(self.shared(), runs);
    }

    /// Widget `widget` goes: a menu of its ends, with no report.
    pub fn gone(&self, widget: WidgetId) {
        super::menus::widget_destroyed(self.shared(), widget);
    }

    /// Something was hidden, or a modal surface came: a menu whose widget the
    /// user does not reach any more ends ([`Content::bounds`]), and the app
    /// hears of it in a later turn.
    pub fn hidden(&self) {
        super::menus::close_out_of_reach(self.shared());
    }

    /// A web page got the focus. If the user pressed it, that was outside of
    /// an open menu, which ends: the app hears of it in a later turn.
    pub fn page_focused(&self) {
        super::drawn_menu::page_focused(self.shared());
    }

    /// Whether a menu of the shell's is open. The pointer is the menu's then,
    /// and hovers nothing else. The shell sees to that where it comes by
    /// messages to windows of this thread; elsewhere the content does.
    pub fn has_menu(&self) -> bool {
        super::drawn_menu::is_open(self.shared())
    }

    /// The pointer was pressed in the content of `window`, and no message said
    /// so: an open menu ends, and so does the keyboard's turn in the menu bar.
    /// The press goes on to what is there. An app hears of the end in a later
    /// turn.
    pub fn pressed(&self, window: WindowId) {
        super::drawn_menu::pressed_outside(self.shared());
        super::drawn_menu_bar::leave(self.shared(), window);
    }

    /// The content is about to make a web view. Every content calls this
    /// before its first WebView2: Windows drops all annotations of a process
    /// whose first one comes after it, the shell's too (`annotate.rs`).
    pub fn before_a_web_view(&self) {
        let _ = super::annotate::services(&self.shared().kit);
    }

    /// Run the body of a callback of WebView2's with its panics contained as in
    /// a window procedure: the session ends with the first.
    pub(super) fn protect(&self, body: impl FnOnce()) {
        super::procs::guarded(Some(self.shared()), || {
            if !super::procs::panicked(self.shared()) {
                body();
            }
            LRESULT(0)
        });
    }

    /// Window `window`, if it is there and can be looked at now. To be asked at
    /// any time, also in the middle of a change of the content's.
    pub fn view(&self, window: WindowId) -> Option<View> {
        let st = self.shared.try_state().ok()?;
        let w = st.windows.get(&window.0)?;
        Some(View {
            hwnd: w.hwnd,
            dpi: w.dpi,
            top: super::command_bar::content_top_px(&st, window),
            palette: w.palette,
        })
    }

    /// The scale of `window`; 96 if it is gone.
    pub(super) fn dpi(&self, window: WindowId) -> u32 {
        let st = self.shared().state.borrow();
        st.windows.get(&window.0).map_or(96, |w| w.dpi)
    }

    /// The colours of `window`; the light ones if it is gone.
    pub(super) fn palette(&self, window: WindowId) -> Palette {
        Palette::of(&self.shared().state.borrow(), window)
    }

    /// The top-level handle of `window`.
    pub(super) fn root(&self, window: WindowId) -> Option<HWND> {
        let st = self.shared().state.borrow();
        st.windows.get(&window.0).map(|w| w.hwnd)
    }

    /// The top-level handles of all windows, by the windows' ids.
    pub(super) fn roots(&self) -> Vec<HWND> {
        let st = self.shared().state.borrow();
        let mut all: Vec<_> = st.windows.iter().map(|(id, w)| (*id, w.hwnd)).collect();
        all.sort_by_key(|(id, _)| *id);
        all.into_iter().map(|(_, hwnd)| hwnd).collect()
    }

    /// The top of the content in the client area of `window`, in pixels.
    pub(super) fn top(&self, window: WindowId) -> i32 {
        super::command_bar::content_top_px(&self.shared().state.borrow(), window)
    }

    /// The window whose top-level handle `hwnd` is, if that can be told now.
    /// To be asked at any time, as [`Shell::view`].
    pub fn window_at(&self, hwnd: HWND) -> Option<WindowId> {
        let st = self.shared.try_state().ok()?;
        st.window_ids.get(&key(hwnd)).copied()
    }

    /// End the session with `error`.
    pub fn fail(&self, error: AluError) {
        *self.shared().error.borrow_mut() = Some(error);
        self.shared().quit.set(true);
        super::procs::wake_loop(self.shared());
    }

    /// Whether the session is ending: nothing is told any more.
    pub fn is_ending(&self) -> bool {
        self.shared().quit.get()
    }
}

/// While one is there, events are queued and nothing is told: a field handles
/// the loss of the focus, say, and Windows is in the middle of the change, so
/// an app's handler that ran now, and moved the focus itself, would be
/// overruled by what Windows has yet to do. When the last one goes the loop
/// comes to what waits.
pub struct Hold {
    shared: Rc<Shared>,
}

impl Hold {
    pub(super) fn enter(shared: &Rc<Shared>) -> Self {
        shared.leaving.set(shared.leaving.get() + 1);
        Hold {
            shared: shared.clone(),
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.shared.leaving.set(self.shared.leaving.get() - 1);
        super::dispatch::wake_for_pending(&self.shared);
    }
}

/// The turn in which the queue is empty ([`Content::idle`]).
pub struct Turn {
    shared: Rc<Shared>,
}

impl Turn {
    pub(super) fn new(shared: Rc<Shared>) -> Self {
        Turn { shared }
    }

    /// Tell the core `event` and apply its answer, before anything else.
    /// `false`: the session ends.
    pub fn tell(&self, event: Event) -> bool {
        super::dispatch::tell(&self.shared, event);
        !self.shared.quit.get()
    }
}
