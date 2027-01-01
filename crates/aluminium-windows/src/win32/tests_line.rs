//! The line between the shell and the content (`line.rs`), asked by a content
//! that only writes down what it is told. It draws nothing: one plain child
//! window in each window has the focus and the keys, as the island of another
//! toolkit would.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Capabilities, Event, Key, ModalToolbar, Modifiers, Mutation, NativeParent, Prop, TextEdit,
    WidgetId, WidgetKind, WindowAppearance, WindowId,
};
use aluminium_core::view::FocusHandle;
use aluminium_core::{AluError, PlatformMetrics, UiCore};

use super::content::Win32Content;
use super::driver::Win32TestDriver;
use super::driver_shell::pump_loop;
use super::kit::Kit;
use super::line::*;
use super::state::Shared;
use super::tests::{native, nth, serial, start, SETTLE};
use super::window::register_class;
use super::{run_with, Session};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{GetUpdateRect, ValidateRect, HBRUSH};
use windows::Win32::UI::Controls::GetWindowTheme;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, GetKeyboardState, SetActiveWindow, SetFocus, SetKeyboardState,
    VK_F5, VK_F6, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
    GetWindowRect, IsWindow, PostMessageW, SendMessageW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, GWL_STYLE, HMENU, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNA, WA_ACTIVE, WA_INACTIVE, WINDOW_EX_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND,
    WM_DPICHANGED, WM_KEYDOWN, WM_NULL, WS_CHILD, WS_POPUP, WS_VISIBLE,
};

const W: WindowId = WindowId(1);

thread_local! {
    /// What was asked and told, in order.
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// What a key does in the content's window, once.
    static ON_KEY: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

fn note(call: impl Into<String>) {
    CALLS.with_borrow_mut(|calls| calls.push(call.into()));
}

/// The name of an event or a mutation.
fn name(value: &impl std::fmt::Debug) -> String {
    let all = format!("{value:?}");
    let end = all.find(|c: char| !c.is_alphanumeric());
    all[..end.unwrap_or(all.len())].to_string()
}

/// The window of the content. It notes the keys it gets.
unsafe extern "system" fn recorded_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        note("got it");
        if let Some(does) = ON_KEY.take() {
            does();
        }
        return LRESULT(0);
    }
    // SAFETY: standard forwarding.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

const RECORDED: PCWSTR = w!("AluminiumRecorded");

/// What the recording content answers.
struct Answers {
    offer: Offered,
    walk: bool,
    equivalent: Result<Option<WidgetId>, InUse>,
    role: Result<Option<WidgetId>, InUse>,
    modal: Result<Modal, InUse>,
    composing: bool,
    /// Whether it cannot tell which widget has the focus.
    focus_in_use: bool,
    can_focus: bool,
    /// Whether it cannot give a widget the focus yet.
    not_now: bool,
    /// Whether the control takes a key that waited.
    declined: bool,
    /// A popup of its own, and the window it belongs to.
    popup: Option<(HWND, WindowId)>,
    /// It gives the focus back itself.
    gives_back: bool,
    /// Emitted at the next mutation it applies.
    in_apply: Option<Event>,
    /// Written by the core the next time a key that waited is offered.
    in_declined: Option<Mutation>,
    /// Told in the next idle turn, and queued in it.
    in_idle: Option<(Event, Event)>,
    /// The events it lets nobody hear, by name.
    drops: &'static str,
    /// Whether its widgets show; `None`: it knows of no widget's place.
    shows: Option<bool>,
    /// Whether a page of its has the keyboard.
    page: bool,
}

struct Recorder {
    shell: Shell,
    /// Its window in each window.
    windows: RefCell<HashMap<u32, HWND>>,
    widgets: RefCell<HashMap<u64, WindowId>>,
    kinds: RefCell<HashMap<u64, WidgetKind>>,
    /// Its widget with the focus.
    focused: Cell<Option<WidgetId>>,
    /// The values that were written to its controls.
    writes: RefCell<Vec<(WidgetId, Prop)>>,
    /// The widgets it was asked about a key of that waited.
    asked: RefCell<Vec<WidgetId>>,
    answers: RefCell<Answers>,
}

impl Recorder {
    fn make(shell: Shell) -> Result<Rc<Recorder>, AluError> {
        let hinstance = shell.shared.kit.hinstance;
        register_class(hinstance, RECORDED, recorded_proc, HBRUSH::default())?;
        Ok(Rc::new(Recorder {
            shell,
            windows: Default::default(),
            widgets: Default::default(),
            kinds: Default::default(),
            focused: Cell::new(None),
            writes: Default::default(),
            asked: Default::default(),
            answers: RefCell::new(Answers {
                offer: Offered::Pass { walk: false },
                walk: false,
                equivalent: Ok(None),
                role: Ok(None),
                modal: Ok(Modal::default()),
                composing: false,
                focus_in_use: false,
                can_focus: true,
                not_now: false,
                declined: false,
                popup: None,
                gives_back: false,
                in_apply: None,
                in_declined: None,
                in_idle: None,
                drops: "none",
                shows: None,
                page: false,
            }),
        }))
    }

    fn window(&self, window: WindowId) -> HWND {
        self.windows.borrow()[&window.0]
    }

    /// The focus goes to `widget`, in its window.
    fn take_focus(&self, window: WindowId, widget: WidgetId) {
        self.focused.set(Some(widget));
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = SetFocus(Some(self.window(window)));
        }
    }
}

impl Content for Recorder {
    fn held(&self) -> Held {
        Held::Free
    }

    fn capabilities(&self, offered: Capabilities) -> Capabilities {
        note("capabilities");
        // As if it drew all that the Win32 content does.
        crate::capabilities::with_widgets(offered, true, false)
    }

