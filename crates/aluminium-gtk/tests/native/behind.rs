//! A dialog has the keyboard: nothing the user writes reaches what is behind
//! one in which nothing takes the focus, whichever way GTK would take it
//! there; and the control behind has all of it again after.

use crate::harness::Case;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(400);
const MAIN: WindowId = WindowId(1);
const KINDS: [WidgetKind; 3] = [
    WidgetKind::TextInput,
    WidgetKind::SecureInput,
    WidgetKind::TextArea,
];

pub const CASES: &[Case] = &[
    (
        "behind_the_focus_comes_back_with_its_selection",
        the_focus_comes_back_with_its_selection,
    ),
    (
        "behind_an_input_method_writes_nothing",
        an_input_method_writes_nothing,
    ),
    (
        "behind_an_open_chooser_or_menu_is_closed",
        an_open_chooser_or_menu_is_closed,
    ),
    (
        "behind_a_middle_click_pastes_nothing",
        a_middle_click_pastes_nothing,
    ),
    (
        "behind_a_disabled_field_has_lost_the_focus",
        a_disabled_field_has_lost_the_focus,
    ),
    (
        "behind_a_search_field_in_the_header_bar_too",
        a_search_field_in_the_header_bar_too,
    ),
];

/// The menu's items, and the F key of each.
const KEYS: [(&str, u8); 2] = [("Close", 6), ("Switch", 7)];

struct Covered {
    driver: GtkTestDriver,
    value: Signal<String>,
    enabled: Signal<bool>,
    /// What the field's `on_focus` heard.
    heard: Rc<RefCell<Vec<bool>>>,
    field: WidgetId,
}

/// A window with a field of `kind` that has the focus and "a kept text", and
/// a menu that opens a notice over it, closes that, and disables the field.
fn covered(kind: WidgetKind) -> Covered {
    let (value, enabled) = (signal("a kept text".to_string()), signal(true));
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let hears = heard.clone();
    let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let open = shown.clone();
    let app = App::new()
        .window(
            Window::new("Behind", move || {
                let hears = hears.clone();
                let focus = move |has| hears.borrow_mut().push(has);
                let field: View = match kind {
                    WidgetKind::TextInput => {
                        let field = TextInput::new().bind(value);
                        field.enabled(enabled).on_focus(focus).into()
                    }
                    WidgetKind::SecureInput => {
                        let field = SecureInput::new().bind(value);
                        field.enabled(enabled).on_focus(focus).into()
                    }
                    _ => {
                        let field = TextArea::new().bind(value);
                        field.enabled(enabled).on_focus(focus).into()
                    }
                };
                let open = open.clone();
                // Clicked by the driver, which leaves the focus alone.
                let open = Button::new("Open").on_click(move || {
                    let notice = || Text::new("Notice").into();
                    let notice = show_modal_overlay(OverlayPlacement::Center, notice);
                    *open.borrow_mut() = Some(notice);
                });
                Column::new().child(field).child(open).into()
            })
            .toolbar(|| Toolbar::new().item(ToolbarItem::search("Search")))
            .size(400.0, 300.0),
        )
        .menu_bar(move || {
            let close = shown.clone();
            let close = MenuItem::new("Close", move || {
                close.borrow_mut().take().expect("a notice").close();
            });
            let switch = MenuItem::new("Switch", move || enabled.update(|on| *on = !*on));
            let key = |n: usize| Shortcut::new(Key::F(KEYS[n].1), Modifiers::NONE);
            let (close, switch) = (close.shortcut(key(0)), switch.shortcut(key(1)));
            MenuBar::new().menu(Menu::new("Test").item(close).item(switch))
        });
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    let mut all = driver.widgets().into_iter();
    let field = all.find(|(_, k)| *k == kind).expect("the field").0;
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    Covered {
        driver,
        value,
        enabled,
        heard,
        field,
    }
}

impl Covered {
    /// Choose `item` of the menu by its key, which leaves the focus alone.
    fn choose(&mut self, item: &str) {
        let key = KEYS.iter().find(|(name, _)| *name == item).unwrap().1;
        self.driver.key_press(MAIN, Key::F(key), Modifiers::NONE);
        self.driver.pump(SETTLE);
    }

