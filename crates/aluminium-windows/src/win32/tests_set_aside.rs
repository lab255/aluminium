//! The keyboard while a dialog is up in which nothing takes the focus
//! (`set_aside.rs`): nothing the user types reaches what had it, by whatever
//! way Windows would take it there, and that has all of it again after.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertButton, AlertOptions, AlertPresentation, ButtonRole, Event, Key, Modifiers, Mutation,
    WidgetId, WidgetKind,
};
use aluminium_core::show_alert;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};

use super::driver::Win32TestDriver;
use super::driver_front::bring_to_front;
use super::tests::{native, nth, serial, start, SETTLE};
use super::tests_command_bar::{search_id, W};
use super::tests_composition::{composing, with_input_method};
use super::text::get_window_text;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL, EM_UNDO};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetActiveWindow, SetFocus, VK_F4, VK_PROCESSKEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EndMenu, GetGUIThreadInfo, PostMessageW, SendMessageW,
    EVENT_OBJECT_FOCUS, GUITHREADINFO, GUI_INMENUMODE, WINEVENT_OUTOFCONTEXT, WM_CONTEXTMENU,
    WM_KEYDOWN, WM_SYSKEYDOWN, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};

const KINDS: [WidgetKind; 3] = [
    WidgetKind::TextInput,
    WidgetKind::SecureInput,
    WidgetKind::TextArea,
];

/// What the app does when told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Order {
    /// Another dialog with a text in it, and a button if asked for.
    Open {
        button: bool,
    },
    /// The same, once a menu is open.
    OpenInMenu,
    /// Close the last one.
    Close,
    /// A popover, with a field that has a text if asked for.
    Panel {
        field: bool,
    },
    /// An alert, drawn in the window or the system's own.
    Ask(AlertPresentation),
    /// Enable the field, or disable it.
    Switch,
    AskField,
    AskButton,
    /// Its own text for the field.
    Write(&'static str),
}

pub(super) const OPEN: Order = Order::Open { button: false };

pub(super) type Orders = Rc<RefCell<Vec<Order>>>;

/// This thread runs a menu's loop.
fn in_menu() -> bool {
    let mut thread = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `thread` is valid for writes.
    let known = unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut thread) }.is_ok();
    known && thread.flags.contains(GUI_INMENUMODE)
}

pub(super) struct Covered {
    pub driver: Win32TestDriver,
    pub value: Signal<String>,
    enabled: Signal<bool>,
    /// What the field's `on_focus` heard.
    heard: Rc<RefCell<Vec<bool>>>,
    orders: Orders,
    /// A menu was still open a second after its dialog came.
    menu_stayed: Rc<Cell<bool>>,
    /// How often a tool of the command bar was pressed.
    pressed: Rc<Cell<u32>>,
    pub field: WidgetId,
    button: WidgetId,
}