    fn open(&self, window: WindowId, parent: HWND) -> Result<(), AluError> {
        note(format!("open {}", window.0));
        // SAFETY: a plain window of a registered class, in one of this thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                RECORDED,
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                0,
                0,
                Some(parent),
                None::<HMENU>,
                Some(self.shell.shared.kit.hinstance),
                None,
            )
        }
        .map_err(|e| AluError::Backend(e.to_string()))?;
        self.windows.borrow_mut().insert(window.0, hwnd);
        Ok(())
    }

    fn place(&self, window: WindowId, place: Place) {
        let Place { rect, dpi } = place;
        let size = (rect.right - rect.left, rect.bottom - rect.top);
        note(format!("place {} at {} {size:?} {dpi}", window.0, rect.top));
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = SetWindowPos(
                self.window(window),
                None,
                rect.left,
                rect.top,
                size.0,
                size.1,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn refit(&self, window: WindowId) {
        note(format!("refit {}", window.0));
    }

    fn appearance(&self, window: WindowId) {
        let dark = self.shell.view(window).is_some_and(|view| view.is_dark());
        note(format!("appearance {} dark: {dark}", window.0));
    }

    fn active(&self, window: WindowId, active: bool) {
        note(format!("active {} {active}", window.0));
    }

    fn moved(&self, window: WindowId) {
        note(format!("moved {}", window.0));
    }

    fn close(&self, window: WindowId) {
        // SAFETY: a plain query.
        let there = unsafe { IsWindow(Some(self.window(window))) }.as_bool();
        let widgets = self.widgets.borrow().len();
        note(format!(
            "close {} window: {there} widgets: {widgets}",
            window.0
        ));
    }

    fn stop(&self) {
        note("stop");
    }

    fn end(&self) {
        let windows = self.windows.borrow();
        // SAFETY: plain queries.
        let there = windows
            .values()
            .any(|hwnd| unsafe { IsWindow(Some(*hwnd)) }.as_bool());
        note(format!("end windows: {there}"));
    }

    fn begin_batch(&self) {
        note("begin");
    }

    fn apply(&self, mutation: Mutation) -> Result<(), AluError> {
        note(format!("apply {}", name(&mutation)));
        match mutation {
            Mutation::Create {
                id, parent, kind, ..
            } => {
                self.kinds.borrow_mut().insert(id.0, kind);
                let mut widgets = self.widgets.borrow_mut();
                let window = match parent {
                    NativeParent::Window(window) => window,
                    NativeParent::ScrollContent(parent) | NativeParent::SurfaceContent(parent) => {
                        widgets[&parent.0]
                    }
                    other => panic!("no app here has {other:?}"),
                };
                widgets.insert(id.0, window);
            }
            Mutation::Destroy { id } => {
                self.widgets.borrow_mut().remove(&id.0);
            }
            Mutation::SetProp { id, prop } => {
                assert!(self.widgets.borrow().contains_key(&id.0), "{id} is gone");
                let is_value = matches!(
                    prop,
                    Prop::Checked(_)
                        | Prop::Value(_)
                        | Prop::Selected(_)
                        | Prop::DateValue(_)
                        | Prop::WellColor(_)
                );
                let is_text = matches!(prop, Prop::Text(_))
                    && self.kinds.borrow().get(&id.0) == Some(&WidgetKind::TextInput);
                if is_value || is_text {
                    self.writes.borrow_mut().push((id, prop));
                }
            }
            _ => {}
        }
        let event = self.answers.borrow_mut().in_apply.take();
        if let Some(event) = event {
            self.shell.emit(event);
        }
        Ok(())
    }

    fn end_batch(&self) -> Result<Vec<WindowId>, AluError> {
        note("end batch");
        Ok(Vec::new())
    }

    fn before_focus(&self) {
        note("before focus");
    }

    fn batch_told(&self) {
        note("batch told");
    }

    fn telling(&self, _began: Began, event: Event) -> Option<Event> {
        note(format!("telling {}", name(&event)));
        (name(&event) != self.answers.borrow().drops).then_some(event)
    }

    fn idle(&self, turn: &Turn) -> Vec<Event> {
        let events = self.answers.borrow_mut().in_idle.take();
        let Some((now, queued)) = events else {
            return Vec::new();
        };
        assert!(turn.tell(now));
        vec![queued]
    }

    fn tick(&self) {
        note("tick");
    }

    fn composing(&self, _window: WindowId, msg: &MSG) -> bool {
        if msg.message == WM_KEYDOWN {
            note("composing");
        }
        self.answers.borrow().composing
    }

    fn offer(&self, window: Option<WindowId>, msg: &MSG, key: Option<(Key, Modifiers)>) -> Offered {
        if msg.message != WM_KEYDOWN {
            return Offered::Pass { walk: false };
        }
        assert_eq!(key.is_some(), window.is_some(), "a key only for a window");
        note(format!("offer {:?}", window.map(|window| window.0)));
        self.answers.borrow().offer
    }

    fn declined(&self, widget: WidgetId, _key: Key, _modifiers: Modifiers) -> bool {
        note("declined");
        self.asked.borrow_mut().push(widget);
        let write = self.answers.borrow_mut().in_declined.take();
        if let Some(write) = write {
            super::batch::apply_batch(&self.shell.shared, vec![write]).expect("apply");
        }
        self.answers.borrow().declined
    }

    fn untaken(&self, widget: WidgetId, _key: Key, _modifiers: Modifiers) {
        note("untaken");
        self.asked.borrow_mut().push(widget);
    }

    fn key_target(
        &self,
        _window: WindowId,
        _key: Key,
        _modifiers: Modifiers,
        step: KeyStep,
    ) -> Result<Option<WidgetId>, InUse> {
        note(name(&step));
        let answers = self.answers.borrow();
        match step {
            KeyStep::Equivalent => answers.equivalent,
            KeyStep::Role => answers.role,
        }
    }

    fn walk(&self, _window: WindowId, _msg: &MSG, _menu_has_it: bool) -> bool {
        note("walk");
        self.answers.borrow().walk
    }

    fn keep_in_reach(&self) {}

    fn holds(&self, _window: WindowId) -> bool {
        false
    }

    fn give_back(&self, window: WindowId) -> bool {
        let gives = self.answers.borrow().gives_back;
        if gives {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = SetFocus(Some(self.window(window)));
            }
        }
        gives
    }

    fn focused(&self, window: WindowId) -> Result<Option<WidgetId>, InUse> {
        if self.answers.borrow().focus_in_use {
            return Err(InUse);
        }
        // SAFETY: a plain query.
        let here = unsafe { GetFocus() } == self.window(window);
        Ok(self.focused.get().filter(|_| here))
    }

    fn can_focus(&self, _widget: WidgetId) -> Result<bool, InUse> {
        Ok(self.answers.borrow().can_focus)
    }

    fn focus(&self, widget: WidgetId) -> Focused {
        note(format!("focus {}", widget.0));
        if self.answers.borrow().not_now {
            return Focused::NotNow;
        }
        let window = self.widgets.borrow()[&widget.0];
        self.take_focus(window, widget);
        Focused::Moved
    }

    fn enter(&self, window: WindowId, at: Enter, from: HWND) -> bool {
        let of = self.shell.strip_window(from).map(|window| window.0);
        note(format!("enter {} {at:?} from {of:?}", window.0));
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = SetFocus(Some(self.window(window)));
        }
        true
    }

    fn focus_told(&self, widget: WidgetId, gained: bool, _by_pointer: bool) {
        let log = self.shell.shared.event_log.borrow();
        let told = Event::FocusChanged {
            id: widget,
            focused: gained,
        };
        let known = log.as_ref().is_some_and(|log| log.contains(&told));
        note(format!("focus told {} {gained} known: {known}", widget.0));
    }

    fn lend(&self) -> Option<Lent> {
        self.answers.borrow().page.then(|| Lent {
            widget: WidgetId(0),
            hwnd: self.window(W),
        })
    }

    fn still_lent(&self, _page: &Lent) -> bool {
        false
    }

    fn window_of(&self, widget: WidgetId) -> Result<Option<WindowId>, InUse> {
        Ok(self.widgets.borrow().get(&widget.0).copied())
    }

    fn owns(&self, hwnd: HWND) -> Option<WindowId> {
        let popup = self.answers.borrow().popup;
        popup
            .filter(|(popup, _)| *popup == hwnd)
            .map(|(_, window)| window)
    }

    fn modal(&self, _window: WindowId) -> Result<Modal, InUse> {
        self.answers.borrow().modal
    }

    fn bounds(&self, widget: WidgetId) -> Result<Option<Bounds>, InUse> {
        let Some(shows) = self.answers.borrow().shows else {
            return Ok(None);
        };
        let window = self.widgets.borrow()[&widget.0];
        let mut rect = RECT::default();
        // SAFETY: a live window of this thread; rect is valid for writes.
        unsafe { GetWindowRect(self.window(window), &mut rect) }.expect("its place");
        Ok(Some(Bounds {
            window,
            rect,
            shows,
        }))
    }

    fn edit(&self, command: Edit) {
        note(format!("edit {command:?}"));
    }

    fn window_message(
        &self,
        _window: HWND,
        msg: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        (msg == WM_COMMAND).then_some(LRESULT(42))
    }
}

/// A session with the recording content.
struct Run {
    content: Rc<Recorder>,
    session: Session,
}

impl Run {
    fn of(app: App) -> Run {
        CALLS.take();
        ON_KEY.take();
        let mut content = None;
        let make = |shell, _| -> Result<Rc<dyn Content>, AluError> {
            let made = Recorder::make(shell)?;
            content = Some(made.clone());
            Ok(made)
        };
        let core = UiCore::new(app);
        let session = Session::start(core, make, Measuring::Given, true, true).expect("a session");
        let content = content.expect("its content");
        let run = Run { content, session };
        run.pump();
        run
    }

    /// `of`, with what the start did forgotten.
    fn quiet(app: App) -> Run {
        let run = Run::of(app);
        CALLS.take();
        run.events();
        run
    }

    fn pump(&self) {
        pump_loop(&self.session.shared, false, Instant::now() + SETTLE);
    }

    fn root(&self) -> HWND {
        self.content.shell.view(W).expect("the window").hwnd
    }

    /// The widget of the app's that is the `n`th in it.
    fn widget(&self, n: usize) -> WidgetId {
        let mut ids: Vec<u64> = self.content.widgets.borrow().keys().copied().collect();
        ids.sort();
        WidgetId(ids[n])
    }

    /// What the core heard since the last call.
    fn events(&self) -> Vec<Event> {
        let mut log = self.session.shared.event_log.borrow_mut();
        std::mem::take(log.as_mut().expect("a log"))
    }

    fn clicks(&self) -> usize {
        let events = self.events();
        let clicks = events.iter().filter(|e| matches!(e, Event::Clicked { .. }));
        clicks.count()
    }

    fn answer(&self, change: impl FnOnce(&mut Answers)) {
        change(&mut self.content.answers.borrow_mut());
    }

    /// Press `vk` in window `to`; what is asked for it, in order.
    fn press_in(&self, to: HWND, vk: u16) -> Vec<String> {
        CALLS.take();
        // SAFETY: a live window of this thread.
        unsafe { PostMessageW(Some(to), WM_KEYDOWN, WPARAM(vk.into()), LPARAM(1)) }
            .expect("PostMessageW");
        self.pump();
        only(&[
            "composing",
            "offer",
            "Equivalent",
            "Role",
            "walk",
            "got it",
            "enter",
        ])
    }

    /// Press `vk` in the content.
    fn press(&self, vk: u16) -> Vec<String> {
        self.press_in(self.content.window(W), vk)
    }
}

/// The calls since the last look that begin with one of `these`.
fn only(these: &[&str]) -> Vec<String> {
    let mut calls = CALLS.take();
    calls.retain(|call| these.iter().any(|this| call.starts_with(this)));
    calls
}

fn at(calls: &[String], call: &str) -> usize {
    let found = calls.iter().position(|c| c.starts_with(call));
    found.unwrap_or_else(|| panic!("no {call:?} in {calls:#?}"))
}

/// `these` were called in this order, each for the first time.
fn in_order(calls: &[String], these: &[&str]) {
    let places: Vec<usize> = these.iter().map(|call| at(calls, call)).collect();
    assert!(places.is_sorted(), "{these:?}: {places:?} in {calls:#?}");
}

/// A label that counts the clicks of the button under it, and another button.
fn counter() -> App {
    let clicks = signal(0);
    native(
        App::new().window(
            Window::new("Line", move || {
                Column::new()
                    .child(Text::dynamic(move || format!("{} clicks", clicks.get())))
                    .child(Button::new("Go").on_click(move || clicks.update(|n| *n += 1)))
                    .child(Button::new("Other"))
                    .into()
            })
            .size(320.0, 200.0),
        ),
    )
}

