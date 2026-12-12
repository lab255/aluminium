//! WS-1 Phase D through the headless reference backend: window styles and
//! insets, toolbars, surface roles, icons and text weight.

mod common;
use aluminium_core::headless::{headless_capabilities, HEADLESS_TITLEBAR_INSETS};
use aluminium_core::protocol::{NativeToolbar, ToolbarItemId};
use aluminium_core::view::fallback_path;
use aluminium_core::{
    icon, Capabilities, FontWeight, Icon, Rgba, SafeArea, Size, SurfaceRole, TextMeasurer,
    TextStyle, Toolbar, ToolbarItem, WindowInsets, WindowStyle,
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