/// A window with a field of `kind`, which has "a kept text" and the focus, a
/// button, and a command bar.
pub(super) fn covered_app(kind: WidgetKind) -> (App, impl FnOnce(Win32TestDriver) -> Covered) {
    let (value, enabled) = (signal("a kept text".to_string()), signal(true));
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let orders = Orders::default();
    let menu_stayed: Rc<Cell<bool>> = Rc::default();
    let pressed: Rc<Cell<u32>> = Rc::default();
    let (hears, told, stayed, presses) = (
        heard.clone(),
        orders.clone(),
        menu_stayed.clone(),
        pressed.clone(),
    );
    let app = App::new().window(
        Window::new("Behind", move || {
            let hears = hears.clone();
            let focus = move |has| hears.borrow_mut().push(has);
            let (of_field, of_button) = (FocusHandle::new(), FocusHandle::new());
            let field: View = match kind {
                WidgetKind::TextInput => TextInput::new()
                    .bind(value)
                    .enabled(enabled)
                    .focus_handle(&of_field)
                    .on_focus(focus)
                    .into(),
                WidgetKind::SecureInput => SecureInput::new()
                    .bind(value)
                    .enabled(enabled)
                    .focus_handle(&of_field)
                    .on_focus(focus)
                    .into(),
                _ => TextArea::new()
                    .bind(value)
                    .enabled(enabled)
                    .focus_handle(&of_field)
                    .on_focus(focus)
                    .into(),
            };
            let shown: RefCell<Vec<OverlayHandle>> = RefCell::default();
            let (told, stayed) = (told.clone(), stayed.clone());
            let (button, ticks) = (of_button.clone(), Cell::new(0));
            interval(10, move || {
                let open = |button: bool| {
                    let content = move || match button {
                        true => Button::new("In it").into(),
                        false => Text::new("Notice").into(),
                    };
                    let overlay = show_modal_overlay(OverlayPlacement::Center, content);
                    shown.borrow_mut().push(overlay);
                };
                if ticks.get() > 0 {
                    ticks.set(ticks.get() + 1);
                    if ticks.get() > 100 && in_menu() {
                        stayed.set(true);
                        ticks.set(0);
                        // SAFETY: ends this thread's menu loop.
                        let _ = unsafe { EndMenu() };
                    }
                }
                for order in told.take() {
                    match order {
                        Order::Open { button } => open(button),
                        Order::OpenInMenu if !in_menu() => told.borrow_mut().push(order),
                        Order::OpenInMenu => {
                            open(false);
                            ticks.set(1);
                        }
                        Order::Close => shown.borrow_mut().pop().expect("a dialog").close(),
                        Order::Panel { field } => {
                            let content = move || match field {
                                true => TextInput::new().bind(signal("a name".into())).into(),
                                false => Text::new("Notice").into(),
                            };
                            shown.borrow_mut().push(Popover::new(content).show());
                        }
                        Order::Ask(how) => {
                            let alert = AlertOptions::new("Sure?").presentation(how);
                            let alert = alert.button(AlertButton::new("Ok"));
                            let cancel = AlertButton::new("Cancel").role(ButtonRole::Cancel);
                            show_alert(alert.button(cancel), |_| ());
                        }
                        Order::Switch => enabled.update(|on| *on = !*on),
                        Order::AskField => of_field.focus(),
                        Order::AskButton => button.focus(),
                        Order::Write(text) => value.set(text.into()),
                    }
                }
            })
            .detach();
            Column::new()
                .child(field)
                .child(Button::new("Other").focus_handle(&of_button))
                .into()
        })
        .toolbar(move || {
            let presses = presses.clone();
            Toolbar::new()
                .item(ToolbarItem::button("Tool").on_action(move || presses.set(presses.get() + 1)))
                .item(ToolbarItem::search("Search"))
        })
        .size(480.0, 320.0),
    );
    let finish = move |driver: Win32TestDriver| {
        let (field, button) = (nth(&driver, kind, 0), nth(&driver, WidgetKind::Button, 0));
        let mut on = Covered {
            driver,
            value,
            enabled,
            heard,
            orders,
            menu_stayed,
            pressed,
            field,
            button,
        };
        bring_to_front(on.root());
        on.driver.perform(field, NativeAction::Focus);
        on.driver.pump(SETTLE);
        assert_eq!(focus(), on.hwnd());
        on.driver.take_events();
        on
    };
    (app, finish)
}

pub(super) fn covered(kind: WidgetKind) -> Covered {
    let (app, finish) = covered_app(kind);
    finish(start(app))
}

/// Windows' focus.
fn focus() -> HWND {
    // SAFETY: a plain query.
    unsafe { GetFocus() }
}

/// Send `msg` to `hwnd`, as another program does.
fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

impl Covered {
    pub fn root(&self) -> HWND {
        self.driver.window_hwnd(W).unwrap()
    }

    pub fn hwnd(&self) -> HWND {
        self.driver.hwnd(self.field).unwrap()
    }

