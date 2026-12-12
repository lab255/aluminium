//! WS-1 Phase D through the headless reference backend: window styles and
//! insets, toolbars, surface roles, icons and text weight.

mod common;
use aluminium_core::headless::{headless_capabilities, HEADLESS_TITLEBAR_INSETS};
use aluminium_core::protocol::{NativeToolbar, ToolbarItemId};
use aluminium_core::view::fallback_path;
use aluminium_core::{
    icon, Capabilities, FontWeight, Icon, Pane, Rgba, SafeArea, Size, SplitView, SurfaceRole,
    TextMeasurer, TextStyle, Toolbar, ToolbarItem, WindowInsets, WindowStyle,
};
use common::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The headless capabilities, changed by `f`.
fn caps(f: impl FnOnce(&mut Capabilities)) -> Capabilities {
    let mut caps = headless_capabilities();
    f(&mut caps);
    caps
}

fn log() -> Rc<RefCell<Vec<String>>> {
    Rc::new(RefCell::new(Vec::new()))
}

// ---- window style and insets ------------------------------------------------

fn full_size_app() -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Inset", || {
                SafeArea::new(Text::new("below the title bar").test_id("label")).into()
            })
            .style(WindowStyle::FullSizeContent)
            .subtitle("A subtitle")
            .size(400.0, 300.0),
        ),
    )
}

#[test]
fn a_full_size_content_window_reports_its_insets() {
    let ui = full_size_app();
    let window = WindowId(1);
    let w = &ui.windows[&window];
    assert_eq!(w.style, WindowStyle::FullSizeContent);
    assert_eq!(w.subtitle, "A subtitle");
    assert_eq!(w.insets, HEADLESS_TITLEBAR_INSETS);
    let snapshot = aluminium_core::inspect::BackendTestDriver::window_snapshot(&ui, window)
        .expect("open window");
    assert_eq!(snapshot.insets, HEADLESS_TITLEBAR_INSETS);
}

#[test]
fn a_view_padded_by_the_insets_clears_the_title_bar_at_two_inset_values() {
    let mut ui = full_size_app();
    let window = WindowId(1);
    let label = ui.find_by_test_id("label").unwrap();
    let frame = ui.absolute_frame(label);
    let insets = ui.windows[&window].insets;
    assert!(
        frame.y >= insets.top,
        "{frame:?} under the title bar ({insets:?})"
    );
    assert!(
        frame.x >= insets.leading,
        "{frame:?} under the window buttons"
    );

    // A taller title bar (a toolbar, say): the label moves, keeping its
    // widget.
    ui.set_window_insets(window, WindowInsets::new(52.0, 0.0, 12.0));
    assert_eq!(ui.find_by_test_id("label"), Some(label), "same widget");
    let moved = ui.absolute_frame(label);
    assert_eq!(moved.y, 52.0);
    assert_eq!(moved.x, 0.0);
    assert!(moved.x + moved.width <= 400.0 - 12.0);
}

#[test]
fn a_plain_window_reports_no_insets() {
    let ui = app(|| SafeArea::new(Text::new("x").test_id("x")).into());
    assert_eq!(ui.windows[&WindowId(1)].insets, WindowInsets::ZERO);
    let x = ui.find_by_test_id("x").unwrap();
    assert_eq!(ui.absolute_frame(x).y, 0.0);
}

// ---- toolbars ------------------------------------------------------------------

fn toolbar_app(log: Rc<RefCell<Vec<String>>>, enabled: Signal<bool>) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Main", || Text::new("content").into())
                .style(WindowStyle::Unified)
                .toolbar(move || {
                    let (a, b, c) = (log.clone(), log.clone(), log.clone());
                    Toolbar::new()
                        .item(
                            ToolbarItem::button("Add")
                                .icon(Icon::Add)
                                .tooltip("Add an item")
                                .on_action(move || a.borrow_mut().push("add".into())),
                        )
                        .item(
                            ToolbarItem::button("Delete")
                                .icon(Icon::Delete)
                                .enabled(enabled)
                                .on_action(move || b.borrow_mut().push("delete".into())),
                        )
                        .item(ToolbarItem::flexible_space())
                        .item(
                            ToolbarItem::search("Search")
                                .on_change(move |t| c.borrow_mut().push(format!("search {t}"))),
                        )
                }),
        ),
    )
}

#[test]
fn the_toolbar_reaches_the_backend_as_plain_data() {
    let log = log();
    let core = UiCore::new(App::new().window(
        Window::new("Main", || Text::new("x").into()).toolbar(|| {
            Toolbar::new()
                .item(ToolbarItem::button("Back").icon(Icon::ChevronLeft))
                .item(ToolbarItem::separator())
                .item(ToolbarItem::search("Find"))
        }),
    ));
    let _ = log;
    core.set_capabilities(headless_capabilities());
    let batch = core.init();
    let toolbar: NativeToolbar = batch
        .iter()
        .find_map(|m| match m {
            Mutation::SetToolbar {
                window,
                toolbar: Some(t),
            } if *window == WindowId(1) => Some(t.clone()),
            _ => None,
        })
        .expect("SetToolbar in the first batch");
    assert_eq!(toolbar.items.len(), 3);
    assert_eq!(toolbar.items[0].title, "Back");
    assert_eq!(toolbar.items[0].icon, Some(Icon::ChevronLeft));
    assert_eq!(
        toolbar.items[1].kind,
        aluminium_core::protocol::ToolbarItemKind::Separator
    );
    assert!(matches!(
        &toolbar.items[2].kind,
        aluminium_core::protocol::ToolbarItemKind::Search { placeholder } if placeholder == "Find"
    ));
    // Ids are distinct.
    let ids: std::collections::HashSet<ToolbarItemId> =
        toolbar.items.iter().map(|i| i.id).collect();
    assert_eq!(ids.len(), 3);
}

