//! WS-6 Phase D chrome: the header bar, window styles and insets, the
//! primary menu, toolbars and icons. Each case runs in both
//! configurations (libadwaita, and plain GTK with
//! `ALUMINIUM_GTK_ADWAITA=0` or `--no-default-features`) and asserts the
//! one it is in.

use crate::harness::Case;
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{FontWeight, Rect, SurfaceRole};
use aluminium_core::protocol::{
    Icon, ToolbarItemId, ToolbarItemKind, ToolbarPlacement, WindowInsets, WindowStyle,
};
use aluminium_core::view::{Pane, SafeArea, SplitDividers, SplitView, Toolbar, ToolbarItem};
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "a_popover_surface_looks_like_gtks_popover",
        a_popover_surface_looks_like_gtks_popover,
    ),
    (
        "backend_instances_leave_no_libadwaita_resources_behind",
        backend_instances_leave_no_libadwaita_resources_behind,
    ),
    (
        "the_header_bar_shows_the_title_and_subtitle",
        the_header_bar_shows_the_title_and_subtitle,
    ),
    (
        "a_full_size_window_reports_the_header_bar_once_and_runs_under_it",
        a_full_size_window_reports_the_header_bar_once_and_runs_under_it,
    ),
    (
        "a_plain_window_reports_no_insets_and_starts_below_the_band",
        a_plain_window_reports_no_insets_and_starts_below_the_band,
    ),
    (
        "toolbar_items_are_placed_in_the_header_bar_and_report",
        toolbar_items_are_placed_in_the_header_bar_and_report,
    ),
    (
        "a_checked_secondary_command_keeps_its_check_mark",
        a_checked_secondary_command_keeps_its_check_mark,
    ),
    (
        "a_focused_toolbar_button_takes_return_and_space",
        a_focused_toolbar_button_takes_return_and_space,
    ),
    (
        "app_menus_are_the_primary_menu_with_libadwaita",
        app_menus_are_the_primary_menu_with_libadwaita,
    ),
    (
        "every_icon_is_in_the_symbolic_icon_theme",
        every_icon_is_in_the_symbolic_icon_theme,
    ),
    (
        "a_semantic_icon_is_drawn_in_its_tint",
        a_semantic_icon_is_drawn_in_its_tint,
    ),
    (
        "surface_roles_paint_libadwaitas_surfaces",
        surface_roles_paint_libadwaitas_surfaces,
    ),
    (
        "font_weights_and_line_heights_are_drawn_as_measured",
        font_weights_and_line_heights_are_drawn_as_measured,
    ),
    (
        "split_view_dividers_drag_clamp_and_collapse_as_headless_does",
        split_view_dividers_drag_clamp_and_collapse_as_headless_does,
    ),
    (
        "a_fixed_divider_stays_and_the_window_still_resizes",
        a_fixed_divider_stays_and_the_window_still_resizes,
    ),
    (
        "layout_metrics_are_measured_from_libadwaitas_widgets",
        layout_metrics_are_measured_from_libadwaitas_widgets,
    ),
];

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(400);

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn by_test_id(app: App, test_id: &str) -> WidgetId {
    HeadlessUi::new(app)
        .find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no widget {test_id:?}"))
}

fn insets_reports(driver: &GtkTestDriver) -> Vec<WindowInsets> {
    driver
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::WindowInsetsChanged { insets, .. } => Some(*insets),
            _ => None,
        })
        .collect()
}

/// `widget`'s top-left in `relative_to`'s coordinates.
fn origin_in(widget: &gtk4::Widget, relative_to: &gtk4::Widget) -> (f32, f32) {
    let p = widget
        .compute_point(relative_to, &gtk4::graphene::Point::zero())
        .expect("same window");
    (p.x(), p.y())
}

fn type_name(widget: &gtk4::Widget) -> String {
    widget.type_().name().to_string()
}

/// The window style, subtitle and title reach the header bar: an
/// `AdwHeaderBar` with an `AdwWindowTitle`, or a `GtkHeaderBar` title bar.
fn the_header_bar_shows_the_title_and_subtitle() {
    let app = || {
        App::new().window(
            Window::new("Inbox", || Text::new("Body").into())
                .subtitle("3 unread")
                .style(WindowStyle::Unified)
                .size(360.0, 240.0),
        )
    };
    let driver = boot(app());
    assert!(driver.capabilities().window_styles);
    assert_eq!(driver.window_style(MAIN), Some(WindowStyle::Unified));
    assert_eq!(
        driver.window_titles(MAIN),
        Some(("Inbox".to_string(), "3 unread".to_string()))
    );
    let header = driver.header_bar(MAIN).expect("a header bar");
    assert!(header.is_mapped(), "the header bar is shown");
    let window = driver.window(MAIN).unwrap();
    if GtkTestDriver::uses_libadwaita() {
        assert_eq!(type_name(&header), "AdwHeaderBar");
        assert_eq!(type_name(window.upcast_ref()), "AdwApplicationWindow");
        assert_ne!(
            window.titlebar().as_ref(),
            Some(&header),
            "the header bar is content, not the title bar"
        );
    } else {
        assert_eq!(type_name(&header), "GtkHeaderBar");
        assert_eq!(window.titlebar().as_ref(), Some(&header), "the title bar");
    }
}