    /// The app does `order`.
    pub fn order(&mut self, order: Order) {
        self.orders.borrow_mut().push(order);
        let orders = self.orders.clone();
        let end = Instant::now() + Duration::from_secs(10);
        while !orders.borrow().is_empty() {
            assert!(Instant::now() < end, "waited in vain: {order:?}");
            self.driver.run_for(Duration::from_millis(5));
        }
        self.driver.run_for(Duration::from_millis(50));
    }

    /// Typed as an emoji panel types: characters without keys.
    pub fn type_text(&mut self, text: &str) {
        bring_to_front(self.root());
        self.driver.type_text(text).expect("type");
        self.driver.run_for(Duration::from_millis(50));
    }

    fn selection(&self) -> (usize, usize) {
        let both = send(self.hwnd(), EM_GETSEL, 0, 0) as usize;
        (both & 0xffff, both >> 16)
    }

    pub fn select(&self, from: usize, to: usize) {
        send(self.hwnd(), EM_SETSEL, from, to as isize);
    }

    pub fn text(&self) -> String {
        get_window_text(self.hwnd())
    }

    /// The field has heard of a composition.
    pub fn composes(&mut self) {
        let field = self.field;
        super::tests_drawn_menus::until(&mut self.driver, "a composition", |driver| {
            composing(driver, field)
        });
        self.driver.pump(SETTLE);
    }

    /// The field is set aside: the window has the focus, the field has it for
    /// the app.
    #[track_caller]
    fn is_aside(&self, what: &str) {
        assert_eq!(focus(), self.root(), "{what}");
        assert_eq!(self.driver.focused(), Some(self.field), "{what}");
    }
}

/// The app hears nothing; the window has the focus until the dialog is gone,
/// and then the field, what was selected with it.
#[test]
fn the_focus_comes_back_with_its_selection() {
    let _serial = serial();
    for kind in KINDS {
        for (from, to) in [(2, 6), (4, 4)] {
            let what = format!("{kind:?} {from}..{to}");
            let mut on = covered(kind);
            on.select(from, to);
            on.order(OPEN);
            on.is_aside(&what);
            on.type_text("x");
            assert_eq!(on.text(), "a kept text", "{what}");
            // The app asks for what it has.
            on.order(Order::AskField);
            on.is_aside(&what);
            on.order(Order::Close);
            assert_eq!(focus(), on.hwnd(), "{what}");
            assert_eq!(on.selection(), (from, to), "{what}");
            assert_eq!(*on.heard.borrow(), [true], "{what}");
            on.type_text("y");
            let whole = "a kept text";
            let expected = format!("{}y{}", &whole[..from], &whole[to..]);
            assert_eq!(on.text(), expected, "{what}");
            assert_eq!(on.value.get_untracked(), expected, "{what}");
            assert!(on.driver.take_error().is_none(), "{what}");
        }
    }
}

/// So too where something in the dialog has had the focus, and after an alert.
#[test]
fn a_field_has_its_selection_after_a_dialog() {
    let _serial = serial();
    for kind in KINDS {
        for (from, to) in [(2, 6), (4, 4)] {
            for how in [
                "dialog",
                "two",
                "drawn",
                "drawn, Escape",
                "own",
                "panel",
                "panel with a field",
            ] {
                let what = format!("{kind:?} {from}..{to} {how}");
                let mut on = covered(kind);
                on.select(from, to);
                let button = Order::Open { button: true };
                match how {
                    "dialog" | "two" => {
                        let times = if how == "two" { 2 } else { 1 };
                        for _ in 0..times {
                            on.order(button);
                            assert_ne!(on.driver.focused(), Some(on.field), "{what}");
                        }
                        for _ in 0..times {
                            on.order(Order::Close);
                        }
                    }
                    "panel" | "panel with a field" => {
                        on.order(Order::Panel {
                            field: how != "panel",
                        });
                        assert_ne!(focus(), on.hwnd(), "{what}");
                        on.order(Order::Close);
                    }
                    alert => {
                        on.driver.respond_to_next_alert(match alert {
                            "drawn, Escape" => None,
                            _ => Some(0),
                        });
                        on.order(Order::Ask(match alert {
                            "own" => AlertPresentation::Native,
                            _ => AlertPresentation::InWindow,
                        }));
                    }
                }
                on.driver.run_for(Duration::from_millis(100));
                assert_eq!(focus(), on.hwnd(), "{what}");
                assert_eq!(on.selection(), (from, to), "{what}");
                assert!(on.driver.take_error().is_none(), "{what}");
            }
        }
    }
}