#[cfg(feature = "wire")]
#[test]
fn the_toolbar_model_round_trips_through_the_wire() {
    let mut toolbar = NativeToolbar::new(vec![aluminium_core::protocol::NativeToolbarItem::new(
        ToolbarItemId(1),
        "Add",
    )]);
    toolbar.items[0].icon = Some(Icon::Add);
    toolbar.items[0].checked = Some(true);
    let mutation = Mutation::SetToolbar {
        window: WindowId(1),
        toolbar: Some(toolbar),
    };
    let bytes = aluminium_core::tree::wire::encode(&mutation).unwrap();
    let back: Mutation = aluminium_core::tree::wire::decode(&bytes).unwrap();
    assert_eq!(back, mutation);
}

#[test]
fn a_toolbar_action_runs_its_handler_and_a_disabled_item_does_not() {
    let log = log();
    let enabled = Rc::new(Cell::new(None));
    let slot = enabled.clone();
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Main", move || {
                slot.set(Some(signal(false)));
                Text::new("content").into()
            })
            .toolbar({
                let log = log.clone();
                let enabled = enabled.clone();
                move || {
                    let (a, b) = (log.clone(), log.clone());
                    let on = enabled.get().unwrap();
                    Toolbar::new()
                        .item(
                            ToolbarItem::button("Add")
                                .on_action(move || a.borrow_mut().push("add".into())),
                        )
                        .item(
                            ToolbarItem::button("Delete")
                                .enabled(on)
                                .on_action(move || b.borrow_mut().push("delete".into())),
                        )
                }
            }),
        ),
    );
    let window = WindowId(1);
    let add = ui.toolbar_item(window, "Add").unwrap().id;
    let delete = ui.toolbar_item(window, "Delete").unwrap().id;
    assert!(!ui.toolbar_item(window, "Delete").unwrap().enabled);

    aluminium_core::inspect::BackendTestDriver::click_toolbar_item(&mut ui, window, add).unwrap();
    // A disabled item: the driver does nothing, and an action the backend
    // reports anyway is ignored by the core.
    aluminium_core::inspect::BackendTestDriver::click_toolbar_item(&mut ui, window, delete)
        .unwrap();
    ui.deliver(Event::ToolbarAction {
        window,
        item: delete,
    });
    assert_eq!(*log.borrow(), ["add"]);

    // Enabled reactively: one SetToolbarItemState, same id.
    enabled.get().unwrap().set(true);
    ui.flush();
    let item = ui.toolbar_item(window, "Delete").unwrap();
    assert!(item.enabled);
    assert_eq!(item.id, delete);
    aluminium_core::inspect::BackendTestDriver::click_toolbar_item(&mut ui, window, delete)
        .unwrap();
    assert_eq!(*log.borrow(), ["add", "delete"]);
}

#[test]
fn a_toolbar_search_field_reports_its_text() {
    let log = log();
    let mut ui = toolbar_app(log.clone(), signal(true));
    let window = WindowId(1);
    let search = ui.windows[&window]
        .toolbar
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|i| {
            matches!(
                i.kind,
                aluminium_core::protocol::ToolbarItemKind::Search { .. }
            )
        })
        .unwrap()
        .id;
    ui.search_toolbar(window, search, "abc");
    assert_eq!(*log.borrow(), ["search abc"]);
}

#[test]
fn without_the_capability_the_toolbar_is_composed_from_widgets() {
    let log = log();
    let caps = caps(|c| c.toolbars = false);
    let l = log.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("Main", || Text::new("content").into()).toolbar(move || {
                let l = l.clone();
                Toolbar::new().item(
                    ToolbarItem::button("Add").on_action(move || l.borrow_mut().push("add".into())),
                )
            }),
        ),
        caps,
    );
    assert!(ui.windows[&WindowId(1)].toolbar.is_none(), "no SetToolbar");
    let add = ui.find_by_text("Add").expect("a button in the content");
    let content = ui.find_by_text("content").unwrap();
    assert!(
        ui.absolute_frame(add).y < ui.absolute_frame(content).y,
        "above the content"
    );
    ui.click("Add");
    assert_eq!(*log.borrow(), ["add"]);
}

// ---- surface roles ---------------------------------------------------------

/// What a `SurfaceRole::Group` surface got: (role, background, border
/// colour, border width, corner radius).
type Look = (Option<SurfaceRole>, Option<Rgba>, Option<Rgba>, f32, f32);

fn group_surface(capabilities: Capabilities) -> Look {
    let ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("Main", || {
            Surface::new()
                .role(SurfaceRole::Group)
                .child(Text::new("inside"))
                .into()
        })),
        capabilities,
    );
    let w = &ui.widgets[&ui.only(WidgetKind::Surface)];
    (
        w.chrome.surface_role,
        w.background,
        w.border_color,
        w.border_width,
        w.corner_radius,
    )
}

