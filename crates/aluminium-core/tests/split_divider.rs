//! The divider of a split view that the core composes, where the backend has no
//! `Capabilities::split_views`: the pointer, the keys and assistive technology.

mod common;
use aluminium_core::headless::headless_capabilities;
use aluminium_core::protocol::{AccessibilityRange, CursorKind, WidgetId};
use aluminium_core::{
    ButtonRole, Capabilities, Pane, SplitChange, SplitDividers, SplitStrings, SplitView,
};
use common::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WINDOW: WindowId = WindowId(1);

/// The changes the app was told, and how often a button at the sidebar's end was
/// clicked.
#[derive(Clone, Default)]
struct Told {
    changes: Rc<RefCell<Vec<SplitChange>>>,
    clicks: Rc<Cell<u32>>,
}

impl Told {
    /// The sidebar's size and whether it is collapsed, for each change.
    fn take(&self) -> Vec<(f32, bool)> {
        let all = self.changes.take();
        all.iter().map(|c| (c.sizes[0], c.collapsed[0])).collect()
    }
}

/// A sidebar of 220 points, of 150 to 400, and content of at least 200, in a window
/// of 800.
fn split(dividers: SplitDividers, told: &Told, change: impl Fn(&mut Capabilities)) -> HeadlessUi {
    let mut caps = headless_capabilities();
    caps.split_views = false;
    change(&mut caps);
    let told = told.clone();
    let content = move || {
        let (changes, clicks) = (told.changes.clone(), told.clicks.clone());
        let end = Surface::new()
            .on_click(move || clicks.set(clicks.get() + 1))
            .height(40.0)
            .test_id("end");
        let sidebar = Column::new()
            .child(Button::new("In the sidebar").test_id("inside"))
            .child(end);
        SplitView::new()
            .pane(
                Pane::new(sidebar)
                    .label("Sidebar")
                    .size(220.0)
                    .limits(150.0, 400.0)
                    .collapsible(),
            )
            .pane(
                Pane::new(Button::new("In the content").test_id("content"))
                    .limits(200.0, f32::INFINITY),
            )
            .collapse_below(600.0)
            .dividers(dividers)
            .on_change(move |change| changes.borrow_mut().push(change))
            .test_id("split")
            .into()
    };
    let window = Window::new("Split", content).size(800.0, 500.0);
    HeadlessUi::with_capabilities(App::new().window(window), caps)
}

fn adjustable(told: &Told) -> HeadlessUi {
    split(SplitDividers::Adjustable, told, |_| {})
}

/// The divider's surface that is there.
fn divider(ui: &HeadlessUi) -> Option<WidgetId> {
    let mut all = ui.widgets.iter().filter(|(id, w)| {
        w.a11y_identifier.as_deref() == Some("split-divider-0") && !ui.is_hidden(**id)
    });
    let found = all.next().map(|(id, _)| *id);
    assert!(all.next().is_none(), "one at a time");
    found
}

fn range(ui: &HeadlessUi) -> AccessibilityRange {
    let id = divider(ui).expect("a divider");
    ui.widgets[&id].wave6.range.clone().expect("a range")
}

/// Where the content begins, and whether the sidebar is hidden.
fn shown(ui: &HeadlessUi) -> (f32, bool) {
    let (content, inside) = (ui.find_by_test_id("content"), ui.find_by_test_id("inside"));
    let x = ui.absolute_frame(content.unwrap()).x;
    (x, ui.is_hidden(inside.unwrap()))
}

fn press(ui: &mut HeadlessUi, x: f32) {
    let hit = ui.pointer_down(WINDOW, x, 300.0, PointerButton::Primary);
    assert_eq!(hit, divider(ui), "the press at {x}");
}

fn drag(ui: &mut HeadlessUi, from: f32, to: f32) {
    press(ui, from);
    ui.pointer_move(WINDOW, to, 320.0);
    ui.pointer_up(WINDOW, to, 320.0, PointerButton::Primary);
}

fn key(ui: &mut HeadlessUi, key: Key, modifiers: Modifiers) {
    ui.press_key(WINDOW, key, modifiers);
}