/// Counts the moves of this thread's focus, for as long as it lives.
struct FocusMoves(HWINEVENTHOOK);

thread_local! {
    static MOVES: Cell<u32> = const { Cell::new(0) };
}

impl FocusMoves {
    fn watch() -> Self {
        unsafe extern "system" fn moved(
            _: HWINEVENTHOOK,
            _: u32,
            _: HWND,
            _: i32,
            _: i32,
            _: u32,
            _: u32,
        ) {
            MOVES.set(MOVES.get() + 1);
        }
        MOVES.set(0);
        // SAFETY: a hook on this thread, removed in `drop`.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_FOCUS,
                EVENT_OBJECT_FOCUS,
                None,
                Some(moved),
                GetCurrentProcessId(),
                GetCurrentThreadId(),
                WINEVENT_OUTOFCONTEXT,
            )
        };
        assert!(!hook.is_invalid());
        FocusMoves(hook)
    }

    fn count(&self) -> u32 {
        MOVES.get()
    }
}

impl Drop for FocusMoves {
    fn drop(&mut self) {
        // SAFETY: the hook of `watch`.
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

/// Keys go nowhere: not to the field, nor by the dialog manager to another
/// control. The system's own do what they do.
#[test]
fn keys_go_nowhere_and_the_systems_go_on() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextInput);
    on.order(OPEN);
    let moves = FocusMoves::watch();
    for key in [
        Key::ArrowDown,
        Key::ArrowRight,
        Key::Character('o'),
        Key::Space,
        Key::Enter,
        Key::Tab,
    ] {
        on.driver.key_press(W, key, Modifiers::NONE).unwrap();
        on.driver.run_for(Duration::from_millis(50));
        on.is_aside(&format!("{key:?}"));
    }
    assert_eq!(moves.count(), 0, "not even for a moment");
    assert_eq!(on.text(), "a kept text");
    let events = on.driver.take_events();
    let closes = |e: &Event| matches!(e, Event::WindowCloseRequested { .. });
    let timer = |e: &Event| matches!(e, Event::Tick { .. });
    assert!(events.iter().all(timer), "{events:?}");
    // SAFETY: a message to a live window of this thread.
    unsafe {
        let (alt, f4) = (LPARAM(1 | 1 << 29), WPARAM(VK_F4.0.into()));
        PostMessageW(Some(on.root()), WM_SYSKEYDOWN, f4, alt).unwrap();
    }
    on.driver.run_for(Duration::from_millis(100));
    let events = on.driver.take_events();
    assert!(events.iter().any(closes), "Alt+F4: {events:?}");
}

/// UI Automation focuses any window. That is not the user's wish, nor the
/// app's: what had the focus has it again after.
#[test]
fn a_focus_from_outside_changes_nothing() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextInput);
    on.select(2, 6);
    on.order(OPEN);
    for id in [on.button, on.field] {
        on.driver.perform(id, NativeAction::Focus);
        on.driver.run_for(Duration::from_millis(50));
        on.is_aside("focused from outside");
    }
    assert_eq!(*on.heard.borrow(), [true]);
    // Where something in the dialog has the focus, it keeps it.
    on.order(Order::Open { button: true });
    let inner = nth(&on.driver, WidgetKind::Button, 1);
    for id in [on.button, on.field] {
        on.driver.perform(id, NativeAction::Focus);
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(Some(focus()), on.driver.hwnd(inner));
        assert_eq!(on.driver.focused(), Some(inner));
    }
    on.order(Order::Close);
    on.order(Order::Close);
    assert_eq!(focus(), on.hwnd());
    assert_eq!(on.selection(), (2, 6));
}