#[test]
fn a_group_surface_without_the_capability_gets_the_theme_look() {
    let (role, background, border, border_width, radius) = group_surface(headless_capabilities());
    assert_eq!(role, None, "no role sent");
    assert!(background.is_some(), "theme background");
    assert!(border.is_some(), "theme border");
    assert!(border_width > 0.0);
    assert!(radius > 0.0, "theme radius");
}

#[test]
fn a_group_surface_with_the_capability_sends_only_the_role() {
    let look = group_surface(caps(|c| c.surface_roles = true));
    assert_eq!(look, (Some(SurfaceRole::Group), None, None, 0.0, 0.0));
}

// ---- icons -----------------------------------------------------------------

#[test]
fn every_icon_name_has_a_fallback_path() {
    assert!(Icon::ALL.len() >= 80);
    for icon in Icon::ALL {
        let path = fallback_path(*icon);
        assert!(path.validate().is_ok(), "{icon:?}");
        assert_eq!(Icon::from_name(icon.name()), Some(*icon));
    }
}

#[test]
fn an_icon_is_drawn_without_the_capability_and_native_with_it() {
    let view = || icon(Icon::Star).size(24.0).a11y_label("Favourite").into();
    let drawn = HeadlessUi::new(App::new().window(Window::new("x", view)));
    let shape = drawn.only(WidgetKind::Shape);
    let w = &drawn.widgets[&shape];
    assert_eq!(w.path.as_ref(), Some(&fallback_path(Icon::Star)));
    let stroke = w.stroke.expect("stroked");
    assert_eq!(stroke.width, 2.0, "2 points at 24 points");
    assert_eq!(w.fill, None);
    assert_eq!(w.frame.width, 24.0);
    assert_eq!(w.a11y_label.as_deref(), Some("Favourite"));

    let native = HeadlessUi::with_capabilities(
        App::new().window(Window::new("x", view)),
        caps(|c| c.icons = true),
    );
    let image = native.only(WidgetKind::Image);
    let w = &native.widgets[&image];
    assert_eq!(w.chrome.icon, Some(Icon::Star));
    assert_eq!(w.frame.width, 24.0);
    assert!(w.image_tint.is_some());
}

// ---- text weight and line height ------------------------------------------

/// Measures with the heuristic, recording each label's weight.
struct WeightMeasurer(Rc<RefCell<Vec<(String, FontWeight)>>>);

impl TextMeasurer for WeightMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.0.borrow_mut().push((text.to_string(), style.weight));
        aluminium_core::HeuristicMeasurer.measure(text, style, max_width)
    }
}

#[test]
fn a_label_at_weight_600_is_measured_semibold() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let ui = HeadlessUi::with_measurer(
        App::new().window(Window::new("x", || {
            Column::new()
                .align(Align::Start)
                .child(
                    Text::new("Weighted")
                        .weight(FontWeight::SEMIBOLD)
                        .test_id("semi"),
                )
                .child(Text::new("Weighted").test_id("regular"))
                .child(Text::new("Weighted").bold().test_id("bold"))
                .into()
        })),
        WeightMeasurer(seen.clone()),
    );
    assert!(seen
        .borrow()
        .iter()
        .any(|(t, w)| t == "Weighted" && *w == FontWeight::SEMIBOLD));
    let width = |id: &str| ui.widgets[&ui.find_by_test_id(id).unwrap()].frame.width;
    let (regular, semi, bold) = (width("regular"), width("semi"), width("bold"));
    assert!(regular < semi && semi < bold, "{regular} < {semi} < {bold}");
    let semi = &ui.widgets[&ui.find_by_test_id("semi").unwrap()];
    assert_eq!(semi.chrome.font_weight, Some(FontWeight::SEMIBOLD));
    assert!(
        semi.bold,
        "600 counts as bold for a backend without weights"
    );
}

#[test]
fn the_last_weight_setter_wins() {
    let ui = app(|| {
        Column::new()
            .child(
                Text::new("a")
                    .weight(FontWeight::SEMIBOLD)
                    .bold()
                    .test_id("a"),
            )
            .child(Text::new("b").bold().weight(FontWeight::LIGHT).test_id("b"))
            .into()
    });
    let a = &ui.widgets[&ui.find_by_test_id("a").unwrap()];
    assert!(a.bold);
    assert_eq!(a.chrome.font_weight, None);
    let b = &ui.widgets[&ui.find_by_test_id("b").unwrap()];
    assert!(!b.bold);
    assert_eq!(b.chrome.font_weight, Some(FontWeight::LIGHT));
}

#[test]
fn without_weights_a_numeric_weight_is_sent_as_bold() {
    let ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("x", || {
            Text::new("w").weight(FontWeight::SEMIBOLD).into()
        })),
        caps(|c| c.font_weights = false),
    );
    let w = &ui.widgets[&ui.only(WidgetKind::Label)];
    assert_eq!(w.chrome.font_weight, None);
    assert!(w.bold);
}

