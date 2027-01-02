//! WS-4 Phase D: native chrome. Window styles and insets, `NSToolbar`,
//! `NSSplitView`, SF Symbols, scrolling into view, layout metrics measured
//! from AppKit's containers, and the baseline and alignment-rect readbacks.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{AlertPresentation, Mutation};
use aluminium_core::{
    AlertBehavior, AlertButton, AlertStyle, FocusHandle, Icon, Pane, PointerButton, PointerEvent,
    PointerMask, PointerPhase, SafeArea, SplitChange, SplitDividers, SplitView, Toolbar,
    ToolbarItem, ToolbarPlacement, WidgetId, WidgetKind, WindowId, WindowStyle,
};
use aluminium_macos::MacosTestDriver;

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{msg_send, ClassType};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSStandardKeyBindingResponding;
use objc2_app_kit::NSTextDidEndEditingNotification;
use objc2_app_kit::NSTextInputClient;
use objc2_app_kit::{
    NSGridView, NSImage, NSLayoutConstraint, NSLayoutFormatOptions, NSScrollView, NSSearchField,
    NSSearchToolbarItem, NSStackView, NSTextView, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    ns_string, NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSPoint, NSRect,
    NSSize, NSString,
};

use super::common::{driver, macos_major, make_key, only, wait_for, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "chrome::a_toolbar_search_keeps_its_item_while_the_sidebar_collapses",
        a_toolbar_search_keeps_its_item_while_the_sidebar_collapses,
    ),
    (
        "chrome::a_toolbar_item_that_stays_takes_its_new_place_and_properties",
        a_toolbar_item_that_stays_takes_its_new_place_and_properties,
    ),
    (
        "chrome::a_misbehaving_peer_that_makes_a_toggle_a_button_gets_its_new_item_too",
        a_misbehaving_peer_that_makes_a_toggle_a_button_gets_its_new_item_too,
    ),
    (
        "chrome::two_searches_in_the_overflow_menu_take_the_focus_in_turn",
        two_searches_in_the_overflow_menu_take_the_focus_in_turn,
    ),
    (
        "chrome::focusing_a_disabled_search_leaves_the_toolbar_alone",
        focusing_a_disabled_search_leaves_the_toolbar_alone,
    ),
    (
        "chrome::an_app_write_waits_for_the_composition_in_a_toolbar_search",
        an_app_write_waits_for_the_composition_in_a_toolbar_search,
    ),
    (
        "chrome::a_composition_that_disabling_a_toolbar_search_ends_is_reported_once",
        a_composition_that_disabling_a_toolbar_search_ends_is_reported_once,
    ),
    (
        "chrome::a_composition_that_ends_as_it_began_still_wins_over_a_write",
        a_composition_that_ends_as_it_began_still_wins_over_a_write,
    ),
    (
        "chrome::a_composed_search_is_delivered_behind_the_sheet_of_the_same_batch",
        a_composed_search_is_delivered_behind_the_sheet_of_the_same_batch,
    ),
    (
        "chrome::a_composition_that_goes_with_its_toolbar_reports_nothing",
        a_composition_that_goes_with_its_toolbar_reports_nothing,
    ),
    (
        "chrome::how_a_composition_ends_inside_a_batch_is_the_input_methods_word",
        how_a_composition_ends_inside_a_batch_is_the_input_methods_word,
    ),
    (
        "chrome::a_composition_the_app_ends_by_moving_the_focus_is_reported",
        a_composition_the_app_ends_by_moving_the_focus_is_reported,
    ),
    (
        "chrome::a_full_size_content_window_reports_the_title_bar_as_insets",
        a_full_size_content_window_reports_the_title_bar_as_insets,
    ),
    (
        "chrome::window_styles_set_the_toolbar_style",
        window_styles_set_the_toolbar_style,
    ),
    (
        "chrome::the_toolbar_model_becomes_an_nstoolbar",
        the_toolbar_model_becomes_an_nstoolbar,
    ),
    (
        "chrome::a_toolbar_keeps_the_content_size_and_the_core_agrees",
        a_toolbar_keeps_the_content_size_and_the_core_agrees,
    ),
    (
        "chrome::a_split_coming_and_going_keeps_the_toolbar_and_its_search_text",
        a_split_coming_and_going_keeps_the_toolbar_and_its_search_text,
    ),
    (
        "chrome::a_split_without_a_sidebar_toggle_keeps_the_title",
        a_split_without_a_sidebar_toggle_keeps_the_title,
    ),
    (
        "chrome::a_label_with_a_line_height_sits_on_the_shared_baseline",
        a_label_with_a_line_height_sits_on_the_shared_baseline,
    ),
    (
        "chrome::a_composite_reports_its_text_bearing_childs_baseline",
        a_composite_reports_its_text_bearing_childs_baseline,
    ),
    (
        "chrome::an_explicit_zero_beats_the_role_and_the_role_leaves_nothing_behind",
        an_explicit_zero_beats_the_role_and_the_role_leaves_nothing_behind,
    ),
    (
        "chrome::a_symbol_keeps_its_fit_outside_list_rows",
        a_symbol_keeps_its_fit_outside_list_rows,
    ),
    (
        "chrome::a_label_and_its_controls_share_a_baseline_in_a_row",
        a_label_and_its_controls_share_a_baseline_in_a_row,
    ),
    (
        "chrome::a_pill_radius_is_half_the_shorter_side_and_still_draws",
        a_pill_radius_is_half_the_shorter_side_and_still_draws,
    ),
    (
        "chrome::a_toolbar_click_runs_its_handler_and_a_disabled_item_does_not",
        a_toolbar_click_runs_its_handler_and_a_disabled_item_does_not,
    ),
    (
        "chrome::typing_in_the_toolbar_search_field_reports_its_text",
        typing_in_the_toolbar_search_field_reports_its_text,
    ),
    (
        "chrome::a_toolbar_is_icon_only_and_keeps_its_labels",
        a_toolbar_is_icon_only_and_keeps_its_labels,
    ),
    (
        "chrome::the_driver_types_in_the_toolbar_search_field",
        the_driver_types_in_the_toolbar_search_field,
    ),
    (
        "chrome::the_app_writes_the_toolbar_search_field_without_an_echo",
        the_app_writes_the_toolbar_search_field_without_an_echo,
    ),
    (
        "chrome::focusing_the_toolbar_search_field_reveals_it_from_the_overflow",
        focusing_the_toolbar_search_field_reveals_it_from_the_overflow,
    ),
    (
        "chrome::focusing_a_search_item_in_the_overflow_menu_shows_it",
        focusing_a_search_item_in_the_overflow_menu_shows_it,
    ),
    (
        "chrome::focusing_a_search_field_that_closed_to_a_button_opens_it",
        focusing_a_search_field_that_closed_to_a_button_opens_it,
    ),
    (
        "chrome::letters_typed_while_a_search_field_opens_all_arrive",
        letters_typed_while_a_search_field_opens_all_arrive,
    ),
    (
        "chrome::a_key_while_a_search_field_waits_for_the_focus_is_the_fields",
        a_key_while_a_search_field_waits_for_the_focus_is_the_fields,
    ),
    (
        "chrome::a_search_field_that_opens_gives_way_to_what_comes_after_it",
        a_search_field_that_opens_gives_way_to_what_comes_after_it,
    ),
    (
        "chrome::a_later_focus_choice_wins_over_a_toolbar_search_reveal",
        a_later_focus_choice_wins_over_a_toolbar_search_reveal,
    ),
    (
        "chrome::the_driver_reads_the_native_insets_the_core_hears",
        the_driver_reads_the_native_insets_the_core_hears,
    ),
    (
        "chrome::split_panes_are_laid_out_side_by_side",
        split_panes_are_laid_out_side_by_side,
    ),
    (
        "chrome::dragging_a_divider_resizes_within_the_limits_and_collapses",
        dragging_a_divider_resizes_within_the_limits_and_collapses,
    ),
    (
        "chrome::a_fixed_divider_stays_and_the_window_still_resizes",
        a_fixed_divider_stays_and_the_window_still_resizes,
    ),
    (
        "chrome::a_split_view_restores_its_autosaved_positions",
        a_split_view_restores_its_autosaved_positions,
    ),
    (
        "chrome::the_toolbar_tracking_separator_lines_up_with_the_divider",
        the_toolbar_tracking_separator_lines_up_with_the_divider,
    ),
    (
        "chrome::every_icon_is_an_sf_symbol_on_this_system",
        every_icon_is_an_sf_symbol_on_this_system,
    ),
    (
        "chrome::an_icon_is_rendered_at_the_backing_scale",
        an_icon_is_rendered_at_the_backing_scale,
    ),
    (STYLE_TEST, a_scroller_style_change_reflows_every_window),
    (
        "chrome::dropping_the_app_removes_the_scroller_observer",
        dropping_the_app_removes_the_scroller_observer,
    ),
    (
        LEGACY_SCROLL_TEST,
        revealing_a_field_with_legacy_scrollers_keeps_the_left_edge,
    ),
    (
        "chrome::scroll_to_visible_scrolls_the_widget_into_view",
        scroll_to_visible_scrolls_the_widget_into_view,
    ),
    (
        "chrome::layout_metrics_are_measured_from_appkit_containers",
        layout_metrics_are_measured_from_appkit_containers,
    ),
    (
        "chrome::sidebar_rows_and_the_scroll_gutter_follow_the_user_settings",
        sidebar_rows_and_the_scroll_gutter_follow_the_user_settings,
    ),
    (
        "chrome::reported_insets_and_baselines_are_the_controls_own",
        reported_insets_and_baselines_are_the_controls_own,
    ),
    (
        "chrome::alignment_rects_and_baselines_are_appkits",
        alignment_rects_and_baselines_are_appkits,
    ),
    (
        "chrome::selected_and_required_reach_appkit_accessibility",
        selected_and_required_reach_appkit_accessibility,
    ),
    (
        "chrome::a_drawn_tab_bar_is_a_radio_group_of_radio_buttons",
        a_drawn_tab_bar_is_a_radio_group_of_radio_buttons,
    ),
    (
        "chrome::a_numeric_weight_is_rendered_and_measured_at_that_weight",
        a_numeric_weight_is_rendered_and_measured_at_that_weight,
    ),
    (
        "chrome::line_height_is_rendered_and_measured_alike",
        line_height_is_rendered_and_measured_alike,
    ),
    (
        "chrome::surface_roles_paint_appkits_own_looks",
        surface_roles_paint_appkits_own_looks,
    ),
    (
        "chrome::the_middle_button_is_reported",
        the_middle_button_is_reported,
    ),
];

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static ENABLED: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
    static CHANGES: RefCell<Vec<SplitChange>> = const { RefCell::new(Vec::new()) };
}

fn log(entry: impl Into<String>) {
    let entry = entry.into();
    LOG.with(|l| l.borrow_mut().push(entry));
}

fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn take_changes() -> Vec<SplitChange> {
    CHANGES.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

/// The widget whose native view has this accessibility identifier.
fn by_test_id(driver: &MacosTestDriver, test_id: &str) -> WidgetId {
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

/// `view`'s frame in its window's content view (y up).
fn in_window(view: &NSView) -> NSRect {
    view.convertRect_toView(view.bounds(), None)
}

// ---- window styles and insets ------------------------------------------------

fn full_size_app() -> App {
    App::new().window(
        Window::new("Inset", || {
            SafeArea::new(Text::new("below the title bar").test_id("label")).into()
        })
        .style(WindowStyle::FullSizeContent)
        .subtitle("A subtitle")
        .size(400.0, 300.0),
    )
}

/// A full-size-content window draws under its title bar and reports the
/// bar as insets: the content view minus `contentLayoutRect`. A view
/// padded by them starts below the title bar.
fn a_full_size_content_window_reports_the_title_bar_as_insets() {
    let driver = driver(full_size_app());
    let window = WindowId(1);
    let native = driver.window(window).expect("window");
    assert!(native
        .styleMask()
        .contains(NSWindowStyleMask::FullSizeContentView));
    assert!(native.titlebarAppearsTransparent());
    assert_eq!(native.subtitle().to_string(), "A subtitle");

    let content = native.contentView().expect("content").frame();
    let layout = native.contentLayoutRect();
    let expected_top = content.size.height - (layout.origin.y + layout.size.height);
    assert!(expected_top > 20.0, "a title bar is {expected_top} tall");
    let snapshot = driver.window_snapshot(window).expect("open");
    assert!(
        (f64::from(snapshot.insets.top) - expected_top).abs() <= 0.5,
        "insets {:?}, contentLayoutRect leaves {expected_top}",
        snapshot.insets
    );
    let label = by_test_id(&driver, "label");
    let view = driver.view(label).expect("label");
    let top = content.size.height - (in_window(&view).origin.y + view.frame().size.height);
    assert!(
        top + 0.5 >= expected_top,
        "the padded label's top {top} is under the title bar ({expected_top})"
    );
}

/// `MacosTestDriver::window_insets` reads the title bar AppKit draws
/// (32pt at the top on macOS 27, not the headless 28), the same insets
/// the snapshot and the core hold; zero for a window whose content starts
/// below its title bar, `None` for no window.
fn the_driver_reads_the_native_insets_the_core_hears() {
    let app = App::new()
        .window(
            Window::new("Inset", || {
                Text::dynamic(|| format!("top {}", use_window_insets().top))
                    .test_id("label")
                    .into()
            })
            .style(WindowStyle::FullSizeContent)
            .size(400.0, 300.0),
        )
        .window(Window::new("Titled", || Text::new("b").into()));
    let mut driver = driver(app);
    driver.pump(SETTLE);
    let window = WindowId(1);
    let native = driver.window(window).expect("window");
    let content = native.contentView().expect("content").frame();
    let layout = native.contentLayoutRect();
    let title_bar = content.size.height - (layout.origin.y + layout.size.height);
    let insets = driver.window_insets(window).expect("open");
    assert!(
        (f64::from(insets.top) - title_bar).abs() <= 0.5 && insets.top >= 28.0,
        "insets {insets:?}, AppKit's title bar is {title_bar}"
    );
    assert_eq!(driver.window_snapshot(window).unwrap().insets, insets);
    let label = driver.snapshot(by_test_id(&driver, "label")).unwrap();
    assert_eq!(label.text.as_deref(), Some(&*format!("top {}", insets.top)));
    assert_eq!(
        driver.window_insets(WindowId(2)),
        Some(aluminium_core::WindowInsets::ZERO)
    );
    assert_eq!(driver.window_insets(WindowId(9)), None);
}

fn window_styles_set_the_toolbar_style() {
    use objc2_app_kit::NSWindowToolbarStyle;
    let app = App::new()
        .window(Window::new("Plain", || Text::new("a").into()).style(WindowStyle::Plain))
        .window(Window::new("Unified", || Text::new("b").into()).style(WindowStyle::Unified));
    let driver = driver(app);
    let plain = driver.window(WindowId(1)).unwrap();
    let unified = driver.window(WindowId(2)).unwrap();
    assert_eq!(plain.toolbarStyle(), NSWindowToolbarStyle::Expanded);
    assert_eq!(unified.toolbarStyle(), NSWindowToolbarStyle::Unified);
    assert!(!plain
        .styleMask()
        .contains(NSWindowStyleMask::FullSizeContentView));
    assert_eq!(driver.window_snapshot(WindowId(1)).unwrap().insets.top, 0.0);
}

// ---- toolbars ----------------------------------------------------------------

fn toolbar_app() -> App {
    take_log();
    App::new().window(
        Window::new("Main", || {
            ENABLED.with(|e| *e.borrow_mut() = Some(signal(false)));
            Text::new("content").into()
        })
        .style(WindowStyle::Unified)
        .size(700.0, 300.0)
        .toolbar(|| {
            let enabled = ENABLED.with(|e| e.borrow().expect("signal"));
            Toolbar::new()
                .item(
                    ToolbarItem::button("Add")
                        .icon(Icon::Add)
                        .tooltip("Add an item")
                        .on_action(|| log("add")),
                )
                .item(
                    ToolbarItem::button("Delete")
                        .icon(Icon::Delete)
                        .enabled(enabled)
                        .on_action(|| log("delete")),
                )
                .item(ToolbarItem::flexible_space())
                .item(ToolbarItem::search("Search").on_change(|t| log(format!("search {t}"))))
        }),
    )
}

fn item_id(driver: &MacosTestDriver, title: &str) -> aluminium_core::protocol::ToolbarItemId {
    driver
        .toolbar_model(WindowId(1))
        .iter()
        .find(|i| match &i.kind {
            aluminium_core::protocol::ToolbarItemKind::Search { placeholder } => {
                placeholder == title
            }
            _ => i.title == title,
        })
        .map(|i| i.id)
        .unwrap_or_else(|| panic!("no toolbar item {title:?}"))
}

fn the_toolbar_model_becomes_an_nstoolbar() {
    let driver = driver(toolbar_app());
    let window = WindowId(1);
    let toolbar = driver.native_toolbar(window).expect("an NSToolbar");
    assert!(driver.window(window).unwrap().toolbar().is_some());
    assert!(!toolbar.allowsUserCustomization());
    let add = driver
        .toolbar_item(window, item_id(&driver, "Add"))
        .expect("Add");
    assert_eq!(add.label().to_string(), "Add");
    assert_eq!(
        add.toolTip().map(|t| t.to_string()).as_deref(),
        Some("Add an item")
    );
    assert!(add.image().is_some(), "an SF Symbol image");
    assert!(add.isEnabled());
    let delete = driver
        .toolbar_item(window, item_id(&driver, "Delete"))
        .expect("Delete");
    assert!(!delete.isEnabled());
    let search = driver
        .toolbar_item(window, item_id(&driver, "Search"))
        .expect("Search");
    assert!(search.downcast_ref::<NSSearchToolbarItem>().is_some());
    let order = driver.toolbar_order(window);
    let pos = |id: &str| order.iter().position(|o| o == id);
    let add_at = pos(&format!("aluminium.item.{}", item_id(&driver, "Add").0)).unwrap();
    let search_at = pos(&format!("aluminium.item.{}", item_id(&driver, "Search").0)).unwrap();
    assert!(add_at < search_at, "{order:?}");
}

fn a_toolbar_click_runs_its_handler_and_a_disabled_item_does_not() {
    let mut driver = driver(toolbar_app());
    let window = WindowId(1);
    make_key(&mut driver, window);
    let (add, delete) = (item_id(&driver, "Add"), item_id(&driver, "Delete"));
    driver.click_toolbar_item(window, add).unwrap();
    driver.click_toolbar_item(window, delete).unwrap();
    driver.pump(SETTLE);
    assert_eq!(take_log(), ["add"]);

    ENABLED.with(|e| e.borrow().unwrap().set(true));
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert!(driver.toolbar_item(window, delete).unwrap().isEnabled());
    driver.click_toolbar_item(window, delete).unwrap();
    driver.pump(SETTLE);
    assert_eq!(take_log(), ["delete"]);
}

fn typing_in_the_toolbar_search_field_reports_its_text() {
    let mut driver = driver(toolbar_app());
    let window = WindowId(1);
    let native = make_key(&mut driver, window);
    let item = driver
        .toolbar_item(window, item_id(&driver, "Search"))
        .unwrap();
    let search = item.downcast::<NSSearchToolbarItem>().unwrap();
    let field = search.searchField();
    assert!(native.makeFirstResponder(Some(&field)));
    let editor = field.currentEditor().expect("a field editor");
    // SAFETY: a string is a valid insertText: argument.
    unsafe { editor.insertText(&NSString::from_str("abc")) };
    driver.pump(SETTLE);
    assert_eq!(take_log().last().map(String::as_str), Some("search abc"));
}

/// A toolbar is icon-only, as macOS 11 and later draw one: no label
/// under an item. Each item keeps its label (the overflow menu's) and
/// its title as the image's accessibility description.
fn a_toolbar_is_icon_only_and_keeps_its_labels() {
    use objc2_app_kit::NSToolbarDisplayMode;
    let driver = driver(toolbar_app());
    let window = WindowId(1);
    let toolbar = driver.window(window).unwrap().toolbar().unwrap();
    assert_eq!(toolbar.displayMode(), NSToolbarDisplayMode::IconOnly);
    let add = driver
        .toolbar_item(window, item_id(&driver, "Add"))
        .unwrap();
    assert_eq!(add.label().to_string(), "Add");
    assert!(add.isBordered());
    let image = add.image().expect("the item's icon");
    assert_eq!(
        image.accessibilityDescription().map(|d| d.to_string()),
        Some("Add".to_string())
    );
}

/// `MacosTestDriver::type_in_toolbar_search` types into the native
/// `NSSearchToolbarItem`'s field: each call replaces the text and reaches
/// the item's `on_change`. Any other item is refused.
fn the_driver_types_in_the_toolbar_search_field() {
    let mut driver = driver(toolbar_app());
    let window = WindowId(1);
    driver.pump(SETTLE);
    let search = item_id(&driver, "Search");
    driver
        .type_in_toolbar_search(window, search, "abc")
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(take_log().last().map(String::as_str), Some("search abc"));
    driver.type_in_toolbar_search(window, search, "xy").unwrap();
    driver.pump(SETTLE);
    assert_eq!(take_log().last().map(String::as_str), Some("search xy"));
    let field = driver
        .toolbar_item(window, search)
        .unwrap()
        .downcast::<NSSearchToolbarItem>()
        .unwrap()
        .searchField();
    assert_eq!(field.stringValue().to_string(), "xy");
    let add = item_id(&driver, "Add");
    assert!(driver.type_in_toolbar_search(window, add, "abc").is_err());
}

thread_local! {
    static QUERY: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
    static FIND: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
}

/// A window whose toolbar search field shows the app's `QUERY` and is
/// focused through `FIND`, after `buttons` toolbar buttons.
fn search_control_app(width: f32, buttons: usize) -> App {
    search_app_at(width, buttons, ToolbarPlacement::Search)
}

/// [`search_control_app`] with the search field at `placement`.
fn search_app_at(width: f32, buttons: usize, placement: ToolbarPlacement) -> App {
    search_app_over(width, buttons, placement, || {
        TextInput::new().test_id("body").into()
    })
}

/// [`search_app_at`] with `content` in the window.
fn search_app_over(
    width: f32,
    buttons: usize,
    placement: ToolbarPlacement,
    content: fn() -> View,
) -> App {
    take_log();
    let find = FocusHandle::new();
    FIND.with(|f| *f.borrow_mut() = Some(find.clone()));
    App::new().window(
        Window::new("Notes", move || {
            QUERY.with(|q| *q.borrow_mut() = Some(signal("start".to_string())));
            content()
        })
        .style(WindowStyle::Unified)
        .size(width, 300.0)
        .toolbar(move || {
            let query = QUERY.with(|q| q.borrow().expect("signal"));
            let mut toolbar = Toolbar::new();
            for n in 0..buttons {
                toolbar = toolbar.item(
                    ToolbarItem::button(format!("Button {n}"))
                        .icon(Icon::Add)
                        .on_action(|| {}),
                );
            }
            toolbar.item(
                ToolbarItem::search("Search")
                    .placement(placement)
                    .text(move || query.get())
                    .focus_handle(&find)
                    .on_change(move |t| {
                        log(format!("search {t}"));
                        query.set(t);
                    }),
            )
        }),
    )
}

fn search_field(driver: &MacosTestDriver) -> Retained<objc2_app_kit::NSSearchField> {
    driver
        .toolbar_item(WindowId(1), item_id(driver, "Search"))
        .unwrap()
        .downcast::<NSSearchToolbarItem>()
        .unwrap()
        .searchField()
}

/// Run the core's pending work (a signal set or a focus request outside
/// an event) and apply what it sends.
fn flush(driver: &mut MacosTestDriver) {
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.run_for(QUIET);
}

/// `SetToolbarSearchText`: the field starts with the app's text and
/// follows its writes, none of them reported back; the insertion point
/// goes to the end of a write; the user's typing still reports.
fn the_app_writes_the_toolbar_search_field_without_an_echo() {
    let mut driver = driver(search_control_app(700.0, 1));
    assert!(driver.core().capabilities().toolbar_search_control);
    driver.pump(SETTLE);
    let field = search_field(&driver);
    assert_eq!(field.stringValue().to_string(), "start", "with the toolbar");
    let query = QUERY.with(|q| q.borrow().unwrap());
    query.set("milk".into());
    flush(&mut driver);
    assert_eq!(field.stringValue().to_string(), "milk", "the app's write");
    assert_eq!(take_log(), Vec::<String>::new(), "no echo");

    // While the field is being edited, a write leaves the caret at its end.
    FIND.with(|f| f.borrow().clone().unwrap()).focus();
    flush(&mut driver);
    let editor = field.currentEditor().expect("focused");
    editor.setSelectedRange(objc2_foundation::NSRange::new(0, 0));
    query.set("bread".into());
    flush(&mut driver);
    assert_eq!(field.stringValue().to_string(), "bread");
    assert_eq!(editor.selectedRange(), objc2_foundation::NSRange::new(5, 0));
    assert_eq!(take_log(), Vec::<String>::new(), "no echo while editing");

    // The user's typing is news.
    let search = item_id(&driver, "Search");
    driver
        .type_in_toolbar_search(WindowId(1), search, "eggs")
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(take_log().last().map(String::as_str), Some("search eggs"));
    assert_eq!(query.get(), "eggs");
}

/// `FocusToolbarItem`: in a window too narrow for its toolbar (the
/// buttons go to the overflow menu and the search item is squeezed), the
/// search item's field takes keyboard focus and widens, whether or not the
/// window is key, and the window's key state does not change. A widget
/// taking focus afterwards takes it back (while the field still widens:
/// see the next test).
fn focusing_the_toolbar_search_field_reveals_it_from_the_overflow() {
    let mut driver = driver(search_control_app(260.0, 6));
    let window = WindowId(1);
    let native = driver.window(window).unwrap();
    native.orderFront(None);
    driver.pump(SETTLE);
    let toolbar = native.toolbar().unwrap();
    let visible = || -> Vec<String> {
        toolbar
            .visibleItems()
            .map(|items| {
                items
                    .iter()
                    .map(|i| i.itemIdentifier().to_string())
                    .collect()
            })
            .unwrap_or_default()
    };
    let search_identifier = format!("aluminium.item.{}", item_id(&driver, "Search").0);
    assert!(
        visible().len() < toolbar.items().count(),
        "the narrow window overflows the toolbar: {:?}",
        visible()
    );
    let field = search_field(&driver);
    assert!(field.currentEditor().is_none());
    let key = native.isKeyWindow();

    FIND.with(|f| f.borrow().clone().unwrap()).focus();
    flush(&mut driver);
    assert!(
        visible().contains(&search_identifier),
        "the search item shows: {:?}",
        visible()
    );
    let editor = field.currentEditor().expect("the field is editing");
    assert!(
        native
            .firstResponder()
            .is_some_and(|r| std::ptr::eq(&*r, editor.as_super().as_super())),
        "the field's editor is the first responder"
    );
    assert_eq!(
        native.isKeyWindow(),
        key,
        "the window's key state is unchanged"
    );

    let body = by_test_id(&driver, "body");
    driver.perform(body, NativeAction::Focus);
    assert!(field.currentEditor().is_none(), "the widget took focus");

    // In the key window too.
    make_key(&mut driver, window);
    FIND.with(|f| f.borrow().clone().unwrap()).focus();
    flush(&mut driver);
    assert!(
        visible().contains(&search_identifier),
        "the search item shows: {:?}",
        visible()
    );
    assert!(
        field.currentEditor().is_some(),
        "the field is editing again"
    );
}

thread_local! {
    static PAIR: RefCell<Vec<(Signal<String>, FocusHandle)>> = const { RefCell::new(Vec::new()) };
}

/// A 260pt window whose toolbar has the searches "One" and "Two" at
/// `placement`, and six buttons; each shows and is focused through its
/// entry in `PAIR`.
fn two_search_app(placement: ToolbarPlacement) -> App {
    PAIR.with(|p| p.borrow_mut().clear());
    App::new().window(
        Window::new("Two", || {
            for _ in 0..2 {
                let one = (signal(String::new()), FocusHandle::new());
                PAIR.with(|p| p.borrow_mut().push(one));
            }
            TextInput::new().test_id("body").into()
        })
        .style(WindowStyle::Unified)
        .size(260.0, 300.0)
        .toolbar(move || {
            let mut toolbar = Toolbar::new();
            for n in 0..6 {
                toolbar = toolbar.item(
                    ToolbarItem::button(format!("Button {n}"))
                        .icon(Icon::Add)
                        .on_action(|| {}),
                );
            }
            for (n, name) in ["One", "Two"].into_iter().enumerate() {
                let (text, focus) = PAIR.with(|p| p.borrow()[n].clone());
                toolbar = toolbar.item(
                    ToolbarItem::search(name)
                        .placement(placement)
                        .text(move || text.get())
                        .focus_handle(&focus)
                        .on_change(move |t| text.set(t)),
                );
            }
            toolbar
        }),
    )
}

fn pair_field(driver: &MacosTestDriver, name: &str) -> Retained<objc2_app_kit::NSSearchField> {
    driver
        .toolbar_item(WindowId(1), item_id(driver, name))
        .unwrap()
        .downcast::<NSSearchToolbarItem>()
        .unwrap()
        .searchField()
}

/// The items in the order AppKit has them.
fn native_order(window: &NSWindow) -> Vec<String> {
    window
        .toolbar()
        .unwrap()
        .items()
        .iter()
        .map(|i| i.itemIdentifier().to_string())
        .collect()
}

/// Two searches in the overflow menu: the one focused last is on screen,
/// has the focus and gets the user's typing, whichever came before and
/// whether or not that one still has text; a query left in the other is
/// kept, and comes back on screen when this search is over. With both over,
/// the toolbar is as declared, whatever the order they were focused and
/// cleared in.
fn two_searches_in_the_overflow_menu_take_the_focus_in_turn() {
    for placement in [ToolbarPlacement::Principal, ToolbarPlacement::Navigation] {
        for (first, second, clear_second_first) in
            [(0, 1, true), (1, 0, true), (0, 1, false), (1, 0, false)]
        {
            let what = format!("{placement:?}, {first} then {second}, {clear_second_first}");
            let mut driver = driver(two_search_app(placement));
            let window = WindowId(1);
            let native = make_key(&mut driver, window);
            let fields = ["One", "Two"].map(|name| pair_field(&driver, name));
            let pair = PAIR.with(|p| p.borrow().clone());
            let declared = driver.toolbar_order(window);
            assert_eq!(native_order(&native), declared, "{what}");
            let hidden = || fields.each_ref().map(|f| f.window().is_none());
            assert_eq!(hidden(), [true, true], "{what}: both overflow");

            let on = |n: usize| {
                fields[n].window().is_some()
                    && fields[n].currentEditor().is_some()
                    && fields[1 - n].currentEditor().is_none()
            };
            // Neither has text: the second takes the first one's place.
            for n in [first, second, first] {
                pair[n].1.focus();
                flush(&mut driver);
                driver.run_for(REVEAL);
                assert!(on(n), "{what}: {n} is on screen with the focus");
            }
            // The user types in each, through the window.
            for (n, key) in [(first, 'a'), (second, 'b')] {
                pair[n].1.focus();
                flush(&mut driver);
                driver.run_for(REVEAL);
                assert!(on(n), "{what}: {n} is on screen with the focus");
                driver
                    .key_press(window, Key::Character(key), Modifiers::NONE)
                    .unwrap();
                driver.pump(SETTLE);
                assert_eq!(pair[n].0.get(), key.to_string(), "{what}: typed in {n}");
            }
            assert_eq!(pair[first].0.get(), "a", "{what}: the first query stays");
            assert_eq!(fields[first].stringValue().to_string(), "a", "{what}");

            let body = by_test_id(&driver, "body");
            driver.perform(body, NativeAction::Focus);
            driver.run_for(QUIET);
            let order = if clear_second_first {
                [second, first]
            } else {
                [first, second]
            };
            pair[order[0]].0.set(String::new());
            flush(&mut driver);
            driver.run_for(REVEAL);
            assert!(
                fields[order[1]].window().is_some(),
                "{what}: the query left is on screen"
            );
            pair[order[1]].0.set(String::new());
            flush(&mut driver);
            driver.run_for(QUIET);
            assert_eq!(native_order(&native), declared, "{what}: as declared");
            assert_eq!(driver.toolbar_order(window), declared, "{what}");
            assert_eq!(hidden(), [true, true], "{what}: both overflow again");
        }
    }
}

/// A disabled search takes no focus, so a request for it moves nothing;
/// one disabled while it is revealed goes back.
fn focusing_a_disabled_search_leaves_the_toolbar_alone() {
    let mut driver = driver(two_search_app(ToolbarPlacement::Principal));
    let window = WindowId(1);
    let native = make_key(&mut driver, window);
    let declared = driver.toolbar_order(window);
    let item = item_id(&driver, "One");
    let enable = |driver: &mut MacosTestDriver, enabled| {
        driver.apply(vec![Mutation::SetToolbarItemState {
            window,
            item,
            enabled,
            checked: None,
        }]);
    };
    let focus = PAIR.with(|p| p.borrow()[0].1.clone());
    enable(&mut driver, false);
    focus.focus();
    flush(&mut driver);
    driver.run_for(QUIET);
    assert_eq!(native_order(&native), declared, "nothing moved");

    enable(&mut driver, true);
    focus.focus();
    flush(&mut driver);
    assert_ne!(native_order(&native), declared, "revealed");
    enable(&mut driver, false);
    driver.run_for(QUIET);
    assert_eq!(native_order(&native), declared, "back");
}

/// The contract's composition rules for a text input hold in a toolbar
/// search: an app's write while the input method composes waits for the
/// end. A commit wins over it; after a cancel it stands. The app and the
/// field agree either way.
fn an_app_write_waits_for_the_composition_in_a_toolbar_search() {
    for commit in [true, false] {
        // Whether the composition goes on after the write.
        for goes_on in [false, true] {
            let what = format!("commit: {commit}, goes on: {goes_on}");
            let mut driver = driver(search_control_app(700.0, 1));
            make_key(&mut driver, WindowId(1));
            let field = search_field(&driver);
            let query = QUERY.with(|q| q.borrow().unwrap());
            query.set(String::new());
            FIND.with(|f| f.borrow().clone().unwrap()).focus();
            flush(&mut driver);
            let editor = field
                .currentEditor()
                .unwrap()
                .downcast::<objc2_app_kit::NSTextView>()
                .unwrap();
            let none = objc2_foundation::NSRange::new(isize::MAX as usize, 0);
            let mark = |text: &str| {
                let length = text.encode_utf16().count();
                // SAFETY: the editor implements NSTextInputClient; the
                // location NSNotFound means "the marked text or selection".
                let _: () = unsafe {
                    msg_send![&*editor, setMarkedText: &*NSString::from_str(text),
                        selectedRange: objc2_foundation::NSRange::new(length, 0),
                        replacementRange: none]
                };
            };
            // SAFETY: as above.
            let marked = || -> bool { unsafe { msg_send![&*editor, hasMarkedText] } };
            mark("に");
            driver.pump(SETTLE);
            assert_eq!(query.get(), "", "{what}: provisional text is no query");

            query.set("server".into());
            flush(&mut driver);
            assert!(marked(), "{what}: the composition goes on");
            assert_eq!(editor.string().to_string(), "に", "{what}");
            if goes_on {
                mark("にほ");
                driver.pump(SETTLE);
                assert_eq!(editor.string().to_string(), "にほ", "{what}");
                assert_eq!(query.get(), "server", "{what}");
            }
            if commit {
                // SAFETY: as above.
                let _: () = unsafe {
                    msg_send![&*editor, insertText: &*NSString::from_str("日本"),
                        replacementRange: none]
                };
            } else {
                mark("");
            }
            driver.pump(SETTLE);
            let expected = if commit { "日本" } else { "server" };
            assert!(!marked(), "{what}");
            assert_eq!(
                field.stringValue().to_string(),
                expected,
                "{what}: the field"
            );
            assert_eq!(query.get(), expected, "{what}: the app");

            // Nothing is left over: the next write lands at once.
            query.set("later".into());
            flush(&mut driver);
            assert_eq!(field.stringValue().to_string(), "later", "{what}");
        }
    }
}

/// The focus moving on commits the composition as typed, as in AppKit's own
/// fields, also when it is the app that moves it: a write held until then
/// is dropped, and the app hears what the field kept.
fn a_composition_the_app_ends_by_moving_the_focus_is_reported() {
    let mut driver = driver(search_control_app(700.0, 1));
    make_key(&mut driver, WindowId(1));
    let field = search_field(&driver);
    let query = QUERY.with(|q| q.borrow().unwrap());
    query.set(String::new());
    FIND.with(|f| f.borrow().clone().unwrap()).focus();
    flush(&mut driver);
    let editor = field.currentEditor().unwrap();
    // SAFETY: the editor implements NSTextInputClient.
    let _: () = unsafe {
        msg_send![&*editor, setMarkedText: &*NSString::from_str("に"),
            selectedRange: objc2_foundation::NSRange::new(1, 0),
            replacementRange: objc2_foundation::NSRange::new(isize::MAX as usize, 0)]
    };
    query.set("server".into());
    flush(&mut driver);
    let id = by_test_id(&driver, "body");
    driver.apply(vec![Mutation::Focus { id }]);
    driver.run_for(QUIET);
    assert!(field.currentEditor().is_none(), "the body has the focus");
    assert_eq!(field.stringValue().to_string(), "に");
    assert_eq!(query.get(), "に", "the app agrees with the field");
}

/// A search app whose field has the focus and shows `before`, typed, and
/// then "に", composed. The log is empty.
fn composing_search(
    before: &str,
) -> (
    MacosTestDriver,
    Retained<NSSearchField>,
    Retained<NSTextView>,
) {
    let mut driver = driver(search_control_app(700.0, 1));
    make_key(&mut driver, WindowId(1));
    let field = search_field(&driver);
    QUERY.with(|q| q.borrow().unwrap()).set(String::new());
    FIND.with(|f| f.borrow().clone().unwrap()).focus();
    flush(&mut driver);
    let editor = field.currentEditor().unwrap();
    let editor = editor.downcast::<NSTextView>().unwrap();
    if !before.is_empty() {
        // SAFETY: the editor implements NSTextInputClient.
        let _: () = unsafe {
            msg_send![&*editor, insertText: &*NSString::from_str(before),
                replacementRange: NO_RANGE]
        };
    }
    mark(&editor, "に");
    driver.pump(SETTLE);
    // (Not the field's own text: asking for it has the field take the
    // editor's, which AppKit otherwise does not do as it is disabled.)
    assert_eq!(editor.string().to_string(), format!("{before}に"));
    assert!(editor.hasMarkedText());
    take_log();
    (driver, field, editor)
}

/// "The marked text, or the selection."
const NO_RANGE: objc2_foundation::NSRange = objc2_foundation::NSRange::new(isize::MAX as usize, 0);

/// Compose `text` in `editor`, as an input method does.
fn mark(editor: &NSTextView, text: &str) {
    let end = objc2_foundation::NSRange::new(text.encode_utf16().count(), 0);
    // SAFETY: the editor implements NSTextInputClient.
    let _: () = unsafe {
        msg_send![editor, setMarkedText: &*NSString::from_str(text),
            selectedRange: end, replacementRange: NO_RANGE]
    };
}

/// The app disables a toolbar search while the user composes in it. AppKit
/// commits the text then, with no word from the field. The field took it
/// while it was enabled: it is reported once, and wins over what the app
/// wrote into the field in the same batch, before or after.
fn a_composition_that_disabling_a_toolbar_search_ends_is_reported_once() {
    for before in ["", "ab"] {
        // The app's writes, before and after the item is disabled.
        let same = format!("{before}に");
        let same = same.as_str();
        // `before` too: the text the app heard last, and `same`: the user's.
        for writes in [
            [None, None],
            [Some("server"), None],
            [None, Some("server")],
            [Some(same), None],
            [None, Some(same)],
            [None, Some(before)],
        ] {
            let what = format!("{before:?}, {writes:?}");
            let (mut driver, field, _) = composing_search(before);
            let query = QUERY.with(|q| q.borrow().unwrap());
            assert_eq!(query.get(), before, "{what}: provisional");
            let (window, item) = (WindowId(1), item_id(&driver, "Search"));
            let write = |text: &str| Mutation::SetToolbarSearchText {
                window,
                item,
                text: text.into(),
            };
            let mut batch: Vec<Mutation> = writes[0].iter().map(|t| write(t)).collect();
            batch.push(Mutation::SetToolbarItemState {
                window,
                item,
                enabled: false,
                checked: None,
            });
            batch.extend(writes[1].iter().map(|t| write(t)));
            driver.apply(batch);
            driver.run_for(QUIET);
            let text = format!("{before}に");
            assert!(field.currentEditor().is_none(), "{what}: takes no input");
            assert_eq!(field.stringValue().to_string(), text, "{what}");
            assert_eq!(take_log(), [format!("search {text}")], "{what}");
            assert_eq!(query.get(), text, "{what}: the app agrees");
            // Nothing is left over: the next write lands at once.
            query.set("later".into());
            flush(&mut driver);
            assert_eq!(field.stringValue().to_string(), "later", "{what}");
        }
    }
}

/// The user composes over the whole text and ends with what the app heard
/// last, while the app wrote something else: the user's text wins, so the
/// app hears it again.
fn a_composition_that_ends_as_it_began_still_wins_over_a_write() {
    let (mut driver, field, editor) = composing_search("");
    let query = QUERY.with(|q| q.borrow().unwrap());
    let insert = |text: &str| {
        // SAFETY: the editor implements NSTextInputClient.
        let _: () = unsafe {
            msg_send![&*editor, insertText: &*NSString::from_str(text),
                replacementRange: NO_RANGE]
        };
    };
    insert("に");
    driver.pump(SETTLE);
    assert_eq!(query.get(), "に");
    editor.setSelectedRange(objc2_foundation::NSRange::new(0, 1));
    mark(&editor, "に");
    take_log();
    let (window, item) = (WindowId(1), item_id(&driver, "Search"));
    query.set("server".into());
    let mut batch = driver.core().flush();
    batch.push(Mutation::SetToolbarItemState {
        window,
        item,
        enabled: false,
        checked: None,
    });
    driver.apply(batch);
    driver.run_for(QUIET);
    assert_eq!(field.stringValue().to_string(), "に");
    assert_eq!(take_log(), ["search に"]);
    assert_eq!(query.get(), "に", "the app agrees with the field");
}

/// The batch that disables the composing field also shows a sheet. That
/// blocks new input, but the field had taken this text: it is delivered.
fn a_composed_search_is_delivered_behind_the_sheet_of_the_same_batch() {
    let window = WindowId(1);
    let query = signal(String::from("ab"));
    let find = FocusHandle::new();
    let search = find.clone();
    let app = App::new().window(
        Window::new("Notes", || {
            Button::new("Show")
                .on_click(|| {
                    aluminium_core::show_alert(
                        aluminium_core::AlertOptions::new("Sheet")
                            .style(AlertStyle::Informational)
                            .button(AlertButton::new("OK"))
                            .behavior(AlertBehavior::Block)
                            .presentation(AlertPresentation::Native),
                        |_| {},
                    );
                })
                .into()
        })
        .style(WindowStyle::Unified)
        .size(700.0, 300.0)
        .toolbar(move || {
            Toolbar::new().item(
                ToolbarItem::search("Search")
                    .placement(ToolbarPlacement::Search)
                    .text(move || query.get())
                    .focus_handle(&search)
                    .on_change(move |t| {
                        log(format!("search {t}"));
                        query.set(t);
                    }),
            )
        }),
    );
    let mut driver = driver(app);
    make_key(&mut driver, window);
    find.focus();
    flush(&mut driver);
    let field = search_field(&driver);
    let editor = field
        .currentEditor()
        .unwrap()
        .downcast::<NSTextView>()
        .unwrap();
    editor.setSelectedRange(objc2_foundation::NSRange::new(2, 0));
    mark(&editor, "に");
    driver.pump(SETTLE);
    assert_eq!(field.stringValue().to_string(), "abに");
    assert!(editor.hasMarkedText());
    take_log();
    driver.hold_next_alert();
    // Register the alert through the core without moving focus from
    // the composing editor before this batch disables the field.
    let mut batch = driver.core().handle_event(aluminium_core::Event::Clicked {
        id: only(&driver, WidgetKind::Button),
    });
    batch.insert(
        0,
        Mutation::SetToolbarItemState {
            window,
            item: item_id(&driver, "Search"),
            enabled: false,
            checked: None,
        },
    );
    driver.apply(batch);
    driver.run_for(QUIET);
    let shown = driver.window(window).unwrap().attachedSheet().is_some();
    assert!(shown, "the sheet is up");
    assert_eq!(field.stringValue().to_string(), "abに");
    assert_eq!(take_log(), ["search abに"]);
    assert_eq!(query.get(), "abに", "the app agrees with the field");
}

/// The composing field goes with its whole toolbar, disabled first or not,
/// for no toolbar or another one: nobody is there to hear of its text.
fn a_composition_that_goes_with_its_toolbar_reports_nothing() {
    for disabled in [false, true] {
        for next in [false, true] {
            let what = format!("disabled: {disabled}, another toolbar: {next}");
            let (mut driver, _, _) = composing_search("ab");
            let query = QUERY.with(|q| q.borrow().unwrap());
            let (window, item) = (WindowId(1), item_id(&driver, "Search"));
            let mut batch = Vec::new();
            if disabled {
                batch.push(Mutation::SetToolbarItemState {
                    window,
                    item,
                    enabled: false,
                    checked: None,
                });
            }
            batch.push(Mutation::SetToolbar {
                window,
                toolbar: next.then(|| aluminium_core::protocol::NativeToolbar::new(Vec::new())),
            });
            driver.apply(batch);
            driver.run_for(QUIET);
            assert_eq!(take_log(), Vec::<String>::new(), "{what}");
            assert_eq!(query.get(), "ab", "{what}");
        }
    }
}

/// Commit and cancellation are told apart by what the input method did, not
/// by the texts: here it answers the app disabling the field, in the middle
/// of a batch, by taking its text out or by committing another. After the first
/// the app's write stands. After the second the user's text wins.
fn how_a_composition_ends_inside_a_batch_is_the_input_methods_word() {
    for (last, expected, reported) in [("", "server", None), ("日本", "日本", Some("日本"))] {
        for after in [false, true] {
            let what = format!("{last:?}, written after: {after}");
            let (mut driver, field, editor) = composing_search("");
            let query = QUERY.with(|q| q.borrow().unwrap());
            let (window, item) = (WindowId(1), item_id(&driver, "Search"));
            if !after {
                query.set("server".into());
                flush(&mut driver);
                assert_eq!(field.stringValue().to_string(), "に", "{what}: it waits");
            }
            // What disabling the field does first.
            let center = NSNotificationCenter::defaultCenter();
            let done = std::cell::Cell::new(false);
            let answer = block2::RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| {
                if done.replace(true) {
                    return;
                }
                if last.is_empty() {
                    mark(&editor, "");
                } else {
                    // SAFETY: the editor implements NSTextInputClient.
                    let _: () = unsafe {
                        msg_send![&*editor, insertText: &*NSString::from_str(last),
                            replacementRange: NO_RANGE]
                    };
                }
            });
            // SAFETY: AppKit's constant; posted and run on this thread.
            let observer = unsafe {
                let name = Some(NSTextDidEndEditingNotification);
                center.addObserverForName_object_queue_usingBlock(name, None, None, &answer)
            };
            let mut batch = vec![Mutation::SetToolbarItemState {
                window,
                item,
                enabled: false,
                checked: None,
            }];
            if after {
                batch.push(Mutation::SetToolbarSearchText {
                    window,
                    item,
                    text: "server".into(),
                });
            }
            driver.apply(batch);
            driver.run_for(QUIET);
            // SAFETY: the token the center returned.
            unsafe { center.removeObserver((*observer).as_ref()) };
            assert_eq!(field.stringValue().to_string(), expected, "{what}");
            let reported: Vec<_> = reported.iter().map(|t| format!("search {t}")).collect();
            assert_eq!(take_log(), reported, "{what}");
        }
    }
}

/// `FocusToolbarItem` for a field AppKit has moved into the overflow menu,
/// where it is in no window and so cannot have focus: the item comes back
/// into the toolbar, the field has the focus and takes typing, and the
/// text stays in step both ways. The window is key in one round and not
/// in the other, and stays so. Once the search is over (the field is empty
/// and lost focus) the item gives its place up again.
fn focusing_a_search_item_in_the_overflow_menu_shows_it() {
    let mut overflowed = 0;
    for placement in [
        ToolbarPlacement::Navigation,
        ToolbarPlacement::Principal,
        ToolbarPlacement::Primary,
        ToolbarPlacement::Search,
    ] {
        for key in [false, true] {
            let what = format!("{placement:?}, key: {key}");
            let mut driver = driver(search_app_at(260.0, 6, placement));
            let window = WindowId(1);
            let native = driver.window(window).unwrap();
            if key {
                make_key(&mut driver, window);
            } else {
                native.orderFront(None);
                driver.run_for(QUIET);
            }
            let search = item_id(&driver, "Search");
            let field = search_field(&driver);
            // (`isVisible` goes stale when an item moves, so ask the field.)
            let hidden = field.window().is_none();
            let order = driver.toolbar_order(window);
            let size = native.frame().size;
            println!("  {what}: in the overflow menu: {hidden}");
            overflowed += usize::from(hidden);
            let was_key = native.isKeyWindow();

            FIND.with(|f| f.borrow().clone().unwrap()).focus();
            flush(&mut driver);
            driver.run_for(REVEAL);
            assert!(
                field.window().is_some_and(|w| std::ptr::eq(&*w, &*native)),
                "{what}: the field is in the window"
            );
            assert!(
                field.currentEditor().is_some(),
                "{what}: the field has the focus"
            );
            // (Another app may have taken the keyboard meanwhile.)
            let app = objc2_app_kit::NSApplication::sharedApplication(native.mtm());
            if !was_key || app.isActive() {
                assert_eq!(native.isKeyWindow(), was_key, "{what}: key as before");
            }
            assert_eq!(native.frame().size, size, "{what}: the window's size");

            // The app writes it, then the user types.
            let query = QUERY.with(|q| q.borrow().unwrap());
            query.set("milk".into());
            flush(&mut driver);
            assert_eq!(field.stringValue().to_string(), "milk", "{what}");
            assert_eq!(take_log(), Vec::<String>::new(), "{what}: no echo");
            driver
                .type_in_toolbar_search(window, search, "eggs")
                .unwrap();
            driver.pump(SETTLE);
            assert_eq!(query.get(), "eggs", "{what}");

            // A search in progress stays on screen without the focus.
            let body = by_test_id(&driver, "body");
            driver.perform(body, NativeAction::Focus);
            driver.run_for(QUIET);
            assert!(field.currentEditor().is_none(), "{what}: the body has it");
            assert!(field.window().is_some(), "{what}: the search is still on");
            // Cleared, the toolbar goes back to what it was.
            query.set(String::new());
            flush(&mut driver);
            driver.run_for(QUIET);
            assert_eq!(driver.toolbar_order(window), order, "{what}: as before");
            assert_eq!(field.window().is_none(), hidden, "{what}: as before");
            let native_order: Vec<String> = native
                .toolbar()
                .unwrap()
                .items()
                .iter()
                .map(|i| i.itemIdentifier().to_string())
                .collect();
            assert_eq!(native_order, order, "{what}: AppKit's items agree");

            // And again: the second search finds the field as the first did.
            // (A field that is still closing loses the focus for a moment.)
            FIND.with(|f| f.borrow().clone().unwrap()).focus();
            flush(&mut driver);
            driver.run_for(REVEAL);
            assert!(field.currentEditor().is_some(), "{what}: focused again");
        }
    }
    assert!(overflowed > 0, "no placement put the field in the overflow");
}

/// Well past the 0.2 s a toolbar search field takes to widen.
const REVEAL: Duration = Duration::from_millis(600);

/// Sets whether every search field uses `beginSearchInteraction`; the
/// backend's own choice is back when this drops, even if the test panics.
struct RevealAlways;

impl RevealAlways {
    fn set(on: bool) -> Self {
        MacosTestDriver::reveal_toolbar_search_always(on);
        RevealAlways
    }
}

impl Drop for RevealAlways {
    fn drop(&mut self) {
        MacosTestDriver::reveal_toolbar_search_always(false);
    }
}

/// A narrow window whose search was used and left empty `gap` ago, or until
/// its field has closed to a button. It is key, or else the second
/// window is. Returns the field's width when open, too.
fn left_search(
    placement: ToolbarPlacement,
    key: bool,
    gap: Option<Duration>,
) -> (MacosTestDriver, Retained<NSWindow>, f64) {
    let content = || {
        let body = TextInput::new().test_id("body");
        let ok = Button::new("OK").role(ButtonRole::Default);
        Column::new()
            .child(body.on_focus(|has| log(format!("body {has}"))))
            .child(ok.on_click(|| log("OK")))
            .into()
    };
    let mut driver = driver(search_app_over(260.0, 6, placement, content));
    make_key(&mut driver, WindowId(1));
    let native = driver.window(WindowId(1)).unwrap();
    let field = search_field(&driver);
    QUERY.with(|q| q.borrow().unwrap()).set(String::new());
    search_now(&mut driver);
    driver.run_for(REVEAL);
    assert!(field.currentEditor().is_some(), "the first search");
    let open = field.frame().size.width;
    let other = other_window(native.mtm());
    if !key {
        other.makeKeyAndOrderFront(None);
        wait_for(&mut driver, "the other window to be key", |_| {
            !native.isKeyWindow()
        });
    }
    let body = by_test_id(&driver, "body");
    driver.perform(body, NativeAction::Focus);
    match gap {
        Some(gap) => driver.run_for(gap),
        None => {
            // Or back into the overflow menu, where it came from.
            wait_for(&mut driver, "the field to close to a button", |_| {
                let shut = field.isHiddenOrHasHiddenAncestor();
                field.window().is_none() || shut && field.frame().size.width < 60.0
            });
            // Focused before the closing is over it may stay narrow.
            driver.run_for(REVEAL);
        }
    }
    (driver, other, open)
}

/// The app focuses the search field.
fn search_now(driver: &mut MacosTestDriver) {
    FIND.with(|f| f.borrow().clone().unwrap()).focus();
    let batch = driver.core().flush();
    driver.apply(batch);
}

/// `FocusToolbarItem` for a field that was left empty in a narrow window,
/// where the toolbar closes it to a button: it opens with the focus and keeps
/// it, and takes typing. (macOS 26 takes the focus from it on the way.) The
/// window is key in one round, and in the other a second window is, and both
/// stay so.
fn focusing_a_search_field_that_closed_to_a_button_opens_it() {
    for placement in [ToolbarPlacement::Primary, ToolbarPlacement::Search] {
        for key in [true, false] {
            let what = format!("{placement:?}, key: {key}");
            // A new window each time: one whose field has opened once
            // more may not close it again.
            let (mut driver, other, open) = left_search(placement, key, None);
            let native = driver.window(WindowId(1)).unwrap();
            let field = search_field(&driver);
            let query = QUERY.with(|q| q.borrow().unwrap());

            search_now(&mut driver);
            // Typed while the field opens: it is not selected later.
            let editor = field.currentEditor().expect("an editor");
            // SAFETY: a field editor takes a string.
            unsafe { editor.insertText(ns_string!("eg")) };
            wait_for(&mut driver, "the field to open with the focus", |_| {
                !field.isHiddenOrHasHiddenAncestor()
                    && field.frame().size.width == open
                    && field.currentEditor().is_some()
            });
            driver.run_for(REVEAL);
            assert_eq!(native.isKeyWindow(), key, "{what}: key as before");
            assert_eq!(field.frame().size.width, open, "{what}: it is open");
            let editor = field.currentEditor().expect("the focus");
            // SAFETY: as above.
            unsafe { editor.insertText(ns_string!("gs")) };
            driver.pump(SETTLE);
            assert_eq!(query.get(), "eggs", "{what}");
            other.close();
        }
    }
}

/// Every letter typed from the app's `focus()` on arrives once and in order,
/// through the closing and the opening of the field, and the app hears of
/// nothing else. The item stays in the toolbar. (A field that was still
/// closing may stay narrow.)
fn letters_typed_while_a_search_field_opens_all_arrive() {
    for placement in [
        ToolbarPlacement::Navigation,
        ToolbarPlacement::Primary,
        ToolbarPlacement::Search,
    ] {
        for gap in [None, Some(30), Some(60), Some(120), Some(180)] {
            let what = format!("{placement:?}, left for {gap:?} ms");
            let gap = gap.map(Duration::from_millis);
            let (mut driver, other, _) = left_search(placement, true, gap);
            let native = driver.window(WindowId(1)).unwrap();
            let field = search_field(&driver);
            take_log();
            search_now(&mut driver);
            let (mut typed, mut heard, mut away) = (String::new(), Vec::new(), 0);
            for letter in ('a'..='z').cycle().take(60) {
                away += usize::from(has_no_focus(&native));
                press(&mut driver, Key::Character(letter));
                typed.push(letter);
                heard.push(format!("search {typed}"));
                assert!(field.window().is_some(), "{what}: the item is there");
                driver.run_for(Duration::from_millis(10));
            }
            driver.run_for(REVEAL);
            println!("  {what}: {away} letters while the field was without the focus");
            assert_eq!(QUERY.with(|q| q.borrow().unwrap()).get(), typed, "{what}");
            // (The body's loss of the focus is the app's own doing.)
            let log: Vec<_> = take_log()
                .into_iter()
                .filter(|l| l != "body false")
                .collect();
            assert_eq!(log, heard, "{what}");
            assert!(field.currentEditor().is_some(), "{what}: the focus");
            other.close();
        }
    }
}

/// Whether nothing in `window` has the focus.
fn has_no_focus(window: &NSWindow) -> bool {
    window
        .firstResponder()
        .is_none_or(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), window))
}