/// What the app itself asks the focus for has it once the dialog is gone, by
/// its handle or by the backend's own request, with a second dialog between.
#[test]
fn the_app_may_choose_what_has_the_focus_after() {
    let _serial = serial();
    for (by_handle, again) in [(true, false), (true, true), (false, false), (false, true)] {
        let what = format!("by handle {by_handle}, again {again}");
        let mut on = covered(WidgetKind::TextInput);
        on.order(OPEN);
        if by_handle {
            on.order(Order::AskButton);
            // The core keeps it to itself until then.
            on.is_aside(&what);
        } else {
            let ask = Mutation::Focus { id: on.button };
            on.driver.apply_mutations(vec![ask]).unwrap();
            on.driver.run_for(Duration::from_millis(50));
            assert_eq!(focus(), on.root(), "{what}");
            assert_eq!(on.driver.focused(), Some(on.button), "{what}");
        }
        if again {
            on.order(OPEN);
            on.order(Order::Close);
            assert_eq!(focus(), on.root(), "{what}");
        }
        on.order(Order::Close);
        assert_eq!(Some(focus()), on.driver.hwnd(on.button), "{what}");
        assert_eq!(on.driver.focused(), Some(on.button), "{what}");
    }
}

/// A second dialog over the first: what the first is over stays set aside.
/// A control of the first is set aside for the second.
#[test]
fn a_second_dialog_leaves_the_first_ones_aside() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextInput);
    on.order(OPEN);
    on.order(OPEN);
    on.is_aside("two");
    on.order(Order::Close);
    on.is_aside("one");
    on.order(Order::Close);
    assert_eq!(focus(), on.hwnd());
    on.order(Order::Open { button: true });
    let inner = nth(&on.driver, WidgetKind::Button, 1);
    let inner = on.driver.hwnd(inner).unwrap();
    assert_eq!(focus(), inner, "in the dialog");
    on.order(OPEN);
    assert_eq!(focus(), on.root(), "under the second");
    on.order(Order::Close);
    assert_eq!(focus(), inner, "in the dialog again");
    on.order(Order::Close);
    assert_eq!(focus(), on.hwnd());
}

/// Disabled while a dialog is over it, the field has lost the focus, and does
/// not have it back once it is enabled.
#[test]
fn a_disabled_field_has_lost_the_focus() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextInput);
    on.order(OPEN);
    on.order(Order::Switch);
    assert!(!on.enabled.get_untracked());
    assert_eq!(*on.heard.borrow(), [true, false]);
    on.order(Order::Switch);
    assert_eq!(focus(), on.root());
    assert_eq!(*on.heard.borrow(), [true, false]);
}

/// Another window of the thread's, for as long as this lives.
struct Other(HWND);

impl Other {
    fn new() -> Self {
        use windows::core::w;
        // SAFETY: creates a window of a system class.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Other"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                40,
                40,
                None,
                None,
                None,
                None,
            )
        };
        Other(hwnd.expect("a window"))
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        // SAFETY: this thread's own window.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// The window is left and comes back while the dialog is up, or the dialog
/// goes in the meantime.
#[test]
fn another_window_changes_nothing() {
    let _serial = serial();
    for goes in [false, true] {
        let what = format!("goes meanwhile: {goes}");
        let mut on = covered(WidgetKind::TextInput);
        // Another control had the focus as the window was left before.
        let other = Other::new();
        on.driver.perform(on.button, NativeAction::Focus);
        on.driver.run_for(Duration::from_millis(50));
        let leave = |on: &mut Covered, to: HWND| {
            // SAFETY: a plain activation of a live window of this thread.
            let _ = unsafe { SetActiveWindow(to) };
            on.driver.run_for(Duration::from_millis(50));
        };
        leave(&mut on, other.0);
        let root = on.root();
        leave(&mut on, root);
        on.driver.perform(on.field, NativeAction::Focus);
        on.driver.run_for(Duration::from_millis(50));
        on.order(OPEN);
        leave(&mut on, other.0);
        if goes {
            on.order(Order::Close);
        }
        leave(&mut on, root);
        if !goes {
            on.is_aside(&what);
            on.order(Order::Close);
        }
        assert_eq!(focus(), on.hwnd(), "{what}");
    }
}

