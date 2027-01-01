//! The backend: the session, its message loop, its windows, and the batches
//! of the core.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Once;

use aluminium_core::protocol::{
    Appearance, Capabilities, Event, Mutation, NativeMenu, Size, WidgetId, WindowAppearance,
    WindowId as CoreWindow,
};
use aluminium_core::runtime::UiCore;
use aluminium_core::AluError;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{FillRect, GetSysColorBrush, COLOR_BTNFACE, HDC};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{EventRevoker, Interface};

use super::host::{pre_translate, Island, Runtime};
use super::local::take_panic;
use super::strip::{self, Next, Strip};
use super::text::{Measurer, Metrics};
use super::widgets::Widget;
use super::{dialog, menus, table, widgets, Result};
use crate::bindings::*;
use crate::handler;

/// Work another thread asked for (the core's waker).
const WAKE: u32 = WM_APP + 1;
/// Work a handler left for the loop: the core never runs inside XAML's code.
const LATER: u32 = WM_APP + 2;

pub(crate) fn error(what: impl std::fmt::Display) -> AluError {
    AluError::Backend(format!("aluminium-winui: {what}"))
}

fn native(error_: windows_core::Error) -> AluError {
    error(error_)
}

fn win32(error_: windows::core::Error) -> AluError {
    error(error_)
}

pub(crate) struct Window {
    pub(crate) hwnd: HWND,
    pub(crate) island: Island,
    /// The menu bar's place above the content.
    pub(crate) column: StackPanel,
    pub(crate) canvas: Canvas,
    pub(crate) menu_bar: Option<menus::Bar>,
    strip: Option<Strip>,
    min: Size,
    shown: bool,
    /// The content's size as the core knows it.
    size: Size,
    pub(crate) alert: Option<dialog::Alert>,
    pub(crate) alerts: VecDeque<dialog::Request>,
    /// Which window in it had the keyboard when it was left.
    left: Cell<Option<HWND>>,
    _events: Vec<EventRevoker>,
}

pub(crate) struct Session {
    // In the order they end: elements, then their windows, then WinUI.
    pub(crate) widgets: RefCell<HashMap<u64, Widget>>,
    pub(crate) windows: RefCell<HashMap<u32, Window>>,
    pub(crate) menus: RefCell<Option<Vec<NativeMenu>>>,
    /// Closed dialogs, until the loop has left their handlers.
    retired: RefCell<Vec<dialog::Alert>>,
    timers: RefCell<HashMap<usize, u64>>,
    pending: RefCell<VecDeque<Event>>,
    /// The widget with the focus, as the core knows.
    pub(crate) reported: Cell<Option<WidgetId>>,
    /// Where the core wants the focus, once it can go there.
    wanted: Cell<Option<WidgetId>>,
    dispatching: Cell<bool>,
    /// A `LATER` is on its way.
    asked: Cell<bool>,
    /// The focus is being taken from the content, to nothing.
    clearing: Cell<bool>,
    quit: Cell<bool>,
    error: RefCell<Option<AluError>>,
    /// A window without a face, for the timers and the messages to the loop.
    messages: HWND,
    core: UiCore,
    _runtime: Rc<Runtime>,
}

thread_local! {
    static SESSION: RefCell<Weak<Session>> = const { RefCell::new(Weak::new()) };
}

fn session() -> Option<Rc<Session>> {
    SESSION.with(|s| s.borrow().upgrade())
}

fn capabilities() -> Capabilities {
    let mut c = Capabilities::default();
    c.timers = true;
    c.sibling_order = true;
    c.hidden = true;
    c.accessibility = true;
    c.focus = true;
    c.ime_composition = true;
    c.window_scale = true;
    c.window_appearance_override = true;
    c.window_appearance_reports = true;
    c.menu_bar = true;
    c.alerts = true;
    c.sheets = true;
    c.tables = true;
    c
}