#[test]
fn the_pointer_drags_the_divider_within_the_limits() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    let id = divider(&ui).unwrap();
    let frame = ui.absolute_frame(id);
    assert_eq!((frame.x, frame.width, frame.height), (218.0, 7.0, 500.0));
    assert_eq!(ui.widgets[&id].cursor, CursorKind::ResizeHorizontal);
    // Taken anywhere in its seven points, it goes as far as the pointer does.
    drag(&mut ui, 218.0, 298.0);
    assert_eq!(shown(&ui), (301.0, false));
    assert_eq!(told.take(), [(300.0, false)]);
    assert_eq!(ui.absolute_frame(id).x, 298.0, "it went along");
    drag(&mut ui, 300.0, 700.0);
    assert_eq!(shown(&ui).0, 401.0, "the sidebar's greatest size");
    drag(&mut ui, 400.0, 90.0);
    assert_eq!(shown(&ui), (151.0, false), "its least");
    // The content keeps its own least size.
    ui.resize(WINDOW, 601.0, 500.0);
    ui.resize(WINDOW, 560.0, 500.0);
    ui.resize(WINDOW, 602.0, 500.0);
    told.take();
    drag(&mut ui, 150.0, 590.0);
    assert_eq!(shown(&ui).0, 401.0);
}

#[test]
fn a_press_without_a_move_and_another_button_change_nothing() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    drag(&mut ui, 222.0, 222.0);
    ui.pointer_down(WINDOW, 220.0, 300.0, PointerButton::Secondary);
    ui.pointer_move(WINDOW, 300.0, 300.0);
    ui.pointer_up(WINDOW, 300.0, 300.0, PointerButton::Secondary);
    assert_eq!(shown(&ui), (221.0, false));
    assert_eq!(told.take(), []);
}

#[test]
fn a_drag_collapses_the_pane_and_drags_it_out_again() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    // In one drag, in and out.
    press(&mut ui, 220.0);
    ui.pointer_move(WINDOW, 60.0, 300.0);
    assert_eq!(shown(&ui), (0.0, true));
    ui.pointer_move(WINDOW, 180.0, 300.0);
    assert_eq!(shown(&ui), (181.0, false));
    ui.pointer_move(WINDOW, 20.0, 300.0);
    ui.pointer_up(WINDOW, 20.0, 300.0, PointerButton::Primary);
    assert_eq!(shown(&ui), (0.0, true));
    assert!(told.take().last().unwrap().1);
    // The divider stays at the edge, without its line, over the content.
    let edge = ui.absolute_frame(divider(&ui).unwrap());
    assert_eq!((edge.x, edge.width), (0.0, 5.0));
    let lines = ui.widgets.iter();
    let mut lines = lines.filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id));
    assert!(lines.next().is_none());
    drag(&mut ui, 1.0, 241.0);
    assert_eq!(shown(&ui), (241.0, false));
    assert_eq!(told.take().last(), Some(&(240.0, false)));
}

#[test]
fn escape_and_a_cancelled_drag_put_the_panes_back() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    let cancels: [fn(&mut HeadlessUi); 2] = [
        |ui| key(ui, Key::Escape, Modifiers::NONE),
        |ui| ui.pointer_cancel(),
    ];
    for cancel in cancels {
        for to in [300.0, 20.0] {
            let id = divider(&ui).unwrap();
            ui.focus(id);
            press(&mut ui, 220.0);
            ui.pointer_move(WINDOW, to, 300.0);
            assert_ne!(shown(&ui).0, 221.0);
            cancel(&mut ui);
            assert_eq!(shown(&ui), (221.0, false));
            assert_eq!(told.take().last(), Some(&(220.0, false)), "the app is told");
            // What the pointer does until the button is up is not the drag's.
            ui.pointer_move(WINDOW, 350.0, 300.0);
            ui.pointer_up(WINDOW, 350.0, 300.0, PointerButton::Primary);
            assert_eq!(shown(&ui), (221.0, false));
            assert_eq!(range(&ui).value, 220.0);
        }
    }
}