/// The command bar's search field, which the core hears no focus of, and its
/// buttons.
#[test]
fn the_command_bar_is_set_aside_too() {
    let _serial = serial();
    let mut on = covered(WidgetKind::TextInput);
    let search = search_id(&on.driver);
    let (bar, edit) = {
        let st = on.driver.session().shared.shell_state();
        let bar = st.windows[&W.0].bar.as_ref().unwrap();
        (bar.hwnd, bar.field(search).unwrap().edit)
    };
    on.driver.session().shared.kit.set_text(edit, "find");
    for of_bar in [edit, bar] {
        on.driver.perform(on.button, NativeAction::Focus);
        // SAFETY: a focus change on a live window of this thread.
        let _ = unsafe { SetFocus(Some(of_bar)) };
        send(edit, EM_SETSEL, 2, 2);
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(focus(), of_bar);
        on.order(OPEN);
        assert_eq!(focus(), on.root());
        on.type_text("x");
        for key in [Key::Space, Key::Enter] {
            on.driver.key_press(W, key, Modifiers::NONE).unwrap();
        }
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(get_window_text(edit), "find");
        assert_eq!(on.pressed.get(), 0);
        on.order(Order::Close);
        assert_eq!(focus(), of_bar);
    }
    // From the bar F6 still goes back to where the keyboard came from.
    let button = on.driver.hwnd(on.button);
    on.driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    on.driver.run_for(Duration::from_millis(50));
    assert_eq!(Some(focus()), button);
}

/// The field's own menu, with its Paste, closes as a dialog comes: a paste in
/// it goes to the field directly.
#[test]
fn the_fields_own_menu_closes() {
    let _serial = serial();
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let mut on = covered(kind);
        on.orders.borrow_mut().push(Order::OpenInMenu);
        // Runs the menu's loop until it ends.
        send(on.hwnd(), WM_CONTEXTMENU, on.hwnd().0 as usize, -1);
        assert!(on.orders.borrow().is_empty(), "{kind:?}: no menu came");
        assert!(!on.menu_stayed.get(), "{kind:?}: it stayed");
        on.driver.run_for(Duration::from_millis(50));
        on.is_aside(&format!("{kind:?}"));
        on.order(Order::Close);
        assert_eq!(focus(), on.hwnd(), "{kind:?}");
    }
}

/// The app's menu for a widget closes too, with a report that it did.
#[test]
fn the_apps_menu_for_a_widget_closes() {
    let _serial = serial();
    let come = Rc::new(Cell::new(false));
    let chosen = Rc::new(Cell::new(0));
    let (comes, chooses) = (come.clone(), chosen.clone());
    let mut driver = start(super::tests::window(move || {
        let (comes, chooses) = (comes.clone(), chooses.clone());
        interval(10, move || {
            if comes.take() {
                let notice =
                    show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
                std::mem::forget(notice);
            }
        })
        .detach();
        Surface::new()
            .width(200.0)
            .height(100.0)
            .context_menu(move || {
                let chooses = chooses.clone();
                Menu::new("").item(MenuItem::new("Erase", move || chooses.set(1)))
            })
            .into()
    }));
    super::tests_drawn_menus::to_front(&mut driver);
    let pad = nth(&driver, WidgetKind::Surface, 0);
    BackendTestDriver::secondary_click(&mut driver, pad, 30.0, 30.0).unwrap();
    use super::tests_drawn_menus::{shown, until};
    until(&mut driver, "the menu opens", |d| shown(d).len() == 1);
    driver.take_events();
    come.set(true);
    until(&mut driver, "the menu goes", |d| shown(d).is_empty());
    driver.run_for(Duration::from_millis(50));
    let events = driver.take_events();
    let closed = |e: &Event| matches!(e, Event::ContextMenuClosed { .. });
    assert_eq!(events.iter().filter(|e| closed(e)).count(), 1, "{events:?}");
}

