//! WS-4D2: the native sidebar layout. A split view at the window's root
//! with a sidebar or inspector pane is hosted in an
//! `NSSplitViewController`: full-height sidebar, AppKit's sidebar tracking
//! separator and title placement, `toggleSidebar:`, AppKit's divider
//! tracking, with the core still owning the sizes.

use std::cell::RefCell;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::{
    Icon, Pane, SplitChange, SplitView, Toolbar, ToolbarItem, ToolbarPlacement, WidgetKind,
    WindowId, WindowStyle,
};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSSplitViewController, NSSplitViewItem, NSSplitViewItemBehavior, NSView, NSWindowStyleMask,
    NSWindowTitleVisibility,
};
use objc2_foundation::{NSPoint, NSRect};

use super::common::{driver, find_text, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "sidebar::a_themed_shortcut_in_a_hosted_pane_answers",
        a_themed_shortcut_in_a_hosted_pane_answers,
    ),
    (
        "sidebar::a_split_views_accessibility_tree_is_the_headless_one_hosted_or_not",
        a_split_views_accessibility_tree_is_the_headless_one_hosted_or_not,
    ),
    (
        "sidebar::a_root_split_with_a_sidebar_gets_the_native_sidebar_layout",
        a_root_split_with_a_sidebar_gets_the_native_sidebar_layout,
    ),
    (
        "sidebar::the_hosted_sidebar_reports_drags_and_the_toggle_and_follows_the_core",
        the_hosted_sidebar_reports_drags_and_the_toggle_and_follows_the_core,
    ),
    (
        "sidebar::the_pointer_reaches_the_hosted_panes_through_the_root",
        the_pointer_reaches_the_hosted_panes_through_the_root,
    ),
    (
        "sidebar::a_split_losing_its_roles_goes_back_to_its_own_split_view",
        a_split_losing_its_roles_goes_back_to_its_own_split_view,
    ),
    (
        "sidebar::a_split_below_the_root_keeps_its_own_split_view",
        a_split_below_the_root_keeps_its_own_split_view,
    ),
    (
        "sidebar::an_inspector_pane_is_an_inspector_item",
        an_inspector_pane_is_an_inspector_item,
    ),
    (
        "sidebar::a_sidebar_that_starts_collapsed_shows_its_pane_when_it_expands",
        a_sidebar_that_starts_collapsed_shows_its_pane_when_it_expands,
    ),
    (
        "sidebar::a_window_resize_is_neither_reported_nor_saved",
        a_window_resize_is_neither_reported_nor_saved,
    ),
    (
        "sidebar::a_window_resize_keeps_three_panes_dividers",
        a_window_resize_keeps_three_panes_dividers,
    ),
    (
        "sidebar::a_fixed_pane_after_the_sidebar_keeps_its_exact_size",
        a_fixed_pane_after_the_sidebar_keeps_its_exact_size,
    ),
    (
        "sidebar::the_driver_says_when_a_hosted_divider_does_not_move",
        the_driver_says_when_a_hosted_divider_does_not_move,
    ),
    (
        "sidebar::a_split_pushed_down_by_a_heading_leaves_the_sidebar_layout",
        a_split_pushed_down_by_a_heading_leaves_the_sidebar_layout,
    ),
    (
        "sidebar::new_pane_roles_rebuild_the_sidebar_layout",
        new_pane_roles_rebuild_the_sidebar_layout,
    ),
    (
        "sidebar::closing_the_window_removes_the_layouts_observer",
        closing_the_window_removes_the_layouts_observer,
    ),
];

thread_local! {
    static CHANGES: RefCell<Vec<SplitChange>> = const { RefCell::new(Vec::new()) };
    static ROLES: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static TOGGLES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static HEADING: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static INSPECTOR: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
}