/// `FullSizeContent`: the content starts at the window's top edge, under
/// the header bar, and the header bar's height is reported as the top
/// inset exactly once while nothing changes; `SafeArea` pads by it.
fn a_full_size_window_reports_the_header_bar_once_and_runs_under_it() {
    let app = || {
        App::new().window(
            Window::new("Photos", || {
                SafeArea::new(Text::new("Below the band").test_id("text")).into()
            })
            .style(WindowStyle::FullSizeContent)
            .size(360.0, 240.0),
        )
    };
    let mut driver = boot(app());
    assert!(driver.capabilities().window_insets);
    let header = driver.header_bar(MAIN).unwrap();
    let root = driver.content_root(MAIN).unwrap();
    // The band's bottom edge, in the content's coordinates.
    let (_, header_top) = origin_in(&header, &root);
    let height = (header_top + header.height() as f32).round();
    assert!(height > 20.0, "a real header bar: {height}");
    assert_eq!(
        insets_reports(&driver),
        vec![WindowInsets::new(height, 0.0, 0.0)],
        "one report, of the header bar's height"
    );
    // The content runs under the band: its top is the header bar's.
    assert!(
        header_top.abs() <= 1.0,
        "the content starts at the band's top: {header_top}"
    );
    // The app padded by the inset.
    let text = by_test_id(app(), "text");
    let frame = driver.snapshot(text).unwrap().frame;
    assert_eq!(frame.y, height, "SafeArea pads by the reported inset");
    // Nothing changes: nothing more is reported.
    driver.clear_events();
    driver.pump(SETTLE);
    assert!(insets_reports(&driver).is_empty(), "{:?}", driver.events());
}

/// A plain window's content starts below its header bar and nothing is
/// reported.
fn a_plain_window_reports_no_insets_and_starts_below_the_band() {
    let driver =
        boot(App::new().window(Window::new("Plain", || Text::new("x").into()).size(300.0, 200.0)));
    assert!(insets_reports(&driver).is_empty(), "{:?}", driver.events());
    let header = driver.header_bar(MAIN).unwrap();
    let root = driver.content_root(MAIN).unwrap();
    let (_, y) = origin_in(&root, &header);
    assert!(
        y >= header.height() as f32 - 0.5,
        "the content is below the band: {y} < {}",
        header.height()
    );
    // And it has the size the app asked for.
    assert_eq!((root.width(), root.height()), (300, 200));
}

type Log = Rc<RefCell<Vec<String>>>;

fn toolbar_app(log: &Log, pinned: Signal<bool>) -> App {
    let log = log.clone();
    App::new().window(
        Window::new("Tools", || Text::new("x").into())
            // Wide enough for the core's composed toolbar (plain GTK),
            // whose trailing half holds four buttons and the 180 pt search
            // field: narrower, the core squeezes the field below GTK's
            // minimum (a core layout issue, reported).
            .size(960.0, 240.0)
            .toolbar(move || {
                let push = |what: &'static str| {
                    let log = log.clone();
                    move || log.borrow_mut().push(what.to_string())
                };
                let search_log = log.clone();
                Toolbar::new()
                    .item(
                        ToolbarItem::button("Sidebar")
                            .icon(Icon::Sidebar)
                            .placement(ToolbarPlacement::Navigation)
                            .on_action(push("sidebar")),
                    )
                    .item(
                        ToolbarItem::search("Find")
                            .placement(ToolbarPlacement::Search)
                            .on_change(move |text| {
                                search_log.borrow_mut().push(format!("search {text}"))
                            }),
                    )
                    .item(
                        ToolbarItem::button("Add")
                            .icon(Icon::Add)
                            .on_action(push("add")),
                    )
                    .item(
                        ToolbarItem::button("Pin")
                            .icon(Icon::Pin)
                            .checked(move || pinned.get())
                            .on_action({
                                let push = push("pin");
                                move || {
                                    push();
                                    pinned.set(!pinned.get());
                                }
                            }),
                    )
                    .item(
                        ToolbarItem::button("Locked")
                            .enabled(false)
                            .on_action(push("locked")),
                    )
                    .item(
                        ToolbarItem::button("Export")
                            .placement(ToolbarPlacement::Secondary)
                            .on_action(push("export")),
                    )
            }),
    )
}