    fn open(&mut self) {
        let mut all = self.driver.widgets().into_iter();
        let button = all.find(|(_, k)| *k == WidgetKind::Button).unwrap().0;
        self.driver.perform(button, NativeAction::Click);
        self.driver.pump(SETTLE);
        let kinds = self.driver.widgets().into_iter();
        let notices = kinds.filter(|(_, k)| *k == WidgetKind::Surface).count();
        assert!(notices > 0, "no dialog");
    }

    /// The text widget of the field, which GTK focuses.
    fn view(&self) -> gtk4::Widget {
        let root = self.driver.native_widget(self.field).expect("the field");
        find(&root, &|w| w.is::<gtk4::Text>() || w.is::<gtk4::TextView>()).expect("its text")
    }

    /// GTK's focus widget.
    fn focus(&self) -> Option<gtk4::Widget> {
        gtk4::prelude::RootExt::focus(&self.driver.window(MAIN).expect("the window"))
    }

    fn selection(&self) -> (i32, i32) {
        let view = self.view();
        if let Some(text) = view.downcast_ref::<gtk4::Text>() {
            return text
                .selection_bounds()
                .unwrap_or((text.position(), text.position()));
        }
        let buffer = view.downcast_ref::<gtk4::TextView>().unwrap().buffer();
        let caret = buffer.cursor_position();
        let bounds = buffer.selection_bounds();
        bounds.map_or((caret, caret), |(a, b)| (a.offset(), b.offset()))
    }

    fn select(&self, from: i32, to: i32) {
        let view = self.view();
        if let Some(text) = view.downcast_ref::<gtk4::Text>() {
            return text.select_region(from, to);
        }
        let buffer = view.downcast_ref::<gtk4::TextView>().unwrap().buffer();
        buffer.select_range(&buffer.iter_at_offset(to), &buffer.iter_at_offset(from));
    }

    fn type_text(&mut self, text: &str) {
        self.driver.type_text(MAIN, text);
        self.driver.pump(SETTLE);
    }
}

/// `root` or the first widget in it that `is` it.
fn find(root: &gtk4::Widget, is: &dyn Fn(&gtk4::Widget) -> bool) -> Option<gtk4::Widget> {
    if is(root) {
        return Some(root.clone());
    }
    let mut children = std::iter::successors(root.first_child(), |w| w.next_sibling());
    children.find_map(|child| find(&child, is))
}

/// The app hears nothing; GTK has the focus nowhere until the dialog is gone,
/// and then where it was, what was selected with it.
fn the_focus_comes_back_with_its_selection() {
    for kind in KINDS {
        for (from, to) in [(2, 6), (4, 4)] {
            let mut on = covered(kind);
            on.select(from, to);
            on.open();
            assert_eq!(on.focus(), None, "{kind:?}");
            assert_eq!(on.driver.focused(), Some(on.field), "{kind:?}");
            // The app gives it the focus once more: it is behind still.
            on.driver.perform(on.field, NativeAction::Focus);
            on.driver.pump(SETTLE);
            assert_eq!(on.focus(), None, "{kind:?}");
            on.select(from, to);
            on.type_text("x");
            assert_eq!(on.value.get_untracked(), "a kept text", "{kind:?}");
            on.choose("Close");
            assert_eq!(on.focus(), Some(on.view()), "{kind:?}");
            assert_eq!(on.selection(), (from, to), "{kind:?}");
            assert_eq!(*on.heard.borrow(), [true], "{kind:?}");
            on.type_text("y");
            let whole = "a kept text";
            let expected = format!("{}y{}", &whole[..from as usize], &whole[to as usize..]);
            assert_eq!(on.value.get_untracked(), expected, "{kind:?}");
        }
    }
}

