//! "The ring follows what was used last" (`docs/BACKEND_CONTRACT.md`): a row
//! of a sidebar and of a list is clicked, a dialog, a menu and a popover are
//! opened over it and closed again, with the pointer and by the keyboard, and
//! the ring has to be there or not. The backends' native tests include this
//! file.

use aluminium_core::components::content::{ListSizing, ListStyle};
use aluminium_core::components::shell::{
    AlertAction, Dialog, Sidebar, SidebarItem, SidebarSection,
};
use aluminium_core::inspect::{BackendTestDriver, PointerPress};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Rect, Shortcut, WidgetId, WindowId};
use std::time::Duration;

pub const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(250);
/// Where nothing is: a press there closes a menu or a popover.
const EMPTY: (f32, f32) = (560.0, 380.0);

/// What a backend's driver has under a name of its own.
pub trait Rings: BackendTestDriver {
    fn ids(&self) -> Vec<WidgetId>;
    fn focus(&self) -> Option<WidgetId>;
    /// What the ring is drawn round, if it is drawn.
    fn ring(&self) -> Option<WidgetId>;
    fn in_window(&self, id: WidgetId) -> Rect;
    /// A key press in the main window, or in its open menu.
    fn key(&mut self, key: Key, modifiers: Modifiers);
    fn menu_is_open(&self) -> bool;
    /// The next context menu stays open, for a driver that closes one that it
    /// was given no answer for.
    fn hold_menu(&mut self) {}
    fn click(&mut self, (x, y): (f32, f32)) {
        let press = PointerPress::new(PointerButton::Primary);
        self.pointer_down(MAIN, x, y, press).expect("down");
        self.pointer_up(MAIN, x, y, press).expect("up");
        self.pump(SETTLE);
    }
}

pub fn app() -> App {
    let window = || {
        let (place, picked) = (signal(Some(1u32)), signal(Some(1u32)));
        let menu = || {
            Menu::new("")
                .item(MenuItem::new("One", || ()))
                .item(MenuItem::new("Two", || ()))
        };
        let item = |i: u32| SidebarItem::new(i, format!("Place {i}"));
        let section = SidebarSection::new("Places");
        let sidebar = Sidebar::new(place)
            .label("Places")
            .section((0..4).fold(section, |s, i| s.item(item(i))))
            .context_menu(move |_| menu());
        let list = List::new(
            || (0..4u32).collect::<Vec<_>>(),
            |i: &u32| *i,
            |i: &u32| ListRow::new(format!("Row {i}")),
        )
        .label("Rows")
        .style(ListStyle::Plain)
        .sizing(ListSizing::FitContent)
        .selection(picked)
        .context_menu(move |_| menu());
        let key = Shortcut::primary;
        let buttons = Row::new()
            .gap(8.0)
            .child(Button::new("Ask").shortcut(key('d')).on_click(ask))
            .child(Button::new("Keys").shortcut(key('l')).on_click(show))
            // These two take no focus, as a toolbar's buttons: it stays in
            // the list.
            .child(quiet("Dialog", ask))
            .child(quiet("Popover", show));
        Row::new()
            .align(Align::Stretch)
            .child(Column::new().width(200.0).child(sidebar))
            .child(
                Column::new()
                    .grow()
                    .padding(16.0)
                    .gap(12.0)
                    .child(buttons)
                    .child(list),
            )
            .into()
    };
    App::new().window(Window::new("Ring", window).size(600.0, 420.0))
}

fn inner() -> View {
    Row::new()
        .gap(8.0)
        .child(Button::new("First"))
        .child(Button::new("Second"))
        .into()
}

fn ask() {
    let dialog = Dialog::new("Sure?", inner);
    dialog.action(AlertAction::cancel()).show();
}

fn show() {
    Popover::new(inner).show();
}

fn quiet(title: &str, f: impl Fn() + 'static) -> Surface {
    let surface = Surface::new().padding(6.0).child(Text::new(title));
    surface.focusable(false).on_click(f)
}