/// Real Return and Space presses activate a focused header-bar toolbar
/// button: the window's key dispatch leaves native chrome its keys (it
/// used to consume plain Return, so nothing happened).
fn a_focused_toolbar_button_takes_return_and_space() {
    let log: Log = Rc::default();
    let mut driver = boot(toolbar_app(&log, signal(false)));
    let (_, add) = item_named(&driver, "Add");
    let add = add.expect("a header-bar button");
    assert!(add.grab_focus(), "the button takes focus");
    driver.pump(SETTLE);
    driver.key_press(MAIN, Key::Enter, Modifiers::NONE);
    driver.pump(SETTLE);
    driver.key_press(MAIN, Key::Space, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add", "add"]);
}

/// A checked command moved into the primary menu keeps its check mark:
/// its action has a boolean state, which follows the app's `checked`.
fn a_checked_secondary_command_keeps_its_check_mark() {
    let pinned = signal(false);
    let mut driver = boot(
        App::new().window(
            Window::new("Menu", || Text::new("x").into())
                .size(560.0, 240.0)
                .toolbar(move || {
                    Toolbar::new().item(
                        ToolbarItem::button("Pinned")
                            .placement(ToolbarPlacement::Secondary)
                            .checked(move || pinned.get())
                            .on_action(move || pinned.set(!pinned.get())),
                    )
                }),
        ),
    );
    let (pin, shown) = item_named(&driver, "Pinned");
    assert!(shown.is_none(), "in the primary menu");
    assert_eq!(driver.toolbar_item_checked(MAIN, pin), Some(false));
    driver.click_toolbar_item(MAIN, pin).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        driver.toolbar_item_checked(MAIN, pin),
        Some(true),
        "checked"
    );
    driver.click_toolbar_item(MAIN, pin).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_item_checked(MAIN, pin), Some(false));
}

fn item_named(driver: &GtkTestDriver, title: &str) -> (ToolbarItemId, Option<gtk4::Widget>) {
    driver
        .toolbar_widgets(MAIN)
        .into_iter()
        .find(|(item, _)| item.title == title)
        .map(|(item, widget)| (item.id, widget))
        .unwrap_or_else(|| panic!("no toolbar item {title:?}"))
}

/// The toolbar is native, in an `AdwHeaderBar` or, without libadwaita, a
/// `GtkHeaderBar`: navigation items at the header bar's start, primary
/// items at its end, the search field (a `GtkSearchEntry`) in the title's
/// place, secondary items in the primary menu. Clicks report
/// `ToolbarAction`, a disabled item reports nothing, a toggle follows the
/// app's state, typing reports `ToolbarSearchChanged`.
fn toolbar_items_are_placed_in_the_header_bar_and_report() {
    let log: Log = Rc::default();
    let pinned = Rc::new(Cell::new(None::<Signal<bool>>));
    let make = {
        let log = log.clone();
        let pinned = pinned.clone();
        move || {
            let signal = signal(false);
            pinned.set(Some(signal));
            toolbar_app(&log, signal)
        }
    };
    let mut driver = boot(make());
    assert!(driver.capabilities().toolbars);
    let header = driver.header_bar(MAIN).unwrap();
    let (sidebar, sidebar_w) = item_named(&driver, "Sidebar");
    let (add, add_w) = item_named(&driver, "Add");
    let (pin, pin_w) = item_named(&driver, "Pin");
    let (locked, _) = item_named(&driver, "Locked");
    let (export, export_w) = item_named(&driver, "Export");
    let (search, search_w) = driver
        .toolbar_widgets(MAIN)
        .into_iter()
        .find(|(item, _)| matches!(item.kind, ToolbarItemKind::Search { .. }))
        .map(|(item, widget)| (item.id, widget))
        .expect("the search item");
    let (sidebar_w, add_w, pin_w, search_w) = (
        sidebar_w.unwrap(),
        add_w.unwrap(),
        pin_w.unwrap(),
        search_w.unwrap(),
    );
    assert!(export_w.is_none(), "a secondary item is a menu entry");
    for w in [&sidebar_w, &add_w, &pin_w, &search_w] {
        assert!(
            w.is_ancestor(&header),
            "{} is in the header bar",
            type_name(w)
        );
        assert!(w.is_mapped());
    }
    // Start, centre, end.
    let x = |w: &gtk4::Widget| origin_in(w, &header).0;
    assert!(
        x(&sidebar_w) < x(&search_w),
        "navigation before the title area"
    );
    assert!(x(&search_w) < x(&add_w), "primary after the title area");
    assert!(x(&add_w) < x(&pin_w), "primary items in order");
    assert_eq!(type_name(&search_w), "GtkSearchEntry");
    assert_eq!(
        sidebar_w
            .downcast_ref::<gtk4::Button>()
            .unwrap()
            .icon_name()
            .as_deref(),
        Some("sidebar-show-symbolic")
    );
    // The secondary item is in the primary menu.
    let primary = driver.primary_menu(MAIN).expect("a primary menu");
    let model = primary.menu_model().unwrap();
    let section = model.item_link(0, "section").expect("a section");
    let label = section
        .item_attribute_value(0, "label", None)
        .and_then(|v| v.get::<String>());
    assert_eq!(label.as_deref(), Some("Export"));

    for item in [sidebar, add, locked, export, search] {
        driver.click_toolbar_item(MAIN, item).unwrap();
    }
    driver.pump(SETTLE);
    assert_eq!(
        *log.borrow(),
        ["sidebar", "add", "export"],
        "a disabled item reports nothing; Return in search has no action handler"
    );
    // The toggle follows the app: on, then off.
    let toggle = pin_w.downcast_ref::<gtk4::ToggleButton>().unwrap().clone();
    assert!(!toggle.is_active());
    driver.click_toolbar_item(MAIN, pin).unwrap();
    driver.pump(SETTLE);
    assert!(pinned.get().unwrap().get(), "the app saw the action");
    assert!(toggle.is_active(), "shown pressed");
    log.borrow_mut().clear();
    driver.type_in_toolbar_search(MAIN, search, "cats").unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["search cats"]);
}