#[test]
fn the_keys_move_the_divider_and_collapse_the_pane() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    let inside = ui.find_by_test_id("inside").unwrap();
    ui.focus(inside);
    while ui.focused() != divider(&ui) {
        ui.tab(WINDOW, true);
        assert_ne!(ui.focused(), ui.find_by_test_id("content"), "it is before");
    }
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    for (pressed, modifiers, at) in [
        (Key::ArrowRight, none, 230.0),
        (Key::ArrowRight, shift, 231.0),
        (Key::ArrowLeft, none, 221.0),
        (Key::ArrowLeft, shift, 220.0),
        (Key::End, none, 400.0),
        (Key::ArrowRight, none, 400.0),
        (Key::Home, none, 150.0),
        (Key::ArrowLeft, none, 150.0),
        (Key::ArrowRight, none, 160.0),
    ] {
        key(&mut ui, pressed, modifiers);
        assert_eq!(shown(&ui), (at + 1.0, false), "{pressed:?} {modifiers:?}");
        assert_eq!(range(&ui).value, f64::from(at));
    }
    assert_eq!(told.take().len(), 7, "told of what changed");
    // Each way to collapse it and to show it again has the focus stay.
    for (hide, show) in [
        (Key::Enter, Key::Enter),
        (Key::Space, Key::Space),
        (Key::Enter, Key::ArrowRight),
    ] {
        key(&mut ui, hide, none);
        assert_eq!(shown(&ui), (0.0, true));
        assert_eq!(ui.focused(), divider(&ui));
        for nothing in [Key::ArrowLeft, Key::Home] {
            key(&mut ui, nothing, none);
            assert_eq!(shown(&ui), (0.0, true));
        }
        key(&mut ui, show, none);
        assert_eq!(shown(&ui), (161.0, false), "the size it had");
        assert_eq!(ui.focused(), divider(&ui));
    }
    // Tab goes on to the content.
    ui.tab(WINDOW, true);
    assert_eq!(ui.focused(), ui.find_by_test_id("content"));
}

#[test]
fn an_arrow_key_never_collapses_a_pane() {
    let content = || {
        let first = Pane::new(Text::new("first")).size(18.0).limits(12.0, 90.0);
        SplitView::new()
            .pane(first.collapsible())
            .pane(Pane::new(Text::new("second").test_id("content")))
            .test_id("split")
            .into()
    };
    let mut caps = headless_capabilities();
    caps.split_views = false;
    let window = Window::new("Split", content).size(800.0, 500.0);
    let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
    ui.focus(divider(&ui).unwrap());
    for _ in 0..2 {
        key(&mut ui, Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(range(&ui).text, "12 points");
    }
}

#[test]
fn return_is_the_default_buttons_where_the_pane_does_not_collapse() {
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let content = move || {
        let clicks = clicks.clone();
        let ok = Button::new("OK").on_click(move || clicks.set(clicks.get() + 1));
        SplitView::new()
            .pane(Pane::new(Text::new("first")).size(200.0))
            .pane(Pane::new(ok.role(ButtonRole::Default)))
            .test_id("split")
            .into()
    };
    let mut caps = headless_capabilities();
    caps.split_views = false;
    let window = Window::new("Split", content).size(800.0, 500.0);
    let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
    let id = divider(&ui).unwrap();
    assert_eq!(ui.widgets[&id].a11y_label.as_deref(), Some("Resize"));
    ui.focus(id);
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(counted.get(), 1);
}

#[test]
fn assistive_technology_reads_and_sets_the_size() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    let id = divider(&ui).unwrap();
    let w = &ui.widgets[&id];
    assert_eq!(w.a11y_role, Some(AccessibilityRole::Separator));
    assert_eq!(w.a11y_label.as_deref(), Some("Resize Sidebar"));
    let is = |value: f64, max: f64, text: &str| {
        AccessibilityRange::new(value, 0.0, max, 10.0).text(text)
    };
    assert_eq!(range(&ui), is(220.0, 400.0, "220 points"));
    ui.adjust_accessibility(id, 333.0);
    assert_eq!(shown(&ui), (334.0, false));
    assert_eq!(range(&ui), is(333.0, 400.0, "333 points"));
    ui.adjust_accessibility(id, 10.0);
    assert_eq!(shown(&ui), (0.0, true));
    assert_eq!(range(&ui), is(0.0, 400.0, "collapsed"));
    ui.adjust_accessibility(divider(&ui).unwrap(), 390.0);
    assert_eq!(told.take(), [(333.0, false), (333.0, true), (390.0, false)]);
    // The size shown, when there is no room for the one it has.
    ui.resize(WINDOW, 611.0, 500.0);
    assert_eq!(range(&ui), is(390.0, 400.0, "390 points"));
}