fn press(driver: &mut MacosTestDriver, key: Key) {
    driver
        .key_press(WindowId(1), key, Modifiers::default())
        .unwrap();
}

/// A key that comes while the focus is on its way back to a search field does
/// what it does in the field: a letter goes behind what was typed, and Return
/// and Escape are not the window's.
fn a_key_while_a_search_field_waits_for_the_focus_is_the_fields() {
    let letter = Key::Character('x');
    let keys = [letter, Key::Character(' '), Key::Enter, Key::Escape];
    for key in keys {
        let mut told = Vec::new();
        for way in ["none", "hidden"] {
            let what = format!("{key:?}, {way}");
            let (mut driver, other, _) = left_search(ToolbarPlacement::Primary, true, None);
            let native = driver.window(WindowId(1)).unwrap();
            let field = search_field(&driver);
            search_now(&mut driver);
            wait_for(&mut driver, "the field to open with the focus", |_| {
                !field.isHiddenOrHasHiddenAncestor()
                    && field.frame().size.width > 100.0
                    && field.currentEditor().is_some()
            });
            press(&mut driver, Key::Character('e'));
            press(&mut driver, Key::Character('g'));
            take_log();
            // As the toolbar does.
            field.setHidden(way == "hidden");
            assert_eq!(has_no_focus(&native), way != "none", "{what}: the focus");
            assert!(field.window().is_some(), "{what}: the item is there");
            assert_eq!(take_log(), Vec::<String>::new(), "{what}: the app hears");
            press(&mut driver, key);
            field.setHidden(false);
            driver.run_for(REVEAL);
            let log = take_log();
            println!(
                "  {what}: {log:?}, focus {}",
                field.currentEditor().is_some()
            );
            told.push((log, field.currentEditor().is_some()));
            other.close();
        }
        assert_eq!(told[1].0, told[0].0, "{key:?}: as with the focus there");
        assert!(key != letter || told[0].0 == ["search egx"], "{told:?}");
    }
}