#[test]
fn line_height_scales_a_labels_measured_height() {
    let ui = app(|| {
        Column::new()
            .child(Text::new("one").test_id("plain"))
            .child(Text::new("two").line_height(1.5).test_id("tall"))
            .into()
    });
    let plain = ui.widgets[&ui.find_by_test_id("plain").unwrap()]
        .frame
        .height;
    let tall = &ui.widgets[&ui.find_by_test_id("tall").unwrap()];
    assert_eq!(tall.chrome.line_height, Some(1.5));
    assert!(
        tall.frame.height > plain * 1.4,
        "{} vs {plain}",
        tall.frame.height
    );
}

// ---- split views -----------------------------------------------------------

fn split_app(changes: Rc<RefCell<Vec<aluminium_core::SplitChange>>>) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Split", move || {
                let changes = changes.clone();
                SplitView::new()
                    .pane(
                        Pane::new(TextInput::new().test_id("search"))
                            .size(220.0)
                            .limits(150.0, 400.0)
                            .collapsible(),
                    )
                    .pane(
                        Pane::new(Text::new("content").test_id("content"))
                            .limits(200.0, f32::INFINITY),
                    )
                    .collapse_below(600.0)
                    .autosave("main")
                    .on_change(move |c| changes.borrow_mut().push(c))
                    .test_id("split")
                    .into()
            })
            .size(800.0, 500.0),
        ),
    )
}

#[test]
fn split_panes_are_native_containers_laid_out_side_by_side() {
    let ui = split_app(Rc::default());
    let split = ui.find_by_test_id("split").unwrap();
    let w = &ui.widgets[&split];
    assert_eq!(w.kind, WidgetKind::SplitView);
    assert_eq!(w.frame.width, 800.0);
    assert_eq!(w.chrome.split_autosave, "main");
    assert_eq!(w.chrome.split_panes.len(), 2);
    assert_eq!(w.chrome.split_panes[0].size, 220.0);
    assert_eq!(w.chrome.split_panes[0].min, 150.0);
    assert!(w.chrome.split_panes[0].collapsible);

    let search = ui.find_by_test_id("search").unwrap();
    let content = ui.find_by_test_id("content").unwrap();
    assert_eq!(
        ui.widgets[&search].parent,
        NativeParent::SplitPane { split, pane: 0 }
    );
    assert_eq!(
        ui.widgets[&content].parent,
        NativeParent::SplitPane { split, pane: 1 }
    );
    // Frames are relative to each pane; the second pane starts after the
    // first and the divider.
    assert_eq!(ui.widgets[&content].frame.x, 0.0);
    assert_eq!(ui.absolute_frame(content).x, 221.0);
    let search_frame = ui.absolute_frame(search);
    assert_eq!(search_frame.x, 0.0);
    assert!(
        search_frame.width <= 220.0,
        "{search_frame:?} inside the sidebar"
    );
}

#[test]
fn dragging_a_divider_resizes_the_panes_within_their_limits() {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let mut ui = split_app(changes.clone());
    let split = ui.find_by_test_id("split").unwrap();
    let content = ui.find_by_test_id("content").unwrap();
    aluminium_core::inspect::BackendTestDriver::drag_split_divider(&mut ui, split, 0, 300.0)
        .unwrap();
    assert_eq!(ui.widgets[&split].chrome.split_panes[0].size, 300.0);
    assert_eq!(ui.absolute_frame(content).x, 301.0);
    assert_eq!(changes.borrow().len(), 1);
    assert_eq!(changes.borrow()[0].sizes[0], 300.0);

    // Past the maximum: held at it.
    ui.drag_divider(split, 0, 700.0).unwrap();
    assert_eq!(ui.widgets[&split].chrome.split_panes[0].size, 400.0);
    assert_eq!(ui.absolute_frame(content).x, 401.0);
}

#[test]
fn a_split_view_collapses_its_sidebar_at_a_set_width_and_restores_the_divider() {
    let mut ui = split_app(Rc::default());
    let window = WindowId(1);
    let split = ui.find_by_test_id("split").unwrap();
    let search = ui.find_by_test_id("search").unwrap();
    let content = ui.find_by_test_id("content").unwrap();
    ui.drag_divider(split, 0, 300.0).unwrap();
    ui.type_text(search, "abc");

    ui.resize(window, 500.0, 500.0);
    let pane = ui.widgets[&split].chrome.split_panes[0];
    assert!(pane.collapsed);
    assert_eq!(pane.size, 0.0);
    assert!(
        ui.is_hidden(search),
        "the collapsed pane's widgets are hidden"
    );
    assert_eq!(ui.find_by_test_id("search"), Some(search), "not destroyed");
    assert_eq!(ui.absolute_frame(content).x, 0.0);
    assert_eq!(ui.widgets[&content].frame.width, 500.0);

    ui.resize(window, 800.0, 500.0);
    let pane = ui.widgets[&split].chrome.split_panes[0];
    assert!(!pane.collapsed);
    assert_eq!(pane.size, 300.0, "the same divider position");
    assert!(!ui.is_hidden(search));
    assert_eq!(ui.find_by_test_id("search"), Some(search));
    assert_eq!(ui.widgets[&search].text, "abc", "state kept");
    assert_eq!(ui.absolute_frame(content).x, 301.0);
}