#[test]
fn the_size_read_is_the_one_shown() {
    let content = || {
        SplitView::new()
            .pane(
                Pane::new(Text::new("first"))
                    .size(390.0)
                    .limits(150.0, 400.0),
            )
            .pane(Pane::new(Text::new("second")).limits(200.0, f32::INFINITY))
            .test_id("split")
            .into()
    };
    let mut caps = headless_capabilities();
    caps.split_views = false;
    let window = Window::new("Split", content).size(800.0, 500.0);
    let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
    ui.resize(WINDOW, 501.0, 500.0);
    let id = divider(&ui).unwrap();
    let at = ui.absolute_frame(id).x + 2.0;
    let now = range(&ui);
    assert_eq!((now.value, now.min, now.max), (at.into(), 150.0, 300.0));
    ui.resize(WINDOW, 800.0, 500.0);
    assert_eq!(range(&ui).value, 390.0);
}

#[test]
fn the_app_has_its_own_words_for_assistive_technology() {
    let content = || {
        let mut strings = SplitStrings::default();
        strings.resize_pane = "{pane}: Breite".into();
        strings.size = "{size} Punkte".into();
        strings.collapsed = "eingeklappt".into();
        SplitView::new()
            .pane(Pane::new(Text::new("first")).label("Leiste").collapsible())
            .pane(Pane::new(Text::new("second")))
            .strings(strings)
            .test_id("split")
            .into()
    };
    let mut caps = headless_capabilities();
    caps.split_views = false;
    let window = Window::new("Split", content).size(800.0, 500.0);
    let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
    let id = divider(&ui).unwrap();
    assert_eq!(
        ui.widgets[&id].a11y_label.as_deref(),
        Some("Leiste: Breite")
    );
    assert_eq!(range(&ui).text, "240 Punkte");
    ui.focus(id);
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(range(&ui).text, "eingeklappt");
}

#[test]
fn a_drag_is_told_to_assistive_technology_at_its_end() {
    let mut ui = adjustable(&Told::default());
    press(&mut ui, 220.0);
    for to in [230.0, 240.0, 20.0, 260.0] {
        ui.pointer_move(WINDOW, to, 300.0);
        assert_eq!(range(&ui).value, 220.0);
    }
    ui.pointer_up(WINDOW, 260.0, 300.0, PointerButton::Primary);
    assert_eq!(range(&ui).value, 260.0);
}

#[test]
fn the_app_says_how_the_dividers_move() {
    let told = Told::default();
    let mut ui = split(SplitDividers::PointerOnly, &told, |_| {});
    let id = divider(&ui).unwrap();
    for _ in 0..4 {
        ui.tab(WINDOW, true);
        assert_ne!(ui.focused(), Some(id), "no Tab stop");
    }
    drag(&mut ui, 220.0, 300.0);
    ui.adjust_accessibility(id, 310.0);
    assert_eq!(shown(&ui).0, 311.0);
    assert_eq!(told.take().len(), 2);

    // A line, and the window's width still collapses the pane.
    let mut fixed = split(SplitDividers::Fixed, &told, |_| {});
    assert_eq!(divider(&fixed), None);
    assert_eq!(shown(&fixed), (221.0, false));
    fixed.resize(WINDOW, 500.0, 500.0);
    assert_eq!(shown(&fixed), (0.0, true));
    fixed.resize(WINDOW, 900.0, 500.0);
    assert_eq!(shown(&fixed), (221.0, false));

    // A backend that reports no pointer has the line too.
    let no_pointer = split(SplitDividers::Adjustable, &told, |c| {
        c.pointer_events = false
    });
    assert_eq!(divider(&no_pointer), None);
    assert_eq!(shown(&no_pointer), (221.0, false));
}