/// What the app or the user wants after the app focused a closed search
/// field stands: the field does not take the focus back, then or later.
/// Neither does one that loses the focus once it is open.
fn a_search_field_that_opens_gives_way_to_what_comes_after_it() {
    type Next = fn(&mut MacosTestDriver, &NSWindow);
    // What takes the focus by itself (`true`), and what only ends the wish.
    let cases: [(&str, bool, Next); 8] = [
        ("the app focuses a widget", true, |driver, _| {
            let body = by_test_id(driver, "body");
            driver.perform(body, NativeAction::Focus);
        }),
        ("the user clicks a widget", true, |driver, _| {
            let body = by_test_id(driver, "body");
            let frame = driver.snapshot(body).unwrap().frame;
            let (x, y) = (frame.x + 5.0, frame.y + 5.0);
            let button = PointerButton::Primary;
            driver.pointer_down(WindowId(1), x, y, button).unwrap();
            driver.pointer_up(WindowId(1), x, y, button).unwrap();
        }),
        ("Escape", false, |driver, _| {
            press(driver, Key::Escape);
        }),
        ("Tab", true, |driver, _| {
            press(driver, Key::Tab);
        }),
        ("another window", false, |_, other| {
            other.makeKeyAndOrderFront(None)
        }),
        ("a dialog", false, |driver, other| {
            let native = driver.window(WindowId(1)).unwrap();
            native.beginSheet_completionHandler(other, None);
        }),
        ("a menu", false, |_, _| {
            // What AppKit says when one opens and closes: opening it would
            // wait here for the user.
            let menu = objc2_app_kit::NSMenu::new(MainThreadMarker::new().unwrap());
            let center = NSNotificationCenter::defaultCenter();
            // SAFETY: AppKit's constants, with the menu they are about.
            unsafe {
                for name in [
                    objc2_app_kit::NSMenuDidBeginTrackingNotification,
                    objc2_app_kit::NSMenuDidEndTrackingNotification,
                ] {
                    center.postNotificationName_object(name, Some(&menu));
                }
            }
        }),
        ("the focus goes once it is open", true, |driver, _| {
            let field = search_field(driver);
            wait_for(driver, "the field to open with the focus", |_| {
                !field.isHiddenOrHasHiddenAncestor() && field.currentEditor().is_some()
            });
            driver.run_for(REVEAL);
            let native = driver.window(WindowId(1)).unwrap();
            native.makeFirstResponder(None);
        }),
    ];
    // Whether the toolbar takes the focus as it opens the field, as macOS 26
    // does and 15 does not.
    let lends = {
        let (mut driver, other, _) = left_search(ToolbarPlacement::Primary, true, None);
        let ends = Rc::new(std::cell::Cell::new(0));
        let count = ends.clone();
        let ended = block2::RcBlock::new(move |_: std::ptr::NonNull<NSNotification>| {
            count.set(count.get() + 1);
        });
        search_now(&mut driver);
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: AppKit's constant; posted and run on this thread.
        let observer = unsafe {
            let name = Some(NSTextDidEndEditingNotification);
            center.addObserverForName_object_queue_usingBlock(name, None, None, &ended)
        };
        driver.run_for(REVEAL);
        // SAFETY: the token the center returned.
        unsafe { center.removeObserver((*observer).as_ref()) };
        other.close();
        ends.get() > 0
    };
    println!("  the toolbar takes the focus for a moment: {lends}");
    assert!(lends || macos_major() != 26, "what macOS 26 does");
    for (what, takes, next) in cases {
        for after in [0, 30] {
            let what = format!("{what}, after {after} ms");
            let (mut driver, other, _) = left_search(ToolbarPlacement::Primary, true, None);
            let native = driver.window(WindowId(1)).unwrap();
            let field = search_field(&driver);
            search_now(&mut driver);
            let opens = after == 0 && lends;
            driver.run_for(Duration::from_millis(after));
            next(&mut driver, &other);
            let editing = || field.currentEditor().is_some();
            let (mut gone, mut back) = (!editing(), false);
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_millis(2600) {
                driver.run_for(Duration::from_millis(5));
                back |= gone && editing();
                gone |= !editing();
            }
            println!("  {what}: opens {opens}, gone {gone}, back {back}");
            assert!(!back, "{what}: the field took the focus back");
            assert!(gone || !(takes || opens), "{what}: the focus went");
            if native.attachedSheet().is_some() {
                native.endSheet(&other);
            }
            other.close();
        }
    }
}

/// Another window, which can take the keyboard from the app's.
fn other_window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let rect = NSRect::new(NSPoint::new(700.0, 300.0), NSSize::new(200.0, 100.0));
    // SAFETY: NSWindow's designated initializer, and its plain property: the
    // `Retained` alone owns it.
    unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Titled,
            objc2_app_kit::NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    }
}

/// Whatever the app or the user focuses while a toolbar search field
/// widens keeps the focus; with no such choice the field has it, and a
/// choice of the field itself counts too. `beginSearchInteraction`, which
/// a field that is not in the window needs, focuses the field once more
/// when its animation ends, so every case runs with it too.
fn a_later_focus_choice_wins_over_a_toolbar_search_reveal() {
    type Choice = fn(&mut MacosTestDriver, WidgetId);
    let focus: Choice = |driver, body| driver.perform(body, NativeAction::Focus);
    let click: Choice = |driver, body| {
        let frame = driver.snapshot(body).unwrap().frame;
        let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        let window = WindowId(1);
        driver
            .pointer_down(window, x, y, PointerButton::Primary)
            .unwrap();
        driver
            .pointer_up(window, x, y, PointerButton::Primary)
            .unwrap();
    };
    let search: Choice = |driver, _| {
        FIND.with(|f| f.borrow().clone().unwrap()).focus();
        let batch = driver.core().flush();
        driver.apply(batch);
    };
    // What happens while the field widens, how long after the start, and
    // whether the field has the focus in the end. The driver holds a press
    // on a text field for 0.1 s, so the last click is still down when the
    // reveal ends, about 0.2 s after its start.
    let cases: [(&str, u64, &[Choice], bool); 6] = [
        ("nothing", 0, &[], true),
        ("the app focuses a widget", 0, &[focus], false),
        ("the app does so later", 100, &[focus], false),
        ("the user clicks a widget", 0, &[click], false),
        ("the user holds the press", 150, &[click], false),
        ("the app changes its mind", 0, &[focus, search], true),
    ];
    for reveal in [false, true] {
        for (what, after, choices, searching) in cases {
            let what = format!("{what}, beginSearchInteraction: {reveal}");
            let _reveal = RevealAlways::set(reveal);
            // A new window each time: an item that has widened once is not
            // squeezed again.
            let mut driver = driver(search_control_app(260.0, 6));
            make_key(&mut driver, WindowId(1));
            let field = search_field(&driver);
            let body = by_test_id(&driver, "body");
            let squeezed = field.frame().size.width;

            search(&mut driver, body);
            driver.run_for(Duration::from_millis(after));
            for choice in choices {
                choice(&mut driver, body);
            }
            driver.run_for(REVEAL);
            let width = field.frame().size.width;
            assert!(
                width > squeezed,
                "{what}: the field widened from {squeezed} to {width}"
            );
            assert_eq!(
                field.currentEditor().is_some(),
                searching,
                "{what}: the search field is editing"
            );
            assert_eq!(
                driver.snapshot(body).unwrap().focused,
                !searching,
                "{what}: the widget has focus"
            );
        }
    }
}