/// A menu that was asked for before the dialog came does not open after.
#[test]
fn the_apps_menu_does_not_open_behind_a_dialog() {
    let _serial = serial();
    let mut driver = start(super::tests::window(move || {
        Surface::new()
            .width(200.0)
            .height(100.0)
            .context_menu(move || {
                let notice = || Text::new("Notice").into();
                std::mem::forget(show_modal_overlay(OverlayPlacement::Center, notice));
                Menu::new("").item(MenuItem::new("Erase", || {}))
            })
            .into()
    }));
    super::tests_drawn_menus::to_front(&mut driver);
    let pad = nth(&driver, WidgetKind::Surface, 0);
    driver.take_events();
    BackendTestDriver::secondary_click(&mut driver, pad, 30.0, 30.0).unwrap();
    driver.run_for(Duration::from_millis(200));
    assert!(super::tests_drawn_menus::shown(&driver).is_empty());
    let events = driver.take_events();
    let of_menu: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::ContextMenuRequested { .. } => Some("asked"),
            Event::ContextMenuClosed { .. } => Some("closed"),
            _ => None,
        })
        .collect();
    assert_eq!(of_menu, ["asked", "closed"], "{events:?}");
}

/// What is being composed is over as the dialog comes; nothing is composed in
/// the field until the dialog is gone.
#[test]
fn an_input_method_writes_nothing() {
    let _serial = serial();
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let (app, finish) = covered_app(kind);
        let Some((service, driver)) = with_input_method(native(app)) else {
            return;
        };
        let mut on = finish(driver);
        on.select(11, 11);
        service.begin("か").expect("compose");
        service.show("かな").expect("compose");
        on.composes();
        on.order(OPEN);
        assert!(service.ended(), "{kind:?}: it goes on");
        on.is_aside(&format!("{kind:?}"));
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        assert_eq!(on.value.get_untracked(), "a kept text", "{kind:?}");
        // Another one, and the key that starts it.
        // SAFETY: a message to a live window of this thread.
        unsafe {
            let key = WPARAM(VK_PROCESSKEY.0.into());
            PostMessageW(Some(on.root()), WM_KEYDOWN, key, LPARAM(1)).unwrap();
        }
        let _ = service.begin("き");
        let _ = service.commit();
        on.driver.run_for(Duration::from_millis(100));
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        // Nothing is composed any more, so the app's text need not wait.
        for text in ["from the app", "a kept text"] {
            on.order(Order::Write(text));
            assert_eq!(on.text(), text, "{kind:?}");
        }
        on.order(Order::Close);
        on.select(11, 11);
        service.begin("き").expect("compose after");
        service.commit().expect("commit");
        on.driver.run_for(Duration::from_millis(100));
        assert_eq!(on.value.get_untracked(), "a kept textき", "{kind:?}");
        assert!(on.driver.take_error().is_none());
    }
}