fn take_changes() -> Vec<SplitChange> {
    CHANGES.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

fn sidebar_toolbar() -> Toolbar {
    Toolbar::new()
        .item(
            ToolbarItem::button("Sidebar")
                .icon(Icon::Sidebar)
                .placement(ToolbarPlacement::Navigation)
                .on_action(|| TOGGLES.with(|t| t.set(t.get() + 1))),
        )
        .item(ToolbarItem::button("Add").icon(Icon::Add))
}

fn sidebar_split(sidebar_role: bool) -> SplitView {
    let mut sidebar = Pane::new(
        Column::new()
            .child(Button::new("Inbox").test_id("inbox"))
            .child(Text::new("sidebar")),
    )
    .size(220.0)
    .limits(150.0, 400.0)
    .collapsible();
    if sidebar_role {
        sidebar = sidebar.sidebar();
    }
    SplitView::new()
        .pane(sidebar)
        .pane(Pane::new(Text::new("content").test_id("content")).limits(200.0, f32::INFINITY))
        .collapse_below(600.0)
        .on_change(|c| CHANGES.with(|l| l.borrow_mut().push(c)))
        .test_id("split")
}

fn sidebar_app(style: WindowStyle) -> App {
    take_changes();
    App::new().window(
        Window::new("Mailboxes", || sidebar_split(true).into())
            .style(style)
            .size(800.0, 500.0)
            .toolbar(sidebar_toolbar),
    )
}

fn sidebar_item(driver: &MacosTestDriver) -> aluminium_core::protocol::ToolbarItemId {
    driver
        .toolbar_model(WindowId(1))
        .iter()
        .find(|i| i.title == "Sidebar")
        .map(|i| i.id)
        .expect("the sidebar toggle")
}

/// The widget whose native view has this accessibility identifier.
fn by_test_id(driver: &MacosTestDriver, test_id: &str) -> aluminium_core::WidgetId {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| {
            driver.view(id).is_some_and(|v| {
                objc2_app_kit::NSAccessibility::accessibilityIdentifier(&*v)
                    .is_some_and(|i| i.to_string() == test_id)
            })
        })
        .unwrap_or_else(|| panic!("no native widget with test id {test_id:?}"))
}

fn controller(driver: &MacosTestDriver) -> Retained<NSSplitViewController> {
    driver
        .sidebar_controller(WindowId(1))
        .expect("the root split view is hosted in an NSSplitViewController")
}

fn items(controller: &NSSplitViewController) -> Vec<Retained<NSSplitViewItem>> {
    controller.splitViewItems().iter().collect()
}

/// `view`'s frame in window coordinates (y up).
fn in_window(view: &NSView) -> NSRect {
    view.convertRect_toView(view.bounds(), None)
}

/// Pump until `done` (AppKit's collapse animation runs longer under load),
/// for at most three seconds.
fn settle_until(driver: &mut MacosTestDriver, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !done() && std::time::Instant::now() < until {
        driver.pump(std::time::Duration::from_millis(50));
    }
    driver.pump(SETTLE);
}

fn item_view(item: &NSSplitViewItem) -> Retained<NSView> {
    item.viewController(MainThreadMarker::new().unwrap()).view()
}

/// Item `i`'s slot, the arranged view the controller's split view sizes,
/// in window coordinates. Its view lies inside: the whole slot, or (a
/// sidebar on macOS 26) inset in it, floating.
fn slot(controller: &NSSplitViewController, i: usize) -> NSRect {
    let slot = in_window(&controller.splitView().arrangedSubviews().objectAtIndex(i));
    let view = in_window(&item_view(&controller.splitViewItems().objectAtIndex(i)));
    let inside = view.origin.x >= slot.origin.x
        && view.origin.y >= slot.origin.y
        && view.origin.x + view.size.width <= slot.origin.x + slot.size.width
        && view.origin.y + view.size.height <= slot.origin.y + slot.size.height;
    assert!(
        inside,
        "item {i}'s view {view:?} is outside its slot {slot:?}"
    );
    slot
}