/// [`counter`]'s button that counts.
const GO: usize = 1;
const OTHER: usize = 2;

const KEY_A: u16 = 0x41;

#[test]
fn a_window_and_its_batches_come_in_order() {
    let _serial = serial();
    let run = Run::of(counter());
    let calls = CALLS.take();
    assert_eq!(calls[0], "capabilities");
    in_order(
        &calls,
        &[
            "capabilities",
            "begin",
            "open 1",
            "place 1",
            "apply Create",
            "end batch",
            "before focus",
            "batch told",
        ],
    );
    // Nothing is applied outside of a batch.
    let mut within = false;
    for call in &calls {
        match &**call {
            "begin" => within = true,
            "end batch" => within = false,
            apply if apply.starts_with("apply") => assert!(within, "{calls:#?}"),
            _ => {}
        }
    }
    // It has the client area.
    let mut client = RECT::default();
    // SAFETY: `client` is valid for writes; the window is live.
    unsafe { GetClientRect(run.root(), &mut client) }.expect("GetClientRect");
    let dpi = run.content.shell.view(W).expect("the window").dpi;
    let place = format!("place 1 at 0 {:?} {dpi}", (client.right, client.bottom));
    assert_eq!(
        calls.iter().rfind(|call| call.starts_with("place")),
        Some(&place)
    );

    // A click, and the batch that answers it.
    run.events();
    let id = run.widget(GO);
    run.content.shell.deliver_now(Event::Clicked { id });
    let calls = CALLS.take();
    in_order(
        &calls,
        &[
            "telling Clicked",
            "begin",
            "apply SetProp",
            "end batch",
            "before focus",
            "batch told",
        ],
    );
}

#[test]
fn the_content_has_its_place_before_the_core_hears_of_it() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let root = run.root();
    let mut rect = RECT::default();
    // SAFETY: plain calls on a live window of this thread.
    unsafe {
        GetWindowRect(root, &mut rect).expect("GetWindowRect");
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let keep = SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(root, None, 0, 0, width + 40, height, SWP_NOMOVE | keep).expect("wider");
    }
    in_order(&CALLS.take(), &["place 1", "telling WindowResized"]);
    // SAFETY: as above.
    unsafe {
        let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE;
        SetWindowPos(root, None, rect.left + 10, rect.top, 0, 0, keep).expect("moved");
    }
    assert!(CALLS.take().contains(&"moved 1".to_string()));

    // Another scale: the place with it, the core, then the fonts once more.
    let dpi = run.content.shell.view(W).expect("the window").dpi * 3 / 2;
    // SAFETY: WM_DPICHANGED's lParam points at the suggested rectangle, which
    // outlives the synchronous send.
    unsafe {
        SendMessageW(
            root,
            WM_DPICHANGED,
            Some(WPARAM((dpi as usize) << 16 | dpi as usize)),
            Some(LPARAM(&rect as *const RECT as isize)),
        );
    }
    let calls = CALLS.take();
    in_order(
        &calls,
        &["place 1", "telling WindowScaleChanged", "refit 1"],
    );
    let first = &calls[at(&calls, "place 1")];
    assert!(first.ends_with(&format!(" {dpi}")), "{first} is not {dpi}");
}

#[test]
fn the_content_hears_of_the_window() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let root = run.root();
    for (how, call) in [
        (WA_INACTIVE, "active 1 false"),
        (WA_ACTIVE, "active 1 true"),
    ] {
        CALLS.take();
        // SAFETY: a plain message to a live window of this thread.
        unsafe { SendMessageW(root, WM_ACTIVATE, Some(WPARAM(how as usize)), None) };
        assert_eq!(only(&["active"]), [call]);
    }
    // What the shell has no use for: the content's answer is the answer.
    let child = run.content.window(W);
    let from = Some(LPARAM(child.0 as isize));
    // SAFETY: as above.
    let answer = unsafe { SendMessageW(root, WM_COMMAND, None, from) };
    assert_eq!(answer.0, 42);
    // Other colours, and only where they change.
    let set = |appearance| {
        CALLS.take();
        let batch = vec![Mutation::SetWindowAppearance {
            window: W,
            appearance,
        }];
        super::batch::apply_batch(&run.session.shared, batch).expect("apply");
        only(&["appearance"])
    };
    set(WindowAppearance::Light);
    assert_eq!(set(WindowAppearance::Dark), ["appearance 1 dark: true"]);
    assert_eq!(set(WindowAppearance::Dark), [""; 0]);
    assert_eq!(set(WindowAppearance::Light), ["appearance 1 dark: false"]);
}

#[test]
fn a_window_that_is_active_again_has_its_focus_back() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let root = run.root();
    let child = run.content.window(W);
    // A content with a window that never "shows" gives it back itself; what
    // the shell remembers has to show.
    for (shows, gives_back, has_it) in [
        (true, false, child),
        (false, false, root),
        (false, true, child),
    ] {
        run.content.answers.borrow_mut().gives_back = gives_back;
        // SAFETY: plain messages to, and changes of, live windows of this
        // thread.
        let after = unsafe {
            let _ = ShowWindow(child, SW_SHOWNA);
            let _ = SetFocus(Some(child));
            if !shows {
                let style = GetWindowLongPtrW(child, GWL_STYLE) & !(WS_VISIBLE.0 as isize);
                SetWindowLongPtrW(child, GWL_STYLE, style);
            }
            SendMessageW(root, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), None);
            let _ = SetFocus(Some(root));
            SendMessageW(root, WM_ACTIVATE, Some(WPARAM(WA_ACTIVE as usize)), None);
            GetFocus()
        };
        assert_eq!(after, has_it, "shows: {shows}, gives back: {gives_back}");
    }
}

#[test]
fn every_answer_to_a_key_is_followed() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let go = Some(run.widget(GO));
    let press = |offer, equivalent, role| {
        run.answer(|a| (a.offer, a.equivalent, a.role) = (offer, equivalent, role));
        let calls = run.press(KEY_A);
        assert_eq!(calls[..2], ["composing", "offer Some(1)"], "{offer:?}");
        (calls[2..].join(", "), run.clicks())
    };
    let no = Ok(None);
    let is = |calls: &str, clicks| (calls.to_string(), clicks);
    use Deliver::{After, Before, Never};
    use Offered::{NotTaken, Pass, Used};
    assert_eq!(press(Used, no, no), is("", 0));
    assert_eq!(press(Pass { walk: false }, no, no), is("got it", 0));
    assert_eq!(press(Pass { walk: true }, no, no), is("walk, got it", 0));
    run.answer(|a| a.walk = true);
    assert_eq!(press(Pass { walk: true }, no, no), is("walk", 0));
    run.answer(|a| a.walk = false);

    let nobody = "Equivalent, Role, walk, got it";
    assert_eq!(press(NotTaken(After), no, no), is(nobody, 0));
    assert_eq!(press(NotTaken(After), Ok(go), no), is("Equivalent", 1));
    assert_eq!(
        press(NotTaken(After), no, Ok(go)),
        is("Equivalent, Role", 1)
    );
    // It cannot tell: no step, and the key is delivered.
    let unknown = "Equivalent, walk, got it";
    assert_eq!(press(NotTaken(After), Err(InUse), Ok(go)), is(unknown, 0));

    assert_eq!(press(NotTaken(Never), no, no), is("Equivalent, Role", 0));
    assert_eq!(press(NotTaken(Never), Ok(go), no), is("Equivalent", 1));

    let first = "walk, got it, Equivalent, Role";
    assert_eq!(press(NotTaken(Before), no, Ok(go)), is(first, 1));
    // The key opened a dialog in the content: it has done its work.
    let topmost = Some(run.widget(OTHER));
    for modal in [
        Err(InUse),
        Ok(Modal {
            topmost,
            toolbar: Some(ModalToolbar::default()),
        }),
    ] {
        let content = run.content.clone();
        let comes = move || content.answers.borrow_mut().modal = modal;
        ON_KEY.set(Some(Box::new(comes)));
        assert_eq!(press(NotTaken(Before), no, Ok(go)), is("walk, got it", 0));
        run.answer(|a| a.modal = Ok(Modal::default()));
    }
    // One that came and is gone again.
    let shell = run.content.shell.clone();
    let comes = move || shell.modal_came(W, ModalToolbar::default());
    ON_KEY.set(Some(Box::new(comes)));
    assert_eq!(press(NotTaken(Before), no, Ok(go)), is("walk, got it", 0));

    // The input method's: past everything.
    run.answer(|a| a.composing = true);
    assert_eq!(run.press(KEY_A), ["composing", "got it"]);
}