fn find(d: &impl Rings, text: &str) -> Option<WidgetId> {
    d.ids().into_iter().find(|id| {
        d.snapshot(*id).is_some_and(|s| {
            s.text.as_deref() == Some(text) || s.a11y_label.as_deref() == Some(text)
        })
    })
}

fn middle(d: &impl Rings, text: &str) -> (f32, f32) {
    let id = find(d, text).unwrap_or_else(|| panic!("no {text:?}"));
    let r = d.in_window(id);
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// What opens over the list.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Over {
    Dialog,
    Popover,
    Menu,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum By {
    Pointer,
    Key,
    /// Return, on the dialog's button.
    Return,
}

/// How it is opened, whether the keyboard is used inside, how it is closed,
/// and whether there is a ring then.
const CASES: [(By, bool, By, bool); 7] = [
    (By::Pointer, false, By::Pointer, false),
    (By::Pointer, false, By::Key, false),
    (By::Pointer, false, By::Return, false),
    (By::Pointer, true, By::Key, true),
    (By::Key, false, By::Key, true),
    (By::Key, false, By::Return, true),
    (By::Key, false, By::Pointer, false),
];

/// Every case for the sidebar (`side`) or the list, and `over`: the wrong ones.
#[must_use]
pub fn check(d: &mut impl Rings, side: bool, over: Over) -> Vec<String> {
    let row = if side { "Place 2" } else { "Row 2" };
    let other = if side { "Place 1" } else { "Row 1" };
    let up = |d: &mut _| click_row(d, other);
    let mut wrong = Vec::new();
    for (open, inside, close, want) in CASES {
        if close == By::Return && over != Over::Dialog {
            continue;
        }
        let what = format!("{row}, {over:?}: {open:?}, inside {inside}, {close:?}");
        up(d);
        click_row(d, row);
        assert_eq!(d.ring(), None, "{what}: after the click");
        let list = d.focus();
        let bare = d.capture(MAIN).expect("a capture");
        let is_open = |d: &_| match over {
            Over::Menu => Rings::menu_is_open(d),
            _ => find(d, "Second").is_some(),
        };
        if over == Over::Menu {
            d.hold_menu();
        }
        match (over, open) {
            (Over::Menu, By::Pointer) => {
                let id = find(d, row).expect("the row");
                d.secondary_click(id, 10.0, 4.0).expect("the click");
            }
            (Over::Menu, _) => d.key(Key::F(10), Modifiers::SHIFT),
            (_, By::Pointer) => {
                let at = middle(d, &format!("{over:?}"));
                d.click(at);
            }
            (Over::Dialog, _) => d.key(Key::Character('d'), primary()),
            (Over::Popover, _) => d.key(Key::Character('l'), primary()),
        }
        d.pump(SETTLE);
        assert!(is_open(d), "{what}: it opens");
        if inside {
            let key = match over {
                Over::Menu => Key::ArrowDown,
                _ => Key::Tab,
            };
            d.key(key, Modifiers::NONE);
            d.pump(SETTLE);
        }
        match close {
            By::Key => d.key(Key::Escape, Modifiers::NONE),
            By::Return => {
                let id = find(d, "Cancel").expect("the button");
                d.perform(id, aluminium_core::inspect::NativeAction::Focus);
                d.pump(SETTLE);
                d.key(Key::Enter, Modifiers::NONE);
            }
            By::Pointer if over == Over::Dialog => {
                let at = middle(d, "Cancel");
                d.click(at);
            }
            By::Pointer => d.click(EMPTY),
        }
        d.pump(SETTLE);
        assert!(!is_open(d), "{what}: it closes");
        assert_eq!(d.focus(), list, "{what}: the focus is back");
        aside(d);
        let ring = d.ring();
        let same = d.capture(MAIN).expect("a capture").rgba == bare.rgba;
        if ring.is_some() != want || same == want {
            wrong.push(format!("{what}: ring {ring:?}, looks as clicked {same}"));
        }
    }
    wrong
}

/// An arrow key after a click shows it, and the next click hides it.
pub fn check_arrows(d: &mut impl Rings, side: bool) {
    let row = if side { "Place 1" } else { "Row 1" };
    for _ in 0..2 {
        click_row(d, row);
        assert_eq!(d.ring(), None, "{row}: after the click");
        d.key(Key::ArrowDown, Modifiers::NONE);
        d.pump(SETTLE);
        assert!(d.ring().is_some(), "{row}: after the arrow");
    }
}

fn click_row(d: &mut impl Rings, row: &str) {
    let at = middle(d, row);
    d.click(at);
    aside(d);
}

/// Off what the pointer is over, which shows that it is.
fn aside(d: &mut impl Rings) {
    let (x, y) = EMPTY;
    d.pointer_move(MAIN, x, y, Modifiers::NONE).expect("move");
    d.pump(SETTLE);
}

fn primary() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    }
}