fn a_root_split_with_a_sidebar_gets_the_native_sidebar_layout() {
    let mut driver = driver(sidebar_app(WindowStyle::Unified));
    let window = WindowId(1);
    let native = make_key(&mut driver, window);
    driver.pump(SETTLE);
    let controller = controller(&driver);
    let items = items(&controller);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].behavior(), NSSplitViewItemBehavior::Sidebar);
    assert_eq!(items[1].behavior(), NSSplitViewItemBehavior::Default);
    assert!(items[0].allowsFullHeightLayout());

    // The sidebar runs the window's full height, under the title bar...
    assert!(native
        .styleMask()
        .contains(NSWindowStyleMask::FullSizeContentView));
    let content = native.contentView().unwrap().frame();
    let sidebar = slot(&controller, 0);
    assert_eq!(sidebar.origin.y, 0.0);
    assert_eq!(sidebar.size.height, content.size.height, "full height");
    assert_eq!(sidebar.size.width, 220.0);

    // ...while the core still lays out below it, at the size it asked for.
    let layout = native.contentLayoutRect();
    let snapshot = driver.window_snapshot(window).unwrap();
    assert_eq!(
        (snapshot.width, snapshot.height),
        (800.0, 500.0),
        "the content area the core lays out in"
    );
    assert_eq!(layout.size.height, 500.0);
    let root = driver.root_view(window).unwrap();
    assert_eq!(
        in_window(&root),
        layout,
        "the root is the content layout area"
    );
    let split = only(&driver, WidgetKind::SplitView);
    let panes = driver.split_panes(split);
    let sidebar_pane = in_window(&panes[0]);
    assert_eq!(
        sidebar_pane.origin.y + sidebar_pane.size.height,
        layout.origin.y + layout.size.height,
        "the sidebar's widgets start below the toolbar"
    );
    assert_eq!(
        sidebar_pane.size,
        objc2_foundation::NSSize::new(220.0, 500.0)
    );
    let content_pane = in_window(&panes[1]);
    assert_eq!(content_pane.origin.x, 221.0, "after the 1 pt divider");
    assert_eq!(content_pane.size.width, 800.0 - 221.0);

    // AppKit's sidebar tracking separator, after the toggle; the title
    // stays (AppKit places it past the separator).
    let order = driver.toolbar_order(window);
    assert_eq!(
        order[..2],
        [
            format!("aluminium.item.{}", sidebar_item(&driver).0),
            "NSToolbarSidebarTrackingSeparatorItemIdentifier".to_string()
        ],
        "{order:?}"
    );
    assert!(!order.iter().any(|o| o == "aluminium.tracking-separator"));
    assert_eq!(native.titleVisibility(), NSWindowTitleVisibility::Visible);
}

fn the_hosted_sidebar_reports_drags_and_the_toggle_and_follows_the_core() {
    let mut driver = driver(sidebar_app(WindowStyle::Unified));
    let window = WindowId(1);
    make_key(&mut driver, window);
    driver.pump(SETTLE);
    let controller = controller(&driver);
    let items = items(&controller);
    let split = only(&driver, WidgetKind::SplitView);
    take_changes();

    // A drag on AppKit's divider, through the driver (as AppKit's own
    // tracking moves it): the core hears it and lays the panes out to
    // match.
    driver.drag_split_divider(split, 0, 300.0).unwrap();
    driver.pump(SETTLE);
    let last = take_changes().pop().expect("the drag is reported");
    assert_eq!(last.sizes[0], 300.0);
    assert_eq!(slot(&controller, 0).size.width, 300.0);
    let panes = driver.split_panes(split);
    assert_eq!(panes[0].frame().size.width, 300.0);
    assert_eq!(in_window(&panes[1]).origin.x, 301.0);

    // The toolbar's sidebar toggle collapses the sidebar with AppKit's
    // animation, and the core hears it.
    let toggle = sidebar_item(&driver);
    driver.click_toolbar_item(window, toggle).unwrap();
    settle_until(&mut driver, || {
        items[0].isCollapsed()
            && CHANGES.with(|c| c.borrow().last().is_some_and(|c| c.collapsed[0]))
    });
    assert!(items[0].isCollapsed(), "toggleSidebar: collapsed it");
    let changes = take_changes();
    assert!(
        changes.last().is_some_and(|c| c.collapsed[0]),
        "the collapse is reported: {changes:?}"
    );
    // Toggled back: the width it had. (Not straight away: the toolbar
    // re-lays out its items as the sidebar goes, and AppKit's collapse
    // animation finishes, setting the item collapsed, a while after the
    // frames stop moving; a toggle before that is undone.)
    driver.pump(std::time::Duration::from_millis(1500));
    driver.click_toolbar_item(window, toggle).unwrap();
    settle_until(&mut driver, || {
        !items[0].isCollapsed()
            && controller
                .splitView()
                .arrangedSubviews()
                .objectAtIndex(0)
                .frame()
                .size
                .width
                == 300.0
            && CHANGES.with(|c| c.borrow().last().is_some_and(|c| !c.collapsed[0]))
    });
    assert!(
        !items[0].isCollapsed(),
        "toggled back ({} toolbar actions)",
        TOGGLES.with(|t| t.get())
    );
    let changes = take_changes();
    let last = changes.last().expect("the expansion is reported");
    assert!(!last.collapsed[0]);
    assert_eq!(last.sizes[0], 300.0);
    assert_eq!(slot(&controller, 0).size.width, 300.0);

    // The core's own collapse (`collapse_below`) reaches the item.
    driver.resize_window(window, 500.0, 500.0).unwrap();
    settle_until(&mut driver, || items[0].isCollapsed());
    assert!(items[0].isCollapsed(), "collapsed below 600 pt");
    driver.resize_window(window, 800.0, 500.0).unwrap();
    settle_until(&mut driver, || {
        !items[0].isCollapsed()
            && controller
                .splitView()
                .arrangedSubviews()
                .objectAtIndex(0)
                .frame()
                .size
                .width
                == 300.0
    });
    assert!(!items[0].isCollapsed(), "expanded again");
    assert_eq!(slot(&controller, 0).size.width, 300.0);
    let snapshot = driver.window_snapshot(window).unwrap();
    assert_eq!((snapshot.width, snapshot.height), (800.0, 500.0));
}