#[test]
fn a_pane_the_user_collapsed_stays_so_when_the_window_is_wide_again() {
    let mut ui = adjustable(&Told::default());
    // The window's width did it: the pane comes back.
    ui.resize(WINDOW, 500.0, 500.0);
    assert_eq!(shown(&ui), (0.0, true));
    assert!(divider(&ui).is_some(), "it can be dragged out");
    ui.resize(WINDOW, 800.0, 500.0);
    assert_eq!(shown(&ui), (221.0, false));
    // The width did it, and then the user had it shown and collapsed it.
    ui.resize(WINDOW, 500.0, 500.0);
    for hidden in [false, true] {
        let id = divider(&ui).unwrap();
        ui.focus(id);
        key(&mut ui, Key::Enter, Modifiers::NONE);
        assert_eq!(shown(&ui).1, hidden);
    }
    ui.resize(WINDOW, 800.0, 500.0);
    assert_eq!(shown(&ui), (0.0, true));
    key(&mut ui, Key::Enter, Modifiers::NONE);
    assert_eq!(shown(&ui), (221.0, false));
    // The user did, by the keys and by the pointer.
    for by_keys in [true, false] {
        if by_keys {
            let id = divider(&ui).unwrap();
            ui.focus(id);
            key(&mut ui, Key::Enter, Modifiers::NONE);
        } else {
            drag(&mut ui, 220.0, 10.0);
        }
        ui.resize(WINDOW, 500.0, 500.0);
        ui.resize(WINDOW, 800.0, 500.0);
        assert_eq!(shown(&ui), (0.0, true), "by the keys: {by_keys}");
        drag(&mut ui, 0.0, 220.0);
        assert_eq!(shown(&ui), (221.0, false));
    }
}

#[test]
fn only_two_points_before_the_line_are_the_dividers() {
    let told = Told::default();
    let mut ui = adjustable(&told);
    let end = ui.find_by_test_id("end").unwrap();
    let frame = ui.absolute_frame(end);
    assert_eq!(frame.x + frame.width, 220.0, "it ends at the line");
    let y = frame.y + 20.0;
    for (x, clicked) in [(217.9, 1), (218.1, 1), (219.9, 1), (200.0, 2)] {
        let hit = ui.pointer_down(WINDOW, x, y, PointerButton::Primary);
        ui.pointer_up(WINDOW, x, y, PointerButton::Primary);
        let wanted = if x < 218.0 { Some(end) } else { divider(&ui) };
        assert_eq!((hit, told.clicks.get()), (wanted, clicked), "at {x}");
    }
}