/// A menu's shortcut is between the two steps of the content.
#[test]
fn a_menus_shortcut_comes_after_an_equivalent_and_before_a_role() {
    let _serial = serial();
    let chosen = Rc::new(Cell::new(0));
    let count = chosen.clone();
    let run = Run::quiet(counter().menu_bar(move || {
        let count = count.clone();
        let item = MenuItem::new("Again", move || count.set(count.get() + 1));
        let item = item.shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
        MenuBar::new().menu(Menu::new("Run").item(item))
    }));
    let go = Some(run.widget(GO));
    let left = Offered::NotTaken(Deliver::After);
    run.answer(|a| (a.offer, a.role) = (left, Ok(go)));
    let calls = run.press(VK_F5.0);
    assert_eq!(calls, ["composing", "offer Some(1)", "Equivalent"]);
    assert_eq!((chosen.get(), run.clicks()), (1, 0));
    run.answer(|a| a.equivalent = Ok(go));
    let calls = run.press(VK_F5.0);
    assert_eq!(calls, ["composing", "offer Some(1)", "Equivalent"]);
    assert_eq!((chosen.get(), run.clicks()), (1, 1));
}

/// A window that is no child of the window it belongs to: only the content
/// knows.
#[test]
fn a_popup_of_the_contents_has_the_keys_of_its_window() {
    let _serial = serial();
    let run = Run::quiet(counter());
    // SAFETY: a plain window of a registered class, never shown.
    let popup = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            RECORDED,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None::<HMENU>,
            Some(run.session.shared.kit.hinstance),
            None,
        )
    }
    .expect("a popup");
    let go = Some(run.widget(GO));
    let left = Offered::NotTaken(Deliver::After);
    run.answer(|a| (a.offer, a.equivalent) = (left, Ok(go)));
    // Nobody's: there are no steps for it.
    assert_eq!(run.press_in(popup, KEY_A), ["offer None", "got it"]);
    run.answer(|a| a.popup = Some((popup, W)));
    let calls = run.press_in(popup, KEY_A);
    assert_eq!(calls, ["composing", "offer Some(1)", "Equivalent"]);
    assert_eq!(run.clicks(), 1);
    run.answer(|a| (a.popup, a.offer) = (None, Offered::Used));
    assert_eq!(run.press_in(popup, KEY_A), ["offer None"]);
    // SAFETY: the window made above.
    unsafe { DestroyWindow(popup) }.expect("DestroyWindow");
}

#[test]
fn the_focus_is_reported_as_the_content_tells_it() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let (go, other) = (run.widget(GO), run.widget(OTHER));
    let changed = |id, focused| Event::FocusChanged { id, focused };
    let told = || only(&["focus told"]);

    run.content.take_focus(W, go);
    wake(&run);
    assert_eq!(run.events(), [changed(go, true)]);
    // The content is told first.
    let call = format!("focus told {} true known: false", go.0);
    assert_eq!(told(), [call]);

    // One at a time, the loss first.
    run.content.take_focus(W, other);
    wake(&run);
    assert_eq!(run.events(), [changed(go, false), changed(other, true)]);
    let calls = [(go, false), (other, true)]
        .map(|(id, gained)| format!("focus told {} {gained} known: false", id.0));
    assert_eq!(told(), calls);

    // It cannot tell: nothing now, and the change in a later turn.
    run.answer(|a| a.focus_in_use = true);
    run.content.take_focus(W, go);
    wake(&run);
    assert_eq!((run.events(), told()), (vec![], vec![]));
    run.answer(|a| a.focus_in_use = false);
    wake(&run);
    assert_eq!(run.events(), [changed(other, false), changed(go, true)]);
}

/// A message that says nothing, for a turn of the loop.
fn wake(run: &Run) {
    // SAFETY: a live window of this thread.
    unsafe { PostMessageW(Some(run.content.window(W)), WM_NULL, WPARAM(0), LPARAM(0)) }
        .expect("PostMessageW");
    run.pump();
}

#[test]
fn the_app_moves_the_focus_after_its_batch() {
    let _serial = serial();
    let handle = FocusHandle::new();
    let run = Run::quiet(native(App::new().window(Window::new("Focus", move || {
        let to = handle.clone();
        Column::new()
            .child(Button::new("Go").on_click(move || to.focus()))
            .child(TextInput::new().a11y_label("Name").focus_handle(&handle))
            .into()
    }))));
    let (go, field) = (run.widget(0), run.widget(1));
    run.answer(|a| a.can_focus = false);
    run.content.shell.deliver_now(Event::Clicked { id: go });
    assert_eq!(only(&["focus "]), [""; 0]);
    run.answer(|a| a.can_focus = true);
    run.events();
    run.content.shell.deliver_now(Event::Clicked { id: go });
    let focus = format!("focus {}", field.0);
    in_order(&CALLS.take(), &["before focus", &focus, "focus told"]);
    let gained = Event::FocusChanged {
        id: field,
        focused: true,
    };
    assert_eq!(run.events(), [Event::Clicked { id: go }, gained]);
}

/// The toolbar and the content, there and back.
#[test]
fn the_focus_goes_to_the_toolbar_and_comes_back() {
    let _serial = serial();
    let run = Run::quiet(native(
        App::new().window(
            Window::new("Bar", || Button::new("Go").into())
                .toolbar(|| Toolbar::new().item(ToolbarItem::button("Add").on_action(|| {}))),
        ),
    ));
    let shell = run.content.shell.clone();
    // SAFETY: a plain query.
    let focus = || unsafe { GetFocus() };
    let in_bar = || shell.strip_window(focus()) == Some(W);
    run.content.take_focus(W, run.widget(0));

    // To the bar: the content is not asked.
    assert_eq!(run.press(VK_F6.0), ["composing"]);
    assert!(in_bar());
    // And back to where it was, by its handle.
    assert_eq!(run.press_in(focus(), VK_F6.0), ["composing"]);
    assert_eq!(focus(), run.content.window(W));

    // Out of the bar with Tab.
    run.press(VK_F6.0);
    assert!(in_bar());
    let calls = run.press_in(focus(), VK_TAB.0);
    assert_eq!(calls, ["composing", "enter 1 First from Some(1)"]);
    assert_eq!(focus(), run.content.window(W));
    run.press(VK_F6.0);
    let calls = with_shift(|| run.press_in(focus(), VK_TAB.0));
    assert_eq!(calls, ["composing", "enter 1 Last from Some(1)"]);
    assert_eq!(focus(), run.content.window(W));
}

/// The title bar, the toolbar and the repaint of a window whose appearance
/// changes are the shell's: this content does nothing about them.
#[test]
fn a_dark_window_has_a_dark_title_bar_and_toolbar_whatever_its_content() {
    let _serial = serial();
    let run = Run::quiet(native(
        App::new().window(
            Window::new("Bar", || Text::new("Body").into())
                .toolbar(|| Toolbar::new().item(ToolbarItem::search("Find"))),
        ),
    ));
    let shared = &run.session.shared;
    let root = run.root();
    let field = {
        let st = shared.state.borrow();
        let bar = st.windows[&W.0].bar.as_ref().expect("a toolbar");
        bar.searches[0].edit
    };
    let mut themes = Vec::new();
    for (appearance, dark) in [
        (WindowAppearance::Light, false),
        (WindowAppearance::Dark, true),
        (WindowAppearance::Light, false),
    ] {
        // SAFETY: a live window of this thread.
        unsafe {
            let _ = ValidateRect(Some(root), None);
        }
        let batch = vec![Mutation::SetWindowAppearance {
            window: W,
            appearance,
        }];
        super::batch::apply_batch(shared, batch).expect("apply");
        let mut title = BOOL::default();
        // SAFETY: plain queries of live windows; `title` has the size given.
        let (theme, repaints) = unsafe {
            let size = std::mem::size_of::<BOOL>() as u32;
            let out = &mut title as *mut BOOL as *mut _;
            DwmGetWindowAttribute(root, DWMWA_USE_IMMERSIVE_DARK_MODE, out, size)
                .expect("the title bar's look");
            let repaints = GetUpdateRect(root, None, false).as_bool();
            (GetWindowTheme(field), repaints)
        };
        assert_eq!(title.as_bool(), dark, "the title bar, {appearance:?}");
        themes.push(theme);
        // The window was light at the start.
        let changes = themes.len() > 1;
        assert_eq!(repaints, changes, "the repaint, {appearance:?}");
    }
    assert_ne!(themes[0], themes[1], "the field's theme: {themes:?}");
}

/// The shell measures the size of its own text. The driver's tests have the
/// core's defaults, where the two agree.
#[test]
fn the_text_of_the_strips_has_the_systems_size_whatever_the_content() {
    let _serial = serial();
    let body = |measuring| {
        let make = |shell, _| -> Result<Rc<dyn Content>, AluError> { Ok(Recorder::make(shell)?) };
        let core = UiCore::new(counter());
        let session = Session::start(core, make, measuring, true, true).expect("a session");
        let kit = session.shared.kit.clone();
        (
            kit.body_size.get(),
            super::metrics::body_font_size(kit.measure_dpi.get()),
        )
    };
    let default = aluminium_core::DefaultMetrics.body_font().size;
    let (size, system) = body(Measuring::Given);
    assert_eq!(size, default);
    assert_ne!(system, default, "this test sees nothing here");
    let (size, system) = body(Measuring::Platform);
    assert_eq!(size, system);
}