#[test]
fn a_pane_the_user_collapsed_stays_collapsed_when_the_window_widens() {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let mut ui = split_app(changes.clone());
    let split = ui.find_by_test_id("split").unwrap();
    let search = ui.find_by_test_id("search").unwrap();
    // Dragged below half the minimum: collapsed.
    ui.drag_divider(split, 0, 40.0).unwrap();
    assert!(ui.widgets[&split].chrome.split_panes[0].collapsed);
    assert!(ui.is_hidden(search));
    assert_eq!(changes.borrow().last().unwrap().collapsed, [true, false]);
    ui.resize(WindowId(1), 900.0, 500.0);
    assert!(ui.widgets[&split].chrome.split_panes[0].collapsed);
    // Dragged out again: back at its kept size.
    ui.drag_divider(split, 0, 220.0).unwrap();
    assert!(!ui.is_hidden(search));
    assert_eq!(ui.widgets[&split].chrome.split_panes[0].size, 220.0);
}

// ---- accessibility states, scrolling and polish tags ----------------------

#[test]
fn selected_and_required_states_reach_the_accessibility_tree() {
    let ui = app(|| {
        Column::new()
            .child(Button::new("Row").a11y_selected(true))
            .child(TextInput::new().a11y_label("Name").a11y_required(true))
            .into()
    });
    let tree = ui.a11y_tree();
    assert!(tree.contains("button \"Row\" selected"), "{tree}");
    assert!(
        tree.contains("\"Name\"") && tree.contains("required"),
        "{tree}"
    );
}

#[test]
fn polish_tags_are_core_only_metadata() {
    let ui = app(|| {
        Column::new()
            .child(Text::new("Name").polish_tag("form.label"))
            .child(TextInput::new().polish_tag("form.control"))
            .child(Text::new("Email").polish_tag("form.label"))
            .into()
    });
    let labels = ui.find_by_polish_tag("form.label");
    assert_eq!(labels.len(), 2);
    assert_eq!(ui.widgets[&labels[0]].text, "Name");
    assert_eq!(ui.widgets[&labels[1]].text, "Email");
    let snap = ui.snapshot(labels[0]).unwrap();
    assert_eq!(snap.polish_tag, Some("form.label"));
    assert!(!ui.a11y_tree().contains("form."), "never exposed");
}

#[test]
fn polish_tags_never_reach_the_backend() {
    let core = UiCore::new(App::new().window(Window::new("x", || {
        Text::new("Name").polish_tag("form.label").into()
    })));
    let batch = core.init();
    assert!(!format!("{batch:?}").contains("form.label"));
}

#[test]
fn a_focus_handle_scrolls_its_widget_into_view() {
    let handle = FocusHandle::new();
    let h = handle.clone();
    let mut ui = app(move || {
        let h = h.clone();
        Scroll::new(
            Column::new()
                .child(Button::new("Jump").on_click(move || h.scroll_to_visible()))
                .child(Spacer::fixed(2000.0))
                .child(Button::new("far").focus_handle(&handle)),
        )
        .into()
    });
    ui.click("Jump");
    let far = ui.find_by_text("far").unwrap();
    assert_eq!(ui.chrome.scrolled_into_view, [far]);
}

// ---- web views and log views -------------------------------------------------

#[test]
fn a_web_view_asks_the_app_about_navigation_and_denies_new_windows_by_default() {
    use aluminium_core::view::{WebView, WebViewHandle};
    use aluminium_core::NavigationKind;
    let events = log();
    let handle = WebViewHandle::new();
    let (h, e) = (handle.clone(), events.clone());
    let mut ui = app(move || {
        let (e1, e2, e3) = (e.clone(), e.clone(), e.clone());
        WebView::new("https://example.com/")
            .on_navigation(|request| request.url.starts_with("https://example.com/"))
            .on_navigated(move |url| e1.borrow_mut().push(format!("navigated {url}")))
            .on_title_changed(move |t| e2.borrow_mut().push(format!("title {t}")))
            .on_message(move |m| e3.borrow_mut().push(format!("message {m}")))
            .handle(&h)
            .into()
    });
    let web = ui.only(WidgetKind::WebView);
    assert_eq!(ui.widgets[&web].chrome.url, "https://example.com/");

    assert!(ui.navigate(
        web,
        "https://example.com/a",
        NavigationKind::LinkActivated,
        false
    ));
    assert!(!ui.navigate(
        web,
        "https://evil.test/",
        NavigationKind::LinkActivated,
        false
    ));
    assert_eq!(ui.widgets[&web].chrome.current_url, "https://example.com/a");
    ui.set_page_title(web, "Example");
    ui.post_from_page(web, "ready");
    assert_eq!(
        *events.borrow(),
        [
            "navigated https://example.com/a",
            "title Example",
            "message ready"
        ]
    );

    assert!(handle.post_message("hello"));
    ui.flush();
    assert_eq!(ui.widgets[&web].chrome.posted_messages, ["hello"]);

    // Without a policy: in place allowed, new windows denied.
    let mut plain = app(|| WebView::new("https://example.com/").into());
    let web = plain.only(WidgetKind::WebView);
    assert!(plain.navigate(
        web,
        "https://other.test/",
        NavigationKind::LinkActivated,
        false
    ));
    assert!(!plain.navigate(
        web,
        "https://other.test/",
        NavigationKind::LinkActivated,
        true
    ));
}

