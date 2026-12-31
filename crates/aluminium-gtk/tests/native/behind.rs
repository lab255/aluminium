//! A dialog has the keyboard: nothing the user writes reaches what is behind
//! one in which nothing takes the focus, whichever way GTK would take it
//! there; and the control behind has all of it again after.

use crate::harness::{self, Case};
use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::Mutation;
use aluminium_core::view::{
    show_modal_overlay, ModalOverlay, ModalToolbar, OverlayHandle, OverlayPlacement,
};
use aluminium_core::{AlertOptions, Rgba, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(400);
const MAIN: WindowId = WindowId(1);
const KINDS: [WidgetKind; 3] = [
    WidgetKind::TextInput,
    WidgetKind::SecureInput,
    WidgetKind::TextArea,
];

thread_local! {
    static NOTICE: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

pub const CASES: &[Case] = &[
    (
        "behind_asking_for_what_had_the_focus_changes_nothing",
        asking_for_what_had_the_focus_changes_nothing,
    ),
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
    ("behind_what_can_be_undone_stays", what_can_be_undone_stays),
    (
        "behind_a_click_does_not_choose_what_has_the_focus_after",
        a_click_does_not_choose_what_has_the_focus_after,
    ),
    (
        "behind_the_app_may_choose_what_has_the_focus_after",
        the_app_may_choose_what_has_the_focus_after,
    ),
    (
        "behind_a_toolbar_button_is_set_aside",
        a_toolbar_button_is_set_aside,
    ),
    (
        "behind_a_late_paste_and_assistive_text_write_nothing",
        a_late_paste_and_assistive_text_write_nothing,
    ),
    (
        "behind_a_typed_number_is_taken_and_no_other",
        a_typed_number_is_taken_and_no_other,
    ),
    (
        "behind_a_second_assistive_number_is_refused",
        a_second_assistive_number_is_refused,
    ),
    (
        "behind_a_colour_well_opens_nothing",
        a_colour_well_opens_nothing,
    ),
    (
        "behind_the_toolbar_follows_the_app",
        the_toolbar_follows_the_app_behind_a_dialog,
    ),
    (
        "behind_a_toolbar_a_dialog_leaves_alive",
        a_toolbar_a_dialog_leaves_alive,
    ),
    (
        "behind_a_table_keeps_its_selection",
        a_table_keeps_its_selection,
    ),
    (
        "behind_a_late_paste_into_a_cell_grid_is_empty",
        a_late_paste_into_a_cell_grid_is_empty,
    ),
];

/// The menu's items, and the F key of each.
const KEYS: [(&str, u8); 4] = [("Close", 6), ("Switch", 7), ("Ask", 8), ("Another", 9)];

struct Covered {
    driver: GtkTestDriver,
    value: Signal<String>,
    enabled: Signal<bool>,
    /// What the field's `on_focus` heard.
    heard: Rc<RefCell<Vec<bool>>>,
    field: WidgetId,
    /// How often the toolbar's button was pressed.
    pressed: Rc<Cell<u32>>,
}

/// A window with a field of `kind` that has the focus and "a kept text", and
/// a button that opens a notice over it. A menu closes the last notice,
/// disables the field, asks for the focus for the button and opens another
/// notice.
fn covered(kind: WidgetKind) -> Covered {
    let (value, enabled) = (signal("a kept text".to_string()), signal(true));
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let hears = heard.clone();
    let shown: Rc<RefCell<Vec<OverlayHandle>>> = Rc::default();
    let show = move |shown: &RefCell<Vec<OverlayHandle>>| {
        let notice = || Text::new("Notice").into();
        let notice = show_modal_overlay(OverlayPlacement::Center, notice);
        shown.borrow_mut().push(notice);
    };
    let wanted = FocusHandle::new();
    let bound = wanted.clone();
    let pressed: Rc<Cell<u32>> = Rc::default();
    let presses = pressed.clone();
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
                let open = Button::new("Open").on_click(move || show(&open));
                let open = open.focus_handle(&bound);
                Column::new().child(field).child(open).into()
            })
            .toolbar(move || {
                let presses = presses.clone();
                let tool = ToolbarItem::button("Tool");
                let tool = tool.on_action(move || presses.set(presses.get() + 1));
                Toolbar::new()
                    .item(tool)
                    .item(ToolbarItem::search("Search"))
            })
            .size(400.0, 300.0),
        )
        .menu_bar(move || {
            let close = shown.clone();
            let close = MenuItem::new("Close", move || {
                let last = close.borrow_mut().pop();
                last.expect("a notice").close();
            });
            let switch = MenuItem::new("Switch", move || enabled.update(|on| *on = !*on));
            let (wanted, shown) = (wanted.clone(), shown.clone());
            let ask = MenuItem::new("Ask", move || wanted.focus());
            let another = MenuItem::new("Another", move || show(&shown));
            let key = |n: usize| Shortcut::new(Key::F(KEYS[n].1), Modifiers::NONE);
            let menu = Menu::new("Test").item(close.shortcut(key(0)));
            let menu = menu.item(switch.shortcut(key(1)));
            let menu = menu.item(ask.shortcut(key(2)));
            MenuBar::new().menu(menu.item(another.shortcut(key(3))))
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
        pressed,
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

impl Covered {
    /// The toolbar's search field, or its button.
    fn tool<T: IsA<gtk4::Widget>>(&self) -> T {
        let widgets = self.driver.toolbar_widgets(MAIN).into_iter();
        let mut widgets = widgets.filter_map(|(_, widget)| widget?.downcast().ok());
        widgets.next().expect("the toolbar's")
    }

    /// A real click in the middle of `widget`.
    fn click(&mut self, widget: &gtk4::Widget) {
        let (w, h) = (widget.width() as f32, widget.height() as f32);
        let to = self.driver.pointer_move_over(widget, w / 2.0, h / 2.0);
        to.expect("move");
        self.driver.pump(SETTLE);
        for pressed in [true, false] {
            self.driver.pointer_button(1, pressed).expect("button");
            self.driver.pump(SETTLE);
        }
    }

    fn act(&mut self, action: &str) {
        self.view()
            .activate_action(action, None)
            .expect("the action");
        self.driver.pump(SETTLE);
    }
}

/// `root` or the first widget in it that `is` it.
pub fn find(root: &gtk4::Widget, is: &dyn Fn(&gtk4::Widget) -> bool) -> Option<gtk4::Widget> {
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

/// A dialog leaves what the user can undo and redo in the field, also where
/// it ends a composition.
fn what_can_be_undone_stays() {
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        for composing in [false, true] {
            let mut on = covered(kind);
            on.select(11, 11);
            on.type_text("x");
            on.type_text("y");
            let told = Rc::new(Cell::new(0));
            let hears = told.clone();
            on.view()
                .connect_notify_local(Some("editable"), move |_, _| {
                    hears.set(hears.get() + 1);
                });
            let dialog = |on: &mut Covered| {
                if composing {
                    let more = format!("{}か", on.value.get_untracked());
                    on.driver.compose_text(on.field, &more).expect("compose");
                }
                on.open();
                assert_eq!(on.driver.marked_text(on.field), None, "{kind:?}");
                on.choose("Close");
            };
            dialog(&mut on);
            on.act("text.undo");
            let undone = on.value.get_untracked();
            let how = format!("{kind:?}, composing {composing}");
            assert!(undone.len() < "a kept textxy".len(), "{how}: {undone}");
            dialog(&mut on);
            on.act("text.redo");
            assert_eq!(on.value.get_untracked(), "a kept textxy", "{how}");
            assert_eq!(told.get(), 0, "{how}");
        }
    }
}

/// The toolbar is under no scrim. A click on its search field gives that
/// neither the focus nor the place of what had it.
fn a_click_does_not_choose_what_has_the_focus_after() {
    for kind in KINDS {
        let mut on = covered(kind);
        on.select(2, 6);
        on.open();
        let search: gtk4::SearchEntry = on.tool();
        on.click(search.upcast_ref());
        assert_eq!(on.focus(), None, "{kind:?}");
        on.type_text("x");
        assert_eq!(search.text(), "", "{kind:?}");
        assert_eq!(on.driver.focused(), Some(on.field), "{kind:?}");
        on.choose("Close");
        assert_eq!(on.focus(), Some(on.view()), "{kind:?}");
        assert_eq!(on.selection(), (2, 6), "{kind:?}");
    }
    // Nothing had it: nothing has it after.
    let mut on = covered(WidgetKind::TextInput);
    let window = on.driver.window(MAIN).unwrap();
    gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    on.driver.pump(SETTLE);
    on.open();
    let search: gtk4::SearchEntry = on.tool();
    on.click(search.upcast_ref());
    on.choose("Close");
    assert_eq!(on.focus(), None);
}

/// What the app itself asks the focus for has it once the dialog is gone,
/// by its handle or through the backend, and with a second dialog between.
fn the_app_may_choose_what_has_the_focus_after() {
    for (by_handle, again) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut on = covered(WidgetKind::TextInput);
        on.open();
        let mut all = on.driver.widgets().into_iter();
        let button = all.find(|(_, k)| *k == WidgetKind::Button).unwrap().0;
        let what = format!("by handle {by_handle}, again {again}");
        if by_handle {
            on.choose("Ask");
            // The core keeps it to itself until then.
            assert_eq!(on.driver.focused(), Some(on.field), "{what}");
        } else {
            on.driver.perform(button, NativeAction::Focus);
            on.driver.pump(SETTLE);
            assert_eq!(on.driver.focused(), Some(button), "{what}");
        }
        assert_eq!(on.focus(), None, "{what}");
        if again {
            // In the place of the first, or over it.
            on.choose("Another");
            on.choose("Close");
            assert_eq!(on.focus(), None, "{what}");
        }
        on.choose("Close");
        assert_eq!(on.focus(), on.driver.native_widget(button), "{what}");
        assert_eq!(on.driver.focused(), Some(button), "{what}");
    }
}

/// It has no focus behind a dialog, and nothing presses it: no key, no click,
/// no assistive technology. The window's own buttons stay.
fn a_toolbar_button_is_set_aside() {
    let mut on = covered(WidgetKind::TextInput);
    let tool: gtk4::Button = on.tool();
    tool.grab_focus();
    on.driver.pump(SETTLE);
    on.open();
    assert_eq!(on.focus(), None);
    for key in [Key::Space, Key::Enter] {
        on.driver.key_press(MAIN, key, Modifiers::NONE);
        on.driver.pump(SETTLE);
    }
    assert_eq!(on.pressed.get(), 0, "a key");
    on.click(tool.upcast_ref());
    assert_eq!(on.pressed.get(), 0, "a click");
    assert_eq!(on.focus(), None);
    // GTK reports a press by assistive technology a while after it.
    let press = |on: &mut Covered| {
        let _ = on.driver.a11y_press_named("Tool");
        for _ in 0..25 {
            on.driver.pump(Duration::from_millis(20));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    press(&mut on);
    // What reaches it all the same, as before it was insensitive.
    tool.emit_clicked();
    assert_eq!(on.pressed.get(), 0, "assistive technology");
    assert!(!tool.is_sensitive());
    let header = on.driver.header_bar(MAIN).expect("the header bar");
    let close = find(&header, &|w| w.has_css_class("close")).expect("a close button");
    assert!(close.is_sensitive());
    on.choose("Close");
    assert!(tool.is_sensitive());
    assert_eq!(on.focus(), Some(tool.clone().upcast()));
    on.click(tool.upcast_ref());
    assert_eq!(on.pressed.get(), 1);
    if harness::accessibility_bus_available() {
        press(&mut on);
        assert_eq!(on.pressed.get(), 2);
    }
}

/// What the app changes in the toolbar behind a dialog shows once that is
/// gone; the primary menu closes, and its toolbar items run nothing.
fn the_toolbar_follows_the_app_behind_a_dialog() {
    let (on, more, menu_too) = (signal(false), signal(false), signal(true));
    let ran: Rc<Cell<u32>> = Rc::default();
    let runs = ran.clone();
    let content = || {
        let open = Button::new("Open").on_click(|| {
            let notice = || Text::new("Notice").into();
            NOTICE.set(Some(show_modal_overlay(OverlayPlacement::Center, notice)));
        });
        Column::new().child(open).into()
    };
    let window = Window::new("Toolbar", content).size(400.0, 300.0);
    let window = window.toolbar(move || {
        let runs = runs.clone();
        let export = ToolbarItem::button("Export").placement(ToolbarPlacement::Secondary);
        let bar = Toolbar::new()
            .item(ToolbarItem::button("One").enabled(on))
            .item(ToolbarItem::button("Two").enabled(move || !on.get()));
        let bar = match menu_too.get() {
            true => bar.item(export.on_action(move || runs.set(runs.get() + 1))),
            false => bar,
        };
        match more.get() {
            true => bar.item(ToolbarItem::button("Three")),
            false => bar,
        }
    });
    let mut driver = GtkTestDriver::new(App::new().window(window)).expect("GTK test driver");
    driver.pump(SETTLE);
    let sensitive = |driver: &GtkTestDriver| {
        let widgets = driver.toolbar_widgets(MAIN).into_iter();
        let buttons = widgets.filter_map(|(_, w)| w?.downcast::<gtk4::Button>().ok());
        buttons.map(|b| b.is_sensitive()).collect::<Vec<_>>()
    };
    assert_eq!(sensitive(&driver), [false, true]);
    let primary = driver.primary_menu(MAIN).expect("a primary menu");
    let export = |primary: &gtk4::MenuButton| {
        let action = |id: u32| format!("tb.item-{id}");
        let run = |id| WidgetExt::activate_action(primary, &action(id), None).is_ok();
        assert!((0..50).any(run), "no action");
    };
    export(&primary);
    assert_eq!(ran.get(), 1);
    primary.popup();
    driver.pump(SETTLE);
    let menu = primary.popover().expect("its menu");
    assert!(menu.is_visible());

    // As by the app itself: a click would close the menu first.
    let mut all = driver.widgets().into_iter();
    let open = all.find(|(_, k)| *k == WidgetKind::Button).unwrap().0;
    let open = driver.native_widget(open).unwrap();
    let open = find(&open, &|w| w.is::<gtk4::Button>()).expect("a button");
    let open = open.downcast::<gtk4::Button>().unwrap();
    open.emit_clicked();
    driver.pump(SETTLE);
    assert!(!menu.is_visible());
    assert!(!primary.is_sensitive());
    export(&primary);
    assert_eq!(ran.get(), 1);
    on.set(true);
    more.set(true);
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(sensitive(&driver), [false; 3]);
    for there in [false, true] {
        menu_too.set(there);
        driver.flush();
        driver.pump(SETTLE);
        assert_eq!(driver.primary_menu(MAIN).is_some(), there);
    }
    let primary = driver.primary_menu(MAIN).expect("a new one");
    assert!(!primary.is_sensitive());
    NOTICE.take().expect("the notice").close();
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(sensitive(&driver), [true, false, true]);
    assert!(primary.is_sensitive());
    export(&primary);
    assert_eq!(ran.get(), 2);

    // The focus does not come back to what the app has disabled.
    let widgets = driver.toolbar_widgets(MAIN).into_iter();
    let mut buttons = widgets.filter_map(|(_, w)| w?.downcast::<gtk4::Button>().ok());
    let one = buttons.next().expect("a button");
    assert!(one.grab_focus());
    driver.pump(SETTLE);
    open.emit_clicked();
    driver.pump(SETTLE);
    on.set(false);
    driver.flush();
    NOTICE.take().expect("the notice").close();
    driver.flush();
    driver.pump(SETTLE);
    let focus = driver
        .window(MAIN)
        .and_then(|w| gtk4::prelude::RootExt::focus(&w));
    assert_eq!(focus, None);
}

/// Behind a dialog that says so, the toolbar's buttons and the primary menu
/// work. The search field stays as behind any other, and a second dialog that
/// says nothing covers it all.
fn a_toolbar_a_dialog_leaves_alive() {
    let ran: Rc<RefCell<Vec<&str>>> = Rc::default();
    let logs = ran.clone();
    let content = || {
        let open = Button::new("Open").on_click(|| {
            let inside = || {
                let another = Button::new("Another").on_click(|| {
                    let notice = || Text::new("Notice").into();
                    NOTICE.set(Some(show_modal_overlay(OverlayPlacement::Center, notice)));
                });
                let ask =
                    Button::new("Ask").on_click(|| show_alert(AlertOptions::new("Sure?"), |_| ()));
                Column::new().child(another).child(ask).into()
            };
            ModalOverlay::new(OverlayPlacement::Center, inside)
                .toolbar(ModalToolbar::Active)
                .show();
        });
        Column::new().child(open).into()
    };
    let window = Window::new("Toolbar", content).size(400.0, 300.0);
    let window = window.toolbar(move || {
        let run = |name: &'static str| {
            let logs = logs.clone();
            move || logs.borrow_mut().push(name)
        };
        let export = ToolbarItem::button("Export").placement(ToolbarPlacement::Secondary);
        let pin = ToolbarItem::button("Pin").checked(|| false);
        Toolbar::new()
            .item(ToolbarItem::button("Delete").on_action(run("delete")))
            .item(pin.on_action(run("pin")))
            .item(ToolbarItem::button("Off").enabled(|| false))
            .item(ToolbarItem::search("Find").on_change(|_| ()))
            .item(export.on_action(run("export")))
    });
    let mut driver = GtkTestDriver::new(App::new().window(window)).expect("GTK test driver");
    driver.pump(SETTLE);
    let widgets: Vec<_> = driver.toolbar_widgets(MAIN).into_iter().collect();
    let shown: Vec<_> = widgets.into_iter().filter_map(|(_, w)| w).collect();
    let primary = driver.primary_menu(MAIN).expect("a primary menu");
    let sensitive = || {
        let all = shown.iter().map(|w| w.is_sensitive());
        all.chain([primary.is_sensitive()]).collect::<Vec<_>>()
    };
    let find_field = shown
        .iter()
        .find_map(|w| w.downcast_ref::<gtk4::SearchEntry>());
    let find_field = find_field.expect("a search field").clone();
    let press = |driver: &mut GtkTestDriver, name: &str| {
        let mut all = driver.widgets().into_iter();
        let is = |(id, kind): &(WidgetId, WidgetKind)| {
            let text = driver.snapshot(*id).and_then(|s| s.text);
            *kind == WidgetKind::Button && text.as_deref() == Some(name)
        };
        let id = all.find(is).expect("the button").0;
        let button = driver.native_widget(id).unwrap();
        let button = find(&button, &|w| w.is::<gtk4::Button>()).expect("a button");
        button.downcast::<gtk4::Button>().unwrap().emit_clicked();
        driver.pump(SETTLE);
    };
    let act = |driver: &mut GtkTestDriver| {
        for widget in &shown[..2] {
            widget
                .downcast_ref::<gtk4::Button>()
                .unwrap()
                .emit_clicked();
            driver.pump(SETTLE);
        }
        let action = |id: u32| format!("tb.item-{id}");
        let run = |id| WidgetExt::activate_action(&primary, &action(id), None).is_ok();
        assert!((0..50).any(run), "no action");
        driver.pump(SETTLE);
        ran.take()
    };
    let all = ["delete", "pin", "export"];
    press(&mut driver, "Open");
    assert_eq!(sensitive(), [true, true, false, false, true]);
    assert_eq!(act(&mut driver), all);
    find_field.grab_focus();
    driver.pump(SETTLE);
    let focus = driver
        .window(MAIN)
        .and_then(|w| gtk4::prelude::RootExt::focus(&w));
    assert!(focus.is_none_or(|w| !w.is_ancestor(&find_field)));
    press(&mut driver, "Another");
    assert_eq!(sensitive(), [false; 5]);
    assert_eq!(act(&mut driver), [""; 0]);
    NOTICE.take().expect("the notice").close();
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(sensitive(), [true, true, false, false, true]);
    assert_eq!(act(&mut driver), all);
    // The dialog's choice is not the alert's.
    press(&mut driver, "Ask");
    let asked = driver.alerts();
    assert_eq!(asked.len(), 1, "the alert is up");
    assert_eq!(act(&mut driver), [""; 0]);
    driver.respond_to_alert(asked[0].0, Some(0)).expect("OK");
    driver.pump(SETTLE);
    assert_eq!(act(&mut driver), all);
}

/// Neither needs the focus.
fn a_late_paste_and_assistive_text_write_nothing() {
    for kind in KINDS {
        let mut on = covered(kind);
        on.view().clipboard().set_text("pasted");
        on.select(0, 6);
        // GTK asks the clipboard, whose answer comes with the loop.
        let view = on.view();
        view.activate_action("clipboard.paste", None)
            .expect("paste");
        on.open();
        let shown = |on: &Covered| on.driver.snapshot(on.field).unwrap().text;
        assert_eq!(shown(&on).as_deref(), Some("a kept text"), "{kind:?}");
        if harness::accessibility_bus_available() {
            on.driver.a11y_set_text(on.field, "spoken").expect("AT-SPI");
            on.driver.pump(SETTLE);
        }
        assert_eq!(shown(&on).as_deref(), Some("a kept text"), "{kind:?}");
        assert_eq!(on.value.get_untracked(), "a kept text", "{kind:?}");
        // The app itself may.
        on.value.set("from the app".to_string());
        on.driver.flush();
        on.driver.pump(SETTLE);
        assert_eq!(shown(&on).as_deref(), Some("from the app"), "{kind:?}");
        on.choose("Close");
        on.select(0, 4);
        on.act("clipboard.paste");
        assert_eq!(on.value.get_untracked(), "pasted the app", "{kind:?}");
    }
}

/// What is typed in a number field is its value as the focus goes to the
/// dialog. Assistive technology then sets no other.
fn a_typed_number_is_taken_and_no_other() {
    for focusable in [false, true] {
        let value = signal(1.0);
        let app = App::new().window(
            Window::new("Number", move || {
                let open = Button::new("Open").on_click(move || {
                    show_modal_overlay(OverlayPlacement::Center, move || match focusable {
                        true => Button::new("In it").into(),
                        false => Text::new("Notice").into(),
                    });
                });
                let field = NumberInput::new(0.0, 10.0).bind(value);
                Column::new().child(field).child(open).into()
            })
            .size(400.0, 300.0),
        );
        let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
        driver.pump(SETTLE);
        let only = |driver: &GtkTestDriver, kind| {
            let mut all = driver.widgets().into_iter();
            all.find(|(_, k)| *k == kind).expect("one").0
        };
        let field = only(&driver, WidgetKind::NumberInput);
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        let spin = driver.native_widget(field).unwrap();
        let spin = find(&spin, &|w| w.is::<gtk4::SpinButton>()).unwrap();
        let spin = spin.downcast::<gtk4::SpinButton>().unwrap();
        spin.select_region(0, -1);
        driver.type_text(MAIN, "07");
        driver.pump(SETTLE);
        let open = only(&driver, WidgetKind::Button);
        driver.perform(open, NativeAction::Click);
        driver.pump(SETTLE);
        assert_eq!(value.get_untracked(), 7.0, "focusable {focusable}");
        assert_eq!(spin.text(), "7", "focusable {focusable}");
        if harness::accessibility_bus_available() {
            driver.a11y_set_value(field, 3.0).expect("AT-SPI");
            driver.pump(SETTLE);
        }
        assert_eq!(value.get_untracked(), 7.0, "focusable {focusable}");
        assert_eq!(spin.text(), "7", "focusable {focusable}");
    }
}

/// Two writes of assistive technology are waiting, and what the app does for
/// the first opens a dialog: the second comes too late.
fn a_second_assistive_number_is_refused() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let value = signal(1.0);
    let heard: Rc<RefCell<Vec<f64>>> = Rc::default();
    let hears = heard.clone();
    let (mut driver, _) = under_a_notice(move || {
        let hears = hears.clone();
        let field = NumberInput::new(0.0, 10.0).value(move || value.get());
        let field = field.on_change(move |to| {
            hears.borrow_mut().push(to);
            value.set(to);
            show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
        });
        field.into()
    });
    let mut all = driver.widgets().into_iter();
    let field = all.find(|(_, k)| *k == WidgetKind::NumberInput).unwrap().0;
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.a11y_set_values(field, &[7.0, 9.0]).expect("AT-SPI");
    driver.pump(SETTLE);
    assert_eq!(*heard.borrow(), [7.0]);
    assert_eq!(value.get_untracked(), 7.0);
    let spin = driver.native_widget(field).unwrap();
    let spin = find(&spin, &|w| w.is::<gtk4::SpinButton>()).unwrap();
    let spin = spin.downcast::<gtk4::SpinButton>().unwrap();
    assert_eq!(spin.text(), "7");
    assert_eq!(spin.adjustment().value(), 7.0);
}

/// A window with `content` and a button that opens a notice over it, which
/// is put in `NOTICE`.
fn under_a_notice(content: impl Fn() -> View + 'static) -> (GtkTestDriver, WidgetId) {
    let app = App::new().window(
        Window::new("Under", move || {
            let open = Button::new("Open").on_click(|| {
                let shown =
                    show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
                NOTICE.with(|n| n.replace(Some(shown)));
            });
            Column::new().child(content()).child(open).into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    let mut all = driver.widgets().into_iter();
    let open = all.find(|(_, k)| *k == WidgetKind::Button).unwrap().0;
    (driver, open)
}

/// The app asks for the focus for what has it: that stays as it is.
fn asking_for_what_had_the_focus_changes_nothing() {
    let (mut driver, open) = under_a_notice(|| {
        let options = ["One", "Two", "Three"];
        RadioGroup::new(options).into()
    });
    let mut all = driver.widgets().into_iter();
    let group = all.find(|(_, k)| *k == WidgetKind::RadioGroup).unwrap().0;
    let last = driver.native_widget(group).unwrap().last_child();
    let last = last.expect("its last row");
    last.grab_focus();
    driver.pump(SETTLE);
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    driver.perform(group, NativeAction::Focus);
    driver.pump(SETTLE);
    let window = driver.window(MAIN).unwrap();
    let focus = || gtk4::prelude::RootExt::focus(&window);
    assert_eq!(focus(), None);
    NOTICE.with(|n| n.take()).expect("the notice").close();
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(focus(), Some(last));
}

/// GTK's rows select themselves for whoever asks: not behind a dialog, and
/// the row shown as selected is the app's.
fn a_table_keeps_its_selection() {
    let selected = signal(Some(1u32));
    let (mut driver, open) = under_a_notice(move || {
        Table::new(|| (0..5u32).collect(), |i: &u32| *i)
            .label("Rows")
            .column(TableColumn::new("name", "Name", |i: &u32| {
                TableCell::text(format!("Row {i}"))
            }))
            .selection(selected)
            .into()
    });
    let mut all = driver.widgets().into_iter();
    let table = all.find(|(_, k)| *k == WidgetKind::Table).unwrap().0;
    // GTK's own model: what a row asks, whoever presses it.
    let model = {
        let view = driver.table_view(table).unwrap();
        let columns = view.downcast_ref::<gtk4::ColumnView>();
        let list = view.downcast_ref::<gtk4::ListView>();
        let of_columns = columns.and_then(|view| view.model());
        of_columns.or_else(|| list?.model()).expect("its model")
    };
    let select = |row: u32| model.select_item(row, true);
    let shown = || {
        let rows = model.selection();
        let rows = (0..rows.size() as u32).map(|n| rows.nth(n));
        rows.collect::<Vec<_>>()
    };
    assert_eq!(shown(), [1]);
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(select(3));
    driver.pump(SETTLE);
    assert_eq!(selected.get_untracked(), Some(1));
    assert_eq!(shown(), [1]);
    NOTICE.with(|n| n.take()).expect("the notice").close();
    driver.flush();
    driver.pump(SETTLE);
    assert!(select(3));
    driver.pump(SETTLE);
    assert_eq!(selected.get_untracked(), Some(3));
    assert_eq!(shown(), [3]);
}

/// Assistive technology presses a colour well: its dialog stays closed.
fn a_colour_well_opens_nothing() {
    for covered in [true, false] {
        let color = signal(Rgba::rgb(10, 20, 30));
        let (mut driver, open) = under_a_notice(move || ColorPicker::new(color).into());
        let mut all = driver.widgets().into_iter();
        let well = all.find(|(_, k)| *k == WidgetKind::ColorWell).unwrap().0;
        let native = driver.native_widget(well).unwrap();
        let button = find(&native, &|w| w.is::<gtk4::Button>()).expect("its button");
        if covered {
            driver.perform(open, NativeAction::Click);
            driver.pump(SETTLE);
        }
        button
            .downcast_ref::<gtk4::Button>()
            .unwrap()
            .emit_clicked();
        driver.pump(SETTLE);
        let dialog = super::pickers::dialog();
        assert_eq!(dialog.is_none(), covered);
        if let Some(dialog) = dialog {
            dialog.close();
            driver.pump(SETTLE);
        }
    }
}

/// The clipboard's answer comes once the dialog is up.
fn a_late_paste_into_a_cell_grid_is_empty() {
    for covered in [true, false] {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let hears = heard.clone();
        let (mut driver, open) = under_a_notice(move || {
            let hears = hears.clone();
            let size = GridSize::Fixed {
                columns: 20,
                rows: 4,
            };
            CellGrid::new(&CellGridHandle::new())
                .size(size)
                .on_input(move |input| {
                    if let CellInput::Paste(text) = input {
                        hears.borrow_mut().push(text);
                    }
                })
                .into()
        });
        let mut all = driver.widgets().into_iter();
        let grid = all.find(|(_, k)| *k == WidgetKind::CellGrid).unwrap().0;
        driver.perform(grid, NativeAction::Focus);
        driver.pump(SETTLE);
        // The desktop's clipboard, which answers in its own time.
        driver.use_real_services();
        let window = driver.window(MAIN).unwrap();
        window.clipboard().set_text("pasted");
        // What Ctrl+Shift+V has the core send.
        driver.apply_mutations(vec![Mutation::PasteCells { id: grid }]);
        assert!(heard.borrow().is_empty(), "answered already");
        if covered {
            driver.perform(open, NativeAction::Click);
        }
        driver.pump(SETTLE);
        let whole = heard.borrow().concat();
        assert_eq!(whole, if covered { "" } else { "pasted" });
    }
}