/// Bring WinUI up on this thread, for this session and those after it.
///
/// What stays behind when it fails: the process's scaling, one reference to
/// the thread's apartment, and the loaded files.
///
/// `resources` is the file with XAML's styles and texts, for a program that
/// is not in the runtime's folder.
pub(crate) fn prepare(
    resources: Option<&std::path::Path>,
) -> std::result::Result<Rc<Runtime>, AluError> {
    let started = Runtime::started();
    start(started, resources).inspect_err(|_| {
        if !started {
            // A program that takes another backend now must not end with our
            // queue on its thread.
            let _ = Runtime::end();
        }
    })
}

fn start(
    started: bool,
    resources: Option<&std::path::Path>,
) -> std::result::Result<Rc<Runtime>, AluError> {
    // SAFETY: the start-up of the thread that has the windows. The apartment
    // is not given back: WinUI stays on the thread until the program ends it.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(win32)?;
    }
    let runtime = Runtime::of_thread(resources).map_err(native)?;
    if !started {
        // Much of XAML starts with its first content only.
        let parent = create_hwnd(w!("AluminiumWinUiWindow"), "", false).map_err(win32)?;
        let tried = Island::new(parent).and_then(|i| i.set_content(&Canvas::new()?.cast()?));
        // SAFETY: our window, which was never shown.
        unsafe {
            let _ = DestroyWindow(parent);
        }
        tried.map_err(native)?;
    }
    Ok(runtime)
}

pub(crate) fn run(core: UiCore) -> std::result::Result<(), AluError> {
    let runtime = prepare(None)?;
    let measurer = Measurer::new().map_err(native)?;
    let messages = create_hwnd(w!("AluminiumWinUiMessages"), "", true).map_err(win32)?;
    let session = Rc::new(Session {
        widgets: RefCell::default(),
        windows: RefCell::default(),
        menus: RefCell::default(),
        retired: RefCell::default(),
        timers: RefCell::default(),
        pending: RefCell::default(),
        reported: Cell::default(),
        wanted: Cell::default(),
        dispatching: Cell::default(),
        asked: Cell::default(),
        clearing: Cell::default(),
        quit: Cell::default(),
        error: RefCell::default(),
        messages,
        core,
        _runtime: runtime,
    });
    SESSION.with(|s| *s.borrow_mut() = Rc::downgrade(&session));
    session.core.set_measurer(measurer.clone());
    let done = session.live();
    // The core may outlive WinUI, and views keep its measurer.
    measurer.end();
    // Nothing of the core's runs any more; what XAML still says is dropped.
    session.quit.set(true);
    session.core.set_waker(|| ());
    session.widgets.borrow_mut().clear();
    let windows: Vec<Window> = session
        .windows
        .borrow_mut()
        .drain()
        .map(|(_, w)| w)
        .collect();
    for window in windows {
        close(window);
    }
    // SAFETY: our window.
    unsafe {
        let _ = DestroyWindow(messages);
    }
    SESSION.with(|s| *s.borrow_mut() = Weak::new());
    done
}