/// `press`, with Shift held as this thread sees it.
fn with_shift<R>(press: impl FnOnce() -> R) -> R {
    let mut keys = [0u8; 256];
    // SAFETY: the buffer is the documented 256 bytes.
    unsafe { GetKeyboardState(&mut keys) }.expect("GetKeyboardState");
    let saved = keys;
    keys[VK_SHIFT.0 as usize] = 0x80;
    // SAFETY: as above.
    unsafe { SetKeyboardState(&keys) }.expect("SetKeyboardState");
    let pressed = press();
    // SAFETY: as above.
    unsafe { SetKeyboardState(&saved) }.expect("SetKeyboardState");
    pressed
}

#[test]
fn what_the_content_emits_is_told_in_its_turn() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let shell = run.content.shell.clone();
    let clicked = Event::Clicked {
        id: run.widget(OTHER),
    };
    let go = Event::Clicked { id: run.widget(GO) };
    let told = || only(&["telling Clicked"]).len();

    // From the middle of a batch: after it.
    run.answer(|a| a.in_apply = Some(clicked.clone()));
    shell.deliver_now(go.clone());
    let calls = CALLS.take();
    let second = calls.iter().rposition(|call| call == "telling Clicked");
    assert!(at(&calls, "batch told") < second.unwrap(), "{calls:#?}");
    assert_eq!(run.events(), [go.clone(), clicked.clone()]);

    // Queued: in the next turn, for which the loop is woken.
    shell.emit(clicked.clone());
    assert_eq!(told(), 0);
    run.pump();
    assert_eq!(told(), 1);

    // Held back, however it is told.
    let (hold, more) = (shell.hold(), shell.hold());
    shell.deliver_now(clicked.clone());
    shell.emit(clicked.clone());
    drop(more);
    run.pump();
    assert_eq!(told(), 0);
    drop(hold);
    assert_eq!(told(), 0);
    run.pump();
    assert_eq!(told(), 2);

    // Nothing to tell any more.
    run.events();
    run.answer(|a| a.drops = "Clicked");
    shell.deliver_now(clicked.clone());
    assert_eq!((told(), run.events()), (1, vec![]));
    run.answer(|a| a.drops = "none");

    // With the queue empty: at once, and in a turn of its own.
    run.answer(|a| a.in_idle = Some((go.clone(), clicked.clone())));
    wake(&run);
    assert_eq!(told(), 1);
    assert_eq!(run.events(), [go, clicked]);
}

/// An alert is on the screen only when the queue is empty, and what is in the
/// queue as the app asks for it is from before it.
#[test]
fn a_dialog_counts_from_when_the_app_asks_for_it() {
    use super::alerts::{self, PendingAlert};
    use aluminium_core::protocol::{
        AlertBehavior, AlertStyle, DialogPresentation, FileDialogKind, FileDialogOptions,
    };
    let _serial = serial();
    let window = |name: &str| Window::new(name, || Text::new("a").into());
    let run = Run::quiet(native(App::new().window(window("A")).window(window("B"))));
    let (shell, shared) = (&run.content.shell, &run.session.shared);
    let windows = [W, WindowId(W.0 + 1)];
    assert!(windows.iter().all(|w| shell.view(*w).is_some()));
    let alert = |window, behavior| {
        let alert = PendingAlert {
            id: 1,
            window,
            style: AlertStyle::default(),
            title: String::new(),
            message: String::new(),
            buttons: Vec::new(),
            behavior,
            suppression: None,
            in_window: false,
        };
        alerts::request(shared, alert);
    };
    let file = |presentation| {
        let mut options = FileDialogOptions::default();
        options.presentation = presentation;
        super::dialogs::request(shared, 1, W, FileDialogKind::Open, options);
    };
    // Which of the windows it is over, for an input from before it.
    let over = |ask: &dyn Fn()| {
        let began = Began::now(shared);
        ask();
        let after = Began::now(shared);
        assert!(!windows.iter().any(|w| shell.came_since(after, *w)));
        windows.map(|w| shell.came_since(began, w))
    };
    let every: [(&dyn Fn(), [bool; 2]); 6] = [
        (&|| alert(Some(W), AlertBehavior::Block), [true, false]),
        (&|| alert(Some(W), AlertBehavior::BlockApp), [true, true]),
        (&|| alert(None, AlertBehavior::Block), [true, true]),
        (&|| alert(Some(W), AlertBehavior::NonBlocking), [false; 2]),
        (&|| file(DialogPresentation::Sheet), [true, false]),
        (&|| file(DialogPresentation::Modal), [true, true]),
    ];
    for (n, (ask, want)) in every.iter().enumerate() {
        assert_eq!(over(*ask), *want, "{n}");
    }
}

#[test]
fn the_toolbar_takes_nothing_while_the_content_cannot_tell() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let shell = &run.content.shell;
    assert!(!shell.blocked(W));
    run.answer(|a| a.modal = Err(InUse));
    assert!(shell.blocked(W));
    let topmost = Some(run.widget(OTHER));
    run.answer(|a| {
        a.modal = Ok(Modal {
            topmost,
            ..Modal::default()
        })
    });
    assert!(shell.blocked(W));
    run.answer(|a| a.modal = Ok(Modal::default()));
    assert!(!shell.blocked(W));
}

/// The first annotation comes before a web view of any content's.
#[test]
fn a_content_with_a_web_view_has_the_annotations_first() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let there = || run.session.shared.kit.acc_props.borrow().is_some();
    assert!(!there(), "nothing here is annotated yet");
    run.content.shell.before_a_web_view();
    assert!(there());
}

#[test]
fn the_clock_runs_while_the_content_wants_it() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let ticks = || only(&["tick"]).len();
    run.pump();
    assert_eq!(ticks(), 0);
    run.content.shell.clock(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = 0;
    while seen < 2 {
        assert!(Instant::now() < deadline, "no tick");
        run.pump();
        seen += ticks();
    }
    run.content.shell.clock(false);
    run.pump();
    ticks();
    run.pump();
    assert_eq!(ticks(), 0);
}

#[test]
fn the_content_ends_after_its_windows() {
    let _serial = serial();
    // The user closes the window.
    let run = Run::quiet(counter());
    // SAFETY: a plain message to a live window of this thread.
    unsafe { SendMessageW(run.root(), WM_CLOSE, None, None) };
    let gone = "close 1 window: true widgets: 0";
    in_order(&CALLS.take(), &["apply Destroy", gone]);
    drop(run);
    assert_eq!(
        only(&["close", "stop", "end"]),
        ["stop", "end windows: false"]
    );
    // The session ends with the window open.
    drop(Run::quiet(counter()));
    let calls = only(&["close", "stop", "end windows"]);
    assert_eq!(calls, [gone, "stop", "end windows: false"]);
    // The app quits, and nobody closes the window but the end of the session.
    let run = Run::quiet(counter());
    let handle = run.content.shell.core().handle();
    let quits = handle.run_on_ui(aluminium_core::runtime::quit);
    quits.expect("the core is open");
    run.pump();
    assert!(run.content.shell.is_ending());
    drop(run);
    let calls = only(&["stop", "end windows"]);
    assert_eq!(calls, ["stop", "end windows: false"]);
}

/// The shell and the content hold each other: the end lets go.
#[test]
fn nothing_of_a_session_is_left_after_it() {
    let _serial = serial();
    type Left = (Weak<Shared>, Weak<Kit>, Weak<dyn Content>);
    type Make = fn(Shell, Measuring) -> Result<Rc<dyn Content>, AluError>;
    let recording: Make = |shell, _| Ok(Recorder::make(shell)?);
    for (which, make) in [("recording", recording), ("Win32", Win32Content::start)] {
        let mut left: Option<Left> = None;
        let core = UiCore::new(counter());
        let handle = core.handle();
        let ran = run_with(core, |shell, measuring| {
            let (shared, kit) = (
                Rc::downgrade(&shell.shared),
                Rc::downgrade(&shell.shared.kit),
            );
            let content = make(shell, measuring)?;
            left = Some((shared, kit, Rc::downgrade(&content)));
            handle
                .run_on_ui(aluminium_core::runtime::quit)
                .expect("open");
            Ok(content)
        });
        ran.expect("the app ran");
        let (shared, kit, content) = left.expect("it was started");
        assert!(content.upgrade().is_none(), "{which}: the content");
        assert!(shared.upgrade().is_none(), "{which}: the shell");
        assert!(kit.upgrade().is_none(), "{which}: the kit");
    }
}

/// A content that cannot start leaves the app to another.
#[test]
fn another_content_runs_the_app_when_one_cannot_start() {
    let _serial = serial();
    let core = UiCore::new(counter());
    let refused = run_with(core.clone(), |_, _| {
        Err(AluError::Backend("not on this system".into()))
    });
    let error = refused.expect_err("it cannot start").to_string();
    assert!(error.contains("not on this system"), "{error}");
    let driver = Win32TestDriver::from_core(core).expect("the app runs");
    assert_eq!(driver.windows(), [W]);
    let label = nth(&driver, WidgetKind::Label, 0);
    let text = driver.snapshot(label).and_then(|s| s.text);
    assert_eq!(text.as_deref(), Some("0 clicks"));
}