/// What it was composing is over as the dialog opens, and it has no keys
/// until the dialog is gone.
fn an_input_method_writes_nothing() {
    for kind in KINDS {
        let mut on = covered(kind);
        on.select(11, 11);
        on.driver
            .compose_text(on.field, "a kept textか")
            .expect("compose");
        on.open();
        assert_eq!(on.driver.marked_text(on.field), None, "{kind:?}");
        // Cancelled: the app hears that the marked text is gone.
        let kept = on.value.get_untracked();
        assert_eq!(kept, "a kept text", "{kind:?}");
        let shown = |on: &Covered| on.driver.snapshot(on.field).unwrap().text;
        assert_eq!(shown(&on).as_deref(), Some(&*kept), "{kind:?}");
        on.type_text("x");
        assert_eq!(on.value.get_untracked(), kept, "{kind:?}");
        assert_eq!(shown(&on).as_deref(), Some(&*kept), "{kind:?}");
        // Nothing is composed any more, so the app's text need not wait.
        for text in ["from the app", "a kept text"] {
            on.value.set(text.to_string());
            on.driver.flush();
            on.driver.pump(SETTLE);
            assert_eq!(shown(&on).as_deref(), Some(text), "{kind:?}");
        }
        on.choose("Close");
        on.select(11, 11);
        let more = "a kept textき";
        on.driver.compose_text(on.field, more).expect("compose");
        on.driver
            .commit_composition(on.field, more)
            .expect("commit");
        assert_eq!(on.value.get_untracked(), more, "{kind:?}");
    }
}

/// The emoji chooser, and the context menu with its Paste.
fn an_open_chooser_or_menu_is_closed() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        for action in ["misc.insert-emoji", "menu.popup"] {
            let mut on = covered(kind);
            let view = on.view();
            view.activate_action(action, None).expect("the action");
            on.driver.pump(SETTLE);
            let open = |view: &gtk4::Widget| {
                let popover = |w: &gtk4::Widget| w.is::<gtk4::Popover>() && w.is_visible();
                find(view, &popover)
            };
            let popover = open(&view).unwrap_or_else(|| panic!("{action} opened nothing"));
            on.open();
            assert!(!popover.is_visible(), "{kind:?} {action}");
            assert_eq!(on.focus(), None, "{kind:?} {action}");
            assert_eq!(on.driver.focused(), Some(on.field), "{kind:?} {action}");
            on.choose("Close");
            assert_eq!(on.focus(), Some(view), "{kind:?} {action}");
        }
    }
}

/// On X11 and Wayland it pastes what is selected anywhere, where it is
/// clicked.
fn a_middle_click_pastes_nothing() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let mut on = covered(kind);
        on.view().primary_clipboard().set_text("primary");
        let click = |on: &mut Covered| {
            on.driver.pointer_move(on.field, 30.0, 10.0).expect("move");
            on.driver.pump(SETTLE);
            for pressed in [true, false] {
                on.driver.pointer_button(2, pressed).expect("button");
                on.driver.pump(SETTLE);
            }
        };
        on.open();
        click(&mut on);
        assert_eq!(on.value.get_untracked(), "a kept text", "{kind:?}");
        on.choose("Close");
        click(&mut on);
        let pasted = on.value.get_untracked();
        assert!(pasted.contains("primary"), "{kind:?}: {pasted}");
    }
}

/// Disabled while a dialog is over it, the field has lost the focus, and does
/// not have it back once it is enabled.
fn a_disabled_field_has_lost_the_focus() {
    for kind in KINDS {
        let mut on = covered(kind);
        on.open();
        on.choose("Switch");
        assert!(!on.enabled.get_untracked());
        assert_eq!(*on.heard.borrow(), [true, false], "{kind:?}");
        on.choose("Switch");
        assert_eq!(on.focus(), None, "{kind:?}");
        assert_eq!(*on.heard.borrow(), [true, false], "{kind:?}");
    }
}

/// The header bar is behind every dialog: its search field, which the core
/// hears no focus of, is set aside too.
fn a_search_field_in_the_header_bar_too() {
    let mut on = covered(WidgetKind::TextInput);
    let window: gtk4::Widget = on.driver.window(MAIN).unwrap().upcast();
    let search = find(&window, &|w| w.is::<gtk4::SearchEntry>()).expect("a search field");
    let search = search.downcast::<gtk4::SearchEntry>().unwrap();
    search.set_text("find");
    search.grab_focus();
    search.set_position(2);
    on.driver.pump(SETTLE);
    let had = on.focus();
    assert!(had.as_ref().is_some_and(|w| w.is_ancestor(&search)));
    on.open();
    assert_eq!(on.focus(), None);
    on.type_text("x");
    assert_eq!(search.text(), "find");
    on.choose("Close");
    assert_eq!(on.focus(), had);
    on.type_text("x");
    assert_eq!(search.text(), "fixnd");
}