/// A surface and a list that say by themselves whether they have a ring.
pub fn saying_app() -> App {
    let window = || {
        let ring = signal(FocusRingVisibility::Platform);
        let picked = signal(Some(1u32));
        let say = move |title: &str, key, to| {
            let button = Button::new(title).shortcut(Shortcut::primary(key));
            button.on_click(move || ring.set(to))
        };
        let of = move || {
            let surface = Surface::new().width(200.0).height(40.0).focusable(true);
            let list = List::new(
                || (0..3u32).collect::<Vec<_>>(),
                |i: &u32| *i,
                |i: &u32| ListRow::new(format!("Row {i}")),
            );
            Column::new()
                .gap(12.0)
                .child(surface.a11y_label("Box").focus_ring(ring.get()))
                .child(
                    list.label("Rows")
                        .sizing(ListSizing::FitContent)
                        .selection(picked)
                        .focus_ring(ring.get()),
                )
                .into()
        };
        Column::new()
            .padding(16.0)
            .gap(12.0)
            .child(say("Hide", 'd', FocusRingVisibility::Hidden))
            .child(say("Show", 'l', FocusRingVisibility::Shown))
            .child(Dyn::new(of))
            .into()
    };
    App::new().window(Window::new("Ring", window).size(600.0, 420.0))
}

/// What has the keyboard loses its ring and gets it again as it says so, and
/// says it before it has the keyboard.
pub fn check_said<D: Rings>(d: &mut D) {
    let (hide, show) = (Key::Character('d'), Key::Character('l'));
    for name in ["Box", "Rows"] {
        let id = find(d, name).expect("it");
        let on = |d: &mut D| {
            // By a key, from the one before it or, at first, from the start.
            for _ in 0..8 {
                if d.focus() == Some(id) {
                    return;
                }
                d.key(Key::Tab, Modifiers::NONE);
                d.pump(SETTLE);
            }
            panic!("Tab does not reach {name}");
        };
        on(d);
        aside(d);
        assert!(d.ring().is_some(), "{name}: as the platform has it");
        let ringed = d.capture(MAIN).expect("a capture").rgba;
        let say = |d: &mut D, key| {
            d.key(key, primary());
            d.pump(SETTLE);
            assert_eq!(d.focus(), Some(id), "{name}: it keeps the keyboard");
            d.capture(MAIN).expect("a capture").rgba
        };
        let without = say(d, hide);
        assert_eq!(d.ring(), None, "{name}: hidden");
        assert!(without != ringed, "{name}: hidden, to look at");
        assert!(say(d, show) == ringed, "{name}: shown");
        assert!(d.ring().is_some(), "{name}: shown");
        let _ = say(d, hide);
        d.key(Key::Tab, Modifiers::SHIFT);
        d.pump(SETTLE);
        on(d);
        aside(d);
        assert_eq!(d.ring(), None, "{name}: hidden before it had the keyboard");
        assert!(
            d.capture(MAIN).expect("a capture").rgba == without,
            "{name}: hidden before, to look at"
        );
        let _ = say(d, show);
    }
}