/// A dialog with a button, which has the focus as it comes: the field would
/// keep what is being composed as the focus leaves it.
#[test]
fn the_dialogs_button_does_not_commit_a_composition() {
    let _serial = serial();
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let (app, finish) = covered_app(kind);
        let Some((service, driver)) = with_input_method(native(app)) else {
            return;
        };
        let mut on = finish(driver);
        on.select(11, 11);
        service.begin("か").expect("compose");
        on.composes();
        on.driver.take_events();
        on.order(Order::Open { button: true });
        let inner = nth(&on.driver, WidgetKind::Button, 1);
        assert_eq!(Some(focus()), on.driver.hwnd(inner), "{kind:?}");
        assert!(service.ended(), "{kind:?}: it goes on");
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        assert_eq!(on.value.get_untracked(), "a kept text", "{kind:?}");
        let told = on.driver.take_events();
        let kept = |e: &Event| match e {
            Event::TextEdited(edit) => !edit.composing && edit.text != "a kept text",
            Event::TextChanged { .. } => true,
            _ => false,
        };
        assert!(!told.iter().any(kept), "{kind:?}: {told:?}");
        on.order(Order::Close);
        assert_eq!(focus(), on.hwnd(), "{kind:?}");
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        assert!(on.driver.take_error().is_none(), "{kind:?}");
    }
}

/// What is selected behind the dialog stays, whoever asks from outside; the
/// app's own texts keep the caret as they do without a dialog.
#[test]
fn a_covered_field_keeps_its_selection() {
    let _serial = serial();
    for kind in KINDS {
        let mut on = covered(kind);
        on.select(2, 6);
        on.order(OPEN);
        on.select(11, 11);
        assert_eq!(on.selection(), (2, 6), "{kind:?}");
        on.order(Order::Write("another text"));
        assert_eq!(on.selection(), (2, 6), "{kind:?}: the app's text");
        on.order(Order::Close);
        assert_eq!(on.selection(), (2, 6), "{kind:?}");
        on.select(4, 4);
        assert_eq!(on.selection(), (4, 4), "{kind:?}");
    }
    let mut on = covered(WidgetKind::TextInput);
    let item = search_id(&on.driver);
    let edit = {
        let st = on.driver.session().shared.shell_state();
        let bar = st.windows[&W.0].bar.as_ref().unwrap();
        bar.field(item).unwrap().edit
    };
    on.order(OPEN);
    let text = "find".to_string();
    let write = Mutation::SetToolbarSearchText {
        window: W,
        item,
        text,
    };
    on.driver.apply_mutations(vec![write]).unwrap();
    // The caret at its end.
    let end = 4 << 16 | 4;
    assert_eq!(send(edit, EM_GETSEL, 0, 0), end);
    send(edit, EM_SETSEL, 0, 0);
    assert_eq!(send(edit, EM_GETSEL, 0, 0), end);
}

/// A dialog leaves what the user can undo in the field.
#[test]
fn what_can_be_undone_stays() {
    let _serial = serial();
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let (app, finish) = covered_app(kind);
        let Some((service, driver)) = with_input_method(native(app)) else {
            return;
        };
        let mut on = finish(driver);
        on.select(11, 11);
        on.type_text("x");
        assert_eq!(on.text(), "a kept textx");
        on.order(OPEN);
        // Not even an Undo from outside reaches it.
        assert_eq!(send(on.hwnd(), EM_UNDO, 0, 0), 0, "{kind:?}");
        assert_eq!(on.text(), "a kept textx", "{kind:?}");
        on.order(Order::Close);
        send(on.hwnd(), EM_UNDO, 0, 0);
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(on.text(), "a kept text", "{kind:?}");
        assert_eq!(on.value.get_untracked(), "a kept text", "{kind:?}");
        // With a composition the dialog cancelled, Undo brings none of it.
        on.select(11, 11);
        on.type_text("x");
        service.begin("か").expect("compose");
        on.composes();
        on.order(OPEN);
        on.order(Order::Close);
        assert_eq!(on.text(), "a kept textx", "{kind:?}");
        send(on.hwnd(), EM_UNDO, 0, 0);
        on.driver.run_for(Duration::from_millis(50));
        let undone = on.text();
        println!("{kind:?}: undone after a cancelled composition: {undone:?}");
        assert!(!undone.contains('か'), "{kind:?}: {undone:?}");
        assert_eq!(on.value.get_untracked(), undone, "{kind:?}");
    }
}