// ---- split views ---------------------------------------------------------------

const AUTOSAVE: &str = "chrome-test";

fn split_app(autosave: Option<&'static str>) -> App {
    take_changes();
    App::new().window(
        Window::new("Split", move || {
            let split = SplitView::new()
                .pane(
                    Pane::new(TextInput::new().test_id("search"))
                        .size(220.0)
                        .limits(150.0, 400.0)
                        .collapsible(),
                )
                .pane(
                    Pane::new(Text::new("content").test_id("content")).limits(200.0, f32::INFINITY),
                )
                .on_change(|c| CHANGES.with(|l| l.borrow_mut().push(c)))
                .test_id("split");
            match autosave {
                Some(name) => split.autosave(name),
                None => split,
            }
            .into()
        })
        .size(800.0, 500.0),
    )
}

fn pane_widths(driver: &MacosTestDriver, split: WidgetId) -> Vec<(f64, f64, bool)> {
    driver
        .split_panes(split)
        .iter()
        .map(|p| (p.frame().origin.x, p.frame().size.width, p.isHidden()))
        .collect()
}

fn split_panes_are_laid_out_side_by_side() {
    let driver = driver(split_app(None));
    let split = only(&driver, WidgetKind::SplitView);
    let view = driver.view(split).unwrap();
    assert!(view.isKindOfClass(objc2_app_kit::NSSplitView::class()));
    assert_eq!(view.frame().size.width, 800.0);
    assert_eq!(
        pane_widths(&driver, split),
        [(0.0, 220.0, false), (221.0, 579.0, false)]
    );
    // Widgets live in their pane's container.
    let content = by_test_id(&driver, "content");
    let panes = driver.split_panes(split);
    let parent = unsafe { driver.view(content).unwrap().superview() }.unwrap();
    assert!(std::ptr::eq(&*parent, &*panes[1]));
    assert_eq!(driver.split_divider_x(split, 0), Some(220.0));
}

fn dragging_a_divider_resizes_within_the_limits_and_collapses() {
    let mut driver = driver(split_app(None));
    let window = WindowId(1);
    make_key(&mut driver, window);
    let split = only(&driver, WidgetKind::SplitView);
    driver.drag_split_divider(split, 0, 300.0).unwrap();
    driver.pump(SETTLE);
    assert_eq!(pane_widths(&driver, split)[0], (0.0, 300.0, false));
    let changes = take_changes();
    assert_eq!(
        changes.last().map(|c| c.sizes[0]),
        Some(300.0),
        "{changes:?}"
    );

    // Past the maximum: held at it.
    driver.drag_split_divider(split, 0, 700.0).unwrap();
    driver.pump(SETTLE);
    assert_eq!(pane_widths(&driver, split)[0], (0.0, 400.0, false));
    assert_eq!(pane_widths(&driver, split)[1].0, 401.0);

    // Below half the minimum: collapsed, the content takes the width.
    driver.drag_split_divider(split, 0, 40.0).unwrap();
    driver.pump(SETTLE);
    let widths = pane_widths(&driver, split);
    assert!(widths[0].2, "the sidebar is hidden: {widths:?}");
    assert_eq!((widths[1].0, widths[1].1), (0.0, 800.0));
    let last = take_changes().pop().expect("a change");
    assert_eq!(last.collapsed, [true, false]);
}

/// `SplitDividers::Fixed`, in the split view's own view and in the window's sidebar
/// layout: the user moves nothing, the window's size is the user's as before, and
/// the pane goes and comes with it and has the size that the app gives it.
fn a_fixed_divider_stays_and_the_window_still_resizes() {
    let window = WindowId(1);
    for sidebar in [false, true] {
        let width = signal(220.0);
        let app = App::new().window(
            Window::new("Fixed", move || {
                let split = move || {
                    let mut pane = Pane::new(Text::new("sidebar").test_id("sidebar"));
                    if sidebar {
                        pane = pane.sidebar();
                    }
                    SplitView::new()
                        .pane(pane.size(width.get()).limits(150.0, 400.0).collapsible())
                        .pane(Pane::new(Text::new("content")).limits(200.0, f32::INFINITY))
                        .collapse_below(600.0)
                        .dividers(SplitDividers::Fixed)
                        .into()
                };
                Dyn::new(split).into()
            })
            .size(800.0, 500.0),
        );
        let mut driver = driver(app);
        make_key(&mut driver, window);
        // Where the content begins: after the line, or at the window's edge.
        let content = |driver: &MacosTestDriver| {
            let split = only(driver, WidgetKind::SplitView);
            let pane = driver.split_panes(split).swap_remove(1);
            pane.convertRect_toView(pane.bounds(), None).origin.x
        };
        let split = only(&driver, WidgetKind::SplitView);
        for to in [300.0, 40.0] {
            // The driver may refuse it, as AppKit does.
            let _ = driver.drag_split_divider(split, 0, to);
            driver.run_for(QUIET);
            assert_eq!(content(&driver), 221.0, "{sidebar}, dragged to {to}");
        }
        for (wide, x) in [
            (1000.0, 221.0),
            (640.0, 221.0),
            (500.0, 0.0),
            (900.0, 221.0),
        ] {
            driver.resize_window(window, wide, 500.0).unwrap();
            driver.run_for(QUIET);
            let now = driver.window(window).unwrap().contentView().unwrap();
            assert_eq!(now.frame().size.width, f64::from(wide), "{sidebar}");
            assert_eq!(content(&driver), x, "{sidebar}, {wide} wide");
        }
        width.set(300.0);
        flush(&mut driver);
        assert_eq!(content(&driver), 301.0, "{sidebar}, the app's size");
    }
}

fn a_split_view_restores_its_autosaved_positions() {
    MacosTestDriver::forget_split_positions(AUTOSAVE);
    {
        let mut driver = driver(split_app(Some(AUTOSAVE)));
        make_key(&mut driver, WindowId(1));
        let split = only(&driver, WidgetKind::SplitView);
        driver.drag_split_divider(split, 0, 300.0).unwrap();
        driver.pump(SETTLE);
        assert_eq!(pane_widths(&driver, split)[0].1, 300.0);
    }
    let driver = driver(split_app(Some(AUTOSAVE)));
    let split = only(&driver, WidgetKind::SplitView);
    let widths = pane_widths(&driver, split);
    MacosTestDriver::forget_split_positions(AUTOSAVE);
    assert_eq!(widths[0], (0.0, 300.0, false));
    // The core was told, so its layout agrees.
    let content = by_test_id(&driver, "content");
    assert_eq!(driver.snapshot(content).unwrap().frame.x, 0.0);
    assert_eq!(widths[1].0, 301.0);
}

fn the_toolbar_tracking_separator_lines_up_with_the_divider() {
    let app = App::new().window(
        Window::new("Sidebar", || {
            SplitView::new()
                .pane(
                    Pane::new(Text::new("sidebar"))
                        .size(220.0)
                        .limits(150.0, 400.0)
                        .collapsible(),
                )
                .pane(Pane::new(Text::new("content")).limits(200.0, f32::INFINITY))
                .into()
        })
        .style(WindowStyle::FullSizeContent)
        .size(800.0, 500.0)
        .toolbar(|| {
            Toolbar::new()
                .item(
                    ToolbarItem::button("Sidebar")
                        .icon(Icon::Sidebar)
                        .placement(aluminium_core::ToolbarPlacement::Navigation),
                )
                .item(ToolbarItem::button("Add").icon(Icon::Add))
        }),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    make_key(&mut driver, window);
    driver.pump(SETTLE);
    let order = driver.toolbar_order(window);
    assert!(
        order.iter().any(|o| o == "aluminium.tracking-separator"),
        "{order:?}"
    );
    assert_eq!(
        driver.window(window).unwrap().titleVisibility(),
        objc2_app_kit::NSWindowTitleVisibility::Hidden,
        "the title would push the sidebar items past the divider"
    );
    let separator = driver
        .toolbar_item_frame(window, "aluminium.tracking-separator")
        .expect("the tracking separator is on screen");
    let split = only(&driver, WidgetKind::SplitView);
    let view = driver.view(split).unwrap();
    let divider = driver.split_divider_x(split, 0).unwrap();
    let divider_x = view
        .convertPoint_toView(NSPoint::new(f64::from(divider) + 0.5, 0.0), None)
        .x;
    let separator_x = separator.origin.x + separator.size.width / 2.0;
    assert!(
        (separator_x - divider_x).abs() <= 1.0,
        "separator centred at {separator_x} ({separator:?}), divider centred at {divider_x}"
    );
    // It follows a drag, as the window next draws.
    driver.drag_split_divider(split, 0, 300.0).unwrap();
    assert_eq!(driver.split_divider_x(split, 0), Some(300.0));
    let divider_x = view.convertPoint_toView(NSPoint::new(300.5, 0.0), None).x;
    wait_for(&mut driver, "the separator to the divider", |driver| {
        let separator = driver
            .toolbar_item_frame(window, "aluminium.tracking-separator")
            .unwrap();
        let separator_x = separator.origin.x + separator.size.width / 2.0;
        (separator_x - divider_x).abs() <= 1.0
    });
}

thread_local!(static SPLIT_ON: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) });

fn a_split_coming_and_going_keeps_the_toolbar_and_its_search_text() {
    let app = App::new().window(
        Window::new("Main", || {
            let on = signal(false);
            SPLIT_ON.with(|s| *s.borrow_mut() = Some(on));
            aluminium_core::view::Dyn::new(move || {
                if on.get() {
                    SplitView::new()
                        .pane(Pane::new(Text::new("sidebar")).size(220.0))
                        .pane(Pane::new(Text::new("content")))
                        .into()
                } else {
                    Text::new("no split").into()
                }
            })
            .grow()
            .into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 400.0)
        .toolbar(|| {
            Toolbar::new()
                .item(
                    ToolbarItem::button("Sidebar")
                        .icon(Icon::Sidebar)
                        .placement(aluminium_core::ToolbarPlacement::Navigation),
                )
                .item(ToolbarItem::search("Search"))
        }),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    driver.pump(SETTLE);
    let toolbar = driver.native_toolbar(window).unwrap();
    let search_id = item_id(&driver, "Search");
    let field = |driver: &MacosTestDriver| {
        driver
            .toolbar_item(window, search_id)
            .unwrap()
            .downcast::<NSSearchToolbarItem>()
            .unwrap()
            .searchField()
    };
    field(&driver).setStringValue(&NSString::from_str("budget"));
    let tracking = |driver: &MacosTestDriver| {
        driver
            .toolbar_order(window)
            .iter()
            .any(|o| o == "aluminium.tracking-separator")
    };
    let title = |driver: &MacosTestDriver| driver.window(window).unwrap().titleVisibility();
    assert!(!tracking(&driver));
    assert_eq!(
        title(&driver),
        objc2_app_kit::NSWindowTitleVisibility::Visible
    );

    let set = |driver: &mut MacosTestDriver, on: bool| {
        SPLIT_ON.with(|s| s.borrow().unwrap().set(on));
        let batch = driver.core().flush();
        driver.apply(batch);
        driver.pump(SETTLE);
    };
    set(&mut driver, true);
    assert!(tracking(&driver), "{:?}", driver.toolbar_order(window));
    assert_eq!(
        toolbar.items().count(),
        driver.toolbar_order(window).len(),
        "the separator is in the toolbar itself"
    );
    assert_eq!(
        title(&driver),
        objc2_app_kit::NSWindowTitleVisibility::Hidden
    );
    assert!(
        std::ptr::eq(&*driver.native_toolbar(window).unwrap(), &*toolbar),
        "the toolbar was rebuilt"
    );
    assert_eq!(field(&driver).stringValue().to_string(), "budget");

    set(&mut driver, false);
    assert!(!tracking(&driver), "{:?}", driver.toolbar_order(window));
    assert_eq!(toolbar.items().count(), driver.toolbar_order(window).len());
    assert_eq!(
        title(&driver),
        objc2_app_kit::NSWindowTitleVisibility::Visible
    );
    assert!(std::ptr::eq(
        &*driver.native_toolbar(window).unwrap(),
        &*toolbar
    ));
    assert_eq!(field(&driver).stringValue().to_string(), "budget");
}

/// A content split under a toolbar with no sidebar toggle: nothing goes
/// over a sidebar, so the title stays.
fn a_split_without_a_sidebar_toggle_keeps_the_title() {
    let app = App::new().window(
        Window::new("Main", || {
            SplitView::new()
                .pane(Pane::new(Text::new("left")))
                .pane(Pane::new(Text::new("right")))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(800.0, 400.0)
        .toolbar(|| Toolbar::new().item(ToolbarItem::button("Add").icon(Icon::Add))),
    );
    let mut driver = driver(app);
    driver.pump(SETTLE);
    assert_eq!(
        driver.window(WindowId(1)).unwrap().titleVisibility(),
        objc2_app_kit::NSWindowTitleVisibility::Visible
    );
}

// ---- icons -----------------------------------------------------------------------

fn every_icon_is_an_sf_symbol_on_this_system() {
    let missing: Vec<String> = Icon::ALL
        .iter()
        .filter_map(|&icon| {
            let Some(name) = MacosTestDriver::sf_symbol(icon) else {
                return Some(format!("{icon:?}: no symbol"));
            };
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(name),
                None,
            )
            .is_none()
            .then(|| format!("{icon:?}: {name}"))
        })
        .collect();
    assert!(missing.is_empty(), "missing SF Symbols: {missing:?}");
}

fn an_icon_is_rendered_at_the_backing_scale() {
    let app = App::new().window(
        Window::new("Icon", || {
            Column::new()
                .padding(20.0)
                .child(aluminium_core::icon(Icon::Settings).test_id("icon"))
                .into()
        })
        .size(200.0, 200.0),
    );
    let driver = driver(app);
    let id = by_test_id(&driver, "icon");
    assert_eq!(driver.image_symbol(id).as_deref(), Some("gearshape"));
    let view = driver.view(id).unwrap();
    let layer = view.layer().expect("layer-backed");
    let scale = view.window().unwrap().backingScaleFactor();
    assert_eq!(
        layer.contentsScale(),
        scale,
        "contents at the backing scale"
    );
    // SAFETY: reading the layer's contents on the main thread.
    assert!(unsafe { layer.contents() }.is_some(), "the symbol is drawn");
}

/// A symbol contained in its frame is rendered to fit and centred (crisp);
/// one that stretches or covers its frame is scaled by the layer as the
/// app's `Fit` says, as any image is.
fn a_symbol_keeps_its_fit_outside_list_rows() {
    use aluminium_core::ImageFit;
    let symbol = |fit: ImageFit, id: &'static str| {
        aluminium_core::Image::symbol("square")
            .width(120.0)
            .height(30.0)
            .fit(fit)
            .test_id(id)
    };
    let app = App::new().window(
        Window::new("Fits", move || {
            Column::new()
                .padding(20.0)
                .gap(10.0)
                .child(symbol(ImageFit::Contain, "contain"))
                .child(symbol(ImageFit::Stretch, "stretch"))
                .child(symbol(ImageFit::Cover, "cover"))
                .into()
        })
        .size(300.0, 200.0),
    );
    let driver = driver(app);
    let gravity = |id: &str| {
        let view = driver.view(by_test_id(&driver, id)).unwrap();
        view.layer().unwrap().contentsGravity().to_string()
    };
    assert_eq!(gravity("contain"), "center");
    assert_eq!(gravity("stretch"), "resize");
    assert_eq!(gravity("cover"), "resizeAspectFill");
}

// ---- scrolling into view -------------------------------------------------------

thread_local! {
    static HANDLE: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
}

fn scroll_to_visible_scrolls_the_widget_into_view() {
    let app = App::new().window(
        Window::new("Scroll", || {
            let handle = FocusHandle::new();
            HANDLE.with(|h| *h.borrow_mut() = Some(handle.clone()));
            Scroll::new(
                Column::new()
                    .child(Button::new("top"))
                    .child(Spacer::fixed(2000.0))
                    .child(Button::new("far").focus_handle(&handle).test_id("far")),
            )
            .into()
        })
        .size(300.0, 300.0),
    );
    let mut driver = driver(app);
    let far = by_test_id(&driver, "far");
    let view = driver.view(far).unwrap();
    let scroll = scroll_view_of(&view).expect("in a scroll view");
    let visible = |scroll: &NSScrollView, view: &NSView| {
        let clip = scroll.contentView();
        let frame = view.convertRect_toView(view.bounds(), Some(&clip));
        let bounds = clip.bounds();
        frame.origin.y >= bounds.origin.y - 0.5
            && frame.origin.y + frame.size.height <= bounds.origin.y + bounds.size.height + 0.5
    };
    assert!(!visible(&scroll, &view), "starts out of view");
    HANDLE.with(|h| h.borrow().as_ref().unwrap().scroll_to_visible());
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert!(visible(&scroll, &view), "scrolled into view");
}

fn dropping_the_app_removes_the_scroller_observer() {
    let weak = objc2::rc::autoreleasepool(|_| {
        let driver = driver(App::new().window(Window::new("Scroll", || Text::new("a").into())));
        objc2::rc::Weak::from_retained(&driver.scroller_observer())
    });
    assert!(objc2::rc::autoreleasepool(|_| weak.load().is_none()));
}

const STYLE_TEST: &str = "chrome::a_scroller_style_change_reflows_every_window";

/// Give each child process the destination preference. Start both
/// windows at the other style, then have AppKit report the preference.
fn a_scroller_style_change_reflows_every_window() {
    use objc2_app_kit::{NSPreferredScrollerStyleDidChangeNotification, NSScrollerStyle};
    let Ok(mode) = std::env::var("ALUMINIUM_TEST_SCROLL_STYLE") else {
        for mode in ["Always", "WhenScrolling"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .env("ALUMINIUM_TEST_SCROLL_STYLE", mode)
                .args([STYLE_TEST, "-AppleShowScrollBars", mode])
                .status()
                .unwrap();
            assert!(status.success(), "{mode} exited with {status}");
        }
        return;
    };
    let (from, to) = if mode == "Always" {
        (NSScrollerStyle::Overlay, NSScrollerStyle::Legacy)
    } else {
        (NSScrollerStyle::Legacy, NSScrollerStyle::Overlay)
    };
    let window = |name: &'static str, width| {
        Window::new(name, move || {
            Scroll::new(
                Column::new()
                    .align(Align::Stretch)
                    .gap(320.0)
                    .child(Text::new("Top"))
                    .child(TextInput::new().width_percent(100.0).test_id(name)),
            )
            .into()
        })
        .size(width, 200.0)
    };
    for production in [true, false] {
        let app = App::new()
            .window(window("one", 300.0))
            .window(window("two", 380.0));
        let mut driver = if production {
            MacosTestDriver::new(app)
        } else {
            MacosTestDriver::with_measurer(app, aluminium_core::HeuristicMeasurer)
        }
        .unwrap();
        driver.pump(SETTLE);
        let fields = ["one", "two"].map(|name| {
            let field = driver.view(by_test_id(&driver, name)).unwrap();
            let scroll = scroll_view_of(&field).unwrap();
            assert_eq!(scroll.scrollerStyle(), to);
            (scroll, field)
        });
        let check = |style| {
            for (scroll, field) in &fields {
                let width = scroll.contentView().bounds().size.width;
                assert_eq!(scroll.scrollerStyle(), style);
                assert_eq!(
                    width < scroll.bounds().size.width,
                    style == NSScrollerStyle::Legacy
                );
                assert_eq!(
                    field.frame().size.width,
                    width,
                    "production={production} {style:?}"
                );
            }
        };
        for (scroll, _) in &fields {
            scroll.setScrollerStyle(from);
        }
        driver.set_scroller_style(from);
        driver.pump(SETTLE);
        check(from);
        // A synthetic notification alone doesn't retile AppKit's views.
        // Reproduce that part of the system change in both windows.
        for (scroll, _) in &fields {
            scroll.setScrollerStyle(to);
        }
        // SAFETY: AppKit's immutable notification name, on the main thread.
        unsafe {
            NSNotificationCenter::defaultCenter()
                .postNotificationName_object(NSPreferredScrollerStyleDidChangeNotification, None);
        }
        driver.pump(SETTLE);
        check(to);
    }
}

const LEGACY_SCROLL_TEST: &str =
    "chrome::revealing_a_field_with_legacy_scrollers_keeps_the_left_edge";

/// A mouse or “Show scroll bars: Always” gives AppKit a non-overlay
/// scroller. Ask for it in this process alone, before AppKit starts.
fn revealing_a_field_with_legacy_scrollers_keeps_the_left_edge() {
    use objc2_app_kit::NSScrollerStyle;
    if std::env::var_os("ALUMINIUM_TEST_LEGACY_SCROLL").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("ALUMINIUM_TEST_LEGACY_SCROLL", "1")
            .args([LEGACY_SCROLL_TEST, "-AppleShowScrollBars", "Always"])
            .status()
            .unwrap();
        assert!(
            status.success(),
            "legacy scroller test exited with {status}"
        );
        return;
    }
    for production in [true, false] {
        let app = App::new().window(
            Window::new("Scroll", || {
                Scroll::new(
                    Column::new()
                        .align(Align::Stretch)
                        .padding(4.0)
                        .gap(320.0)
                        .child(Text::new("Top"))
                        .child(TextInput::new().width_percent(100.0).test_id("far")),
                )
                .into()
            })
            .size(300.0, 200.0),
        );
        let mut driver = if production {
            MacosTestDriver::new(app)
        } else {
            MacosTestDriver::with_measurer(app, aluminium_core::HeuristicMeasurer)
        }
        .unwrap();
        driver.pump(SETTLE);
        let id = by_test_id(&driver, "far");
        let field = driver.view(id).unwrap();
        let scroll = scroll_view_of(&field).unwrap();
        assert_eq!(scroll.scrollerStyle(), NSScrollerStyle::Legacy);
        let clip = scroll.contentView();
        assert!(clip.bounds().size.width < scroll.bounds().size.width);
        driver.apply(vec![Mutation::ScrollToVisible { id }]);
        driver.pump(SETTLE);
        let shown = clip.bounds();
        let frame = field.convertRect_toView(field.bounds(), Some(&clip));
        assert!(shown.origin.y > 0.0);
        assert_eq!(shown.origin.x, 0.0, "production={production}");
        assert_eq!(
            frame.origin.x + frame.size.width,
            shown.size.width - 4.0,
            "production={production}"
        );
        assert_eq!(
            f64::from(driver.core().metrics().scroll_metrics().reserved()),
            scroll.bounds().size.width - shown.size.width
        );
    }
}