fn close(window: Window) {
    let hwnd = window.hwnd;
    // The island goes before the window it is in.
    drop(window);
    // SAFETY: our window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

impl Session {
    fn live(self: &Rc<Self>) -> std::result::Result<(), AluError> {
        let core = &self.core;
        core.set_capabilities(capabilities());
        core.set_metrics(Metrics);
        let to = self.messages.0 as isize;
        core.set_waker(move || {
            // SAFETY: a message without pointers; a window that is gone
            // refuses it.
            unsafe {
                let _ = PostMessageW(Some(HWND(to as *mut _)), WAKE, WPARAM(0), LPARAM(0));
            }
        });
        let batch = core.init();
        self.apply_and_pump(batch);
        let mut message = MSG::default();
        loop {
            if let Some(panic) = take_panic() {
                return Err(error(format_args!("a handler panicked: {panic}")));
            }
            if let Some(error) = self.error.borrow_mut().take() {
                return Err(error);
            }
            if self.quit.get() {
                return match core.take_panic() {
                    Some(panic) => Err(AluError::Backend(panic)),
                    None => Ok(()),
                };
            }
            // SAFETY: `message` is valid for writes.
            match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
                0 => {
                    // Not ours: WinUI or the program asked its thread to end.
                    return Ok(());
                }
                -1 => return Err(win32(windows::core::Error::from_thread())),
                _ => {
                    self.note_input(&message);
                    if !self.strip_tab(&message) && !pre_translate(&message) {
                        // SAFETY: a message from this thread's queue.
                        unsafe {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            }
        }
    }

    /// Which window a key or press went to, and who has the focus then.
    fn note_input(&self, message: &MSG) {
        let what = match message.message {
            WM_KEYDOWN => "WM_KEYDOWN",
            WM_CHAR => "WM_CHAR",
            WM_LBUTTONDOWN => "WM_LBUTTONDOWN",
            WM_POINTERDOWN => "WM_POINTERDOWN",
            _ => return,
        };
        note(|| {
            // SAFETY: a plain query.
            let focus = unsafe { GetFocus() };
            format!(
                "INPUT {what} {:#x} sent at {}, read at {}, to {}; focus: {} {:?}",
                message.wParam.0,
                message.time,
                tick(),
                class_of(message.hwnd),
                class_of(focus),
                self.focused(),
            )
        });
    }

    /// Report `event` to the core, from the loop. A handler of XAML's may
    /// run inside its layout, or inside a call of ours into it.
    pub(crate) fn emit(&self, event: Event) {
        self.pending.borrow_mut().push_back(event);
        self.later();
    }

    pub(crate) fn retire(&self, alert: dialog::Alert) {
        self.retired.borrow_mut().push(alert);
        self.later();
    }

    pub(crate) fn later(&self) {
        if self.asked.replace(true) {
            return;
        }
        // SAFETY: a message without pointers, to our window.
        unsafe {
            let _ = PostMessageW(Some(self.messages), LATER, WPARAM(0), LPARAM(0));
        }
    }

    fn apply_and_pump(self: &Rc<Self>, batch: Vec<Mutation>) {
        self.dispatching.set(true);
        self.apply(batch);
        self.dispatching.set(false);
        self.pump();
    }

    fn pump(self: &Rc<Self>) {
        if self.dispatching.replace(true) {
            return;
        }
        while !self.quit.get() {
            let next = self.pending.borrow_mut().pop_front();
            let event = match next {
                Some(event) => event,
                None => {
                    self.core.run_row_step();
                    self.show_new_windows();
                    if !self.pending.borrow().is_empty() {
                        continue;
                    }
                    self.move_focus();
                    match self.focus_change() {
                        Some(event) => event,
                        None => break,
                    }
                }
            };
            log(&event);
            let batch = self.core.handle_event(event);
            self.apply(batch);
        }
        self.dispatching.set(false);
        if self.quit.get() {
            self.pending.borrow_mut().clear();
            self.later(); // the loop may wait
        }
    }

    /// The next focus report: that the old widget lost it, then that the
    /// new one has it.
    fn focus_change(&self) -> Option<Event> {
        let (now, known) = (self.focused(), self.reported.get());
        if now == known {
            return None;
        }
        if let Some(id) = known {
            self.reported.set(None);
            return Some(Event::FocusChanged { id, focused: false });
        }
        self.reported.set(now);
        now.map(|id| Event::FocusChanged { id, focused: true })
    }

    /// The widget with the keyboard focus. XAML keeps a focused element for
    /// each content, also for one whose window has no focus: so Windows is
    /// asked first where the keyboard is.
    fn focused(&self) -> Option<WidgetId> {
        // SAFETY: plain queries.
        let hwnd = unsafe { GetFocus() };
        let content = {
            let windows = self.windows.borrow();
            let (_, window) = windows
                .iter()
                .find(|(_, w)| unsafe { IsChild(w.hwnd, hwnd) }.as_bool())?;
            window.column.cast::<IUIElement>().ok()?
        };
        let root = content.XamlRoot().ok()?;
        let element = FocusManager::GetFocusedElementWithRoot(&root).ok()?;
        let mut element = element.cast::<DependencyObject>().ok()?;
        let widgets = self.widgets.borrow();
        loop {
            // The control itself, or the one it is a part of.
            if let Ok(ui) = element.cast::<UIElement>() {
                if let Some((id, _)) = widgets.iter().find(|(_, w)| w.element == ui) {
                    return Some(WidgetId(*id));
                }
            }
            element = VisualTreeHelper::GetParent(&element).ok()?;
        }
    }

    fn move_focus(&self) {
        let Some(id) = self.wanted.get() else { return };
        let element = self.widgets.borrow().get(&id.0).map(|w| w.element.clone());
        let moved = match element {
            Some(e) => e
                .cast::<IUIElement>()
                .and_then(|e| e.Focus(FocusState::Programmatic))
                .unwrap_or(false),
            None => true, // gone: nothing to wait for
        };
        // Not in a window that is shown yet: its `Loaded` asks again.
        if moved {
            self.wanted.set(None);
        }
    }

    /// Take the keyboard from the content of `window`: XAML has no focus on
    /// nothing, and moves it to a neighbour when its control goes.
    fn clear_focus(&self, window: CoreWindow) {
        let hwnd = self.windows.borrow().get(&window.0).map(|w| w.hwnd);
        self.clearing.set(true);
        // SAFETY: our window, on its thread.
        unsafe {
            let _ = SetFocus(hwnd);
        }
        self.clearing.set(false);
    }

    /// Give a Tab in the strip its effect.
    fn strip_tab(&self, message: &MSG) -> bool {
        let next = {
            let windows = self.windows.borrow();
            let found = windows.values().find_map(|w| {
                // From nothing, as after a control that is gone.
                let nothing = strip::tab(message)
                    .filter(|_| message.hwnd == w.hwnd)
                    .map(|back| Next::Content { last: back });
                let next = nothing.or_else(|| w.strip.as_ref()?.tab(message))?;
                Some((next, w.island.source().clone()))
            });
            found
        };
        match next {
            Some((Next::Control(control), _)) => {
                // SAFETY: our control, on its thread.
                unsafe {
                    let _ = SetFocus(Some(control));
                }
            }
            Some((Next::Content { last }, source)) => enter(&source, last),
            None => return false,
        }
        self.later();
        true
    }

    fn apply(self: &Rc<Self>, batch: Vec<Mutation>) {
        let had = self.focused().and_then(|id| {
            let window = self.widgets.borrow().get(&id.0)?.window;
            Some((id, window))
        });
        // Everything a batch has that this proof does not, in one error.
        let mut missing: Vec<String> = Vec::new();
        for mutation in batch {
            match self.apply_one(mutation, &mut missing) {
                Ok(()) => {}
                Err(e) => {
                    self.fail(native(e));
                    return;
                }
            }
        }
        // The batch took the focused control away: the focus is on nothing,
        // unless the core has moved it.
        if let Some((id, window)) = had {
            if self.wanted.get().is_none() && !widgets::takes_focus(self, id) {
                self.clear_focus(window);
            }
        }
        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            self.fail(error(format_args!(
                "this proof does not support {}",
                missing.join("; ")
            )));
        }
    }

    pub(crate) fn fail(&self, error: AluError) {
        self.error.borrow_mut().get_or_insert(error);
        self.quit.set(true);
        self.later();
    }

    fn apply_one(self: &Rc<Self>, mutation: Mutation, missing: &mut Vec<String>) -> Result<()> {
        match mutation {
            Mutation::CreateWindow {
                window,
                title,
                width,
                height,
                min_width,
                min_height,
                appearance,
                ..
            } => self.create_window(
                window,
                &title,
                Size::new(width, height),
                Size::new(min_width, min_height),
                appearance,
            )?,
            Mutation::SetWindowTitle { window, title } => {
                if let Some(window) = self.windows.borrow().get(&window.0) {
                    // SAFETY: our window.
                    unsafe {
                        let _ = SetWindowTextW(window.hwnd, &HSTRING::from(title));
                    }
                }
            }
            Mutation::SetWindowAppearance { window, appearance } => {
                if let Some(window) = self.windows.borrow().get(&window.0) {
                    window.set_appearance(appearance)?;
                }
            }
            Mutation::CloseWindow { window } => {
                let window = self.windows.borrow_mut().remove(&window.0);
                if let Some(window) = window {
                    close(window);
                }
            }
            Mutation::Quit => self.quit.set(true),
            Mutation::StartTimer { id, ms } => {
                // SAFETY: our window; `WM_TIMER` finds the core's id.
                unsafe {
                    let ms = u32::try_from(ms).unwrap_or(u32::MAX);
                    let key = id as usize;
                    self.timers.borrow_mut().insert(key, id);
                    SetTimer(Some(self.messages), key, ms, None);
                }
            }
            Mutation::StopTimer { id } => {
                self.timers.borrow_mut().remove(&(id as usize));
                // SAFETY: our window.
                unsafe {
                    let _ = KillTimer(Some(self.messages), id as usize);
                }
            }
            Mutation::Create {
                id,
                kind,
                parent,
                props,
                before,
            } => widgets::create(self, id, kind, parent, props, before, missing)?,
            Mutation::SetProp { id, prop } => widgets::set_prop(self, id, prop, missing)?,
            Mutation::SetFrame { id, frame } => widgets::set_frame(self, id, frame)?,
            Mutation::Destroy { id } => widgets::destroy(self, id)?,
            Mutation::Reorder { id, before } => widgets::reorder(self, id, before)?,
            Mutation::Focus { id } => self.wanted.set(Some(id)),
            Mutation::SetMenuBar { menus, .. } => menus::set_bar(self, menus, missing)?,
            Mutation::SetMenuItemState {
                item,
                enabled,
                checked,
            } => menus::set_state(self, item, enabled, checked)?,
            Mutation::ShowAlert {
                id,
                window,
                title,
                message,
                buttons,
                suppression,
                ..
            } => {
                if suppression.is_some() {
                    missing.push("an alert's checkbox".into());
                }
                let request = dialog::Request {
                    id,
                    title,
                    message,
                    buttons,
                };
                dialog::ask(self, window, request, missing)?;
            }
            mutation => {
                if !table::apply(self, &mutation, missing)? {
                    let text = format!("{mutation:?}");
                    let name = text.split([' ', '{', '(']).next().unwrap_or_default();
                    missing.push(format!("Mutation::{name}"));
                }
            }
        }
        Ok(())
    }

    fn create_window(
        self: &Rc<Self>,
        id: CoreWindow,
        title: &str,
        size: Size,
        min: Size,
        appearance: WindowAppearance,
    ) -> Result<()> {
        let hwnd = match create_hwnd(w!("AluminiumWinUiWindow"), title, false) {
            Ok(hwnd) => hwnd,
            Err(e) => {
                self.fail(win32(e));
                return Ok(());
            }
        };
        let island = Island::new(hwnd)?;
        // The one place that names a theme's brush: no code can.
        let column: StackPanel = XamlReader::Load(
            r#"<StackPanel xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Background="{ThemeResource SolidBackgroundFillColorBaseBrush}"/>"#,
        )?
        .cast()?;
        let canvas = Canvas::new()?;
        column
            .cast::<IPanel>()?
            .Children()?
            .Append(&canvas.cast::<UIElement>()?)?;
        island.set_content(&column.cast()?)?;
        let me = Rc::downgrade(self);
        let element = column.cast::<IFrameworkElement>()?;
        let mut events = Vec::new();
        events.push(element.ActualThemeChanged(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.report_theme(id);
            }
        }))?);
        let me = Rc::downgrade(self);
        events.push(element.Loaded(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.later();
            }
        }))?);
        let me = Rc::downgrade(self);
        // The focus leaves the content at its start or its end.
        events.push(island.source().TakeFocusRequested(handler!(
            move |args: DesktopWindowXamlSourceTakeFocusRequestedEventArgs| {
                let reason = args.Request().and_then(|r| r.Reason());
                if let (Some(me), Ok(reason)) = (me.upgrade(), reason) {
                    me.leave(id, reason == XamlSourceFocusNavigationReason::Last);
                }
            }
        ))?);
        let strip = if Strip::wanted() {
            match Strip::new(hwnd, scale_of(hwnd)) {
                Ok(strip) => Some(strip),
                Err(e) => {
                    self.fail(win32(e));
                    return Ok(());
                }
            }
        } else {
            None
        };
        let window = Window {
            hwnd,
            island,
            column,
            canvas,
            menu_bar: None,
            strip,
            min,
            shown: false,
            size,
            alert: None,
            left: Cell::default(),
            alerts: VecDeque::new(),
            _events: events,
        };
        window.set_appearance(appearance)?;
        set_client_size(hwnd, size, 0.0);
        self.windows.borrow_mut().insert(id.0, window);
        // A later window has the bar the others have.
        let menus = self.menus.borrow().clone();
        if menus.is_some() {
            menus::set_bar(self, menus, &mut Vec::new())?;
        }
        Ok(())
    }

    /// The focus left the content of `id`, backwards or forwards: into the
    /// strip, or without one to the content's other end.
    fn leave(&self, id: CoreWindow, backwards: bool) {
        let source = {
            let windows = self.windows.borrow();
            let Some(window) = windows.get(&id.0) else {
                return;
            };
            match &window.strip {
                Some(strip) => {
                    strip.enter(backwards);
                    None
                }
                None => Some(window.island.source().clone()),
            }
        };
        if let Some(source) = source {
            enter(&source, backwards);
        }
        self.later();
    }

    fn report_theme(self: &Rc<Self>, id: CoreWindow) {
        let theme = self.windows.borrow().get(&id.0).and_then(|w| {
            w.column
                .cast::<IFrameworkElement>()
                .and_then(|e| e.ActualTheme())
                .ok()
        });
        if let Some(theme) = theme {
            let appearance = if theme == ElementTheme::Dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            self.emit(Event::WindowAppearanceChanged {
                window: id,
                appearance,
            });
        }
    }

    fn show_new_windows(self: &Rc<Self>) {
        let new: Vec<(CoreWindow, HWND)> = {
            let mut windows = self.windows.borrow_mut();
            let new = windows.iter_mut().filter(|(_, w)| !w.shown);
            new.map(|(id, w)| {
                w.shown = true;
                (CoreWindow(*id), w.hwnd)
            })
            .collect()
        };
        for (id, hwnd) in new {
            // SAFETY: our window.
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            self.pending
                .borrow_mut()
                .push_back(Event::WindowScaleChanged {
                    window: id,
                    scale: dpi as f32 / 96.0,
                });
            // The bar took its place above the content, which keeps the
            // size the app asked for.
            // (The borrow ends first: this sends WM_SIZE.)
            let wanted = {
                let windows = self.windows.borrow();
                windows
                    .get(&id.0)
                    .map(|w| (w.size, w.bar_height() + w.strip_height()))
            };
            if let Some((size, bar)) = wanted {
                set_client_size(hwnd, size, bar);
            }
            // SAFETY: our window.
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(hwnd);
            }
            self.resized(id);
            self.report_theme(id);
        }
    }

    /// Fit the island and the content to the window, and say so.
    pub(crate) fn resized(self: &Rc<Self>, id: CoreWindow) {
        let size = {
            let mut windows = self.windows.borrow_mut();
            let Some(window) = windows.get_mut(&id.0) else {
                return;
            };
            match window.fit() {
                Ok(size) if window.shown && size != window.size => {
                    window.size = size;
                    size
                }
                _ => return,
            }
        };
        self.emit(Event::WindowResized {
            window: id,
            width: size.width,
            height: size.height,
        });
    }

    fn window_of(&self, hwnd: HWND) -> Option<CoreWindow> {
        let windows = self.windows.try_borrow().ok()?;
        let (id, _) = windows.iter().find(|(_, w)| w.hwnd == hwnd)?;
        Some(CoreWindow(*id))
    }
}