fn the_pointer_reaches_the_hosted_panes_through_the_root() {
    let mut driver = driver(sidebar_app(WindowStyle::Unified));
    let window = WindowId(1);
    let native = make_key(&mut driver, window);
    driver.pump(SETTLE);
    let content = native.contentView().unwrap();
    // SAFETY: a plain property read.
    let frame_view = unsafe { content.superview() }.unwrap();
    let hit = |view: &NSView| {
        let b = view.bounds();
        let centre = view.convertPoint_toView(
            NSPoint::new(b.size.width / 2.0, b.size.height / 2.0),
            Some(&frame_view),
        );
        content.hitTest(centre)
    };
    let inbox = driver.view(by_test_id(&driver, "inbox")).unwrap();
    let got = hit(&inbox).expect("something is hit");
    assert!(
        got.isDescendantOf(&inbox),
        "the button in the sidebar takes the click, not the root over it: {got:?}"
    );
    // An empty spot of the content pane goes to the pane, not the root.
    let root = driver.root_view(window).unwrap();
    let split = only(&driver, WidgetKind::SplitView);
    let panes = driver.split_panes(split);
    let point = panes[1].convertPoint_toView(NSPoint::new(300.0, 400.0), Some(&frame_view));
    let got = content.hitTest(point).expect("something is hit");
    assert!(
        !std::ptr::eq(&*got, &*root),
        "the root lets the pointer through"
    );
}