/// Text is measured at the scale of the window whose scale changed last. One
/// that is only resized does not take the measuring back.
#[test]
fn a_resize_leaves_the_measuring_to_the_window_that_changed_scale() {
    let _serial = serial();
    let window = |title: &'static str| Window::new(title, || Text::new("text").into());
    let app = App::new().window(window("One")).window(window("Two"));
    let mut driver = start(app);
    let (one, two) = (WindowId(1), WindowId(2));
    driver.simulate_scale(one, 1.25).expect("one");
    driver.simulate_scale(two, 1.5).expect("two");
    let measured_at = |driver: &Win32TestDriver| driver.session().shared.kit.measure_dpi.get();
    assert_eq!(measured_at(&driver), 144);
    let hwnd = driver.window_hwnd(one).expect("the first window");
    let mut rect = RECT::default();
    driver.take_events();
    // SAFETY: plain calls on a live window of this thread.
    unsafe {
        GetWindowRect(hwnd, &mut rect).expect("GetWindowRect");
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE;
        SetWindowPos(hwnd, None, 0, 0, width + 50, height, keep).expect("wider");
    }
    let events = driver.take_events();
    let resized = |e: &Event| matches!(e, Event::WindowResized { window, .. } if *window == one);
    assert!(events.iter().any(resized), "{events:?}");
    assert_eq!(measured_at(&driver), 144);
}

/// A handler of the content's is on the stack, and Windows sends messages into
/// it: a size, a wake.
#[test]
fn nothing_is_told_inside_a_handler_and_everything_after_it() {
    let _serial = serial();
    let run = Run::quiet(counter());
    let shell = run.content.shell.clone();
    let hold = shell.hold();
    shell.emit(Event::Clicked { id: run.widget(GO) });
    let mut rect = RECT::default();
    // SAFETY: plain calls on a live window of this thread.
    unsafe {
        GetWindowRect(run.root(), &mut rect).expect("GetWindowRect");
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let keep = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE;
        SetWindowPos(run.root(), None, 0, 0, width + 30, height, keep).expect("wider");
    }
    shell.later();
    run.pump();
    assert_eq!(run.events(), []);
    assert_eq!(only(&["telling", "begin"]), [""; 0]);
    drop(hold);
    assert_eq!(run.events(), [], "told by the drop itself");
    run.pump();
    let told = only(&["telling"]);
    assert_eq!(told, ["telling Clicked", "telling WindowResized"]);

    // A turn with nothing in the queue: the focus moved.
    let hold = shell.hold();
    run.content.take_focus(W, run.widget(GO));
    shell.later();
    run.pump();
    run.events();
    drop(hold);
    run.pump();
    let gained = Event::FocusChanged {
        id: run.widget(GO),
        focused: true,
    };
    assert_eq!(run.events(), [gained]);
}

/// An app whose window has a clickable surface that uses `a`, a button, and
/// a menu with F5.
fn keys(chosen: Rc<Cell<u32>>) -> App {
    let view = || {
        Column::new()
            .child(
                Surface::new()
                    .width(200.0)
                    .height(40.0)
                    .focusable(true)
                    .on_click(|| {})
                    .on_key_press(|key, _| key == Key::Character('a')),
            )
            .child(Button::new("Go").on_click(|| {}))
            .into()
    };
    let bar = move || {
        let chosen = chosen.clone();
        let item = MenuItem::new("Again", move || chosen.set(chosen.get() + 1));
        let item = item.shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
        MenuBar::new().menu(Menu::new("Run").item(item))
    };
    native(App::new().window(Window::new("Keys", view)).menu_bar(bar))
}

/// Keys that a handler of the content's marks as used wait for the core.
#[test]
fn a_key_that_waits_has_its_steps_in_its_turn() {
    let _serial = serial();
    let chosen = Rc::new(Cell::new(0));
    let run = Run::quiet(keys(chosen.clone()));
    let shell = run.content.shell.clone();
    let none = Modifiers::NONE;
    let kinds = run.content.kinds.borrow().clone();
    let of = |kind| WidgetId(*kinds.iter().find(|(_, k)| **k == kind).expect("one").0);
    let (surface, go) = (of(WidgetKind::Surface), of(WidgetKind::Button));
    let down = |key| Event::KeyDown {
        id: surface,
        key,
        modifiers: none,
    };
    let steps = || {
        run.pump();
        only(&["telling", "declined", "Equivalent", "Role", "untaken"]).join(", ")
    };
    let all = Rest::StepsThenUntaken;

    // Nobody uses it: everybody is asked, in this order.
    shell.emit_key(W, surface, Some(down(Key::Tab)), Key::Tab, none, all);
    let nobody = "telling KeyDown, declined, Equivalent, Role, untaken";
    assert_eq!(steps(), nobody);
    assert_eq!(run.events(), [down(Key::Tab)]);
    // The control had it: only the steps are left.
    shell.emit_key(W, surface, None, Key::Tab, none, Rest::Steps);
    assert_eq!(steps(), "Equivalent, Role");
    // The control takes it now.
    run.answer(|a| a.declined = true);
    shell.emit_key(W, surface, None, Key::Space, none, all);
    assert_eq!(steps(), "declined");
    run.answer(|a| a.declined = false);
    // The menu has it, between the two steps.
    shell.emit_key(W, surface, None, Key::F(5), none, all);
    assert_eq!(steps(), "declined, Equivalent, telling MenuAction");
    assert_eq!(chosen.get(), 1);

    // The surface uses it: no step. Another key after it with no event of its
    // own is not taken for used.
    run.answer(|a| a.role = Ok(Some(go)));
    run.events();
    let a = Key::Character('a');
    shell.emit_key(W, surface, Some(down(a)), a, none, all);
    shell.emit_key(W, surface, None, Key::Enter, none, all);
    let second = "declined, Equivalent, Role, telling Clicked";
    assert_eq!(steps(), format!("telling KeyDown, {second}"));
    assert_eq!(run.events(), [down(a), Event::Clicked { id: go }]);

    // What it does keeps its place among the events around it.
    let first = Event::Clicked { id: surface };
    let last = Event::HoverChanged {
        id: surface,
        hovered: true,
    };
    shell.emit(first.clone());
    shell.emit_key(W, surface, None, Key::Enter, none, all);
    shell.emit(last.clone());
    steps();
    assert_eq!(run.events(), [first, Event::Clicked { id: go }, last]);
}

/// The app's handler moves the focus and leaves the key: it is still the one's
/// that it was pressed for, not of what has the focus in its turn.
#[test]
fn a_key_that_waits_stays_its_widgets() {
    let _serial = serial();
    let to = FocusHandle::new();
    let view = move || {
        let (there, on_key) = (to.clone(), to.clone());
        let surface = || Surface::new().width(200.0).height(40.0).focusable(true);
        let first = surface().on_key_press(move |_, _| {
            on_key.focus();
            false
        });
        let second = surface().focus_handle(&there).on_click(|| {});
        Column::new().child(first).child(second).into()
    };
    let run = Run::quiet(native(App::new().window(Window::new("Keys", view))));
    let (first, second) = (run.widget(0), run.widget(1));
    let (key, modifiers) = (Key::Space, Modifiers::NONE);
    run.content.take_focus(W, first);
    run.pump();
    let shell = &run.content.shell;
    let down = Event::KeyDown {
        id: first,
        key,
        modifiers,
    };
    shell.emit_key(W, first, Some(down), key, modifiers, Rest::StepsThenUntaken);
    run.pump();
    assert_eq!(run.content.focused.get(), Some(second));
    assert_eq!(run.content.asked.take(), [first, first]);
}

/// A menu that is asked for from inside a handler of the content's: the app
/// hears of it in the next turn, and still how it was asked for.
#[test]
fn a_menu_asked_for_from_a_handler_waits_and_knows_the_keyboard() {
    let _serial = serial();
    let view = || {
        let menu = || Menu::new("").item(MenuItem::new("Copy", || {}));
        Button::new("Go").context_menu(menu).into()
    };
    let run = Run::quiet(native(App::new().window(Window::new("Menu", view))));
    let shared = &run.session.shared;
    let id = run.widget(0);
    for by_keyboard in [true, false] {
        let handler = run.content.shell.hold();
        let event = Event::ContextMenuRequested { id, x: 1.0, y: 1.0 };
        run.content.shell.menu_asked(event.clone(), by_keyboard);
        run.content.shell.deliver_queued();
        assert_eq!(run.events(), [], "told inside the handler");
        drop(handler);
        // Told by itself, not with the loop, which would open the menu.
        run.content.shell.deliver_queued();
        assert_eq!(run.events(), [event]);
        let opens = super::menus::opens_by_keyboard(shared);
        assert_eq!(opens, Some(by_keyboard));
    }
}

/// Without a handler around it nothing is told either, until the loop's turn.
#[test]
fn a_menu_asked_for_is_not_told_at_once() {
    let _serial = serial();
    let run = Run::quiet(keys(Default::default()));
    let id = run.widget(0);
    let event = Event::ContextMenuRequested { id, x: 1.0, y: 1.0 };
    run.content.shell.menu_asked(event.clone(), true);
    assert_eq!(run.events(), []);
    run.pump();
    assert_eq!(run.events(), [event]);
}