fn scroll_view_of(view: &NSView) -> Option<Retained<NSScrollView>> {
    let mut at = unsafe { view.superview() };
    while let Some(v) = at {
        if let Ok(scroll) = v.clone().downcast::<NSScrollView>() {
            return Some(scroll);
        }
        at = unsafe { v.superview() };
    }
    None
}

// ---- metrics ---------------------------------------------------------------------

/// Each reported layout metric is the spacing of the AppKit container it
/// was measured from.
fn layout_metrics_are_measured_from_appkit_containers() {
    let mtm = MainThreadMarker::new().unwrap();
    let driver = driver(App::new().window(Window::new("M", || Text::new("m").into())));
    let metrics = driver.layout_metrics();

    // Auto Layout's standard superview spacing: `|-[v]-|`.
    let container = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 300.0)),
    );
    let child = NSView::new(mtm);
    child.setTranslatesAutoresizingMaskIntoConstraints(false);
    container.addSubview(&child);
    let any: &objc2::runtime::AnyObject = &child;
    let views = NSDictionary::from_slices(&[ns_string!("v")], &[any]);
    let constraints = unsafe {
        NSLayoutConstraint::constraintsWithVisualFormat_options_metrics_views(
            ns_string!("H:|-[v]-|"),
            NSLayoutFormatOptions::empty(),
            None,
            &views,
        )
    };
    NSLayoutConstraint::activateConstraints(&constraints);
    container.layoutSubtreeIfNeeded();
    assert_eq!(f64::from(metrics.window_margin), child.frame().origin.x);
    assert!(metrics.window_margin > 0.0);

    let stack = NSStackView::stackViewWithViews(&NSArray::new(), mtm);
    assert_eq!(f64::from(metrics.control), stack.spacing());
    let grid = NSGridView::new(mtm);
    assert_eq!(f64::from(metrics.related), grid.rowSpacing());
}

/// Each control's reported alignment rect is its frame less AppKit's
/// `alignmentRectInsets`, and its first baseline AppKit's
/// `firstBaselineOffsetFromTop`.
fn alignment_rects_and_baselines_are_appkits() {
    let app = App::new().window(
        Window::new("Controls", || {
            Column::new()
                .padding(20.0)
                .gap(12.0)
                .child(Button::new("Push"))
                .child(Checkbox::new("Check"))
                .child(TextInput::new().test_id("field"))
                .child(Select::new(vec!["One".to_string(), "Two".to_string()]))
                .child(Text::new("Label"))
                .into()
        })
        .size(300.0, 300.0),
    );
    let driver = driver(app);
    let mut insetted = 0;
    for kind in [
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::TextInput,
        WidgetKind::Select,
        WidgetKind::Label,
    ] {
        let id = only(&driver, kind);
        let view = driver.view(id).unwrap();
        let snapshot = driver.snapshot(id).unwrap();
        let frame = view.frame();
        let insets = view.alignmentRectInsets();
        if insets.top + insets.left + insets.bottom + insets.right > 0.0 {
            insetted += 1;
        }
        let rect = snapshot.alignment_rect.expect("an alignment rect");
        let expected = [
            frame.origin.x + insets.left,
            frame.origin.y + insets.top,
            frame.size.width - insets.left - insets.right,
            frame.size.height - insets.top - insets.bottom,
        ];
        let got = [rect.x, rect.y, rect.width, rect.height].map(f64::from);
        for (g, e) in got.iter().zip(expected) {
            assert!((g - e).abs() < 0.01, "{kind:?}: {got:?} != {expected:?}");
        }
        let baseline = snapshot.first_baseline.expect("a baseline");
        let expected = frame.origin.y + view.firstBaselineOffsetFromTop();
        assert!(
            (f64::from(baseline) - expected).abs() < 0.01,
            "{kind:?}: baseline {baseline} != {expected}"
        );
        assert!(baseline > rect.y && baseline <= rect.y + rect.height + 4.0);
    }
    assert!(insetted > 0, "AppKit insets some control's alignment rect");
}

/// A number input's baseline is its field's (not the wrapper's top), a
/// radio group's its first row's, each where AppKit draws it, read in the
/// window and compared with the readback in the widget's parent.
fn a_composite_reports_its_text_bearing_childs_baseline() {
    use objc2_app_kit::{NSButton, NSTextField};
    let app = App::new().window(
        Window::new("Composites", || {
            Column::new()
                .padding(20.0)
                .gap(12.0)
                .child(Text::new("Above"))
                .child(NumberInput::new(0.0, 10.0).bind(signal(3.0)))
                .child(RadioGroup::new(["Small", "Medium", "Large"]).bind(signal(0)))
                .into()
        })
        .size(300.0, 300.0),
    );
    let driver = driver(app);
    // The drawn baseline of `child` (a descendant of `view`), in window
    // coordinates (y up).
    let drawn = |child: &NSView| {
        let rect = in_window(child);
        rect.origin.y + rect.size.height - child.firstBaselineOffsetFromTop()
    };
    for kind in [WidgetKind::NumberInput, WidgetKind::RadioGroup] {
        let id = only(&driver, kind);
        let view = driver.view(id).unwrap();
        let text: Retained<NSView> = match kind {
            WidgetKind::NumberInput => find_subview::<NSTextField>(&view)
                .expect("a field")
                .into_super()
                .into_super(),
            _ => find_subview::<NSButton>(&view)
                .expect("a radio row")
                .into_super()
                .into_super(),
        };
        let baseline = driver
            .snapshot(id)
            .unwrap()
            .first_baseline
            .unwrap_or_else(|| panic!("{kind:?} reports no baseline"));
        // SAFETY: the view is in a window; its superview is valid.
        let parent = unsafe { view.superview() }.unwrap();
        let read = parent
            .convertPoint_toView(NSPoint::new(0.0, f64::from(baseline)), None)
            .y;
        let expected = drawn(&text);
        assert!(
            (read - expected).abs() < 0.5,
            "{kind:?}: read back at {read} in the window, drawn at {expected}"
        );
    }
}

/// The first subview of `view` (depth first, `view` excluded) of class `T`.
fn find_subview<T: objc2::DowncastTarget>(view: &NSView) -> Option<Retained<T>> {
    for sub in view.subviews().iter() {
        if let Ok(found) = sub.clone().downcast::<T>() {
            return Some(found);
        }
        if let Some(found) = find_subview::<T>(&sub) {
            return Some(found);
        }
    }
    None
}

// ---- pointer ---------------------------------------------------------------------