/// A line on stderr with `ALUMINIUM_WINUI_LOG` set, for the probe.
pub(crate) fn note(line: impl FnOnce() -> String) {
    thread_local!(static ON: bool = std::env::var_os("ALUMINIUM_WINUI_LOG").is_some());
    if ON.with(|on| *on) {
        eprintln!("{}", line());
    }
}

/// The time of the messages, in milliseconds.
pub(crate) fn tick() -> u32 {
    // SAFETY: a plain query.
    unsafe { GetTickCount() }
}

fn log(event: &Event) {
    note(|| format!("EVENT {event:?}"));
}

fn class_of(hwnd: HWND) -> String {
    let mut name = [0; 128];
    // SAFETY: the buffer is ours.
    let length = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
    String::from_utf16_lossy(&name[..length])
}

impl Window {
    fn scale(&self) -> f32 {
        scale_of(self.hwnd)
    }

    pub(crate) fn bar_height(&self) -> f32 {
        self.menu_bar.as_ref().map_or(0.0, |bar| bar.height())
    }

    fn strip_height(&self) -> f32 {
        self.strip.as_ref().map_or(0.0, |_| strip::HEIGHT)
    }

    /// Give the island the client area and the content what the bar leaves.
    fn fit(&self) -> Result<Size> {
        let mut client = RECT::default();
        // SAFETY: our window; `client` is valid for writes.
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let scale = self.scale();
        client.top = (self.strip_height() * scale).round() as i32;
        self.island.place(client)?;
        client.bottom -= client.top;
        let size = Size::new(
            client.right as f32 / scale,
            (client.bottom as f32 / scale - self.bar_height()).max(0.0),
        );
        let canvas = self.canvas.cast::<IFrameworkElement>()?;
        canvas.SetWidth(f64::from(size.width))?;
        canvas.SetHeight(f64::from(size.height))?;
        Ok(size)
    }