#[test]
fn a_key_that_waits_ends_with_the_dialog_or_the_window() {
    let _serial = serial();
    let run = Run::quiet(keys(Default::default()));
    let shell = run.content.shell.clone();
    let none = Modifiers::NONE;
    let all = Rest::StepsThenUntaken;
    let id = run.widget(0);
    let clicked = Event::Clicked { id };
    let press = || shell.emit_key(W, id, Some(clicked.clone()), Key::Tab, none, all);
    let steps = || {
        run.pump();
        only(&["telling", "declined", "Equivalent", "Role", "untaken"]).join(", ")
    };
    // A dialog comes between the press and its turn, and may be gone again:
    // the event is told, and no step runs.
    press();
    shell.modal_came(W, ModalToolbar::default());
    assert_eq!(steps(), "telling Clicked");
    // One that the content shows, or cannot tell of, then or now.
    let modal = Ok(Modal {
        topmost: Some(id),
        ..Modal::default()
    });
    for (then, now) in [
        (Ok(Modal::default()), modal),
        (Ok(Modal::default()), Err(InUse)),
        (Err(InUse), Ok(Modal::default())),
        (Err(InUse), Err(InUse)),
    ] {
        run.answer(|a| a.modal = then);
        press();
        run.answer(|a| a.modal = now);
        assert_eq!(steps(), "telling Clicked", "{then:?}, {now:?}");
    }
    // The same one all the time is nothing new.
    run.answer(|a| a.modal = modal);
    press();
    let every = "telling Clicked, declined, Equivalent, Role, untaken";
    assert_eq!(steps(), every);
    // Its window is gone: nothing is told or asked.
    run.events();
    shell.emit_key(WindowId(9), id, Some(clicked.clone()), Key::Tab, none, all);
    assert_eq!((steps(), run.events()), (String::new(), vec![]));
}

/// The content is not ready to give the focus: it has it later.
#[test]
fn a_focus_that_cannot_be_given_yet_is_given_later() {
    let _serial = serial();
    let handle = FocusHandle::new();
    let view = move || {
        let to = handle.clone();
        Column::new()
            .child(Button::new("Go").on_click(move || to.focus()))
            .child(TextInput::new().a11y_label("Name").focus_handle(&handle))
            .into()
    };
    let run = Run::quiet(native(App::new().window(Window::new("Focus", view))));
    let (go, field) = (run.widget(0), run.widget(1));
    let shell = run.content.shell.clone();
    let focus = format!("focus {}", field.0);
    let asked = |run: &Run| {
        run.pump();
        let mut calls = CALLS.take();
        calls.retain(|call| *call == focus);
        calls.len()
    };
    let ask = |run: &Run| {
        run.answer(|a| a.not_now = true);
        shell.deliver_now(Event::Clicked { id: go });
        assert!(asked(run) > 0);
        run.events();
        run.answer(|a| a.not_now = false);
    };

    ask(&run);
    shell.later();
    assert_eq!(asked(&run), 1);
    let gained = Event::FocusChanged {
        id: field,
        focused: true,
    };
    assert_eq!(run.events(), [gained]);
    shell.later();
    assert_eq!(asked(&run), 0, "it has it");

    // The user moved the focus meanwhile, and keeps it.
    run.content.take_focus(W, go);
    wake(&run);
    ask(&run);
    run.content.focused.set(None);
    shell.later();
    assert_eq!(asked(&run), 0);
    // The widget cannot have it any more, and later can.
    ask(&run);
    run.answer(|a| a.can_focus = false);
    shell.later();
    assert_eq!(asked(&run), 0);
    run.answer(|a| a.can_focus = true);
    shell.later();
    assert_eq!(asked(&run), 0);
    // The app asks for another, which cannot have it.
    ask(&run);
    run.answer(|a| a.can_focus = false);
    let batch = vec![Mutation::Focus { id: go }];
    super::batch::apply_batch(&run.session.shared, batch).expect("apply");
    run.answer(|a| a.can_focus = true);
    shell.later();
    assert_eq!(asked(&run), 0);
    // What the content cannot tell now is no change.
    ask(&run);
    run.answer(|a| a.focus_in_use = true);
    shell.later();
    assert_eq!(asked(&run), 0);
    run.answer(|a| a.focus_in_use = false);
    shell.later();
    assert_eq!(asked(&run), 1);
}

/// The batch that asks for the focus activates the window too, which gives the
/// focus back to what had it there. That is no move of the user's: the wish
/// waits all the same.
#[test]
fn a_focus_that_waits_outlives_the_activation_of_its_window() {
    let _serial = serial();
    const OTHER_ONE: WindowId = WindowId(2);
    let window = |title: &str| {
        let view = || Column::new().child(Button::new("Go")).into();
        Window::new(title, view).size(240.0, 160.0)
    };
    for activates in [false, true] {
        let app = App::new().window(window("First")).window(window("Second"));
        let run = Run::quiet(native(app));
        let shell = run.content.shell.clone();
        let there = shell.view(OTHER_ONE).expect("the second window").hwnd;
        let widgets = run.content.widgets.borrow().clone();
        let button = widgets.iter().find(|(_, window)| **window == OTHER_ONE);
        let id = WidgetId(*button.expect("its button").0);
        let focus = format!("focus {}", id.0);
        let asked = || CALLS.take().iter().filter(|call| **call == focus).count();
        let mut batch = vec![Mutation::Focus { id }];
        if activates {
            batch.insert(0, Mutation::FocusWindow { window: OTHER_ONE });
        }
        let what = format!("{batch:?}");
        // Each window has had the focus in its content, and the first is active.
        for window in [OTHER_ONE, W] {
            let root = shell.view(window).expect("a window").hwnd;
            // SAFETY: live windows of this thread.
            unsafe {
                let _ = SetActiveWindow(root);
                let _ = SetFocus(Some(run.content.window(window)));
            }
        }
        run.content.focused.set(None);
        run.pump();
        // SAFETY: a plain query.
        assert_ne!(unsafe { GetActiveWindow() }, there, "{what}");
        CALLS.take();
        run.events();

        run.answer(|a| a.not_now = true);
        super::batch::apply_batch(&run.session.shared, batch).expect("apply");
        assert_eq!(asked(), 1, "{what}");
        // SAFETY: plain queries.
        let now = unsafe { (GetActiveWindow(), GetFocus()) };
        assert_eq!(now, (there, run.content.window(OTHER_ONE)), "{what}");
        run.pump();
        CALLS.take();
        run.answer(|a| a.not_now = false);
        shell.later();
        run.pump();
        assert_eq!(asked(), 1, "{what}");
        let gained = Event::FocusChanged { id, focused: true };
        assert_eq!(run.events(), [gained], "{what}");
    }
}

/// The content hides the widget of an open menu, or a page of its is pressed,
/// maybe in the middle of a handler: the menu ends, and the app hears of it in
/// a turn of its own.
#[test]
fn a_menu_that_the_content_ends_is_told_of_later() {
    let _serial = serial();
    let view = || {
        // A native one would wait for a user in a loop of its own.
        let menu = || {
            let menu = Menu::new("").item(MenuItem::new("Copy", || {}));
            menu.presentation(MenuPresentation::Drawn)
        };
        Button::new("Go").context_menu(menu).into()
    };
    let run = Run::quiet(native(App::new().window(Window::new("Menu", view))));
    let (shared, shell) = (&run.session.shared, &run.content.shell);
    let id = run.widget(0);
    let hides = || {
        run.answer(|a| a.shows = Some(false));
        shell.hidden();
    };
    let has_page_pressed = || {
        run.answer(|a| a.page = true);
        shell.page_focused();
    };
    for (what, ends) in [
        ("hidden", &hides as &dyn Fn()),
        ("a page", &has_page_pressed),
    ] {
        run.answer(|a| (a.shows, a.page) = (Some(true), false));
        shell.menu_asked(Event::ContextMenuRequested { id, x: 1.0, y: 1.0 }, false);
        run.pump();
        assert!(super::drawn_menu::is_open(shared), "{what}");
        run.events();
        ends();
        assert_eq!(run.events(), [], "{what}: told in the call");
        run.pump();
        assert!(!super::drawn_menu::is_open(shared), "{what}");
        let events = run.events();
        let closed = |e: &Event| matches!(e, Event::ContextMenuClosed { id: of, .. } if *of == id);
        assert!(
            events.len() == 1 && closed(&events[0]),
            "{what}: {events:?}"
        );
    }
}

/// A slider, a checkbox and a select, and what the app writes to them.
#[derive(Clone, Copy)]
struct Values {
    level: Signal<f64>,
    on: Signal<bool>,
    at: Signal<usize>,
    /// Whether the slider is there.
    there: Signal<bool>,
}

impl Values {
    fn has(self) -> (f64, bool, usize) {
        (self.level.get(), self.on.get(), self.at.get())
    }
}

/// An app with [`Values`] under a button that does `on_click` to them.
fn values(on_click: fn(Values)) -> (Run, Values) {
    let values = Values {
        level: signal(0.0),
        on: signal(false),
        at: signal(0),
        there: signal(true),
    };
    let view = move || {
        let items: Vec<String> = (0..9).map(|n| n.to_string()).collect();
        Column::new()
            .child(Button::new("Go").on_click(move || on_click(values)))
            .child(Checkbox::new("On").bind(values.on))
            .child(Select::new(items).bind(values.at))
            .child(Dyn::new(move || match values.there.get() {
                true => Slider::new(0.0, 100.0).bind(values.level).into(),
                false => Text::new("gone").into(),
            }))
            .into()
    };
    let run = Run::quiet(native(App::new().window(Window::new("Values", view))));
    run.content.writes.take();
    (run, values)
}