fn the_middle_button_is_reported() {
    take_log();
    let app = App::new().window(
        Window::new("Middle", || {
            Column::new()
                .padding(20.0)
                .child(Surface::new().width(200.0).height(100.0).on_pointer_events(
                    PointerMask::ALL,
                    |e: PointerEvent| {
                        let phase = match e.phase {
                            PointerPhase::Down => "down",
                            PointerPhase::Up => "up",
                            PointerPhase::Move => "move",
                            _ => "other",
                        };
                        log(format!("{phase} {:?}", e.button));
                    },
                ))
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = driver(app);
    let window = WindowId(1);
    make_key(&mut driver, window);
    driver
        .pointer_down(window, 50.0, 50.0, PointerButton::Middle)
        .unwrap();
    driver
        .pointer_up(window, 50.0, 50.0, PointerButton::Middle)
        .unwrap();
    driver.pump(SETTLE);
    let log = take_log();
    assert_eq!(
        log.iter()
            .filter(|l| !l.starts_with("move"))
            .collect::<Vec<_>>(),
        ["down Some(Middle)", "up Some(Middle)"]
    );
}

// ---- accessibility states ----------------------------------------------------

/// `AccessibilitySelected` and `AccessibilityRequired` are AppKit's
/// `AXSelected` and `AXRequired`, and the tree dump reports them as the
/// reference does.
fn selected_and_required_reach_appkit_accessibility() {
    let app = App::new().window(
        Window::new("AX", || {
            Column::new()
                .padding(20.0)
                .child(Button::new("Row").a11y_selected(true))
                .child(TextInput::new().a11y_label("Name").a11y_required(true))
                .child(Button::new("Plain"))
                .into()
        })
        .size(300.0, 200.0),
    );
    let driver = driver(app);
    let row = super::common::find_text(&driver, "Row");
    let field = only(&driver, WidgetKind::TextInput);
    let plain = super::common::find_text(&driver, "Plain");
    let selected = |id| -> bool {
        let view = driver.view(id).unwrap();
        unsafe { objc2::msg_send![&*view, isAccessibilitySelected] }
    };
    let required = |id| -> bool {
        let view = driver.view(id).unwrap();
        unsafe { objc2::msg_send![&*view, isAccessibilityRequired] }
    };
    assert!(selected(row));
    assert!(!selected(plain));
    assert!(required(field));
    assert!(!required(plain));
    let tree = driver.a11y_tree();
    assert!(tree.contains("button \"Row\" selected"), "{tree}");
    assert!(
        tree.contains("\"Name\"") && tree.contains(" required"),
        "{tree}"
    );
    assert!(!tree.contains("\"Plain\" selected"), "{tree}");
}

/// A drawn tab bar is an `AXRadioGroup` of `AXRadioButton`s, as AppKit's
/// own tabs are: the current one is selected and its value is 1.
fn a_drawn_tab_bar_is_a_radio_group_of_radio_buttons() {
    use aluminium_core::components::shell::{Tab, Tabs, TabsStyle};
    let current = signal(0u8);
    let app = App::new().window(
        Window::new("Tabs", move || {
            Tabs::new(current)
                .style(TabsStyle::Bar)
                .label("Sections")
                .tab(Tab::new(0, "One", move || {
                    Button::new("Next").on_click(move || current.set(1))
                }))
                .tab(Tab::new(1, "Two", || Text::new("second page")))
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = driver(app);
    let tree = driver.a11y_tree();
    assert!(tree.contains("radio-group \"Sections\""), "{tree}");
    assert!(tree.contains("radio-button \"One\" selected"), "{tree}");
    assert!(tree.contains("radio-button \"Two\"\n"), "{tree}");
    let value = |driver: &MacosTestDriver, text: &str| -> Option<i32> {
        // The tab is the surface its title is in.
        let mut view = driver.view(super::common::find_text(driver, text)).unwrap();
        loop {
            let role: Option<objc2::rc::Retained<objc2_foundation::NSString>> =
                unsafe { objc2::msg_send![&*view, accessibilityRole] };
            if role.is_some_and(|r| r.to_string() == "AXRadioButton") {
                let value: Option<objc2::rc::Retained<objc2::runtime::AnyObject>> =
                    unsafe { objc2::msg_send![&*view, accessibilityValue] };
                return value?
                    .downcast::<objc2_foundation::NSNumber>()
                    .ok()
                    .map(|n| n.as_i32());
            }
            view = unsafe { view.superview() }?;
        }
    };
    assert_eq!(value(&driver, "One"), Some(1));
    assert_eq!(value(&driver, "Two"), Some(0));
    let next = only(&driver, WidgetKind::Button);
    driver.perform(next, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(value(&driver, "One"), Some(0));
    assert_eq!(value(&driver, "Two"), Some(1));
    let tree = driver.a11y_tree();
    assert!(tree.contains("radio-button \"Two\" selected"), "{tree}");
}

// ---- text weight and line height ---------------------------------------------

fn font_weight_of(font: &objc2_app_kit::NSFont) -> f64 {
    use objc2_app_kit::{NSFontDescriptor, NSFontWeightTrait};
    let traits = font
        .fontDescriptor()
        .objectForKey(unsafe { objc2_app_kit::NSFontTraitsAttribute });
    let traits = traits
        .and_then(|t| t.downcast::<NSDictionary>().ok())
        .expect("font traits");
    let _ = NSFontDescriptor::class();
    let weight = traits
        .objectForKey(unsafe { NSFontWeightTrait })
        .and_then(|w| w.downcast::<objc2_foundation::NSNumber>().ok())
        .expect("a weight trait");
    weight.doubleValue()
}

/// A label at weight 600 is drawn in the semibold system font, and the core
/// lays it out at the width AppKit needs for that font.
fn a_numeric_weight_is_rendered_and_measured_at_that_weight() {
    let app = App::new().window(
        Window::new("Weights", || {
            Column::new()
                .padding(20.0)
                .align(Align::Start)
                .child(
                    Text::new("Weighted words")
                        .weight(aluminium_core::FontWeight::SEMIBOLD)
                        .test_id("semi"),
                )
                .child(Text::new("Weighted words").test_id("regular"))
                .child(
                    Text::new("Weighted words")
                        .weight(aluminium_core::FontWeight::SEMIBOLD)
                        .bold()
                        .test_id("bold"),
                )
                .into()
        })
        .size(400.0, 200.0),
    );
    let driver = driver(app);
    let field = |id: &str| {
        driver
            .view(by_test_id(&driver, id))
            .unwrap()
            .downcast::<objc2_app_kit::NSTextField>()
            .unwrap()
    };
    let (semi, regular, bold) = (field("semi"), field("regular"), field("bold"));
    let semibold = unsafe { objc2_app_kit::NSFontWeightSemibold };
    let w = |f: &objc2_app_kit::NSTextField| font_weight_of(&f.font().unwrap());
    assert!((w(&semi) - semibold).abs() < 0.01, "semibold: {}", w(&semi));
    assert!(w(&regular).abs() < 0.01, "regular: {}", w(&regular));
    assert!(w(&bold) > semibold, "the later Bold wins: {}", w(&bold));
    // Laid out at the width AppKit needs: the fitting width of the
    // semibold field, wider than the regular one.
    let fit = semi.fittingSize().width;
    let frame = semi.frame().size.width;
    assert!(
        (frame - fit).abs() <= 1.0,
        "semibold frame {frame}, AppKit fits {fit}"
    );
    assert!(frame > regular.frame().size.width);
}

/// A label with `LineHeight(2.0)` draws its lines twice as tall, and the
/// core gives it the height AppKit needs for that.
fn line_height_is_rendered_and_measured_alike() {
    let app = App::new().window(
        Window::new("Lines", || {
            Column::new()
                .padding(20.0)
                .align(Align::Start)
                .child(Text::new("one").test_id("plain"))
                .child(Text::new("two").line_height(2.0).test_id("tall"))
                .into()
        })
        .size(300.0, 200.0),
    );
    let driver = driver(app);
    let plain = driver.view(by_test_id(&driver, "plain")).unwrap();
    let tall = driver
        .view(by_test_id(&driver, "tall"))
        .unwrap()
        .downcast::<objc2_app_kit::NSTextField>()
        .unwrap();
    let (plain_h, tall_h) = (plain.frame().size.height, tall.frame().size.height);
    assert!(tall_h > plain_h * 1.8, "{tall_h} vs {plain_h}");
    let fit = tall.fittingSize().height;
    assert!(
        (tall_h - fit).abs() <= 1.0,
        "frame {tall_h}, AppKit fits {fit}"
    );
    assert_eq!(tall.stringValue().to_string(), "two");
}

/// `LineHeight` moves AppKit's first baseline down (the extra leading goes
/// above the glyphs), or up for a compressed line (the cut comes off the
/// top); the measurer's font metrics say so, so a baseline-aligned row
/// lines the label up with its neighbours.
fn a_label_with_a_line_height_sits_on_the_shared_baseline() {
    let app = App::new().window(
        Window::new("Lines", || {
            Row::new()
                .padding(20.0)
                .align(Align::Baseline)
                .child(Text::new("plain").test_id("plain"))
                .child(Text::new("big").font_size(36.0).test_id("big"))
                .child(Text::new("tall").line_height(2.0).test_id("tall"))
                .child(Text::new("tight").line_height(0.75).test_id("tight"))
                .child(Text::new("tighter").line_height(0.5).test_id("tighter"))
                .into()
        })
        .size(400.0, 200.0),
    );
    let driver = driver(app);
    let baseline = |id: &str| {
        let view = driver.view(by_test_id(&driver, id)).unwrap();
        in_window(&view).origin.y + in_window(&view).size.height - view.firstBaselineOffsetFromTop()
    };
    let (plain, big, tall) = (baseline("plain"), baseline("big"), baseline("tall"));
    let tight = baseline("tight");
    assert!((plain - big).abs() <= 1.0, "plain {plain}, big {big}");
    assert!((plain - tall).abs() <= 1.0, "plain {plain}, tall {tall}");
    assert!((plain - tight).abs() <= 1.0, "plain {plain}, tight {tight}");
    let tighter = baseline("tighter");
    assert!(
        (plain - tighter).abs() <= 1.0,
        "plain {plain}, tighter {tighter}"
    );
}

/// In a baseline-aligned row, a form label lines up with each kind of
/// control beside it where AppKit draws them: the measured text insets and
/// font metrics put the core's baselines where AppKit's are.
fn a_label_and_its_controls_share_a_baseline_in_a_row() {
    let row = |control: View, id: &'static str| -> View {
        Row::new()
            .align(Align::Baseline)
            .gap(8.0)
            .child(Text::new("Name").test_id(format!("{id}.label")))
            .child(control)
            .into()
    };
    let app = App::new().window(
        Window::new("Rows", move || {
            Column::new()
                .padding(20.0)
                .gap(12.0)
                .child(row(TextInput::new().test_id("field").into(), "field"))
                .child(row(
                    Select::new(vec!["Small".to_string(), "Large".to_string()])
                        .test_id("select")
                        .into(),
                    "select",
                ))
                .child(row(
                    Checkbox::new("Open at login").test_id("check").into(),
                    "check",
                ))
                .child(row(
                    Button::new("Choose").test_id("button").into(),
                    "button",
                ))
                .into()
        })
        .size(400.0, 300.0),
    );
    let driver = driver(app);
    let drawn = |id: &str| {
        let view = driver.view(by_test_id(&driver, id)).unwrap();
        let rect = in_window(&view);
        rect.origin.y + rect.size.height - view.firstBaselineOffsetFromTop()
    };
    let mut off = Vec::new();
    for id in ["field", "select", "check", "button"] {
        let (label, control) = (drawn(&format!("{id}.label")), drawn(id));
        if (label - control).abs() > 1.0 {
            off.push(format!("{id}: label at {label}, control at {control}"));
        }
    }
    assert!(off.is_empty(), "{off:?}");
}

// ---- surface roles -------------------------------------------------------------

/// With `surface_roles` the core sends only the role: a sidebar is AppKit's
/// behind-window sidebar vibrancy, a group a rounded, outlined box on the
/// system fill, and the app's own background still wins.
fn surface_roles_paint_appkits_own_looks() {
    use objc2_app_kit::{NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectView};
    let app = App::new().window(
        Window::new("Roles", || {
            Row::new()
                .child(
                    Surface::new()
                        .role(aluminium_core::SurfaceRole::Sidebar)
                        .width(150.0)
                        .height(200.0)
                        .test_id("sidebar")
                        .child(Text::new("Inbox")),
                )
                .child(
                    Column::new()
                        .padding(20.0)
                        .gap(10.0)
                        .child(
                            Surface::new()
                                .role(aluminium_core::SurfaceRole::Group)
                                .width(200.0)
                                .height(60.0)
                                .test_id("group"),
                        )
                        .child(
                            Surface::new()
                                .role(aluminium_core::SurfaceRole::Card)
                                .background(aluminium_core::Rgba::rgb(255, 0, 0))
                                .width(200.0)
                                .height(60.0)
                                .test_id("card"),
                        ),
                )
                .into()
        })
        .size(500.0, 300.0),
    );
    let driver = driver(app);
    assert!(driver.core().capabilities().surface_roles);
    let sidebar = by_test_id(&driver, "sidebar");
    assert_eq!(
        driver.surface_role(sidebar),
        Some(aluminium_core::SurfaceRole::Sidebar)
    );
    let view = driver.view(sidebar).unwrap();
    let effect = view
        .subviews()
        .iter()
        .find_map(|v| v.downcast::<NSVisualEffectView>().ok())
        .expect("a visual-effect view behind the sidebar");
    assert_eq!(effect.material(), NSVisualEffectMaterial::Sidebar);
    assert_eq!(
        effect.blendingMode(),
        NSVisualEffectBlendingMode::BehindWindow
    );

    let group = driver.view(by_test_id(&driver, "group")).unwrap();
    let layer = group.layer().expect("layer-backed");
    assert_eq!(layer.cornerRadius(), 10.0);
    assert_eq!(layer.borderWidth(), 1.0);
    let fill = layer.backgroundColor().expect("a fill");
    let alpha = objc2_core_graphics::CGColor::alpha(Some(&fill));
    // AppKit's fill for a group box, a faint tint over the window's colour,
    // not the opaque control background of systems that lack it.
    let expected = objc2_app_kit::NSColor::quaternarySystemFillColor()
        .colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace())
        .unwrap()
        .alphaComponent();
    assert!(expected > 0.0 && expected < 0.5);
    assert!(
        (alpha - expected).abs() < 0.01,
        "the group's fill has alpha {alpha}, the system's {expected}"
    );

    // The app's background wins over the role's fill; the radius is the
    // role's.
    let card = driver.view(by_test_id(&driver, "card")).unwrap();
    let rep = super::common::render_layer(&card);
    let colour = super::common::densest_pixel(&rep);
    assert!(
        colour.redComponent() > 0.8
            && colour.greenComponent() < 0.3
            && colour.blueComponent() < 0.3,
        "the card is the app's red: {colour:?}"
    );
    assert_eq!(card.layer().unwrap().cornerRadius(), 12.0);
}

/// The sidebar row height follows the user's sidebar icon size, and the
/// scroll gutter the scroller style: zero for overlay scrollers, a legacy
/// scroller's own width otherwise (read from a real scroll view).
/// A card the app gives `CornerRadius(0)` and `BorderWidth(0)` is square
/// and unoutlined; a card whose role is taken away loses the role's radius
/// and outline.
fn an_explicit_zero_beats_the_role_and_the_role_leaves_nothing_behind() {
    use aluminium_core::protocol::{Mutation, Prop};
    let card = |id: &'static str| {
        Surface::new()
            .role(aluminium_core::SurfaceRole::Card)
            .width(200.0)
            .height(60.0)
            .test_id(id)
    };
    let app = App::new().window(
        Window::new("Roles", move || {
            Column::new()
                .padding(20.0)
                .gap(10.0)
                .child(card("square").corner_radius(0.0).border_width(0.0))
                .child(card("plain"))
                .child(card("framed").border_width(2.0))
                .child(
                    Surface::new()
                        .width(200.0)
                        .height(20.0)
                        .border_width(2.0)
                        .test_id("roleless"),
                )
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = driver(app);
    let square = driver.view(by_test_id(&driver, "square")).unwrap();
    let layer = square.layer().unwrap();
    assert_eq!(layer.cornerRadius(), 0.0, "an explicit zero radius");
    assert_eq!(layer.borderWidth(), 0.0, "an explicit zero border");

    let plain = by_test_id(&driver, "plain");
    let layer = driver.view(plain).unwrap().layer().unwrap();
    assert_eq!(layer.cornerRadius(), 12.0);
    assert_eq!(layer.borderWidth(), 1.0);
    driver.apply(vec![Mutation::SetProp {
        id: plain,
        prop: Prop::SurfaceRole(None),
    }]);
    driver.pump(SETTLE);
    let layer = driver.view(plain).unwrap().layer().unwrap();
    assert_eq!(layer.cornerRadius(), 0.0, "the role's radius went with it");
    assert_eq!(layer.borderWidth(), 0.0, "the role's outline went with it");

    // With the app's own border width, the role's colour goes and the
    // border is drawn as on a surface that never had a role.
    let framed = by_test_id(&driver, "framed");
    driver.apply(vec![Mutation::SetProp {
        id: framed,
        prop: Prop::SurfaceRole(None),
    }]);
    driver.pump(SETTLE);
    let colour = |id: WidgetId| {
        let layer = driver.view(id).unwrap().layer().unwrap();
        assert_eq!(layer.borderWidth(), 2.0);
        let c = layer.borderColor().expect("a border colour");
        let n = objc2_core_graphics::CGColor::number_of_components(Some(&c));
        let p = objc2_core_graphics::CGColor::components(Some(&c));
        // SAFETY: `components` points at `n` CGFloats owned by the colour.
        let c = unsafe { std::slice::from_raw_parts(p, n) };
        // As RGBA, whether the colour is grey or RGB.
        match c {
            [g, a] => [*g, *g, *g, *a],
            [r, g, b, a] => [*r, *g, *b, *a],
            other => panic!("unexpected colour components {other:?}"),
        }
    };
    let roleless = by_test_id(&driver, "roleless");
    assert_eq!(
        colour(framed),
        colour(roleless),
        "the role's border colour stayed behind"
    );
}

use objc2_app_kit::NSOutlineViewDataSource;

objc2::define_class!(
    // SAFETY: NSObject has no subclassing requirements; no `Drop` impl.
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumTestOneRowSource"]
    /// An outline data source with one leaf row.
    struct OneRow;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for OneRow {}

    // SAFETY: the signatures match the protocol's methods.
    unsafe impl NSOutlineViewDataSource for OneRow {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        fn children(
            &self,
            _outline: &objc2_app_kit::NSOutlineView,
            item: Option<&objc2::runtime::AnyObject>,
        ) -> isize {
            if item.is_none() {
                1
            } else {
                0
            }
        }

        #[unsafe(method_id(outlineView:child:ofItem:))]
        fn child(
            &self,
            _outline: &objc2_app_kit::NSOutlineView,
            _index: isize,
            _item: Option<&objc2::runtime::AnyObject>,
        ) -> Retained<objc2::runtime::AnyObject> {
            NSString::from_str("Inbox").into_super().into_super()
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        fn expandable(
            &self,
            _outline: &objc2_app_kit::NSOutlineView,
            _item: &objc2::runtime::AnyObject,
        ) -> bool {
            false
        }
    }
);

impl OneRow {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's `init` on an allocated instance.
        unsafe { objc2::msg_send![super(this), init] }
    }
}

/// A pill radius (999, as `RadiusStyle::Pill` sends) is limited to half the
/// surface's shorter side, as AppKit draws nothing in a masking layer whose
/// radius is larger; the surface still paints, and the limit follows a
/// frame change.
fn a_pill_radius_is_half_the_shorter_side_and_still_draws() {
    let app = App::new().window(
        Window::new("Pill", || {
            Column::new()
                .padding(20.0)
                .child(
                    Surface::new()
                        .width(200.0)
                        .height(40.0)
                        .corner_radius(999.0)
                        .background(aluminium_core::Rgba::rgb(255, 0, 0))
                        .test_id("pill"),
                )
                .into()
        })
        .size(300.0, 120.0),
    );
    let driver = driver(app);
    let pill = driver.view(by_test_id(&driver, "pill")).unwrap();
    let layer = pill.layer().unwrap();
    assert!(layer.masksToBounds());
    assert_eq!(layer.cornerRadius(), 20.0);
    let rep = super::common::render_layer(&pill);
    let colour = super::common::densest_pixel(&rep);
    assert!(
        colour.redComponent() > 0.8 && colour.greenComponent() < 0.3,
        "the pill is drawn: {colour:?}"
    );
    pill.setFrameSize(NSSize::new(200.0, 24.0));
    assert_eq!(layer.cornerRadius(), 12.0, "after a frame change");
}

fn sidebar_rows_and_the_scroll_gutter_follow_the_user_settings() {
    use objc2_app_kit::{NSScroller, NSScrollerStyle};
    let mtm = MainThreadMarker::new().unwrap();
    let driver = driver(App::new().window(Window::new("M", || Text::new("m").into())));
    // A real source list's first row, at the user's setting (a sidebar's
    // rows take the default row size style, as Interface Builder's
    // source lists do).
    let outline = objc2_app_kit::NSOutlineView::initWithFrame(
        objc2_app_kit::NSOutlineView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 200.0)),
    );
    outline.setStyle(objc2_app_kit::NSTableViewStyle::SourceList);
    outline.setRowSizeStyle(objc2_app_kit::NSTableViewRowSizeStyle::Default);
    let column = objc2_app_kit::NSTableColumn::initWithIdentifier(
        objc2_app_kit::NSTableColumn::alloc(mtm),
        ns_string!("name"),
    );
    outline.addTableColumn(&column);
    // SAFETY: the column was added to this outline and outlives it here.
    unsafe { outline.setOutlineTableColumn(Some(&column)) };
    let source = OneRow::new(mtm);
    // SAFETY: `source` outlives every use of the outline in this test.
    unsafe { outline.setDataSource(Some(objc2::runtime::ProtocolObject::from_ref(&*source))) };
    outline.reloadData();
    assert_eq!(outline.numberOfRows(), 1);
    let row = outline.rectOfRow(0).size.height;
    assert_eq!(f64::from(driver.sidebar_row_height()), row);

    let (gutter, overlay) = driver.scroll_gutter();
    let style = NSScroller::preferredScrollerStyle(mtm);
    assert_eq!(overlay, style == NSScrollerStyle::Overlay);
    let scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 200.0)),
    );
    scroll.setHasVerticalScroller(true);
    scroll.setScrollerStyle(style);
    let viewport = scroll.contentSize().width;
    assert_eq!(
        f64::from(gutter),
        200.0 - viewport,
        "the viewport loses the gutter"
    );
}

/// Each kind's reported alignment insets are AppKit's `alignmentRectInsets`
/// for that control, and the first baseline the core predicts from the
/// reported text inset is where AppKit draws it.
fn reported_insets_and_baselines_are_the_controls_own() {
    let app = App::new().window(
        Window::new("Controls", || {
            Column::new()
                .padding(20.0)
                .gap(12.0)
                .align(Align::Start)
                .child(Button::new("Push"))
                .child(Checkbox::new("Check"))
                .child(TextInput::new())
                .child(Select::new(vec!["One".to_string(), "Two".to_string()]))
                .child(Text::new("Label"))
                .into()
        })
        .size(300.0, 300.0),
    );
    let driver = driver(app);
    let font = objc2_app_kit::NSFont::systemFontOfSize(objc2_app_kit::NSFont::systemFontSize());
    for kind in [
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::TextInput,
        WidgetKind::Select,
        WidgetKind::Label,
    ] {
        let metrics = driver.control_metrics(kind, aluminium_core::ControlSize::Regular);
        let id = only(&driver, kind);
        let view = driver.view(id).unwrap();
        let i = view.alignmentRectInsets();
        let reported = metrics.alignment_insets;
        let got = [reported.top, reported.left, reported.bottom, reported.right].map(f64::from);
        let expected = [i.top, i.left, i.bottom, i.right];
        for (g, e) in got.iter().zip(expected) {
            assert!(
                (g - e).abs() < 0.01,
                "{kind:?}: insets {got:?}, AppKit {expected:?}"
            );
        }
        let inset = metrics.text_inset.expect("a text inset");
        let predicted = view.frame().origin.y + f64::from(inset) + font.ascender();
        let drawn = f64::from(driver.snapshot(id).unwrap().first_baseline.unwrap());
        assert!(
            (predicted - drawn).abs() <= 0.5,
            "{kind:?}: predicted baseline {predicted}, AppKit's {drawn}"
        );
    }
}

/// A window given a toolbar keeps the content size the app asked for; the
/// toolbar takes its height from the frame. What the driver reads back and
/// what the core lays out in are the content view's size, not
/// `contentRectForFrameRect:`'s (which takes off the title bar only, so
/// with a toolbar it said the content was taller than it is).
fn a_toolbar_keeps_the_content_size_and_the_core_agrees() {
    let app = App::new().window(
        Window::new("Main", || {
            Surface::new()
                .child(Text::new("top"))
                .test_id("root")
                .into()
        })
        .style(WindowStyle::Unified)
        .size(700.0, 300.0)
        .toolbar(|| Toolbar::new().item(ToolbarItem::button("Add").on_action(|| {}))),
    );
    let driver = driver(app);
    let window = WindowId(1);
    let native = driver.window(window).unwrap();
    let view = native.contentView().unwrap().frame().size;
    assert_eq!((view.width, view.height), (700.0, 300.0));
    let snapshot = driver.window_snapshot(window).unwrap();
    assert_eq!((snapshot.width, snapshot.height), (700.0, 300.0));
    // The core lays the root out in the content view's size, so the root's
    // view fills it exactly rather than running 32 pt past it.
    let root = driver.view(by_test_id(&driver, "root")).unwrap();
    let frame = in_window(&root);
    assert_eq!(
        (frame.size.width, frame.size.height),
        (700.0, 300.0),
        "the core laid the root out at {frame:?}"
    );

    // Taking the toolbar away keeps the content size too: the frame, not
    // the content, gives up the toolbar's height.
    let mut driver = driver;
    driver.apply(vec![aluminium_core::protocol::Mutation::SetToolbar {
        window,
        toolbar: None,
    }]);
    driver.pump(SETTLE);
    assert!(driver.native_toolbar(window).is_none());
    let view = native.contentView().unwrap().frame().size;
    assert_eq!(
        (view.width, view.height),
        (700.0, 300.0),
        "removing the toolbar"
    );
    let snapshot = driver.window_snapshot(window).unwrap();
    assert_eq!((snapshot.width, snapshot.height), (700.0, 300.0));
}

type Native = Retained<objc2_app_kit::NSToolbarItem>;

/// The app's items by title or prompt, in display order.
fn shown_items(driver: &MacosTestDriver) -> Vec<String> {
    let model = driver.toolbar_model(WindowId(1));
    let name = |identifier: &String| {
        let item = model
            .iter()
            .find(|i| *identifier == format!("aluminium.item.{}", i.id.0))?;
        Some(match &item.kind {
            aluminium_core::protocol::ToolbarItemKind::Search { placeholder } => {
                placeholder.clone()
            }
            _ => item.title.clone(),
        })
    };
    let order = native_order(&driver.window(WindowId(1)).expect("the window"));
    assert_eq!(order, driver.toolbar_order(WindowId(1)));
    order.iter().filter_map(name).collect()
}

fn native(driver: &MacosTestDriver, title: &str) -> Native {
    let id = item_id(driver, title);
    driver.toolbar_item(WindowId(1), id).expect("a native item")
}

fn field_of(item: &Native) -> Retained<objc2_app_kit::NSSearchField> {
    let item = item.clone().downcast::<NSSearchToolbarItem>();
    item.expect("a search item").searchField()
}

/// Typed text, the selection, the focus and an unfinished composition stay
/// while Show Sidebar comes and goes, in a window built in Rust and in an
/// ops client's; a field in the overflow menu at the time keeps its text.
fn a_toolbar_search_keeps_its_item_while_the_sidebar_collapses() {
    use super::split_toolbar::{app, client_ops, FIELDS, HEIGHT, NARROW, SHOW_SIDEBAR, TINY, WIDE};
    let window = WindowId(1);
    for client in [false, true] {
        let mut driver = driver(app(client));
        if client {
            driver.core().apply_ops(&client_ops()).expect("the ops");
            flush(&mut driver);
        }
        make_key(&mut driver, window);
        assert_eq!(shown_items(&driver), FIELDS, "client: {client}");
        let toolbar = driver.native_toolbar(window).expect("an NSToolbar");
        let items = FIELDS.map(|name| native(&driver, name));
        let field = field_of(&items[1]);
        let find = item_id(&driver, FIELDS[1]);
        driver
            .type_in_toolbar_search(window, find, "unsent draft")
            .unwrap();
        driver.run_for(QUIET);
        let selection = objc2_foundation::NSRange::new(2, 4);
        let editor = field.currentEditor().expect("the focus");
        editor.setSelectedRange(selection);

        let resize = |driver: &mut MacosTestDriver, width: f32| {
            driver.resize_window(window, width, HEIGHT).unwrap();
            driver.run_for(QUIET);
            let what = format!("client: {client}, {width}");
            let mut expected = FIELDS.to_vec();
            if width < WIDE {
                expected.insert(0, SHOW_SIDEBAR);
            }
            let mut shown = shown_items(driver);
            if width == TINY {
                // A revealed search comes before the others.
                shown.sort_by_key(|name| expected.iter().position(|e| e == name));
            }
            assert_eq!(shown, expected, "{what}");
            let now = driver.native_toolbar(window).expect("an NSToolbar");
            assert!(std::ptr::eq(&*now, &*toolbar), "{what}: the same toolbar");
            for (item, name) in items.iter().zip(FIELDS) {
                let now = native(driver, name);
                assert!(std::ptr::eq(&*now, &**item), "{what}: {name} stays");
            }
            what
        };
        for width in [NARROW, WIDE, NARROW] {
            let what = resize(&mut driver, width);
            assert_eq!(field.stringValue().to_string(), "unsent draft", "{what}");
            let editor = field.currentEditor().expect("the focus stays");
            assert_eq!(editor.selectedRange(), selection, "{what}");
        }

        // An input method composes in it meanwhile.
        let editor = field
            .currentEditor()
            .unwrap()
            .downcast::<objc2_app_kit::NSTextView>()
            .unwrap();
        let mark = |text: &str| {
            let length = text.encode_utf16().count();
            // SAFETY: the editor implements NSTextInputClient; the location
            // NSNotFound means "the marked text or selection".
            let _: () = unsafe {
                msg_send![&*editor, setMarkedText: &*NSString::from_str(text),
                    selectedRange: objc2_foundation::NSRange::new(length, 0),
                    replacementRange: objc2_foundation::NSRange::new(isize::MAX as usize, 0)]
            };
        };
        editor.setSelectedRange(objc2_foundation::NSRange::new(12, 0));
        mark("に");
        for width in [WIDE, NARROW] {
            let what = resize(&mut driver, width);
            // SAFETY: as above.
            let marked: bool = unsafe { msg_send![&*editor, hasMarkedText] };
            assert!(marked, "{what}: the composition goes on");
            assert_eq!(editor.string().to_string(), "unsent draftに", "{what}");
        }
        mark("");
        driver.run_for(QUIET);

        // Without the room for the fields, and back.
        resize(&mut driver, WIDE);
        resize(&mut driver, TINY);
        println!("  in the overflow menu: {}", field.window().is_none());
        resize(&mut driver, WIDE);
        assert_eq!(field.stringValue().to_string(), "unsent draft");
        assert!(
            field.window().is_some(),
            "client: {client}: on screen again"
        );
    }
}

/// The contract beyond what the core does today: an item in front of one
/// that stays and one behind it change places while it has the focus, it
/// takes a new prompt, a toggle comes in place of a button, and what is left
/// out goes. The same items again make nothing new.
fn a_toolbar_item_that_stays_takes_its_new_place_and_properties() {
    use aluminium_core::protocol::{
        NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind,
    };
    let window = WindowId(1);
    let body = Window::new("Items", || Text::new("x").into()).size(900.0, 240.0);
    let mut driver = driver(App::new().window(body));
    let button = |id, title: &str| NativeToolbarItem::new(ToolbarItemId(id), title);
    let search = |prompt: &str| {
        let mut item = button(902, "");
        item.kind = ToolbarItemKind::Search {
            placeholder: prompt.into(),
        };
        item
    };
    let set = |driver: &mut MacosTestDriver, items: Vec<NativeToolbarItem>| {
        driver.apply(vec![Mutation::SetToolbar {
            window,
            toolbar: Some(NativeToolbar::new(items)),
        }]);
        driver.run_for(QUIET);
    };
    let first = [button(901, "Back"), search("Find"), button(903, "Send")];
    set(&mut driver, first.to_vec());
    make_key(&mut driver, window);
    assert_eq!(shown_items(&driver), ["Back", "Find", "Send"]);
    let before = ["Back", "Find", "Send"].map(|name| native(&driver, name));
    let field = field_of(&before[1]);
    driver
        .type_in_toolbar_search(window, ToolbarItemId(902), "unsent draft")
        .unwrap();
    let selection = objc2_foundation::NSRange::new(2, 4);
    field
        .currentEditor()
        .expect("the focus")
        .setSelectedRange(selection);
    let editing = |what: &str| {
        let editor = field.currentEditor().expect("the focus stays");
        assert_eq!(editor.selectedRange(), selection, "{what}");
        assert_eq!(field.stringValue().to_string(), "unsent draft", "{what}");
    };

    let toolbar = driver.native_toolbar(window).unwrap();
    let native_items = |driver: &MacosTestDriver| -> Vec<Native> {
        driver.native_toolbar(window).unwrap().items().to_vec()
    };
    let shown = native_items(&driver);
    set(&mut driver, first.to_vec());
    let again = native_items(&driver);
    assert_eq!(again.len(), shown.len());
    let same = |a: &Native, b: &Native| std::ptr::eq(&**a, &**b);
    assert!(
        again.iter().zip(&shown).all(|(a, b)| same(a, b)),
        "nothing changed, nothing is new"
    );
    editing("the same items");

    // Send and Back change places around the field.
    let mut send = button(903, "Send now");
    send.tooltip = "Sends it".into();
    send.enabled = false;
    let changed = vec![
        send.clone(),
        button(905, "New"),
        search("Search"),
        button(901, "Back"),
    ];
    set(&mut driver, changed);
    let order = ["Send now", "New", "Search", "Back"];
    assert_eq!(shown_items(&driver), order);
    assert!(std::ptr::eq(
        &*driver.native_toolbar(window).unwrap(),
        &*toolbar
    ));
    for (item, name) in before.iter().zip(["Back", "Search", "Send now"]) {
        assert!(same(&native(&driver, name), item), "{name} stays");
    }
    let shown = native(&driver, "Send now");
    assert_eq!(shown.label().to_string(), "Send now");
    assert_eq!(shown.toolTip().unwrap().to_string(), "Sends it");
    assert!(!shown.isEnabled());
    let prompt = field.placeholderString().expect("a prompt");
    assert_eq!(prompt.to_string(), "Search");
    editing("another order");

    // A toggle is another item, in the same place.
    send.id = ToolbarItemId(907);
    send.checked = Some(true);
    let toggled = vec![send, search("Search"), button(901, "Back")];
    set(&mut driver, toggled);
    assert_eq!(shown_items(&driver), ["Send now", "Search", "Back"]);
    assert!(!same(&native(&driver, "Send now"), &before[2]));
    assert!(native(&driver, "Send now").view().is_some());
    editing("a toggle");

    set(&mut driver, vec![search("Search")]);
    assert_eq!(shown_items(&driver), ["Search"]);
    editing("alone");
}

/// A misbehaving peer repeats an id for a toggle that is a button now, and
/// the other way, which the contract does not allow (the headless reference
/// refuses it). The item, which needs another native one, goes out before anything goes in: an item
/// that is new in the same change is there too, wherever it goes.
fn a_misbehaving_peer_that_makes_a_toggle_a_button_gets_its_new_item_too() {
    use aluminium_core::protocol::{NativeToolbar, NativeToolbarItem, ToolbarItemId};
    let window = WindowId(1);
    let body = Window::new("Items", || Text::new("x").into()).size(900.0, 240.0);
    let mut driver = driver(App::new().window(body));
    let item = |id, title: &str, checked| {
        let mut item = NativeToolbarItem::new(ToolbarItemId(id), title);
        item.checked = checked;
        item
    };
    let set = |driver: &mut MacosTestDriver, items: Vec<NativeToolbarItem>| {
        let names: Vec<_> = items.iter().map(|i| i.title.clone()).collect();
        let toggles: Vec<_> = items.iter().map(|i| i.checked.is_some()).collect();
        driver.apply(vec![Mutation::SetToolbar {
            window,
            toolbar: Some(NativeToolbar::new(items)),
        }]);
        driver.run_for(QUIET);
        // `shown_items` reads AppKit's own list.
        assert_eq!(shown_items(driver), names);
        for (name, toggle) in names.iter().zip(toggles) {
            assert_eq!(native(driver, name).view().is_some(), toggle, "{name}");
        }
    };
    let last = || item(903, "Last", None);
    set(&mut driver, vec![item(901, "A", Some(false)), last()]);
    let kept = native(&driver, "Last");
    let (a, b) = (item(901, "A", None), item(902, "B", None));
    set(&mut driver, vec![b, a, last()]);
    let (a, c) = (item(901, "A", Some(true)), item(904, "C", None));
    set(&mut driver, vec![a, last(), c]);
    assert!(std::ptr::eq(&*native(&driver, "Last"), &*kept));
}