    fn set_appearance(&self, appearance: WindowAppearance) -> Result<()> {
        let theme = match appearance {
            WindowAppearance::Dark => ElementTheme::Dark,
            WindowAppearance::Light => ElementTheme::Light,
            _ => ElementTheme::Default,
        };
        let element = self.column.cast::<IFrameworkElement>()?;
        element.SetRequestedTheme(theme)?;
        // The title bar is the system's.
        let dark = i32::from(element.ActualTheme()? == ElementTheme::Dark);
        // SAFETY: the attribute's own type, and our window.
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
        Ok(())
    }
}

/// Tab into the content from outside it, at its first or its last control.
fn enter(source: &DesktopWindowXamlSource, last: bool) {
    let reason = if last {
        XamlSourceFocusNavigationReason::Last
    } else {
        XamlSourceFocusNavigationReason::First
    };
    let _ = super::host::navigate(source, reason);
}

fn scale_of(hwnd: HWND) -> f32 {
    // SAFETY: our window.
    unsafe { GetDpiForWindow(hwnd) as f32 / 96.0 }
}

/// Make the content area `size`, below a menu bar of `bar`.
fn set_client_size(hwnd: HWND, size: Size, bar: f32) {
    let scale = scale_of(hwnd);
    let mut outer = RECT {
        left: 0,
        top: 0,
        right: (size.width * scale).round() as i32,
        bottom: ((size.height + bar) * scale).round() as i32,
    };
    // SAFETY: our window; `outer` is valid for writes.
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let _ = AdjustWindowRectExForDpi(
            &mut outer,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE(0),
            dpi,
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            outer.right - outer.left,
            outer.bottom - outer.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn create_hwnd(
    class: windows::core::PCWSTR,
    title: &str,
    messages_only: bool,
) -> windows::core::Result<HWND> {
    static CLASSES: Once = Once::new();
    // SAFETY: the class names are static; the procedure is ours.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        CLASSES.call_once(|| {
            for class in [w!("AluminiumWinUiWindow"), w!("AluminiumWinUiMessages")] {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance.into(),
                    lpszClassName: class,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                });
            }
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            &HSTRING::from(title),
            if messages_only {
                WINDOW_STYLE(0)
            } else {
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN
            },
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            messages_only.then_some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mut handled = None;
    super::local::contain(|| handled = handle(hwnd, message, w, l));
    // SAFETY: the arguments Windows passed.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, w, l) })
}