fn roles_app() -> App {
    take_changes();
    App::new().window(
        Window::new("Main", || {
            let on = signal(true);
            ROLES.with(|s| *s.borrow_mut() = Some(on));
            aluminium_core::view::Dyn::new(move || sidebar_split(on.get()).into()).into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 500.0)
        .toolbar(sidebar_toolbar),
    )
}

fn a_split_losing_its_roles_goes_back_to_its_own_split_view() {
    let mut driver = driver(roles_app());
    let window = WindowId(1);
    let native = make_key(&mut driver, window);
    driver.pump(SETTLE);
    let controller = driver
        .sidebar_controller(window)
        .expect("hosted while the panes have roles");
    let root = driver.root_view(window).unwrap();
    let split = only(&driver, WidgetKind::SplitView);
    let hosted = in_window(&driver.split_panes(split)[0]);
    let sidebar = slot(&controller, 0);
    assert_eq!(
        (hosted.origin.x, hosted.size.width, sidebar.size.width),
        (0.0, 220.0, 220.0),
        "hosted: the sidebar's container {hosted:?} fills its slot {sidebar:?}"
    );

    ROLES.with(|s| s.borrow().unwrap().set(false));
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert!(driver.sidebar_controller(window).is_none(), "unhosted");
    assert!(native.contentViewController().is_none());
    assert!(
        std::ptr::eq(&*native.contentView().unwrap(), &*root),
        "the root is the content view again"
    );
    assert!(!native
        .styleMask()
        .contains(NSWindowStyleMask::FullSizeContentView));
    let snapshot = driver.window_snapshot(window).unwrap();
    assert_eq!((snapshot.width, snapshot.height), (800.0, 500.0));
    let split_view = driver.view(split).unwrap();
    let panes = driver.split_panes(split);
    assert!(panes.iter().all(|p| {
        // SAFETY: a plain property read.
        unsafe { p.superview() }.is_some_and(|s| std::ptr::eq(&*s, &*split_view))
    }));
    assert_eq!(panes[0].frame().size.width, 220.0);
    let order = driver.toolbar_order(window);
    assert!(
        order.iter().any(|o| o == "aluminium.tracking-separator"),
        "our own separator again: {order:?}"
    );
    assert_eq!(native.titleVisibility(), NSWindowTitleVisibility::Hidden);

    // And back.
    ROLES.with(|s| s.borrow().unwrap().set(true));
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert!(driver.sidebar_controller(window).is_some(), "hosted again");
    let snapshot = driver.window_snapshot(window).unwrap();
    assert_eq!((snapshot.width, snapshot.height), (800.0, 500.0));
}

fn a_split_below_the_root_keeps_its_own_split_view() {
    let app = App::new().window(
        Window::new("Main", || {
            Column::new()
                .child(Text::new("A header above the split"))
                .child(sidebar_split(true))
                .into()
        })
        .size(800.0, 500.0),
    );
    let mut driver = driver(app);
    driver.pump(SETTLE);
    assert!(driver.sidebar_controller(WindowId(1)).is_none());
    let native = driver.window(WindowId(1)).unwrap();
    assert!(!native
        .styleMask()
        .contains(NSWindowStyleMask::FullSizeContentView));
}

fn an_inspector_pane_is_an_inspector_item() {
    let app = App::new().window(
        Window::new("Main", || {
            SplitView::new()
                .pane(Pane::new(Text::new("sidebar")).size(200.0).sidebar())
                .pane(Pane::new(Text::new("content")).size(400.0))
                .pane(Pane::new(Text::new("inspector")).inspector())
                .into()
        })
        .style(WindowStyle::Unified)
        .size(900.0, 500.0),
    );
    let mut driver = driver(app);
    driver.pump(SETTLE);
    let controller = controller(&driver);
    let items = items(&controller);
    assert_eq!(
        items.iter().map(|i| i.behavior()).collect::<Vec<_>>(),
        [
            NSSplitViewItemBehavior::Sidebar,
            NSSplitViewItemBehavior::Default,
            NSSplitViewItemBehavior::Inspector
        ]
    );
    // The core's geometry: each pane after a 1 pt divider, the
    // inspector taking the rest.
    let split = only(&driver, WidgetKind::SplitView);
    let panes: Vec<(f64, f64)> = driver
        .split_panes(split)
        .iter()
        .map(|p| {
            let f = in_window(p);
            (f.origin.x, f.size.width)
        })
        .collect();
    assert_eq!(panes, [(0.0, 200.0), (201.0, 400.0), (602.0, 298.0)]);
}

/// Keyboard dispatch walks the panes in document order, hosted or not: a
/// themed button (a clickable surface with a shortcut) in the hosted
/// sidebar answers its key equivalent.
fn a_themed_shortcut_in_a_hosted_pane_answers() {
    let app = App::new().window(
        Window::new("Mailboxes", || {
            let saves = signal(0);
            SplitView::new()
                .pane(
                    Pane::new(
                        Surface::new()
                            .on_click(move || saves.set(saves.get() + 1))
                            .child(Text::new("Save")),
                    )
                    .size(220.0)
                    .sidebar(),
                )
                .pane(Pane::new(Text::dynamic(move || {
                    format!("Saves: {}", saves.get())
                })))
                .into()
        })
        .size(800.0, 500.0),
    );
    let mut driver = driver(app);
    make_key(&mut driver, WindowId(1));
    assert!(driver.sidebar_controller(WindowId(1)).is_some(), "hosted");
    let surface = only(&driver, WidgetKind::Surface);
    driver.apply(vec![aluminium_core::protocol::Mutation::SetProp {
        id: surface,
        prop: aluminium_core::protocol::Prop::KeyEquivalent(aluminium_core::Shortcut::primary('s')),
    }]);
    driver
        .key_press(
            WindowId(1),
            aluminium_core::Key::Character('s'),
            aluminium_core::Modifiers::META,
        )
        .unwrap();
    driver.pump(SETTLE);
    find_text(&driver, "Saves: 1");
}

/// The accessibility tree lists a split view's panes under it, as the
/// headless reference does, whether its panes are in the split view or
/// hosted in the window's sidebar layout.
fn a_split_views_accessibility_tree_is_the_headless_one_hosted_or_not() {
    for roles in [false, true] {
        let app = || {
            App::new().window(
                Window::new("Mailboxes", move || sidebar_split(roles).into()).size(800.0, 500.0),
            )
        };
        let mut native = driver(app());
        native.pump(SETTLE);
        assert_eq!(native.sidebar_controller(WindowId(1)).is_some(), roles);
        let expected = aluminium_core::headless::HeadlessUi::new(app()).a11y_tree();
        let actual = native.a11y_tree();
        assert_eq!(
            actual, expected,
            "roles {roles}\n--- native ---\n{actual}\n--- headless ---\n{expected}"
        );
    }
}

/// A sidebar collapsed from the start (a narrow window, `collapse_below`)
/// shows its widgets once it expands: hosting does not carry over the
/// plain split view's hiding of a collapsed pane.
fn a_sidebar_that_starts_collapsed_shows_its_pane_when_it_expands() {
    take_changes();
    let app = App::new().window(
        Window::new("Mailboxes", || sidebar_split(true).into())
            .style(WindowStyle::Unified)
            .size(500.0, 500.0),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    driver.pump(SETTLE);
    let controller = controller(&driver);
    let items = items(&controller);
    assert!(items[0].isCollapsed(), "collapsed below 600 pt");

    driver.resize_window(window, 800.0, 500.0).unwrap();
    settle_until(&mut driver, || {
        !items[0].isCollapsed() && slot(&controller, 0).size.width == 220.0
    });
    assert!(!items[0].isCollapsed(), "expanded at 800 pt");
    let split = only(&driver, WidgetKind::SplitView);
    let container = driver.split_panes(split)[0].clone();
    assert!(
        container.isDescendantOf(&item_view(&items[0])),
        "the sidebar's widgets are hosted in its item"
    );
    let frame = in_window(&container);
    assert_eq!(frame.size.width, 220.0, "{frame:?}");
    assert!(frame.size.height > 0.0, "{frame:?}");
    assert!(
        !container.isHiddenOrHasHiddenAncestor(),
        "the sidebar's widgets are not hidden"
    );
    let inbox = driver.view(by_test_id(&driver, "inbox")).unwrap();
    assert!(!inbox.isHiddenOrHasHiddenAncestor());
}

const AUTOSAVE: &str = "sidebar-test";

fn autosaved_app() -> App {
    take_changes();
    App::new().window(
        Window::new("Mailboxes", || {
            SplitView::new()
                .pane(
                    Pane::new(Text::new("sidebar"))
                        .size(220.0)
                        .limits(150.0, 400.0)
                        .sidebar(),
                )
                .pane(Pane::new(Text::new("content")).limits(200.0, f32::INFINITY))
                .on_change(|c| CHANGES.with(|l| l.borrow_mut().push(c)))
                .autosave(AUTOSAVE)
                .into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 500.0),
    )
}

/// A narrower window squeezes the hosted sidebar for display only (the
/// contract's clamp): the core is not told and the autosave keeps the
/// size the user dragged, which comes back as the window grows.
fn a_window_resize_is_neither_reported_nor_saved() {
    MacosTestDriver::forget_split_positions(AUTOSAVE);
    let window = WindowId(1);
    {
        let mut driver = driver(autosaved_app());
        driver.pump(SETTLE);
        let controller = controller(&driver);
        let split = only(&driver, WidgetKind::SplitView);
        driver.drag_split_divider(split, 0, 300.0).unwrap();
        driver.pump(SETTLE);
        let last = take_changes().pop().expect("the drag is reported");
        assert_eq!(last.sizes[0], 300.0);

        driver.resize_window(window, 420.0, 500.0).unwrap();
        driver.pump(SETTLE);
        assert!(
            slot(&controller, 0).size.width < 300.0,
            "squeezed to fit: {:?}",
            slot(&controller, 0)
        );
        let changes = take_changes();
        assert!(changes.is_empty(), "the squeeze is reported: {changes:?}");

        driver.resize_window(window, 800.0, 500.0).unwrap();
        settle_until(&mut driver, || slot(&controller, 0).size.width == 300.0);
        assert_eq!(slot(&controller, 0).size.width, 300.0, "back as it grows");
        let changes = take_changes();
        assert!(changes.is_empty(), "the growth is reported: {changes:?}");
    }
    let mut driver = driver(autosaved_app());
    driver.pump(SETTLE);
    let restored = slot(&controller(&driver), 0).size.width;
    MacosTestDriver::forget_split_positions(AUTOSAVE);
    assert_eq!(restored, 300.0, "the autosave keeps the dragged size");
}

/// A pane after the first gets the size the core gave it, its limits
/// included: the divider's point is not taken out of it.
fn a_fixed_pane_after_the_sidebar_keeps_its_exact_size() {
    let app = App::new().window(
        Window::new("Mailboxes", || {
            SplitView::new()
                .pane(Pane::new(Text::new("sidebar")).size(200.0).sidebar())
                .pane(
                    Pane::new(Text::new("list"))
                        .size(400.0)
                        .limits(400.0, 400.0),
                )
                .pane(Pane::new(Text::new("content")))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(900.0, 500.0),
    );
    let mut driver = driver(app);
    driver.pump(SETTLE);
    assert!(driver.sidebar_controller(WindowId(1)).is_some(), "hosted");
    let split = only(&driver, WidgetKind::SplitView);
    let widths: Vec<(f64, f64)> = driver
        .split_panes(split)
        .iter()
        .map(|p| {
            let f = in_window(p);
            (f.origin.x, f.size.width)
        })
        .collect();
    assert_eq!(
        widths,
        vec![(0.0, 200.0), (201.0, 400.0), (602.0, 298.0)],
        "each pane at its size, a 1 pt divider after each but the last"
    );
    // The sidebar's divider moves, the fixed pane after it.
    driver.drag_split_divider(split, 0, 250.0).unwrap();
    driver.pump(SETTLE);
    let after: Vec<f64> = driver
        .split_panes(split)
        .iter()
        .map(|p| in_window(p).origin.x)
        .collect();
    assert_eq!(after, vec![0.0, 251.0, 652.0]);
}

/// `drag_split_divider` on a hosted divider that cannot move (a fixed
/// sidebar) is an error, not a silent success.
fn the_driver_says_when_a_hosted_divider_does_not_move() {
    take_changes();
    let app = App::new().window(
        Window::new("Mailboxes", || {
            SplitView::new()
                .pane(
                    Pane::new(Text::new("sidebar"))
                        .size(220.0)
                        .limits(220.0, 220.0)
                        .sidebar(),
                )
                .pane(Pane::new(Text::new("content")))
                .on_change(|c| CHANGES.with(|l| l.borrow_mut().push(c)))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 500.0),
    );
    let mut driver = driver(app);
    driver.pump(SETTLE);
    let controller = controller(&driver);
    let split = only(&driver, WidgetKind::SplitView);
    let moved = driver.drag_split_divider(split, 0, 300.0);
    driver.pump(SETTLE);
    assert!(moved.is_err(), "a divider that cannot move: {moved:?}");
    assert_eq!(slot(&controller, 0).size.width, 220.0);
    assert!(take_changes().is_empty());
}

/// A heading appearing above the hosted split view moves it off the
/// window's top: it no longer fills the window, so it goes back to its own
/// split view, and comes back to the sidebar layout with the heading gone.
fn a_split_pushed_down_by_a_heading_leaves_the_sidebar_layout() {
    take_changes();
    let app = App::new().window(
        Window::new("Mailboxes", || {
            let heading = signal(false);
            HEADING.with(|s| *s.borrow_mut() = Some(heading));
            Column::new()
                .child(aluminium_core::view::Dyn::new(move || {
                    if heading.get() {
                        Text::new("Heading").into()
                    } else {
                        Column::new().into()
                    }
                }))
                .child(sidebar_split(true))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 500.0),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    driver.pump(SETTLE);
    assert!(driver.sidebar_controller(window).is_some(), "hosted");
    let split = only(&driver, WidgetKind::SplitView);
    let set = |driver: &mut MacosTestDriver, on: bool| {
        HEADING.with(|s| s.borrow().unwrap().set(on));
        let batch = driver.core().flush();
        driver.apply(batch);
        driver.pump(SETTLE);
    };

    set(&mut driver, true);
    let frame = driver.snapshot(split).unwrap().frame;
    assert!(
        frame.y > 0.0,
        "the heading pushed the split view down: {frame:?}"
    );
    assert!(
        driver.sidebar_controller(window).is_none(),
        "a split view below a heading is not the window's sidebar layout"
    );
    let pane = in_window(&driver.split_panes(split)[0]);
    let root = in_window(&driver.root_view(window).unwrap());
    assert_eq!(
        root.origin.y + root.size.height - (pane.origin.y + pane.size.height),
        f64::from(frame.y),
        "the panes are where the core put the split view"
    );

    set(&mut driver, false);
    assert!(driver.sidebar_controller(window).is_some(), "hosted again");
}

/// New roles on the same split view (sidebar and content to content and
/// inspector) rebuild the sidebar layout's items.
fn new_pane_roles_rebuild_the_sidebar_layout() {
    take_changes();
    let app = App::new().window(
        Window::new("Main", || {
            let inspector = signal(false);
            INSPECTOR.with(|s| *s.borrow_mut() = Some(inspector));
            aluminium_core::view::Dyn::new(move || {
                let on = inspector.get();
                let mut first = Pane::new(Text::new("first")).size(220.0);
                let mut second = Pane::new(Text::new("second"));
                if on {
                    second = second.inspector();
                } else {
                    first = first.sidebar();
                }
                SplitView::new()
                    .pane(first)
                    .pane(second)
                    .test_id("split")
                    .into()
            })
            .into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 500.0),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    driver.pump(SETTLE);
    let split = only(&driver, WidgetKind::SplitView);
    let behaviours = |driver: &MacosTestDriver| {
        items(&controller(driver))
            .iter()
            .map(|i| i.behavior())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        behaviours(&driver),
        [
            NSSplitViewItemBehavior::Sidebar,
            NSSplitViewItemBehavior::Default
        ]
    );

    INSPECTOR.with(|s| s.borrow().unwrap().set(true));
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert_eq!(
        only(&driver, WidgetKind::SplitView),
        split,
        "the same split view"
    );
    assert_eq!(
        behaviours(&driver),
        [
            NSSplitViewItemBehavior::Default,
            NSSplitViewItemBehavior::Inspector
        ]
    );
    assert!(driver.sidebar_controller(window).is_some());
}

/// The sidebar layout's resize observer goes with its window: the
/// notification centre no longer holds it.
fn closing_the_window_removes_the_layouts_observer() {
    let mut driver = driver(sidebar_app(WindowStyle::Unified));
    let window = WindowId(1);
    driver.pump(SETTLE);
    let weak = objc2::rc::autoreleasepool(|_| {
        let observer = driver
            .sidebar_observer(window)
            .expect("the hosted layout observes its split view");
        objc2::rc::Weak::from_retained(&observer)
    });
    driver.apply(vec![aluminium_core::protocol::Mutation::CloseWindow {
        window,
    }]);
    driver.pump(SETTLE);
    let alive = objc2::rc::autoreleasepool(|_| weak.load().is_some());
    assert!(!alive, "the observer outlives its window");
}

/// Three panes through a window resize: squeezed as the contract's clamp
/// shrinks them (in proportion, never below their minimums), unreported,
/// and back at the core's sizes as the window grows again.
fn a_window_resize_keeps_three_panes_dividers() {
    take_changes();
    let app = App::new().window(
        Window::new("Mailboxes", || {
            SplitView::new()
                .pane(
                    Pane::new(Text::new("sidebar"))
                        .size(300.0)
                        .limits(100.0, f32::INFINITY)
                        .sidebar(),
                )
                .pane(
                    Pane::new(Text::new("list"))
                        .size(300.0)
                        .limits(100.0, f32::INFINITY),
                )
                .pane(Pane::new(Text::new("detail")).limits(200.0, f32::INFINITY))
                .on_change(|c| CHANGES.with(|l| l.borrow_mut().push(c)))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(902.0, 500.0),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    driver.pump(SETTLE);
    assert!(driver.sidebar_controller(window).is_some(), "hosted");
    let split = only(&driver, WidgetKind::SplitView);
    let panes = driver.split_panes(split);
    let widths = || -> Vec<f64> { panes.iter().map(|p| in_window(p).size.width).collect() };
    assert_eq!(widths(), vec![300.0, 300.0, 300.0]);
    take_changes();

    driver.resize_window(window, 602.0, 500.0).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        widths(),
        vec![200.0, 200.0, 200.0],
        "shrunk in proportion, the detail at its minimum"
    );
    driver.resize_window(window, 902.0, 500.0).unwrap();
    settle_until(&mut driver, || widths() == vec![300.0, 300.0, 300.0]);
    assert_eq!(widths(), vec![300.0, 300.0, 300.0], "back as it grows");
    let changes = take_changes();
    assert!(changes.is_empty(), "the resize is reported: {changes:?}");
}