#[test]
fn a_log_view_appends_without_resending_and_caps_its_lines() {
    use aluminium_core::view::{LogHandle, LogView};
    let handle = LogHandle::new();
    handle.append("before mount\n");
    let h = handle.clone();
    let mut ui = app(move || LogView::new(&h).max_lines(10_000).into());
    let log_view = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widgets[&log_view].text, "before mount\n");
    assert!(ui.widgets[&log_view].chrome.follow_tail);

    let mut biggest = 0;
    for i in 0..12_000 {
        handle.append(format!("line {i}\n"));
        if i % 1000 == 999 {
            let core_batch = ui.deliver(Event::Wake);
            biggest = biggest.max(core_batch);
        }
    }
    ui.flush();
    let text = &ui.widgets[&log_view].text;
    assert_eq!(text.lines().count(), 10_000, "capped");
    assert!(text.starts_with("line 2000\n"));
    assert!(text.ends_with("line 11999\n"));
    assert!(
        biggest <= 1000,
        "one AppendText per append, never the whole text"
    );
}

// ---- status items, activation, reopen, quitting, clipboard, URLs -----------

#[test]
fn a_status_item_shows_its_menu_and_reports_clicks() {
    use aluminium_core::{ActivationPolicy, PointerButton, StatusItem};
    let events = log();
    let (e1, e2) = (events.clone(), events.clone());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .activation_policy(ActivationPolicy::Accessory)
            .status_item(move || {
                let (a, b) = (e1.clone(), e2.clone());
                StatusItem::new("Appliance")
                    .icon(Icon::Bolt)
                    .tooltip("Appliance is running")
                    .menu(Menu::new("").item(MenuItem::new("Open", move || {
                        a.borrow_mut().push("open".into())
                    })))
                    .on_click(move |button| b.borrow_mut().push(format!("{button:?}")))
            }),
    );
    assert_eq!(ui.chrome.activation_policy, ActivationPolicy::Accessory);
    let (id, item) = ui.status_item("Appliance").unwrap();
    assert_eq!(item.icon, Some(Icon::Bolt));
    assert_eq!(item.tooltip, "Appliance is running");
    ui.choose_status_menu_item(id, &["Open"]).unwrap();
    aluminium_core::inspect::BackendTestDriver::click_status_item(
        &mut ui,
        id,
        PointerButton::Secondary,
    )
    .unwrap();
    assert_eq!(*events.borrow(), ["open", "Secondary"]);
}

#[test]
fn reopen_reaches_the_app() {
    let events = log();
    let e = events.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .on_reopen(move |visible| e.borrow_mut().push(format!("reopen {visible}"))),
    );
    ui.reopen();
    assert_eq!(*events.borrow(), ["reopen true"]);
}

fn two_windows(refuse: Rc<Cell<bool>>, quit_on_last: bool) -> HeadlessUi {
    let mut app = App::new()
        .window(Window::new("A", move || {
            let refuse = refuse.clone();
            on_close_requested(move || {
                if refuse.get() {
                    CloseDecision::Cancel
                } else {
                    CloseDecision::Close
                }
            });
            Text::new("a").into()
        }))
        .window(Window::new("B", || Text::new("b").into()));
    if !quit_on_last {
        app = app.quit_on_last_window_closed(false);
    }
    HeadlessUi::new(app)
}

#[test]
fn a_platform_quit_request_closes_every_window_then_quits() {
    for quit_on_last in [true, false] {
        let mut ui = two_windows(Rc::default(), quit_on_last);
        assert!(ui.request_quit(), "quit_on_last {quit_on_last}");
        assert!(ui.windows.values().all(|w| !w.open));
    }
}

#[test]
fn a_window_can_refuse_a_quit_request() {
    let refuse = Rc::new(Cell::new(true));
    let mut ui = two_windows(refuse.clone(), false);
    assert!(!ui.request_quit());
    assert!(ui.windows[&WindowId(1)].open);
    assert!(ui.windows[&WindowId(2)].open, "stopped at the refusal");
    refuse.set(false);
    assert!(ui.request_quit());
}

#[test]
fn request_quit_from_a_handler_asks_the_windows_first() {
    let refuse = Rc::new(Cell::new(true));
    let r = refuse.clone();
    let mut ui = HeadlessUi::new(App::new().window(Window::new("A", move || {
        let r = r.clone();
        on_close_requested(move || {
            if r.get() {
                CloseDecision::Cancel
            } else {
                CloseDecision::Close
            }
        });
        Button::new("Quit").on_click(request_quit).into()
    })));
    ui.click("Quit");
    assert!(!ui.is_quit());
    refuse.set(false);
    ui.click("Quit");
    assert!(ui.is_quit());
}

#[test]
fn the_clipboard_and_urls_are_ops_with_capabilities() {
    use aluminium_core::{open_url, set_clipboard_text};
    let view = || {
        Button::new("Go")
            .on_click(|| {
                set_clipboard_text("copied");
                open_url("https://example.com/");
            })
            .into()
    };
    let mut ui = app(view);
    ui.click("Go");
    assert_eq!(ui.chrome.clipboard.as_deref(), Some("copied"));
    assert_eq!(ui.chrome.opened_urls, ["https://example.com/"]);

    let mut without = HeadlessUi::with_capabilities(
        App::new().window(Window::new("x", view)),
        caps(|c| {
            c.clipboard_write = false;
            c.open_url = false;
        }),
    );
    without.click("Go");
    assert_eq!(without.chrome.clipboard, None);
    assert!(without.chrome.opened_urls.is_empty());
}