/// With libadwaita there is no menu bar: the app's menus are the primary
/// menu's submenus, at the header bar's end. Plain GTK keeps the bar.
fn app_menus_are_the_primary_menu_with_libadwaita() {
    let driver = boot(
        App::new()
            .window(Window::new("Menus", || Text::new("x").into()).size(300.0, 200.0))
            .menu_bar(|| MenuBar::new().menu(Menu::standard_edit())),
    );
    let lines = driver.menu_bar_lines(MAIN).expect("the menus");
    assert_eq!(lines.first().map(String::as_str), Some("Edit"));
    let window = driver.window(MAIN).unwrap();
    let mut bars = Vec::new();
    let mut stack = vec![window.clone().upcast::<gtk4::Widget>()];
    while let Some(w) = stack.pop() {
        if w.is::<gtk4::PopoverMenuBar>() {
            bars.push(w.clone());
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    if GtkTestDriver::uses_libadwaita() {
        assert!(bars.is_empty(), "no menu bar under libadwaita");
        let primary = driver.primary_menu(MAIN).expect("a primary menu");
        assert!(primary.is_ancestor(&driver.header_bar(MAIN).unwrap()));
        assert_eq!(primary.icon_name().as_deref(), Some("open-menu-symbolic"));
    } else {
        assert_eq!(bars.len(), 1, "the menu bar");
        assert!(driver.primary_menu(MAIN).is_none());
    }
}

/// Every semantic icon maps to a symbolic icon the theme has.
fn every_icon_is_in_the_symbolic_icon_theme() {
    let driver = boot(App::new().window(Window::new("Icons", || Text::new("x").into())));
    assert!(driver.capabilities().icons);
    let theme = gtk4::IconTheme::for_display(&gtk4::gdk::Display::default().unwrap());
    let names = GtkTestDriver::symbolic_icon_names();
    assert!(names.len() >= 90, "every icon is mapped: {}", names.len());
    let missing: Vec<_> = names
        .iter()
        .filter(|(_, name)| !theme.has_icon(name))
        .collect();
    assert!(missing.is_empty(), "not in the icon theme: {missing:?}");
}

/// `Capabilities::icons`: a mounted semantic icon is the theme's symbolic
/// icon, drawn in its tint (the core skips its own fallback drawing, so an
/// unhandled `Prop::Icon` would leave the image blank).
fn a_semantic_icon_is_drawn_in_its_tint() {
    const RED: Rgba = Rgba::rgb(0xff, 0x00, 0x00);
    let app = || {
        App::new().window(
            Window::new("Icon", || {
                Row::new()
                    .padding(20.0)
                    .child(icon(Icon::Search).size(48.0).color(RED).test_id("search"))
                    .into()
            })
            .size(200.0, 120.0),
        )
    };
    let driver = boot(app());
    let id = by_test_id(app(), "search");
    let picture = driver
        .native_widget(id)
        .unwrap()
        .downcast::<gtk4::Picture>()
        .expect("an image");
    assert!(picture.paintable().is_some(), "the icon has a paintable");
    let capture = driver.capture(MAIN).unwrap();
    let mut red = 0;
    for y in 0..capture.height {
        for x in 0..capture.width {
            let p = capture.pixel(x, y).unwrap();
            if p.r > 200 && p.g < 60 && p.b < 60 {
                red += 1;
            }
        }
    }
    // A 48 pt magnifier's strokes cover a few hundred pixels.
    assert!(red > 100, "the icon is drawn in its tint: {red} red pixels");
}

fn split_app(log: &Log) -> App {
    let log = log.clone();
    App::new().window(
        Window::new("Split", move || {
            let log = log.clone();
            SplitView::new()
                .pane(
                    Pane::new(Text::new("Sidebar").test_id("side"))
                        .size(200.0)
                        .limits(120.0, 320.0)
                        .collapsible(),
                )
                .pane(Pane::new(Text::new("Content")).limits(200.0, f32::INFINITY))
                .on_change(move |change| {
                    log.borrow_mut()
                        .push(format!("{:?} {:?}", change.sizes, change.collapsed))
                })
                .test_id("split")
                .into()
        })
        .size(600.0, 300.0),
    )
}

/// Native dividers on the core's sizes: panes where the core lays them
/// out, a real drag reports `SplitChanged` clamped to the pane's limits,
/// a drag below half the minimum collapses the pane (hidden with its
/// widgets), each report as the headless reference makes it, and a window
/// too narrow shrinks the panes for display without a report.
fn split_view_dividers_drag_clamp_and_collapse_as_headless_does() {
    let log: Log = Rc::default();
    let reference: Log = Rc::default();
    let mut driver = boot(split_app(&log));
    let mut headless = HeadlessUi::new(split_app(&reference));
    assert!(driver.capabilities().split_views);
    let split = by_test_id(split_app(&Rc::default()), "split");
    let side = by_test_id(split_app(&Rc::default()), "side");
    let (panes, dividers) = driver.split_frames(split).expect("a native split view");
    assert_eq!(
        panes,
        vec![
            Some(Rect::new(0.0, 0.0, 200.0, 300.0)),
            Some(Rect::new(201.0, 0.0, 399.0, 300.0)),
        ]
    );
    let hit = dividers[0].expect("a divider");
    assert_eq!(hit.x + hit.width / 2.0, 200.5, "centred on the line");
    // Assistive technology finds the panes' widgets under the split view.
    let tree = driver.a11y_tree().expect("AT-SPI tree");
    assert_eq!(tree, headless.a11y_tree());
    assert!(tree.contains("  split-group"), "{tree}");
    assert!(tree.contains("    text \"Sidebar\""), "{tree}");
    // A real drag reports as it goes; where it ends is the headless
    // reference's answer for the same position.
    let mut ends = Vec::new();
    for position in [260.0, 500.0, 70.0, 40.0] {
        driver.drag_split_divider(split, 0, position).unwrap();
        driver.pump(SETTLE);
        headless.drag_divider(split, 0, position).unwrap();
        let native = log.borrow().last().cloned();
        let expected = reference.borrow().last().cloned();
        assert_eq!(native, expected, "dragged to {position}");
        ends.extend(native);
    }
    assert_eq!(
        ends,
        [
            "[260.0, 240.0] [false, false]",
            "[320.0, 240.0] [false, false]",
            "[120.0, 240.0] [false, false]",
            "[120.0, 240.0] [true, false]",
        ]
    );
    let (panes, _) = driver.split_frames(split).unwrap();
    assert_eq!(panes[0], None, "collapsed");
    assert_eq!(panes[1], Some(Rect::new(0.0, 0.0, 600.0, 300.0)));
    let side_widget = driver.native_widget(side).unwrap();
    assert!(!side_widget.is_mapped(), "its widgets are hidden with it");
    let tree = driver.a11y_tree().expect("AT-SPI tree");
    assert_eq!(tree, headless.a11y_tree());
    assert!(!tree.contains("Sidebar"), "{tree}");
    // Out again, then the window shrinks below the panes' sizes: shown
    // shrunk, nothing reported.
    driver.drag_split_divider(split, 0, 300.0).unwrap();
    driver.pump(SETTLE);
    assert!(side_widget.is_mapped());
    log.borrow_mut().clear();
    BackendTestDriver::resize_window(&mut driver, MAIN, 400.0, 300.0).unwrap();
    driver.pump(SETTLE);
    let (panes, _) = driver.split_frames(split).unwrap();
    let shown = panes[0].unwrap().width;
    assert!(
        (120.0..300.0).contains(&shown),
        "shrunk for display: {shown}"
    );
    assert!(log.borrow().is_empty(), "not reported: {:?}", log.borrow());
}

/// `SplitDividers::Fixed`: the user moves nothing, the window's size is the user's as
/// before, and the pane goes and comes with it and has the size that the app gives it.
fn a_fixed_divider_stays_and_the_window_still_resizes() {
    let width = signal(220.0);
    let app = App::new().window(
        Window::new("Fixed", move || {
            let split = move || {
                let sidebar = Pane::new(Text::new("sidebar")).size(width.get());
                SplitView::new()
                    .pane(sidebar.limits(150.0, 400.0).collapsible())
                    .pane(Pane::new(Text::new("content")).limits(200.0, f32::INFINITY))
                    .collapse_below(600.0)
                    .dividers(SplitDividers::Fixed)
                    .test_id("split")
                    .into()
            };
            Dyn::new(split).into()
        })
        .size(800.0, 300.0),
    );
    let mut driver = boot(app);
    let found = |driver: &GtkTestDriver| {
        let mut all = (1..100).map(WidgetId);
        all.find(|id| driver.split_frames(*id).is_some())
            .expect("a split view")
    };
    let first = |driver: &GtkTestDriver| {
        let (panes, _) = driver.split_frames(found(driver)).unwrap();
        panes[0].map_or(0.0, |pane| pane.width)
    };
    for to in [300.0, 40.0] {
        let split = found(&driver);
        let _ = driver.drag_split_divider(split, 0, to);
        driver.pump(SETTLE);
        assert_eq!(first(&driver), 220.0);
    }
    for (wide, size) in [
        (1000.0, 220.0),
        (640.0, 220.0),
        (500.0, 0.0),
        (900.0, 220.0),
    ] {
        BackendTestDriver::resize_window(&mut driver, MAIN, wide, 300.0).unwrap();
        driver.pump(SETTLE);
        assert_eq!(first(&driver), size, "{wide} wide");
    }
    width.set(300.0);
    driver.flush();
    driver.pump(SETTLE);
    assert_eq!(first(&driver), 300.0);
}

/// A label's numeric weight and line height reach Pango, and the frame the
/// core measured with the same attributes is the height GTK lays the
/// label out at (the production measurer, not the heuristic one).
fn font_weights_and_line_heights_are_drawn_as_measured() {
    let app = || {
        App::new().window(
            Window::new("Type", || {
                Column::new()
                    .padding(12.0)
                    .gap(8.0)
                    .child(Text::new("Regular\nlines").test_id("plain"))
                    .child(
                        Text::new("Semibold\nlines")
                            .weight(FontWeight::SEMIBOLD)
                            .line_height(1.5)
                            .test_id("styled"),
                    )
                    .into()
            })
            .size(300.0, 240.0),
        )
    };
    let mut driver = GtkTestDriver::new(app()).expect("GTK driver");
    driver.pump(SETTLE);
    let caps = driver.capabilities();
    assert!(caps.font_weights && caps.line_height);
    let plain = by_test_id(app(), "plain");
    let styled = by_test_id(app(), "styled");
    let label = |id| {
        driver
            .native_widget(id)
            .unwrap()
            .downcast::<gtk4::Label>()
            .expect("a label")
    };
    let attr = |id, kind: gtk4::pango::AttrType| {
        label(id)
            .attributes()
            .unwrap()
            .attributes()
            .into_iter()
            .find(|a| a.type_() == kind)
    };
    let weight = attr(styled, gtk4::pango::AttrType::Weight)
        .and_then(|a| a.downcast_ref::<gtk4::pango::AttrInt>().map(|i| i.value()));
    assert_eq!(weight, Some(600));
    let line = attr(styled, gtk4::pango::AttrType::LineHeight).and_then(|a| {
        a.downcast_ref::<gtk4::pango::AttrFloat>()
            .map(|f| f.value())
    });
    assert_eq!(line, Some(1.5));
    assert!(attr(plain, gtk4::pango::AttrType::LineHeight).is_none());
    for id in [plain, styled] {
        let frame = driver.snapshot(id).unwrap().frame;
        let (_, natural, _, _) = label(id).measure(gtk4::Orientation::Vertical, frame.width as i32);
        assert_eq!(frame.height, natural as f32, "{id}: measured as drawn");
    }
    let height = |id| driver.snapshot(id).unwrap().frame.height;
    assert!(
        height(styled) > height(plain) * 1.3,
        "1.5x lines are taller: {} vs {}",
        height(styled),
        height(plain)
    );
}

/// A named colour of the theme as GTK resolves it now.
fn theme_color(name: &str) -> Option<Rgba> {
    let label = gtk4::Label::new(None);
    #[allow(deprecated)]
    let c = label.style_context().lookup_color(name)?;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Rgba::new(
        byte(c.red()),
        byte(c.green()),
        byte(c.blue()),
        byte(c.alpha()),
    ))
}

const ROLES: [(SurfaceRole, &str); 6] = [
    (SurfaceRole::Group, "card_bg_color"),
    (SurfaceRole::Card, "card_bg_color"),
    (SurfaceRole::Sidebar, "sidebar_bg_color"),
    (SurfaceRole::Toolbar, "headerbar_bg_color"),
    (SurfaceRole::Popover, "popover_bg_color"),
    (SurfaceRole::Banner, ""),
];

/// With libadwaita each role is libadwaita's surface: its style class, and
/// the colour it paints in both appearances is the stylesheet's own for
/// that surface (a banner is a translucent accent). Without it the
/// capability is off and the core sends the theme's colours as props.
fn surface_roles_paint_libadwaitas_surfaces() {
    let app = || {
        App::new().window(
            Window::new("Roles", || {
                let mut row = Row::new().padding(10.0).gap(10.0);
                for (i, (role, _)) in ROLES.iter().enumerate() {
                    row = row.child(
                        Surface::new()
                            .role(*role)
                            .width(40.0)
                            .height(40.0)
                            .test_id(format!("role{i}")),
                    );
                }
                row.into()
            })
            .size(360.0, 80.0),
        )
    };
    let mut driver = boot(app());
    let ids: Vec<WidgetId> = (0..ROLES.len())
        .map(|i| by_test_id(app(), &format!("role{i}")))
        .collect();
    if !GtkTestDriver::uses_libadwaita() {
        assert!(!driver.capabilities().surface_roles, "plain GTK: off");
        let paint = driver.surface_paint(ids[0]).unwrap();
        assert!(
            paint.background.is_some(),
            "the core sent the theme's colours"
        );
        return;
    }
    assert!(driver.capabilities().surface_roles);
    for (id, class) in ids.iter().zip(["card", "card", "sidebar-pane"]) {
        assert!(
            driver.native_widget(*id).unwrap().has_css_class(class),
            "{class}"
        );
    }
    for appearance in [Appearance::Light, Appearance::Dark] {
        driver.simulate_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let capture = driver.capture(MAIN).unwrap();
        for (i, (role, color)) in ROLES.iter().enumerate() {
            let x = 10 + i * 50 + 20;
            let pixel = capture.pixel(x, 30).unwrap();
            if color.is_empty() {
                assert!(pixel.a > 0, "{role:?} paints: {pixel:?}");
                continue;
            }
            let want = theme_color(color).unwrap_or_else(|| panic!("libadwaita names {color}"));
            // A translucent colour (dark cards) is premultiplied in the
            // capture: compare its alpha, and opaque colours exactly.
            if want.a == 255 {
                assert_eq!(pixel, want, "{role:?} in {appearance:?}");
            } else {
                assert!(
                    pixel.a.abs_diff(want.a) <= 2,
                    "{role:?}: {pixel:?} vs {want:?}"
                );
            }
        }
    }
    driver.simulate_system_appearance(None);
}

// ---- layout metrics ---------------------------------------------------------

/// Each layout metric the backend gives the core is its source widget's
/// measurement (taken afresh here), and that measurement is libadwaita's
/// published spacing. Without libadwaita, GNOME's starting table.
fn layout_metrics_are_measured_from_libadwaitas_widgets() {
    use aluminium_core::theme::LayoutMetrics;
    let mut driver = GtkTestDriver::new(
        App::new().window(Window::new("Metrics", || Text::new("metrics").into())),
    )
    .expect("GTK driver");
    driver.pump(SETTLE);
    let metrics = driver.layout_metrics();
    if !GtkTestDriver::uses_libadwaita() {
        assert_eq!(metrics, LayoutMetrics::gnome());
    }
    #[cfg(feature = "libadwaita")]
    if GtkTestDriver::uses_libadwaita() {
        let s = GtkTestDriver::layout_metric_sources();
        // Right to left, the same widgets measure the same spaces (B sits
        // left of A in the header bar; a row's title inset is from its
        // right edge), never a negative one.
        gtk4::Widget::set_default_direction(gtk4::TextDirection::Rtl);
        let rtl = GtkTestDriver::layout_metric_sources();
        gtk4::Widget::set_default_direction(gtk4::TextDirection::Ltr);
        assert_eq!(rtl, s, "right to left measures as left to right");
        // (metric, given to the core, measured from its source, libadwaita's value)
        let rows = [
            (
                "window_margin: a preferences page's group inset",
                metrics.window_margin,
                s.window_margin,
                12.0,
            ),
            (
                "group: between preferences groups",
                metrics.group,
                s.group,
                24.0,
            ),
            (
                "section_header: a group's header to its list",
                metrics.section_header,
                s.section_header,
                12.0,
            ),
            (
                "button: between header bar buttons",
                metrics.button,
                s.button,
                6.0,
            ),
            (
                "row_inset_horizontal: an action row's title inset",
                metrics.row_inset_horizontal,
                s.row_inset_horizontal,
                14.0,
            ),
            (
                "row_inset_vertical: a tall action row's title inset",
                metrics.row_inset_vertical,
                s.row_inset_vertical,
                8.0,
            ),
            (
                "row_height_small: an action row's minimum",
                metrics.row_height_small,
                s.row_height,
                54.0,
            ),
            (
                "row_height_regular: an action row's minimum",
                metrics.row_height_regular,
                s.row_height,
                54.0,
            ),
            (
                "row_height_large: an action row's minimum",
                metrics.row_height_large,
                s.row_height,
                54.0,
            ),
            (
                "content_max_width: AdwClamp's maximum",
                metrics.content_max_width.unwrap_or(0.0),
                s.content_max_width,
                600.0,
            ),
            (
                "sidebar_width.min: AdwOverlaySplitView's",
                metrics.sidebar_width.min,
                s.sidebar_min,
                180.0,
            ),
            (
                "sidebar_width.max: AdwOverlaySplitView's",
                metrics.sidebar_width.max,
                s.sidebar_max,
                280.0,
            ),
            (
                "min_hit_target: a text button's minimum height",
                metrics.min_hit_target,
                s.min_hit_target,
                34.0,
            ),
        ];
        let mut wrong = Vec::new();
        for (name, given, measured, adwaita) in rows {
            if given != measured || measured != adwaita {
                wrong.push(format!(
                    "{name}: given {given}, measured {measured}, libadwaita {adwaita}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        let ideal = metrics.sidebar_width.ideal;
        assert!(
            (180.0..=280.0).contains(&ideal),
            "the ideal within the range: {ideal}"
        );
        let gnome = LayoutMetrics::gnome();
        assert_eq!(
            (metrics.control, metrics.related),
            (gnome.control, gnome.related),
            "HIG constants"
        );
    }
}

/// Three backend instances created and dropped in turn: the role rules
/// are on the display once, and no style-manager handler outlives its
/// instance (Astra round 2).
fn backend_instances_leave_no_libadwaita_resources_behind() {
    let (_, before) = GtkTestDriver::libadwaita_resources();
    for _ in 0..3 {
        let driver = boot(App::new().window(Window::new("Dispose", || Text::new("x").into())));
        let (providers, handlers) = GtkTestDriver::libadwaita_resources();
        if GtkTestDriver::uses_libadwaita() {
            assert_eq!(providers, 1, "the role rules, once per display");
            assert!(handlers > before, "the live instance's handlers");
        }
        drop(driver);
    }
    let (providers, handlers) = GtkTestDriver::libadwaita_resources();
    assert_eq!(handlers, before, "no handler outlives its instance");
    assert!(providers <= 1, "the role rules, once per display");
}

/// Pixels of a picture of a widget, premultiplied over `over`.
struct Picture {
    width: usize,
    pixels: Vec<[f32; 3]>,
}

/// GTK's own popover of `size` (arrowless, as a drop-down's list is), drawn
/// `margin` points in from the corner of a picture, over `over`.
fn real_popover(size: (i32, i32), margin: i32, over: f32) -> Picture {
    let window = gtk4::Window::builder()
        .default_width(400)
        .default_height(300)
        .build();
    let anchor = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    window.set_child(Some(&anchor));
    window.present();
    let popover = gtk4::Popover::builder()
        .has_arrow(false)
        .autohide(false)
        .build();
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    popover.set_child(Some(&content));
    popover.set_parent(&anchor);
    let contents = content.parent().expect("the popover's contents");
    popover.popup();
    let run = |ms: u64| {
        let until = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < until {
            gtk4::glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    run(300);
    let (_, natural, _, _) = contents.measure(gtk4::Orientation::Horizontal, -1);
    // Its hairline goes round the content, outside `size`.
    content.set_size_request(size.0 + 2 - natural, size.1 + 2 - natural);
    run(500);
    let bounds = contents.compute_bounds(&popover).expect("its contents");
    let (dx, dy) = (
        (margin - 1) as f32 - bounds.x(),
        (margin - 1) as f32 - bounds.y(),
    );
    let (width, height) = (size.0 + 2 * margin, size.1 + 2 * margin);
    let snapshot = gtk4::Snapshot::new();
    snapshot.translate(&gtk4::graphene::Point::new(dx, dy));
    gtk4::WidgetPaintable::new(Some(&popover)).snapshot(
        &snapshot,
        f64::from(popover.width()),
        f64::from(popover.height()),
    );
    let node = snapshot.to_node().expect("a drawing");
    let frame = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    let texture = popover
        .renderer()
        .expect("a renderer")
        .render_texture(&node, Some(&frame));
    let mut bytes = vec![0u8; (width * height * 4) as usize];
    let mut download = gtk4::gdk::TextureDownloader::new(&texture);
    download.set_format(gtk4::gdk::MemoryFormat::R8g8b8a8Premultiplied);
    let (data, stride) = download.download_bytes();
    for y in 0..height as usize {
        let row = y * width as usize * 4;
        bytes[row..row + width as usize * 4]
            .copy_from_slice(&data[y * stride..y * stride + width as usize * 4]);
    }
    popover.unparent();
    window.destroy();
    let pixels = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let rest = over * (1.0 - f32::from(p[3]) / 255.0);
            [0, 1, 2].map(|c| f32::from(p[c]) + rest)
        })
        .collect();
    Picture {
        width: width as usize,
        pixels,
    }
}

/// A popover-role surface looks like GTK's own popover in light and dark:
/// background, corner radius, border and the shadow around it, pixel by
/// pixel. (The contract's popover has no arrow: the core does not tell the
/// backend what it points at.)
fn a_popover_surface_looks_like_gtks_popover() {
    const SIZE: (i32, i32) = (160, 100);
    const MARGIN: i32 = 24;
    if !GtkTestDriver::uses_libadwaita() {
        return;
    }
    for (appearance, over) in [(Appearance::Light, 250u8), (Appearance::Dark, 36)] {
        let mut driver = boot(
            App::new().window(
                Window::new("Popover", move || {
                    Surface::new()
                        .grow()
                        .background(Rgba::rgb(over, over, over))
                        .padding(MARGIN as f32)
                        .child(
                            Surface::new()
                                .role(SurfaceRole::Popover)
                                .width(SIZE.0 as f32)
                                .height(SIZE.1 as f32),
                        )
                        .into()
                })
                .size(400.0, 300.0),
            ),
        );
        driver.simulate_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let ours = driver.capture(MAIN).expect("a capture");
        let real = real_popover(SIZE, MARGIN, f32::from(over));
        let height = real.pixels.len() / real.width;
        let (mut worst, mut off) = (0.0f32, 0);
        for y in 0..height {
            for x in 0..real.width {
                let want = real.pixels[y * real.width + x];
                let p = ours.pixel(x, y).expect("a pixel");
                let have = [p.r, p.g, p.b].map(f32::from);
                let d = (0..3)
                    .map(|c| (want[c] - have[c]).abs())
                    .fold(0.0, f32::max);
                worst = worst.max(d);
                off += usize::from(d > 2.0);
            }
        }
        assert_eq!(
            off, 0,
            "{appearance:?}: {off} pixels differ from GTK's popover, by up to {worst}"
        );
    }
}