fn handle(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let session = session()?;
    let done = Some(LRESULT(0));
    match message {
        WAKE => {
            session.emit(Event::Wake);
            return done;
        }
        LATER => {
            session.asked.set(false);
            if super::local::in_handler() {
                // A loop inside a handler of XAML's runs this one.
                session.later();
                return done;
            }
            let retired = std::mem::take(&mut *session.retired.borrow_mut());
            drop(retired);
            widgets::settle(&session, None);
            table::report_visible(&session);
            session.pump();
            return done;
        }
        WM_TIMER => {
            let id = session.timers.borrow().get(&w.0).copied()?;
            session.emit(Event::Tick { id });
            return done;
        }
        _ => {}
    }
    let id = session.window_of(hwnd)?;
    match message {
        WM_CLOSE => {
            session.emit(Event::WindowCloseRequested { window: id });
            done
        }
        WM_SIZE => {
            session.resized(id);
            done
        }
        WM_ACTIVATE => {
            // Windows gives the keyboard to the window itself, and has
            // forgotten which of its children had it.
            let left = {
                let windows = session.windows.try_borrow().ok()?;
                let window = windows.get(&id.0)?;
                if w.0 as u32 & 0xffff == WA_INACTIVE {
                    // SAFETY: plain queries.
                    let focus = unsafe { GetFocus() };
                    let ours = focus == hwnd || unsafe { IsChild(hwnd, focus) }.as_bool();
                    window.left.set(ours.then_some(focus));
                    return None;
                }
                window.left.take()?
            };
            // SAFETY: a plain query, and our window or one in it.
            unsafe {
                if left != hwnd && !IsChild(hwnd, left).as_bool() {
                    return None;
                }
                // It was on nothing: there it stays.
                session.clearing.set(left == hwnd);
                let _ = SetFocus(Some(left));
                session.clearing.set(false);
            }
            session.later();
            done
        }
        WM_SETFOCUS if session.clearing.get() => done,
        WM_SETFOCUS => {
            // The focus belongs to the content.
            let source = session
                .windows
                .try_borrow()
                .ok()?
                .get(&id.0)?
                .island
                .source()
                .clone();
            let _ = super::host::navigate(&source, XamlSourceFocusNavigationReason::Restore);
            done
        }
        WM_ERASEBKGND => {
            if Strip::wanted() {
                let mut client = RECT::default();
                // SAFETY: our window, and the device context of the message.
                unsafe {
                    let _ = GetClientRect(hwnd, &mut client);
                    FillRect(HDC(w.0 as *mut _), &client, GetSysColorBrush(COLOR_BTNFACE));
                }
            }
            Some(LRESULT(1))
        }
        WM_GETMINMAXINFO => {
            let windows = session.windows.try_borrow().ok()?;
            let window = windows.get(&id.0)?;
            let scale = window.scale();
            // SAFETY: Windows passes a MINMAXINFO to write to.
            let info = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = (window.min.width * scale) as i32;
            info.ptMinTrackSize.y = (window.min.height * scale) as i32;
            done
        }
        WM_DPICHANGED => {
            // SAFETY: Windows passes the rectangle it suggests.
            let r = unsafe { *(l.0 as *const RECT) };
            // SAFETY: our window.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            session.emit(Event::WindowScaleChanged {
                window: id,
                scale: (w.0 & 0xffff) as f32 / 96.0,
            });
            done
        }
        _ => None,
    }
}