// ---- overlay layer and popovers ---------------------------------------------

fn overlay_app(shown: Rc<RefCell<Option<aluminium_core::OverlayHandle>>>) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Overlay", move || {
                let shown = shown.clone();
                Column::new()
                    .child(Button::new("Show").on_click(move || {
                        let handle = aluminium_core::show_overlay(
                            aluminium_core::OverlayPlacement::Center,
                            || {
                                Surface::new()
                                    .width(100.0)
                                    .height(50.0)
                                    .on_click(|| {})
                                    .test_id("panel")
                                    .into()
                            },
                        );
                        *shown.borrow_mut() = Some(handle);
                    }))
                    .child(Surface::new().grow().on_click(|| {}).test_id("content"))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    )
}

#[test]
fn an_overlay_is_laid_out_against_the_window_hit_first_and_takes_no_space() {
    let shown = Rc::new(RefCell::new(None));
    let mut ui = overlay_app(shown.clone());
    let window = WindowId(1);
    let content = ui.find_by_test_id("content").unwrap();
    let before = ui.absolute_frame(content);
    assert_eq!(ui.hit_test(window, 200.0, 150.0), Some(content));

    ui.click("Show");
    let panel = ui.find_by_test_id("panel").expect("overlay shown");
    // Centred in the whole window, not in the content's remaining space.
    let frame = ui.absolute_frame(panel);
    assert_eq!((frame.x, frame.y), (150.0, 125.0), "{frame:?}");
    assert_eq!((frame.width, frame.height), (100.0, 50.0));
    // The content's layout is untouched.
    assert_eq!(ui.absolute_frame(content), before);
    assert_eq!(ui.find_by_test_id("content"), Some(content), "same widget");
    // Above the content: the pointer reaches the overlay first, and the
    // content where the overlay has no widget.
    assert_eq!(ui.hit_test(window, 200.0, 150.0), Some(panel));
    assert_eq!(ui.hit_test(window, 20.0, 280.0), Some(content));

    let handle = shown.borrow().clone().unwrap();
    assert!(handle.is_open());
    handle.close();
    ui.flush();
    assert_eq!(ui.find_by_test_id("panel"), None, "closed");
    assert!(!handle.is_open());
    assert_eq!(ui.hit_test(window, 200.0, 150.0), Some(content));
}

fn popover_app(
    edge: aluminium_core::Edge,
    dismissed: Rc<Cell<u32>>,
    at_bottom: bool,
) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Popover", move || {
                let anchor = FocusHandle::new();
                let a = anchor.clone();
                let dismissed = dismissed.clone();
                let button = Button::new("Info")
                    .focus_handle(&anchor)
                    .test_id("anchor")
                    .on_click(move || {
                        let dismissed = dismissed.clone();
                        aluminium_core::Popover::new(|| {
                            Text::new("Details").test_id("details").into()
                        })
                        .anchor(&a)
                        .edge(edge)
                        .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                        .show();
                    });
                let column = Column::new().padding(20.0);
                if at_bottom {
                    column.child(Spacer::new()).child(button).into()
                } else {
                    column.child(button).child(Spacer::new()).into()
                }
            })
            .size(400.0, 300.0),
        ),
    )
}

#[test]
fn a_popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it() {
    let dismissed = Rc::new(Cell::new(0));
    let mut ui = popover_app(aluminium_core::Edge::Bottom, dismissed.clone(), false);
    let window = WindowId(1);
    let anchor = ui.find_by_test_id("anchor").unwrap();
    let a = ui.absolute_frame(anchor);
    ui.click("Info");
    let details = ui.find_by_test_id("details").expect("popover shown");
    let d = ui.absolute_frame(details);
    assert!(
        d.y >= a.y + a.height + aluminium_core::view::POPOVER_GAP,
        "{d:?} below the anchor {a:?}"
    );
    assert!(d.x >= a.x, "{d:?} lined up with the anchor {a:?}");
    // The panel is a popover surface, focused so Escape reaches it.
    let panel = ui.focused().expect("the popover takes focus");
    assert_eq!(ui.widgets[&panel].kind, WidgetKind::Surface);

    // A click outside lands on the scrim, not the content beneath.
    let outside = ui.hit_test(window, 390.0, 290.0).expect("the scrim");
    assert_ne!(outside, anchor);
    ui.click_id(outside);
    assert_eq!(ui.find_by_test_id("details"), None, "dismissed");
    assert_eq!(dismissed.get(), 1);
    assert_eq!(ui.hit_test(window, a.x + 1.0, a.y + 1.0), Some(anchor));
}

#[test]
fn escape_dismisses_a_popover_once() {
    let dismissed = Rc::new(Cell::new(0));
    let mut ui = popover_app(aluminium_core::Edge::Bottom, dismissed.clone(), false);
    let window = WindowId(1);
    ui.click("Info");
    assert!(ui.find_by_test_id("details").is_some());
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(ui.find_by_test_id("details"), None);
    assert_eq!(dismissed.get(), 1);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(dismissed.get(), 1, "once");
}