#[test]
fn three_panes_have_two_dividers() {
    let content = || {
        let pane = |name: &str| Pane::new(Text::new(name)).limits(100.0, 500.0);
        SplitView::new()
            .pane(pane("first").size(200.0).collapsible())
            .pane(pane("second").size(200.0).collapsible())
            // All of it takes presses.
            .pane(Pane::new(Surface::new().grow().on_click(|| ())).limits(100.0, 500.0))
            .test_id("split")
            .into()
    };
    let mut caps = headless_capabilities();
    caps.split_views = false;
    let window = Window::new("Split", content).size(800.0, 500.0);
    let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
    let at = |ui: &HeadlessUi, id: &str| {
        let frame = ui.absolute_frame(ui.find_by_test_id(id).expect(id));
        (frame.x, frame.width)
    };
    let drag = |ui: &mut HeadlessUi, from: f32, to: f32| {
        ui.pointer_down(WINDOW, from, 300.0, PointerButton::Primary);
        ui.pointer_move(WINDOW, to, 300.0);
        ui.pointer_up(WINDOW, to, 300.0, PointerButton::Primary);
    };
    let (first, second) = ("split-divider-0", "split-divider-1");
    assert_eq!(at(&ui, first), (198.0, 7.0));
    assert_eq!(at(&ui, second), (399.0, 7.0));
    drag(&mut ui, 200.0, 250.0);
    drag(&mut ui, 451.0, 551.0);
    drag(&mut ui, 551.0, 260.0);
    // The middle pane is collapsed: one line in the middle of its divider, and to
    // the right of that what brings the pane back. Neither lies over the other, whose
    // focus ring it would cut.
    assert_eq!(at(&ui, first), (248.0, 5.0));
    assert_eq!(at(&ui, second), (253.0, 5.0));
    drag(&mut ui, 250.0, 200.0);
    assert_eq!(at(&ui, first), (198.0, 5.0));
    drag(&mut ui, 205.0, 405.0);
    assert_eq!(at(&ui, first), (198.0, 7.0));
    assert_eq!(at(&ui, second), (399.0, 7.0));
    // Both are: one beside the other at the edge, and each brings its own pane back.
    drag(&mut ui, 401.0, 210.0);
    drag(&mut ui, 199.0, 10.0);
    assert_eq!(at(&ui, first), (0.0, 5.0));
    assert_eq!(at(&ui, second), (5.0, 5.0));
    for (x, divider) in [(2.0, first), (7.0, second)] {
        let hit = ui.pointer_down(WINDOW, x, 300.0, PointerButton::Primary);
        ui.pointer_up(WINDOW, x, 300.0, PointerButton::Primary);
        assert_eq!(hit, ui.find_by_test_id(divider), "over the third pane");
    }
    drag(&mut ui, 7.0, 157.0);
    assert_eq!(at(&ui, first), (0.0, 5.0));
    assert!(at(&ui, second).0 > 100.0);
    drag(&mut ui, 2.0, 152.0);
    assert!(at(&ui, first).0 > 100.0);
}

#[test]
fn a_native_split_view_gets_a_fixed_pane_with_its_size_as_both_limits() {
    for native in [true, false] {
        let width = signal(220.0);
        let content = move || {
            let split = move || {
                let sidebar = Pane::new(Text::new("first")).size(width.get());
                SplitView::new()
                    .pane(sidebar.limits(150.0, 400.0).collapsible())
                    .pane(Pane::new(Text::new("second").test_id("second")).limits(200.0, 900.0))
                    .collapse_below(400.0)
                    .dividers(SplitDividers::Fixed)
                    .into()
            };
            Dyn::new(split).into()
        };
        let mut caps = headless_capabilities();
        caps.split_views = native;
        let window = Window::new("Split", content).size(800.0, 500.0);
        let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
        let second = |ui: &HeadlessUi| ui.absolute_frame(ui.find_by_test_id("second").unwrap()).x;
        for (window, size, x) in [
            (800.0, 220.0, 221.0),
            (410.0, 220.0, 221.0),
            (390.0, 220.0, 0.0),
            (900.0, 220.0, 221.0),
            (900.0, 300.0, 301.0),
        ] {
            ui.resize(WINDOW, window, 500.0);
            width.set(size);
            ui.flush();
            assert_eq!(second(&ui), x, "native {native}, {window} wide");
            let split = ui
                .widgets
                .values()
                .find(|w| w.kind == WidgetKind::SplitView);
            assert_eq!(split.is_some(), native);
            if let Some(split) = split {
                let pane = split.chrome.split_panes[0];
                assert_eq!((pane.min, pane.max, pane.collapsible), (size, size, false));
                assert_eq!(split.chrome.split_panes[1].max, 900.0);
            }
            if native {
                let all = ui.widgets.iter();
                let mut all = all.filter(|(_, w)| w.kind == WidgetKind::SplitView);
                let id = *all.next().unwrap().0;
                for to in [20.0, 250.0] {
                    let _ = ui.drag_divider(id, 0, to);
                    assert_eq!(second(&ui), x, "{window} wide, dragged to {to}");
                }
            }
        }
    }
}