impl Run {
    fn of_kind(&self, kind: WidgetKind) -> WidgetId {
        let kinds = self.content.kinds.borrow();
        let mut of = kinds.iter().filter(|(_, k)| **k == kind);
        WidgetId(*of.next().expect("one of the kind").0)
    }

    /// Queue what the user did, all of it before the core hears any.
    fn queue(&self, events: impl IntoIterator<Item = Event>) {
        for event in events {
            self.content.shell.emit(event);
        }
    }

    /// The values the controls got since the last call, once all is told.
    fn writes(&self) -> Vec<Prop> {
        self.pump();
        let writes = self.content.writes.take();
        writes.into_iter().map(|(_, prop)| prop).collect()
    }
}

/// The app writes to a control whose value the user has changed since, more
/// than once: the control keeps the user's, which the app gets.
#[test]
fn a_queued_value_wins_over_a_write_before_it() {
    let _serial = serial();
    let (run, app) = values(|app| {
        app.level.set(50.0);
        app.on.set(true);
        app.at.set(7);
    });
    let go = run.of_kind(WidgetKind::Button);
    let slider = run.of_kind(WidgetKind::Slider);
    let (check, select) = (
        run.of_kind(WidgetKind::Checkbox),
        run.of_kind(WidgetKind::Select),
    );
    let moved = |value| Event::ValueChanged { id: slider, value };
    let toggled = |value| Event::Toggled { id: check, value };
    let chosen = |index| Event::SelectionChanged { id: select, index };
    run.queue([
        Event::Clicked { id: go },
        moved(54.0),
        toggled(true),
        chosen(1),
        moved(55.0),
        toggled(false),
        chosen(2),
        moved(56.0),
        toggled(true),
        toggled(false),
        chosen(3),
    ]);
    assert_eq!(run.writes(), []);
    assert_eq!(app.has(), (56.0, false, 3));

    // Nothing is queued: the write is one.
    run.queue([Event::Clicked { id: go }]);
    let all = [Prop::Value(50.0), Prop::Checked(true), Prop::Selected(7)];
    let writes = run.writes();
    assert_eq!(writes.len(), 3, "{writes:?}");
    assert!(all.iter().all(|prop| writes.contains(prop)), "{writes:?}");

    // A batch that answers nothing, as from a timer; and a value that comes
    // with a key.
    let shell = run.content.shell.clone();
    let (key, none) = (Key::ArrowRight, Modifiers::NONE);
    shell.emit_key(W, slider, Some(moved(57.0)), key, none, Rest::Steps);
    let write = Mutation::SetProp {
        id: slider,
        prop: Prop::Value(9.0),
    };
    super::batch::apply_batch(&run.session.shared, vec![write]).expect("apply");
    assert_eq!(run.writes(), []);
    assert_eq!(app.has().0, 57.0);
}

/// The content lets nobody hear of the user's value: the control gets what the
/// app wrote last.
#[test]
fn a_write_that_was_held_back_comes_when_the_value_is_not_told() {
    let _serial = serial();
    let (run, app) = values(|app| app.level.update(|level| *level += 10.0));
    let go = run.of_kind(WidgetKind::Button);
    let id = run.of_kind(WidgetKind::Slider);
    run.answer(|a| a.drops = "ValueChanged");
    let clicked = Event::Clicked { id: go };
    let moved = |value| Event::ValueChanged { id, value };
    run.queue([clicked.clone(), clicked.clone(), moved(54.0), moved(55.0)]);
    assert_eq!(run.writes(), [Prop::Value(20.0)]);
    assert_eq!(app.has().0, 20.0);
    // With a key whose window is gone by then.
    let shell = run.content.shell.clone();
    let (key, none) = (Key::ArrowRight, Modifiers::NONE);
    shell.emit_key(WindowId(9), id, Some(moved(56.0)), key, none, Rest::Steps);
    assert_eq!(run.writes(), []);
    run.queue([clicked]);
    assert_eq!(run.writes(), [Prop::Value(30.0)]);
}

/// A write to a field is held behind the edit that is queued, and the core hears
/// that it was discarded.
#[test]
fn a_queued_edit_wins_over_a_write_before_it() {
    let _serial = serial();
    let text = signal(String::new());
    let view = move || {
        let write = move || text.set("own".into());
        let field = TextInput::new().bind(text);
        let column = Column::new().child(Button::new("Go").on_click(write));
        column.child(field).into()
    };
    let run = Run::quiet(native(App::new().window(Window::new("Text", view))));
    let (go, id) = (
        run.of_kind(WidgetKind::Button),
        run.of_kind(WidgetKind::TextInput),
    );
    run.content.writes.take();
    let clicked = Event::Clicked { id: go };

    let edit = TextEdit::new(id, "typed");
    run.queue([clicked.clone(), Event::TextEdited(edit.clone())]);
    assert_eq!(run.writes(), []);
    assert_eq!(text.get(), "typed");
    let told = Event::TextEdited(edit.discarded_text(true));
    assert_eq!(run.events(), [clicked.clone(), told]);

    // Nothing is queued: the write is one.
    run.queue([clicked]);
    assert_eq!(run.writes(), [Prop::Text("own".into())]);
}

/// The queue is empty while a key does its work, and what was queued behind the
/// key is back in it afterwards: a value among that is queued all the while.
#[test]
fn a_value_behind_a_key_is_queued_while_the_key_does_its_work() {
    let _serial = serial();
    let (run, app) = values(|app| app.level.update(|level| *level += 10.0));
    let go = run.of_kind(WidgetKind::Button);
    let id = run.of_kind(WidgetKind::Slider);
    let shell = run.content.shell.clone();
    run.answer(|a| a.role = Ok(Some(go)));
    // The key presses the button, and the app writes.
    let press_and_move = |value| {
        let (key, none) = (Key::Enter, Modifiers::NONE);
        shell.emit_key(W, id, None, key, none, Rest::StepsThenUntaken);
        run.queue([Event::ValueChanged { id, value }]);
        run.events();
    };
    press_and_move(54.0);
    assert_eq!(run.writes(), []);
    let moved = Event::ValueChanged { id, value: 54.0 };
    assert_eq!(run.events(), [Event::Clicked { id: go }, moved]);
    assert_eq!(app.has().0, 54.0);
    // It is not told.
    run.answer(|a| a.drops = "ValueChanged");
    press_and_move(55.0);
    assert_eq!(run.writes(), [Prop::Value(64.0)]);
    assert_eq!(app.has().0, 64.0);
    // Nothing is left of either.
    run.queue([Event::Clicked { id: go }]);
    assert_eq!(run.writes(), [Prop::Value(74.0)]);

    // The button's click is queued too, so the app writes when all is back.
    // The account holds in between as well: a write while the queue is out.
    let write = |value| {
        let prop = Prop::Value(value);
        Some(Mutation::SetProp { id, prop })
    };
    run.answer(|a| (a.role, a.in_declined) = (Ok(None), write(1.0)));
    press_and_move(56.0);
    assert_eq!(
        run.writes(),
        [Prop::Value(1.0)],
        "after the value, not before"
    );
    run.answer(|a| (a.drops, a.in_declined) = ("none", write(2.0)));
    press_and_move(57.0);
    assert_eq!(run.writes(), [], "with the queue out");
    assert_eq!(app.has().0, 57.0);
}

/// The slider's limits change with its value: at once, and the user's value is
/// shown again within them. A slider that goes takes all of it along.
#[test]
fn a_queued_value_is_shown_in_the_new_limits_and_ends_with_its_widget() {
    let _serial = serial();
    let (run, app) = values(|app| app.there.set(false));
    let id = run.of_kind(WidgetKind::Slider);
    let moved = |value| Event::ValueChanged { id, value };
    let set = |prop| Mutation::SetProp { id, prop };
    let apply = |batch| {
        super::batch::apply_batch(&run.session.shared, batch).expect("apply");
    };
    run.queue([moved(54.0), moved(55.0)]);
    CALLS.take();
    let range = Prop::Range {
        min: 0.0,
        max: 60.0,
    };
    apply(vec![set(range), set(Prop::Value(5.0))]);
    assert_eq!(only(&["apply"]), ["apply SetProp"], "the limits alone");
    assert_eq!(run.writes(), [Prop::Value(55.0)]);
    assert_eq!(app.has().0, 55.0);
    let calls = CALLS.take();
    let shown = calls.iter().position(|call| call == "apply SetProp");
    let told = calls
        .iter()
        .rposition(|call| call == "telling ValueChanged");
    assert!(told < shown, "{calls:#?}");

    let go = run.of_kind(WidgetKind::Button);
    run.queue([Event::Clicked { id: go }, moved(56.0), moved(57.0)]);
    apply(vec![set(Prop::Value(6.0))]);
    assert_eq!(run.writes(), []);
}