#[test]
fn a_popover_without_room_on_its_edge_flips_to_the_other_side() {
    let mut ui = popover_app(aluminium_core::Edge::Bottom, Rc::default(), true);
    let anchor = ui.find_by_test_id("anchor").unwrap();
    let a = ui.absolute_frame(anchor);
    ui.click("Info");
    let d = ui.absolute_frame(ui.find_by_test_id("details").unwrap());
    assert!(d.y + d.height <= a.y, "{d:?} above the anchor {a:?}");
}

// ---- keyboard dispatch: who owns Return --------------------------------------

/// The default metrics, reporting `platform`.
struct On(aluminium_core::theme::Platform);

impl aluminium_core::PlatformMetrics for On {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: aluminium_core::protocol::ControlSize,
    ) -> aluminium_core::ControlMetrics {
        aluminium_core::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        aluminium_core::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: aluminium_core::protocol::SystemColor,
        appearance: aluminium_core::protocol::Appearance,
    ) -> Rgba {
        aluminium_core::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> aluminium_core::theme::Platform {
        self.0
    }
}

fn return_app(
    log: Rc<RefCell<Vec<String>>>,
    platform: aluminium_core::theme::Platform,
) -> HeadlessUi {
    HeadlessUi::with_metrics(
        App::new().window(Window::new("Keys", move || {
            let (a, b) = (log.clone(), log.clone());
            Column::new()
                .child(
                    Surface::new()
                        .focusable(true)
                        .height(40.0)
                        .on_click(move || a.borrow_mut().push("surface".into()))
                        .test_id("surface"),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || b.borrow_mut().push("default".into())),
                )
                .into()
        })),
        On(platform),
    )
}

#[test]
fn return_follows_the_platform_idiom() {
    use aluminium_core::theme::{Platform, ReturnKey};
    assert_eq!(
        ReturnKey::for_platform(Platform::MacOS),
        ReturnKey::DefaultButton
    );
    assert_eq!(
        ReturnKey::for_platform(Platform::Windows),
        ReturnKey::FocusedControl
    );
    assert_eq!(
        ReturnKey::for_platform(Platform::Linux),
        ReturnKey::FocusedControl
    );
}

#[test]
fn on_windows_and_gnome_return_presses_the_focused_surface_and_not_the_default_button() {
    use aluminium_core::theme::Platform;
    for platform in [Platform::Windows, Platform::Linux] {
        let log = log();
        let mut ui = return_app(log.clone(), platform);
        let surface = ui.find_by_test_id("surface").unwrap();
        ui.focus(surface);
        assert_eq!(
            ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE),
            Some(surface),
            "{platform:?}"
        );
        assert_eq!(*log.borrow(), ["surface"], "one owner on {platform:?}");
        // Space presses it too; Shift-Return does not.
        ui.press_key(WindowId(1), Key::Space, Modifiers::NONE);
        ui.press_key(WindowId(1), Key::Enter, Modifiers::SHIFT);
        assert_eq!(*log.borrow(), ["surface", "surface"], "{platform:?}");
    }
}

#[test]
fn on_macos_return_goes_to_the_default_button_and_space_presses_the_surface() {
    let log = log();
    let mut ui = return_app(log.clone(), aluminium_core::theme::Platform::MacOS);
    let surface = ui.find_by_test_id("surface").unwrap();
    ui.focus(surface);
    ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE);
    assert_eq!(*log.borrow(), ["default"]);
    ui.press_key(WindowId(1), Key::Space, Modifiers::NONE);
    assert_eq!(*log.borrow(), ["default", "surface"]);
}

#[test]
fn return_key_is_readable_while_building() {
    let seen = Rc::new(Cell::new(None));
    let s = seen.clone();
    let _ui = HeadlessUi::with_metrics(
        App::new().window(Window::new("Q", move || {
            s.set(Some(aluminium_core::return_key()));
            Text::new("x").into()
        })),
        On(aluminium_core::theme::Platform::Windows),
    );
    assert_eq!(seen.get(), Some(aluminium_core::ReturnKey::FocusedControl));
}

#[test]
fn a_focused_push_button_owns_return_where_the_platform_gives_it_return() {
    use aluminium_core::theme::Platform;
    for (platform, expected) in [
        (Platform::Windows, "other"),
        (Platform::Linux, "other"),
        (Platform::MacOS, "default"),
    ] {
        let log = log();
        let (a, b) = (log.clone(), log.clone());
        let mut ui = HeadlessUi::with_metrics(
            App::new().window(Window::new("Dialog", move || {
                let (a, b) = (a.clone(), b.clone());
                Row::new()
                    .child(
                        Button::new("Other").on_click(move || a.borrow_mut().push("other".into())),
                    )
                    .child(
                        Button::new("OK")
                            .role(ButtonRole::Default)
                            .on_click(move || b.borrow_mut().push("default".into())),
                    )
                    .into()
            })),
            On(platform),
        );
        let other = ui.find_by_text("Other").unwrap();
        ui.focus(other);
        ui.press_key(WindowId(1), Key::Enter, Modifiers::NONE);
        assert_eq!(
            *log.borrow(),
            [expected],
            "exactly one owner on {platform:?}"
        );
    }
}
