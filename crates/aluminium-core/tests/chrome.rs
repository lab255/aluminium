//! WS-1 Phase D through the headless reference backend: window styles and
//! insets, toolbars, surface roles, icons and text weight.

mod common;
use aluminium_core::headless::{headless_capabilities, HEADLESS_TITLEBAR_INSETS};
use aluminium_core::protocol::{split_dragged, NativeToolbar, SplitPane, ToolbarItemId};
use aluminium_core::view::fallback_path;
use aluminium_core::{
    icon, Capabilities, FontWeight, Icon, Pane, PaneRole, Rgba, SafeArea, Size, SplitView,
    SurfaceRole, TextMeasurer, TextStyle, Toolbar, ToolbarItem, WindowInsets, WindowStyle,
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

/// The macOS-idiom reference: content in a `SafeArea` starts below the
/// title bar at the leading edge. The window buttons sit in the title bar,
/// not beside the content, so they push nothing right.
#[test]
fn a_safe_area_clears_the_title_bar_but_not_the_window_buttons() {
    let ui = full_size_app();
    let label = ui.find_by_test_id("label").unwrap();
    let frame = ui.absolute_frame(label);
    assert_eq!((frame.x, frame.y), (0.0, 28.0), "{frame:?}");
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

#[path = "common/split_toolbar.rs"]
mod split_toolbar;

/// The window the backends' native tests of the items that stay are of.
#[test]
fn the_toolbar_of_the_native_tests_keeps_its_items() {
    use split_toolbar::{app, client_ops, FIELDS, HEIGHT, NARROW, SHOW_SIDEBAR, TINY, WIDE};
    const W: WindowId = WindowId(1);
    for client in [false, true] {
        let mut ui = HeadlessUi::new(app(client));
        if client {
            ui.core().apply_ops(&client_ops()).expect("the ops");
            ui.flush();
        }
        let ids = |ui: &HeadlessUi| {
            let toolbar = ui.windows[&W].toolbar.as_ref().expect("a toolbar");
            toolbar.items.iter().map(|i| i.id).collect::<Vec<_>>()
        };
        let wide = ids(&ui);
        assert_eq!(wide.len(), 2);
        ui.search_toolbar(W, wide[1], "unsent draft");
        for width in [NARROW, TINY] {
            ui.resize(W, width, HEIGHT);
            assert_eq!(ids(&ui)[1..], wide[..]);
            assert_eq!(ids(&ui)[0], ui.toolbar_item(W, SHOW_SIDEBAR).unwrap().id);
        }
        ui.resize(W, WIDE, HEIGHT);
        assert_eq!(ids(&ui), wide);
        assert_eq!(ui.toolbar_search_text(W, FIELDS[1]), Some("unsent draft"));
    }
}

/// Which ids a `SetToolbar` may have (docs/BACKEND_CONTRACT.md, "Toolbars").
/// An item that stays has its text and focus.
#[test]
fn a_toolbar_may_keep_items_of_the_windows_current_toolbar_only() {
    use aluminium_core::protocol::{NativeToolbarItem, ToolbarItemKind, ToolbarPlacement};
    let window = |title| Window::new(title, || Text::new("x").into());
    let two = || HeadlessUi::new(App::new().window(window("One")).window(window("Two")));
    let button = |id| NativeToolbarItem::new(ToolbarItemId(id), format!("Button {id}"));
    let search = |id, prompt: &str| {
        let mut item = NativeToolbarItem::new(ToolbarItemId(id), "");
        item.kind = ToolbarItemKind::Search {
            placeholder: prompt.into(),
        };
        item
    };
    let set = |ui: &mut HeadlessUi, window, items: Option<Vec<NativeToolbarItem>>| {
        let toolbar = items.map(|items| {
            let mut toolbar = NativeToolbar::new(items);
            toolbar.overflow = aluminium_core::MenuPresentation::Native;
            toolbar
        });
        let window = WindowId(window);
        ui.apply_mutations(vec![Mutation::SetToolbar { window, toolbar }]);
    };

    let mut ui = two();
    set(&mut ui, 1, Some(vec![button(101), search(102, "Find")]));
    ui.search_toolbar(WindowId(1), ToolbarItemId(102), "typed");
    let focus = Mutation::FocusToolbarItem {
        window: WindowId(1),
        item: ToolbarItemId(102),
    };
    ui.apply_mutations(vec![focus]);
    // Another order, other properties, a new item before it.
    set(&mut ui, 1, Some(vec![button(103), search(102, "Search")]));
    assert_eq!(ui.toolbar_search_text(WindowId(1), "Search"), Some("typed"));
    let focused = |ui: &HeadlessUi| ui.windows[&WindowId(1)].focused_toolbar_item;
    assert_eq!(focused(&ui), Some(ToolbarItemId(102)));
    // Left out: gone, with what it had.
    set(&mut ui, 1, Some(vec![button(103)]));
    assert_eq!(focused(&ui), None);

    type Case = (&'static str, u32, Vec<NativeToolbarItem>);
    let mut moved = button(103);
    moved.placement = ToolbarPlacement::Navigation;
    let mut toggle = button(103);
    toggle.checked = Some(false);
    let refused: [Case; 7] = [
        ("a button that is a toggle now", 1, vec![toggle]),
        ("twice in one toolbar", 1, vec![button(110), button(110)]),
        ("from another window", 2, vec![button(103)]),
        ("from an older toolbar", 1, vec![button(103), button(101)]),
        ("of another kind", 1, vec![search(103, "Find")]),
        ("in another placement", 1, vec![moved]),
        ("since the toolbar went", 1, vec![button(103)]),
    ];
    for (what, window, items) in refused {
        let refused = std::panic::catch_unwind(|| {
            let mut ui = two();
            set(&mut ui, 1, Some(vec![button(101), button(103)]));
            set(&mut ui, 1, Some(vec![button(103)]));
            if what == "since the toolbar went" {
                set(&mut ui, 1, None);
            }
            set(&mut ui, window, Some(items));
        });
        let message = refused.expect_err(what);
        let message = message.downcast_ref::<String>().expect("a message");
        assert!(message.contains("toolbar item id"), "{what}: {message}");
    }
}

/// A disabled search field takes no focus, and what has it keeps it. What a
/// field took before it was disabled still reaches the app (an input method
/// that finished after); of one that is gone, nothing does.
#[test]
fn a_disabled_toolbar_search_takes_no_focus_and_reports_what_it_had_taken() {
    let (enabled, there) = (signal(true), signal(true));
    let log = log();
    let l = log.clone();
    let mut ui = HeadlessUi::new(App::new().window(
        Window::new("Main", || TextInput::new().a11y_label("Name").into()).toolbar(move || {
            let l = l.clone();
            let find = ToolbarItem::search("Find")
                .enabled(enabled)
                .on_change(move |t| l.borrow_mut().push(t));
            match there.get() {
                true => Toolbar::new().item(find),
                false => Toolbar::new().item(ToolbarItem::button("Add")),
            }
        }),
    ));
    let window = WindowId(1);
    let item = ui.windows[&window].toolbar.as_ref().unwrap().items[0].id;
    let input = *ui.widgets.keys().next().expect("the input");
    let focus = |ui: &mut HeadlessUi| {
        ui.apply_mutations(vec![Mutation::FocusToolbarItem { window, item }]);
        (ui.focused(), ui.windows[&window].focused_toolbar_item)
    };
    ui.apply_mutations(vec![Mutation::Focus { id: input }]);
    enabled.set(false);
    ui.flush();
    assert_eq!(focus(&mut ui), (Some(input), None), "disabled");
    let commit = |ui: &mut HeadlessUi, text: &str| {
        ui.deliver(Event::ToolbarSearchChanged {
            window,
            item,
            text: text.into(),
        });
    };
    commit(&mut ui, "taken");
    assert_eq!(*log.borrow(), ["taken"]);
    ui.deliver(Event::ToolbarSearchChanged {
        window: WindowId(2),
        item,
        text: "elsewhere".into(),
    });
    assert_eq!(*log.borrow(), ["taken"], "another window's id");
    enabled.set(true);
    ui.flush();
    assert_eq!(focus(&mut ui), (None, Some(item)), "enabled");
    there.set(false);
    ui.flush();
    commit(&mut ui, "late");
    assert_eq!(*log.borrow(), ["taken"], "its item is gone");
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

/// An open overflow menu is a snapshot (#84): an item it showed enabled
/// runs when chosen, though the app disabled it meanwhile. Once the menu
/// has closed, and for an item it showed disabled, the item's state now
/// decides.
#[test]
fn a_toolbar_item_disabled_since_its_overflow_menu_opened_still_runs() {
    let log = log();
    let on = Rc::new(Cell::new(None));
    let slot = on.clone();
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Main", move || {
                slot.set(Some((signal(true), signal(false))));
                Text::new("content").into()
            })
            .toolbar({
                let (log, on) = (log.clone(), on.clone());
                move || {
                    let (l, m) = (log.clone(), log.clone());
                    let (run, other) = on.get().unwrap();
                    Toolbar::new()
                        .item(
                            ToolbarItem::button("Run")
                                .placement(ToolbarPlacement::Secondary)
                                .enabled(run)
                                .on_action(move || l.borrow_mut().push("run".into())),
                        )
                        .item(
                            ToolbarItem::button("Other")
                                .placement(ToolbarPlacement::Secondary)
                                .enabled(other)
                                .on_action(move || m.borrow_mut().push("other".into())),
                        )
                }
            }),
        ),
    );
    let window = WindowId(1);
    let run = ui.toolbar_item(window, "Run").unwrap().id;
    let other = ui.toolbar_item(window, "Other").unwrap().id;
    let (run_on, other_on) = on.get().unwrap();
    ui.deliver(Event::ToolbarOverflowShown { window, open: true });
    run_on.set(false);
    other_on.set(true);
    ui.flush();
    assert!(!ui.toolbar_item(window, "Run").unwrap().enabled);
    ui.deliver(Event::ToolbarAction { window, item: run });
    assert_eq!(*log.borrow(), ["run"], "shown enabled: runs");
    ui.deliver(Event::ToolbarOverflowShown {
        window,
        open: false,
    });
    ui.deliver(Event::ToolbarAction { window, item: run });
    assert_eq!(*log.borrow(), ["run"], "closed: disabled now, nothing");
    // A click on the item enabled since runs, as ever.
    ui.deliver(Event::ToolbarAction {
        window,
        item: other,
    });
    assert_eq!(*log.borrow(), ["run", "other"]);
}

/// The same for a toolbar the app replaced while the menu was open, however
/// often: the toolbar the menu showed is kept until it closes, its items'
/// handlers and the reactive state its builder made (a handler reads a
/// signal of it). Toolbars built and replaced meanwhile were never shown in
/// it, and go at once; once the menu closes, so does the one it showed, and
/// with the window closed nothing runs.
#[test]
fn a_replaced_toolbars_item_still_runs_from_an_open_overflow_menu() {
    let log = log();
    let generation = Rc::new(Cell::new(None));
    let slot = generation.clone();
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Main", move || {
                slot.set(Some(signal(0u32)));
                Text::new("content").into()
            })
            .toolbar({
                let (log, generation) = (log.clone(), generation.clone());
                move || {
                    let n = generation.get().unwrap().get();
                    // State of this toolbar's own, read by its handler.
                    let mine = signal(n * 10);
                    let l = log.clone();
                    Toolbar::new().item(
                        ToolbarItem::button("Run")
                            .placement(ToolbarPlacement::Secondary)
                            .on_action(move || {
                                l.borrow_mut().push(format!("run {n} {}", mine.get()))
                            }),
                    )
                }
            }),
        ),
    );
    let window = WindowId(1);
    let first = ui.toolbar_item(window, "Run").unwrap().id;
    let generation = generation.get().unwrap();

    // Without an open menu a replaced toolbar's item runs nothing.
    generation.set(1);
    ui.flush();
    ui.deliver(Event::ToolbarAction {
        window,
        item: first,
    });
    assert!(log.borrow().is_empty());

    let shown = ui.toolbar_item(window, "Run").unwrap().id;
    ui.deliver(Event::ToolbarOverflowShown { window, open: true });
    let mut between = Vec::new();
    for n in 2..=41 {
        generation.set(n);
        ui.flush();
        between.push(ui.toolbar_item(window, "Run").unwrap().id);
    }
    let last = between.pop().unwrap();
    ui.deliver(Event::ToolbarAction {
        window,
        item: shown,
    });
    assert_eq!(
        *log.borrow(),
        ["run 1 10"],
        "40 toolbars later, with its state"
    );
    for item in &between {
        ui.deliver(Event::ToolbarAction {
            window,
            item: *item,
        });
    }
    assert_eq!(log.borrow().len(), 1, "never shown in the menu: nothing");
    ui.deliver(Event::ToolbarOverflowShown {
        window,
        open: false,
    });
    ui.deliver(Event::ToolbarAction {
        window,
        item: shown,
    });
    assert_eq!(log.borrow().len(), 1, "the menu closed: gone");
    ui.deliver(Event::ToolbarAction { window, item: last });
    assert_eq!(
        *log.borrow(),
        ["run 1 10", "run 41 410"],
        "the toolbar shown"
    );

    ui.deliver(Event::ToolbarOverflowShown { window, open: true });
    ui.deliver(Event::WindowCloseRequested { window });
    ui.deliver(Event::ToolbarAction { window, item: last });
    assert_eq!(log.borrow().len(), 2, "the window closed: nothing");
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
    group_surface_in(capabilities, |surface| surface)
}

/// A Group surface, wrapped by `wrap` (for a theme scope).
fn group_surface_in(capabilities: Capabilities, wrap: impl Fn(View) -> View + 'static) -> Look {
    let ui = HeadlessUi::with_capabilities(
        // A fixed theme: the default follows the host platform.
        App::new()
            .theme(Theme::aluminium())
            .window(Window::new("Main", move || {
                wrap(
                    Surface::new()
                        .role(SurfaceRole::Group)
                        .child(Text::new("inside"))
                        .into(),
                )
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
    let metrics = Theme::aluminium().metrics;
    assert_eq!(border_width, metrics.border_width);
    assert_eq!(radius, metrics.radius.medium, "the theme's medium radius");
}

#[test]
fn a_group_surface_without_the_capability_reads_its_own_theme_scope() {
    let (role, _, _, border_width, radius) = group_surface_in(headless_capabilities(), |surface| {
        ThemeScope::modify(
            |t| {
                t.metrics.radius.medium = 33.0;
                t.metrics.border_width = 2.5;
            },
            surface,
        )
        .into()
    });
    assert_eq!(role, None);
    assert_eq!(radius, 33.0, "the scope's medium radius, not the window's");
    assert_eq!(border_width, 2.5, "the scope's border width");
}

/// A surface with `role` inside a theme whose role colours are all
/// distinct, without the surface-role capability: its background and
/// border.
fn role_colours(role: SurfaceRole) -> (Option<Rgba>, Option<Rgba>) {
    use aluminium_core::theme::ColorToken;
    let ui = HeadlessUi::with_capabilities(
        App::new()
            .theme(Theme::aluminium())
            .window(Window::new("Main", move || {
                ThemeScope::modify(
                    |t| {
                        *t = t
                            .clone()
                            .with_color(ColorToken::GroupBackground, Rgba::rgb(1, 2, 3))
                            .with_color(ColorToken::SidebarBackground, Rgba::rgb(4, 5, 6))
                            .with_color(ColorToken::ControlBackground, Rgba::rgb(7, 8, 9))
                            .with_color(ColorToken::Separator, Rgba::rgb(10, 11, 12));
                    },
                    Surface::new().role(role).child(Text::new("inside")),
                )
                .into()
            })),
        headless_capabilities(),
    );
    let w = &ui.widgets[&ui.only(WidgetKind::Surface)];
    (w.background, w.border_color)
}

#[test]
fn group_and_sidebar_fallbacks_use_their_own_theme_colours() {
    assert_eq!(
        role_colours(SurfaceRole::Group),
        (Some(Rgba::rgb(1, 2, 3)), Some(Rgba::rgb(10, 11, 12))),
        "Group: GroupBackground with a Separator border"
    );
    assert_eq!(
        role_colours(SurfaceRole::Sidebar),
        (Some(Rgba::rgb(4, 5, 6)), None),
        "Sidebar: SidebarBackground, no border"
    );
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
    // And the reference scrolled, the least distance: "far" ends at the
    // viewport's bottom.
    let scroll = ui.widgets[&far].parent.container().unwrap();
    let f = ui.absolute_frame(far);
    let viewport = ui.absolute_frame(scroll);
    assert!(ui.scroll_offset(scroll).1 > 0.0);
    assert_eq!(f.y + f.height, viewport.y + viewport.height);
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
fn a_navigation_policy_that_removes_its_web_view_sends_no_decision() {
    use aluminium_core::view::WebView;
    use aluminium_core::NavigationKind;
    let shown = signal(true);
    let mut ui = app(move || {
        show(
            move || shown.get(),
            move || {
                WebView::new("https://example.com/")
                    .on_navigation(move |_| {
                        shown.set(false);
                        true
                    })
                    .into()
            },
        )
    });
    let web = ui.only(WidgetKind::WebView);
    assert!(!ui.navigate(
        web,
        "https://example.com/a",
        NavigationKind::LinkActivated,
        false
    ));
    assert!(ui.chrome.navigation_decisions.is_empty());
    assert!(!ui.widgets.contains_key(&web), "the view is gone");
}

#[test]
fn an_allowed_new_window_navigation_loads_in_the_same_view() {
    use aluminium_core::view::WebView;
    use aluminium_core::NavigationKind;
    let events = log();
    let e = events.clone();
    let mut ui = app(move || {
        let e = e.clone();
        WebView::new("https://example.com/")
            .on_navigation(|_| true)
            .on_navigated(move |url| e.borrow_mut().push(url))
            .into()
    });
    let web = ui.only(WidgetKind::WebView);
    assert!(ui.navigate(
        web,
        "https://example.com/popup",
        NavigationKind::LinkActivated,
        true
    ));
    assert_eq!(
        ui.widgets[&web].chrome.current_url,
        "https://example.com/popup"
    );
    assert_eq!(*events.borrow(), ["https://example.com/popup"]);
}

#[test]
fn a_kept_log_handle_survives_its_fallback_view_closing() {
    use aluminium_core::view::{LogHandle, LogView};
    let handle = LogHandle::new();
    let h = handle.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new()
            .quit_on_last_window_closed(false)
            .window(Window::new("Log", move || {
                LogView::new(&h).max_lines(3).into()
            })),
        caps(|c| c.log_view = false),
    );
    handle.append("shown\n");
    ui.flush();
    ui.request_close(WindowId(1));
    assert!(!ui.windows[&WindowId(1)].open);
    for i in 0..10 {
        handle.append(format!("after {i}\n"));
    }
    ui.flush();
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
    use aluminium_core::{ActivationPolicy, StatusItem};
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
    assert_eq!(*events.borrow(), ["open"]);
}

#[test]
fn a_status_item_with_a_menu_opens_it_instead_of_reporting_a_click() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::{PointerButton, StatusItem};
    let events = log();
    let (e1, e2) = (events.clone(), events.clone());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .status_item(move || {
                let e = e1.clone();
                StatusItem::new("With menu")
                    .menu(Menu::new("").item(MenuItem::new("Open", || {})))
                    .on_click(move |button| e.borrow_mut().push(format!("menu {button:?}")))
            })
            .status_item(move || {
                let e = e2.clone();
                StatusItem::new("Plain")
                    .on_click(move |button| e.borrow_mut().push(format!("plain {button:?}")))
            }),
    );
    let (with_menu, _) = ui.status_item("With menu").unwrap();
    let (plain, _) = ui.status_item("Plain").unwrap();
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        BackendTestDriver::click_status_item(&mut ui, with_menu, button).unwrap();
        BackendTestDriver::click_status_item(&mut ui, plain, button).unwrap();
    }
    assert_eq!(*events.borrow(), ["plain Primary", "plain Secondary"]);
}

/// An accessory app with no window and one status item, "Appliance",
/// whose click shows a popover dismissed as `dismissal` says. The handle
/// and how many times `on_dismiss` ran are returned for the test to read.
#[allow(clippy::type_complexity)]
fn status_popover_app(
    caps: aluminium_core::Capabilities,
    dismissal: aluminium_core::Dismissal,
) -> (
    HeadlessUi,
    aluminium_core::protocol::StatusItemId,
    Rc<RefCell<Option<aluminium_core::OverlayHandle>>>,
    Rc<Cell<u32>>,
) {
    use aluminium_core::{ActivationPolicy, StatusItem};
    let handle: Rc<RefCell<Option<aluminium_core::OverlayHandle>>> = Rc::default();
    let dismissed = Rc::new(Cell::new(0));
    let (h, d) = (handle.clone(), dismissed.clone());
    let core = UiCore::new(
        App::new()
            .activation_policy(ActivationPolicy::Accessory)
            .status_item(move || {
                let (h, d) = (h.clone(), d.clone());
                StatusItem::new("Appliance")
                    .tooltip("Appliance status")
                    .on_click(move |_| {
                        let (d, slot) = (d.clone(), h.clone());
                        let shown = aluminium_core::Popover::new(move || {
                            let slot = slot.clone();
                            aluminium_core::view::Column::new()
                                .child(Text::new("Details"))
                                .child(TextInput::new().test_id("note"))
                                .child(Button::new("Done").on_click(move || {
                                    let shown = slot.borrow().clone();
                                    if let Some(shown) = shown {
                                        shown.close();
                                    }
                                }))
                                .into()
                        })
                        .dismissal(dismissal)
                        .size(280.0, 160.0)
                        .on_dismiss(move || d.set(d.get() + 1))
                        .show();
                        *h.borrow_mut() = Some(shown);
                    })
            }),
    );
    core.set_measurer(aluminium_core::HeuristicMeasurer);
    let mut ui = HeadlessUi::from_core(core, caps);
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let (id, _) = ui.status_item("Appliance").unwrap();
    (ui, id, handle, dismissed)
}

/// The one open window, the status item's popover.
fn popover_window(ui: &HeadlessUi) -> WindowId {
    let open: Vec<WindowId> = ui
        .windows
        .iter()
        .filter(|(_, w)| w.open)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(open.len(), 1, "one window open: {open:?}");
    open[0]
}

#[test]
fn a_popover_shown_from_a_status_item_hangs_from_it_in_a_window_of_its_own() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::protocol::{WindowActivation, WindowPlacement};
    use aluminium_core::{Dismissal, PointerButton};
    let (mut ui, id, handle, dismissed) =
        status_popover_app(headless_capabilities(), Dismissal::OutsideOrEscape);
    BackendTestDriver::click_status_item(&mut ui, id, PointerButton::Primary).unwrap();
    let window = popover_window(&ui);
    let w = &ui.windows[&window];
    assert_eq!(w.placement, WindowPlacement::StatusItem { id });
    assert_eq!((w.width, w.height), (280.0, 160.0), "Popover::size");
    assert_eq!(w.title, "Appliance status", "named by the item's tooltip");
    assert_eq!(w.activation, WindowActivation::Always);
    assert!(!w.controls.resizable && !w.controls.minimizable && !w.controls.zoomable);
    assert!(w.controls.closable, "a click outside dismisses: closable");
    assert!(ui.find_by_text("Details").is_some());
    assert!(handle.borrow().as_ref().unwrap().is_open());
    assert_eq!(dismissed.get(), 0);
}

#[test]
fn a_status_items_popover_closes_when_it_loses_the_keyboard_and_the_app_runs_on() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::{Dismissal, PointerButton};
    let (mut ui, id, handle, dismissed) =
        status_popover_app(headless_capabilities(), Dismissal::OutsideOrEscape);
    BackendTestDriver::click_status_item(&mut ui, id, PointerButton::Primary).unwrap();
    let window = popover_window(&ui);
    ui.resign_key(window);
    assert!(!ui.windows[&window].open, "a click outside closed it");
    assert!(!handle.borrow().as_ref().unwrap().is_open());
    assert_eq!(dismissed.get(), 1, "on_dismiss ran once");
    assert!(
        !ui.is_quit(),
        "a popover's window closing is not the app's last window closing"
    );
    // Again, and this time Escape from the text field in it.
    BackendTestDriver::click_status_item(&mut ui, id, PointerButton::Primary).unwrap();
    let window = popover_window(&ui);
    let note = ui.find_by_test_id("note").unwrap();
    ui.focus(note);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert!(!ui.windows[&window].open, "Escape closed it");
    assert_eq!(dismissed.get(), 2);
    assert!(!ui.is_quit());
}

#[test]
fn a_status_items_popover_is_dismissed_only_as_its_dismissal_says() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::{Dismissal, PointerButton};
    // Escape only: losing the keyboard leaves it open (and the user has no
    // close button to reach for), Escape closes it.
    let (mut ui, id, _, dismissed) =
        status_popover_app(headless_capabilities(), Dismissal::EscapeOnly);
    BackendTestDriver::click_status_item(&mut ui, id, PointerButton::Primary).unwrap();
    let window = popover_window(&ui);
    assert!(!ui.windows[&window].controls.closable);
    ui.resign_key(window);
    assert!(ui.windows[&window].open, "a click outside does not dismiss");
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert!(!ui.windows[&window].open, "Escape does");
    assert_eq!(dismissed.get(), 1);
    // Explicit: neither; the app closes it.
    let (mut ui, id, handle, dismissed) =
        status_popover_app(headless_capabilities(), Dismissal::Explicit);
    BackendTestDriver::click_status_item(&mut ui, id, PointerButton::Primary).unwrap();
    let window = popover_window(&ui);
    ui.resign_key(window);
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert!(
        ui.windows[&window].open,
        "neither a click outside nor Escape"
    );
    ui.click("Done");
    assert!(!ui.windows[&window].open, "the app closed it");
    assert!(!handle.borrow().as_ref().unwrap().is_open());
    assert_eq!(dismissed.get(), 1, "once, however it went");
    assert!(!ui.is_quit());
}

#[test]
fn a_status_items_popover_is_a_popover_panel_only_where_the_backend_has_one() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::protocol::SurfaceRole;
    use aluminium_core::{Dismissal, PointerButton};
    let role = |popover: bool| {
        let mut caps = headless_capabilities();
        caps.surface_roles = true;
        caps.status_item_popover = popover;
        let (mut ui, id, ..) = status_popover_app(caps, Dismissal::OutsideOrEscape);
        BackendTestDriver::click_status_item(&mut ui, id, PointerButton::Primary).unwrap();
        let window = popover_window(&ui);
        let roles: Vec<SurfaceRole> = ui
            .widgets
            .iter()
            .filter(|(id, _)| ui.window_of(**id) == window)
            .filter_map(|(_, w)| w.chrome.surface_role)
            .collect();
        roles
    };
    assert_eq!(role(true), vec![SurfaceRole::Popover]);
    assert_eq!(role(false), Vec::new(), "a small ordinary window");
}

#[test]
fn a_status_menu_item_follows_its_enabled_signal() {
    use aluminium_core::StatusItem;
    let enabled = signal(false);
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .status_item(move || {
                StatusItem::new("Tray")
                    .menu(Menu::new("").item(MenuItem::new("Sync", || {}).enabled(enabled)))
            }),
    );
    let (id, _) = ui.status_item("Tray").unwrap();
    assert!(
        ui.choose_status_menu_item(id, &["Sync"]).is_err(),
        "disabled"
    );
    enabled.set(true);
    ui.flush();
    ui.choose_status_menu_item(id, &["Sync"])
        .expect("SetMenuItemState reached the tray menu");
}

#[test]
fn a_quit_item_in_a_tray_menu_quits_even_when_closing_windows_would_not() {
    use aluminium_core::StatusItem;
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("Main", || Text::new("x").into()))
            .quit_on_last_window_closed(false)
            .status_item(|| {
                StatusItem::new("Tray").menu(Menu::new("").item(MenuItem::role(MenuRole::Quit)))
            }),
    );
    let (id, _) = ui.status_item("Tray").unwrap();
    ui.choose_status_menu_item(id, &[MenuRole::Quit.title()])
        .unwrap();
    assert!(ui.windows.values().all(|w| !w.open), "windows closed");
    assert!(ui.is_quit(), "and the app quit");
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

/// An open popover keeps its side while its content fits there, whatever
/// share of the window that is. It goes to the other side when only that has
/// the room, stays in the window when neither has, and comes back.
#[test]
fn an_open_popover_goes_where_its_content_fits() {
    use aluminium_core::{Edge, Popover, Rect};
    let window = WindowId(1);
    // The button at `x` and `y`, a popover with a box of `size` in it.
    let open = |edge: Edge, (x, y): (f32, f32), size: (f32, f32), at: (f32, f32)| {
        let mut ui = HeadlessUi::new(
            App::new().window(
                Window::new("Popover", move || {
                    let anchor = FocusHandle::new();
                    let a = anchor.clone();
                    let info = Surface::new()
                        .width(72.0)
                        .height(24.0)
                        .focus_handle(&anchor)
                        .test_id("anchor")
                        .on_click(move || {
                            Popover::new(move || {
                                Surface::new()
                                    .width(size.0)
                                    .height(size.1)
                                    .test_id("box")
                                    .into()
                            })
                            .anchor(&a)
                            .edge(edge)
                            .show();
                        });
                    let row = Row::new().child(Column::new().width(x)).child(info);
                    Column::new()
                        .child(Column::new().height(y))
                        .child(row)
                        .into()
                })
                .size(at.0, at.1),
            ),
        );
        let anchor = ui.find_by_test_id("anchor").unwrap();
        ui.click_id(anchor);
        ui
    };
    let of = |ui: &HeadlessUi, id: &str| -> Rect {
        ui.absolute_frame(ui.find_by_test_id(id).expect("shown"))
    };
    let (g, p) = (aluminium_core::view::POPOVER_GAP, 12.0);

    // Beside the button, and the window made narrower than both.
    let mut ui = open(Edge::Trailing, (265.0, 40.0), (222.0, 30.0), (680.0, 300.0));
    let (anchor, start) = (of(&ui, "anchor"), of(&ui, "box"));
    assert_eq!(start.x, anchor.x + anchor.width + g + p);
    // It fits to the pixel, in a third of the window and less.
    ui.resize(
        window,
        anchor.x + anchor.width + g + p + 222.0 + p + 8.0,
        300.0,
    );
    assert_eq!(of(&ui, "box"), start, "it fits: it stays");
    ui.resize(window, 500.0, 300.0);
    let left = of(&ui, "box");
    assert_eq!(left.x + left.width + p + g, anchor.x, "{left:?}");
    assert_eq!(left.width, 222.0);
    // Room on neither side: whole, and in the window.
    ui.resize(window, 300.0, 300.0);
    let over = of(&ui, "box");
    assert!(
        over.x >= 8.0 + p && over.x + 222.0 + p + 8.0 <= 300.0,
        "{over:?}"
    );
    ui.resize(window, 680.0, 300.0);
    assert_eq!(of(&ui, "box"), start, "and back");

    // Above and below.
    let mut ui = open(Edge::Bottom, (40.0, 200.0), (100.0, 150.0), (300.0, 500.0));
    let (anchor, start) = (of(&ui, "anchor"), of(&ui, "box"));
    assert_eq!(start.y, anchor.y + anchor.height + g + p);
    ui.resize(window, 300.0, 412.0);
    assert_eq!(of(&ui, "box"), start, "it fits: it stays");
    ui.resize(window, 300.0, 300.0);
    let above = of(&ui, "box");
    assert_eq!(above.y + above.height + p + g, anchor.y, "{above:?}");
    // The button itself is below the window's edge.
    ui.resize(window, 300.0, 195.0);
    let over = of(&ui, "box");
    assert!(
        over.y >= 8.0 + p && over.y + 150.0 + p + 8.0 <= 195.0,
        "{over:?}"
    );
    ui.resize(window, 300.0, 500.0);
    assert_eq!(of(&ui, "box"), start, "and back");

    // Opened where its side has a third of the window and the content wants
    // more: on the other side from the start.
    let ui = open(Edge::Trailing, (300.0, 40.0), (240.0, 30.0), (640.0, 300.0));
    let (anchor, at) = (of(&ui, "anchor"), of(&ui, "box"));
    assert_eq!(at.x + at.width + p + g, anchor.x, "{at:?}");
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

/// The panel has the presses in it that nothing there takes: none of them is
/// a click outside.
#[test]
fn a_press_in_a_popover_beside_its_controls_leaves_it_open() {
    use aluminium_core::protocol::PointerButton;
    let dismissed = Rc::new(Cell::new(0));
    let mut ui = popover_app(aluminium_core::Edge::Bottom, dismissed.clone(), false);
    let window = WindowId(1);
    ui.click("Info");
    let details = ui.find_by_test_id("details").expect("popover shown");
    let panel = ui.focused().expect("the popover takes focus");
    let (d, p) = (ui.absolute_frame(details), ui.absolute_frame(panel));
    for (x, y) in [(d.x + 5.0, d.y + 5.0), (p.x + 2.0, p.y + 2.0)] {
        assert_eq!(ui.hit_test(window, x, y), Some(panel), "{x},{y}");
        ui.pointer_down(window, x, y, PointerButton::Primary);
        ui.pointer_up(window, x, y, PointerButton::Primary);
        assert!(ui.find_by_test_id("details").is_some(), "{x},{y}");
    }
    assert_eq!(dismissed.get(), 0);
    ui.pointer_down(window, 390.0, 290.0, PointerButton::Primary);
    ui.pointer_up(window, 390.0, 290.0, PointerButton::Primary);
    assert_eq!(dismissed.get(), 1, "one outside is");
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

// ---- review fixes: capabilities off degrade ----------------------------------

#[test]
fn without_window_styles_a_window_opens_plain_with_no_subtitle() {
    let ui = HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("Plain", || Text::new("x").into())
                .style(WindowStyle::FullSizeContent)
                .subtitle("A subtitle"),
        ),
        caps(|c| {
            c.window_styles = false;
            c.window_insets = false;
        }),
    );
    let w = &ui.windows[&WindowId(1)];
    assert_eq!(w.style, WindowStyle::Plain);
    assert_eq!(w.subtitle, "");
    assert_eq!(w.insets, WindowInsets::ZERO);
}

#[test]
fn without_window_insets_the_insets_an_app_pads_by_stay_zero() {
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("Inset", || {
                SafeArea::new(Text::new("label").test_id("label")).into()
            })
            .style(WindowStyle::FullSizeContent)
            .size(400.0, 300.0),
        ),
        caps(|c| c.window_insets = false),
    );
    let label = ui.find_by_test_id("label").unwrap();
    assert_eq!(ui.windows[&WindowId(1)].style, WindowStyle::FullSizeContent);
    assert_eq!(ui.windows[&WindowId(1)].insets, WindowInsets::ZERO);
    assert_eq!(
        (ui.absolute_frame(label).x, ui.absolute_frame(label).y),
        (0.0, 0.0)
    );
    // A stray report changes nothing either.
    ui.deliver(Event::WindowInsetsChanged {
        window: WindowId(1),
        insets: WindowInsets::new(52.0, 80.0, 0.0),
    });
    assert_eq!(ui.absolute_frame(label).y, 0.0);
}

#[test]
fn without_split_views_a_split_view_is_an_ordinary_row_of_panes() {
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("Split", || {
                SplitView::new()
                    .pane(
                        Pane::new(Text::new("sidebar").test_id("sidebar"))
                            .size(220.0)
                            .limits(150.0, 400.0)
                            .collapsible(),
                    )
                    .pane(
                        Pane::new(Text::new("content").test_id("content"))
                            .limits(200.0, f32::INFINITY),
                    )
                    .collapse_below(600.0)
                    .into()
            })
            .size(800.0, 500.0),
        ),
        caps(|c| c.split_views = false),
    );
    assert!(ui.widgets.values().all(|w| w.kind != WidgetKind::SplitView));
    assert!(ui
        .widgets
        .values()
        .all(|w| !matches!(w.parent, NativeParent::SplitPane { .. })));
    let sidebar = ui.find_by_test_id("sidebar").unwrap();
    let content = ui.find_by_test_id("content").unwrap();
    assert_eq!(ui.absolute_frame(content).x, 221.0, "fixed sidebar width");
    // Collapsing still works: hidden, not destroyed, then restored.
    ui.resize(WindowId(1), 500.0, 500.0);
    assert!(ui.is_hidden(sidebar));
    assert_eq!(ui.absolute_frame(content).x, 0.0);
    ui.resize(WindowId(1), 800.0, 500.0);
    assert_eq!(ui.find_by_test_id("sidebar"), Some(sidebar));
    assert!(!ui.is_hidden(sidebar));
    assert_eq!(ui.absolute_frame(content).x, 221.0);
}

// ---- pane roles (WS-4D2) -----------------------------------------------------

fn roled_split(roles: bool) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Split", move || {
                let mut sidebar = Pane::new(Text::new("sidebar").test_id("sidebar"))
                    .size(200.0)
                    .limits(150.0, 300.0)
                    .collapsible();
                let content = Pane::new(Text::new("content").test_id("content"));
                let mut inspector = Pane::new(Text::new("inspector").test_id("inspector"))
                    .size(250.0)
                    .collapsible();
                if roles {
                    sidebar = sidebar.sidebar();
                    inspector = inspector.inspector();
                }
                SplitView::new()
                    .pane(sidebar)
                    .pane(content)
                    .pane(inspector)
                    .test_id("split")
                    .into()
            })
            .size(900.0, 500.0),
        ),
    )
}

#[test]
fn pane_roles_reach_the_backend_and_change_nothing_else() {
    let mut ui = roled_split(true);
    let split = ui.find_by_test_id("split").unwrap();
    let roles = |ui: &HeadlessUi| -> Vec<PaneRole> {
        ui.widgets[&split]
            .chrome
            .split_panes
            .iter()
            .map(|p| p.role)
            .collect()
    };
    assert_eq!(
        roles(&ui),
        [PaneRole::Sidebar, PaneRole::Content, PaneRole::Inspector]
    );
    // A drag rebuilds the panes from the core's state: the roles stay.
    ui.drag_divider(split, 0, 250.0).unwrap();
    assert_eq!(
        roles(&ui),
        [PaneRole::Sidebar, PaneRole::Content, PaneRole::Inspector]
    );

    // A backend that ignores the role (headless, GTK, Win32) lays the
    // panes out exactly as without one.
    let mut plain = roled_split(false);
    let plain_split = plain.find_by_test_id("split").unwrap();
    assert!(plain.widgets[&plain_split]
        .chrome
        .split_panes
        .iter()
        .all(|p| p.role == PaneRole::Content));
    plain.drag_divider(plain_split, 0, 250.0).unwrap();
    for id in ["sidebar", "content", "inspector"] {
        assert_eq!(
            ui.absolute_frame(ui.find_by_test_id(id).unwrap()),
            plain.absolute_frame(plain.find_by_test_id(id).unwrap()),
            "{id}"
        );
    }
}

#[test]
fn drags_clamp_to_limits_and_the_room_left() {
    let panes = vec![
        SplitPane::new(200.0).limits(100.0, 300.0).collapsible(true),
        SplitPane::new(0.0).limits(150.0, f32::INFINITY),
    ];
    // Within limits.
    let moved = split_dragged(&panes, 600.0, 0, 250.0).unwrap();
    assert_eq!(moved[0].size, 250.0);
    // Past the maximum.
    assert_eq!(
        split_dragged(&panes, 600.0, 0, 500.0).unwrap()[0].size,
        300.0
    );
    // The last pane keeps its minimum: 400 - 150 - 1.
    assert_eq!(
        split_dragged(&panes, 400.0, 0, 390.0).unwrap()[0].size,
        249.0
    );
    // Below half the minimum: collapsed, size kept.
    let collapsed = split_dragged(&panes, 600.0, 0, 40.0).unwrap();
    assert!(collapsed[0].collapsed);
    assert_eq!(collapsed[0].size, 200.0);
    // Between half the minimum and the minimum: the minimum.
    assert_eq!(
        split_dragged(&panes, 600.0, 0, 70.0).unwrap()[0].size,
        100.0
    );
    // Unchanged: nothing.
    assert_eq!(split_dragged(&panes, 600.0, 0, 200.0), None);
    // No such divider.
    assert_eq!(split_dragged(&panes, 600.0, 1, 10.0), None);
}

// ---- review fixes: split views -----------------------------------------------

#[test]
fn dragging_a_divider_never_pushes_a_pane_out_of_a_three_pane_split() {
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Three", || {
                SplitView::new()
                    .pane(
                        Pane::new(Text::new("a").test_id("a"))
                            .size(100.0)
                            .limits(80.0, 300.0),
                    )
                    .pane(
                        Pane::new(Text::new("b").test_id("b"))
                            .size(200.0)
                            .limits(80.0, 300.0),
                    )
                    .pane(Pane::new(Text::new("c").test_id("c")).limits(80.0, f32::INFINITY))
                    .test_id("split")
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let split = ui.find_by_test_id("split").unwrap();
    ui.drag_divider(split, 0, 249.0).unwrap();
    let panes = &ui.widgets[&split].chrome.split_panes;
    let offsets = aluminium_core::protocol::split_pane_offsets(panes);
    let last_start = offsets[2];
    assert!(
        last_start + panes[2].min <= 400.0,
        "the last pane starts at {last_start} in a 400-point split: {panes:?}"
    );
    let c = ui.find_by_test_id("c").unwrap();
    assert!(ui.absolute_frame(c).x < 400.0);
}

#[test]
fn shrinking_the_window_keeps_every_pane_on_screen_and_widening_restores_them() {
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Resize", || {
                SplitView::new()
                    .pane(
                        Pane::new(Text::new("a").test_id("a"))
                            .size(450.0)
                            .limits(80.0, 600.0),
                    )
                    .pane(Pane::new(Text::new("b").test_id("b")).limits(100.0, f32::INFINITY))
                    .into()
            })
            .size(650.0, 300.0),
        ),
    );
    let pane = |ui: &HeadlessUi, id: &str| {
        let text = ui.find_by_test_id(id).unwrap();
        ui.absolute_frame(text)
    };
    assert_eq!(pane(&ui, "a").x, 0.0);
    let b_at_650 = pane(&ui, "b").x;
    assert!(b_at_650 > 450.0, "a at its preferred 450: b at {b_at_650}");

    ui.resize(WindowId(1), 350.0, 300.0);
    let b = pane(&ui, "b");
    assert!(
        b.x + 100.0 <= 350.0,
        "the last pane keeps its 100-point minimum inside a 350-point window: starts at {}",
        b.x
    );

    ui.resize(WindowId(1), 650.0, 300.0);
    assert_eq!(pane(&ui, "b").x, b_at_650, "the preferred size is restored");
}

#[test]
fn adding_a_pane_mounts_a_new_split_view_instead_of_panicking() {
    let inspector = signal(false);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Grow", move || {
        Dyn::new(move || {
            let mut split = SplitView::new()
                .pane(
                    Pane::new(Text::new("sidebar"))
                        .size(150.0)
                        .limits(100.0, 300.0),
                )
                .pane(Pane::new(Text::new("content")).limits(100.0, f32::INFINITY));
            if inspector.get() {
                split = split.pane(Pane::new(Text::new("inspector")).limits(100.0, f32::INFINITY));
            }
            split.test_id("split").into()
        })
        .into()
    })));
    let before = ui.find_by_test_id("split").unwrap();
    inspector.set(true);
    ui.flush();
    let after = ui.find_by_test_id("split").unwrap();
    assert_ne!(before, after, "a new widget");
    assert_eq!(ui.widgets[&after].chrome.split_panes.len(), 3);
    assert!(ui.has_text("inspector"));
}

// ---- review fixes: overlays --------------------------------------------------

#[test]
fn an_overlay_shown_while_the_window_is_built_appears() {
    let ui = HeadlessUi::new(App::new().window(Window::new("Toast", || {
        aluminium_core::show_overlay(aluminium_core::OverlayPlacement::Top, || {
            Text::new("Saved").test_id("toast").into()
        });
        Text::new("content").into()
    })));
    let toast = ui.find_by_test_id("toast").expect("shown from the builder");
    assert!(!ui.is_hidden(toast));
}

#[test]
fn a_second_overlay_never_rebuilds_the_first() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Two", || {
        Column::new()
            .child(Button::new("Dialog").on_click(|| {
                aluminium_core::show_overlay(aluminium_core::OverlayPlacement::Center, || {
                    let count = signal(0);
                    Column::new()
                        .child(Text::dynamic(move || format!("count {}", count.get())))
                        .child(Button::new("More").on_click(move || count.update(|c| *c += 1)))
                        .into()
                });
            }))
            .child(Button::new("Toast").on_click(|| {
                aluminium_core::show_overlay(aluminium_core::OverlayPlacement::Top, || {
                    Text::new("toast").into()
                });
            }))
            .into()
    })));
    ui.click("Dialog");
    ui.click("More");
    let label = ui.find_by_text("count 1").expect("the dialog counted");
    ui.click("Toast");
    assert!(ui.has_text("toast"));
    assert_eq!(
        ui.find_by_text("count 1"),
        Some(label),
        "same widget, same state"
    );
    ui.click("More");
    assert!(ui.has_text("count 2"));
}

// ---- review fixes: popovers --------------------------------------------------

fn field_popover_app(dismissed: Rc<Cell<u32>>, cancelled: Rc<Cell<u32>>) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Popover", move || {
                let anchor = FocusHandle::new();
                let a = anchor.clone();
                let (dismissed, cancelled) = (dismissed.clone(), cancelled.clone());
                Column::new()
                    .padding(20.0)
                    .child(Button::new("Edit").focus_handle(&anchor).on_click(move || {
                        let dismissed = dismissed.clone();
                        aluminium_core::Popover::new(|| TextInput::new().test_id("field").into())
                            .anchor(&a)
                            .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                            .show();
                    }))
                    .child(
                        Button::new("Cancel")
                            .role(ButtonRole::Cancel)
                            .on_click(move || cancelled.set(cancelled.get() + 1)),
                    )
                    .into()
            })
            .size(400.0, 300.0),
        ),
    )
}

#[test]
fn escape_from_a_text_field_in_a_popover_dismisses_it_once_and_nothing_else() {
    let (dismissed, cancelled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut ui = field_popover_app(dismissed.clone(), cancelled.clone());
    ui.click("Edit");
    let field = ui.find_by_test_id("field").unwrap();
    ui.focus(field);
    ui.press_key(WindowId(1), Key::Escape, Modifiers::NONE);
    assert_eq!(ui.find_by_test_id("field"), None, "dismissed");
    assert_eq!((dismissed.get(), cancelled.get()), (1, 0));
    // With the popover gone, Escape is the window's again.
    ui.press_key(WindowId(1), Key::Escape, Modifiers::NONE);
    assert_eq!((dismissed.get(), cancelled.get()), (1, 1));
}

#[test]
fn escape_on_a_focused_popover_panel_does_not_also_cancel_the_window() {
    let (dismissed, cancelled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut ui = field_popover_app(dismissed.clone(), cancelled.clone());
    ui.click("Edit");
    let panel = ui.focused().expect("the panel takes focus");
    assert_eq!(ui.widgets[&panel].kind, WidgetKind::Surface);
    ui.press_key(WindowId(1), Key::Escape, Modifiers::NONE);
    assert_eq!((dismissed.get(), cancelled.get()), (1, 0));
}

#[test]
fn a_wide_popover_near_the_window_edge_stays_inside_it() {
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Edge", || {
                let anchor = FocusHandle::new();
                let a = anchor.clone();
                Row::new()
                    .child(Spacer::new())
                    .child(Button::new("More").focus_handle(&anchor).on_click(move || {
                        aluminium_core::Popover::new(|| {
                            Surface::new()
                                .width(200.0)
                                .height(40.0)
                                .test_id("wide")
                                .into()
                        })
                        .anchor(&a)
                        .show();
                    }))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    ui.click("More");
    let wide = ui.find_by_test_id("wide").unwrap();
    let f = ui.absolute_frame(wide);
    assert_eq!(f.width, 200.0);
    assert!(
        f.x >= 0.0 && f.x + f.width <= 400.0,
        "{f:?} leaves the 400-point window"
    );
}

/// What can happen to the anchor of [`anchor_app`]'s popover.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Anchor {
    Fine,
    Hidden,
    /// With what it is in.
    InHidden,
    Disabled,
    Removed,
    Rebuilt,
    /// With a handle of its own.
    RebuiltWithAnother,
}

/// A popover on "Info", and "Away" beside it. A line of the window counts how
/// often it was dismissed.
fn anchor_app(
    anchor: aluminium_core::Signal<Anchor>,
    lost: Option<aluminium_core::AnchorLost>,
    opened: impl Fn() + 'static,
) -> HeadlessUi {
    let opened = Rc::new(opened);
    HeadlessUi::new(
        App::new().window(
            Window::new("Anchor", move || {
                let dismissed = signal(0);
                let handle = FocusHandle::new();
                let opened = opened.clone();
                let button = move || -> View {
                    let state = anchor.get();
                    let handle = match state {
                        Anchor::RebuiltWithAnother => FocusHandle::new(),
                        _ => handle.clone(),
                    };
                    if state == Anchor::Removed {
                        return Text::new("Nothing").into();
                    }
                    let (a, opened) = (handle.clone(), opened.clone());
                    Button::new("Info")
                        .focus_handle(&handle)
                        .hidden(state == Anchor::Hidden)
                        .enabled(state != Anchor::Disabled)
                        .on_click(move || {
                            let mut popover = aluminium_core::Popover::new(|| {
                                TextInput::new().test_id("inside").autofocus().into()
                            })
                            .anchor(&a)
                            .on_dismiss(move || dismissed.update(|n| *n += 1));
                            if let Some(lost) = lost {
                                popover = popover.anchor_lost(lost);
                            }
                            popover.show();
                            opened();
                        })
                        .into()
                };
                Column::new()
                    .child(
                        Column::new()
                            .hidden(move || anchor.get() == Anchor::InHidden)
                            .child(Dyn::new(button)),
                    )
                    .child(Text::dynamic(move || {
                        format!("dismissed {}", dismissed.get())
                    }))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    )
}

#[test]
fn a_popover_closes_when_its_anchor_goes() {
    use aluminium_core::AnchorLost;
    let losses = [
        Anchor::Hidden,
        Anchor::InHidden,
        Anchor::Disabled,
        Anchor::Removed,
    ];
    for loss in losses {
        for keep in [false, true] {
            let anchor = signal(Anchor::Fine);
            let mut ui = anchor_app(anchor, keep.then_some(AnchorLost::Keep), || {});
            ui.click("Info");
            assert!(ui.find_by_test_id("inside").is_some());
            anchor.set(loss);
            ui.flush();
            let open = ui.find_by_test_id("inside").is_some();
            assert_eq!(open, keep, "{loss:?}");
            // In the same batch, once.
            let line = format!("dismissed {}", u32::from(!keep));
            assert!(ui.has_text(&line), "{loss:?}, keep: {keep}");
            // Nothing in the window is still covered.
            anchor.set(Anchor::Fine);
            ui.flush();
            if !keep {
                assert!(ui.focused().is_none_or(|id| ui.widgets.contains_key(&id)));
                ui.click("Info");
                assert!(ui.find_by_test_id("inside").is_some(), "{loss:?}");
                assert!(ui.has_text("dismissed 1"));
            }
        }
    }
}

#[test]
fn a_popover_stays_open_when_its_anchor_is_built_again() {
    for rebuilt in [Anchor::Rebuilt, Anchor::RebuiltWithAnother] {
        let anchor = signal(Anchor::Fine);
        let mut ui = anchor_app(anchor, None, || {});
        ui.click("Info");
        anchor.set(rebuilt);
        ui.flush();
        assert!(ui.find_by_test_id("inside").is_some(), "{rebuilt:?}");
        assert!(ui.has_text("dismissed 0"));
        anchor.set(Anchor::Removed);
        ui.flush();
        assert!(ui.find_by_test_id("inside").is_none(), "{rebuilt:?}");
        assert!(ui.has_text("dismissed 1"));
    }
}

/// The app that disables the button as it opens the popover means both.
#[test]
fn a_popover_shown_as_its_anchor_is_disabled_stays_until_it_goes() {
    let anchor = signal(Anchor::Fine);
    let mut ui = anchor_app(anchor, None, move || anchor.set(Anchor::Disabled));
    ui.click("Info");
    assert!(ui.find_by_test_id("inside").is_some());
    anchor.set(Anchor::Fine);
    ui.flush();
    assert!(ui.find_by_test_id("inside").is_some());
    anchor.set(Anchor::Disabled);
    ui.flush();
    assert!(ui.find_by_test_id("inside").is_none());
    // One whose anchor goes with that same click is not left on its own.
    let anchor = signal(Anchor::Fine);
    let mut ui = anchor_app(anchor, None, move || anchor.set(Anchor::Removed));
    ui.click("Info");
    assert!(ui.find_by_test_id("inside").is_none());
    assert!(ui.has_text("dismissed 1"));
}

/// One shown for an anchor that is hidden does not close for that, but it
/// does when the anchor is removed.
#[test]
fn a_popover_shown_for_a_hidden_anchor_closes_when_that_is_removed() {
    let (shown, there, dismissed) = (signal(false), signal(true), signal(0));
    let mut ui = app(move || {
        let anchor = FocusHandle::new();
        let a = anchor.clone();
        Column::new()
            .child(Dyn::new(move || match there.get() {
                true => Button::new("Info")
                    .focus_handle(&anchor)
                    .hidden(move || !shown.get())
                    .into(),
                false => Text::new("Nothing").into(),
            }))
            .child(Button::new("Open").on_click(move || {
                aluminium_core::Popover::new(|| TextInput::new().test_id("inside").into())
                    .anchor(&a)
                    .on_dismiss(move || dismissed.update(|n| *n += 1))
                    .show();
            }))
            .into()
    });
    ui.click("Open");
    assert!(ui.find_by_test_id("inside").is_some());
    there.set(false);
    ui.flush();
    assert!(ui.find_by_test_id("inside").is_none());
    assert_eq!(dismissed.get(), 1);
}

/// A popover anchored to "Info", with a field outside it ("other") and,
/// inside, buttons that focus that field and close, or just close.
fn focus_popover_app(
    focus_on_close: Option<aluminium_core::FocusOnClose>,
    anchored: bool,
) -> HeadlessUi {
    HeadlessUi::new(
        App::new().window(
            Window::new("Popover", move || {
                let anchor = FocusHandle::new();
                let other = FocusHandle::new();
                let (a, o) = (anchor.clone(), other.clone());
                let focus_on_close = focus_on_close.clone();
                let button = Button::new("Info")
                    .focus_handle(&anchor)
                    .test_id("anchor")
                    .on_click(move || {
                        let slot: Rc<RefCell<Option<aluminium_core::OverlayHandle>>> =
                            Rc::default();
                        let (s1, s2, o) = (slot.clone(), slot.clone(), o.clone());
                        let mut popover = aluminium_core::Popover::new(move || {
                            let (s1, s2, o) = (s1.clone(), s2.clone(), o.clone());
                            Column::new()
                                .child(TextInput::new().test_id("inside").autofocus())
                                .child(Button::new("Elsewhere").on_click(move || {
                                    o.focus();
                                    s1.borrow().as_ref().unwrap().close();
                                }))
                                .child(Button::new("Done").on_click(move || {
                                    s2.borrow().as_ref().unwrap().close();
                                }))
                                .into()
                        });
                        if anchored {
                            popover = popover.anchor(&a);
                        }
                        if let Some(f) = focus_on_close.clone() {
                            popover = popover.focus_on_close(f);
                        }
                        *slot.borrow_mut() = Some(popover.show());
                    });
                Column::new()
                    .child(TextInput::new().focus_handle(&other).test_id("other"))
                    .child(button)
                    .into()
            })
            .size(400.0, 300.0),
        ),
    )
}

#[test]
fn closing_a_popover_gives_focus_back_to_its_anchor() {
    let window = WindowId(1);
    // Escape, a click outside, and the app closing it from a button inside.
    for how in ["escape", "outside", "app"] {
        let mut ui = focus_popover_app(None, true);
        let anchor = ui.find_by_test_id("anchor").unwrap();
        ui.click("Info");
        let inside = ui.find_by_test_id("inside").unwrap();
        assert_eq!(ui.focused(), Some(inside), "{how}: the popover took focus");
        match how {
            "escape" => {
                ui.press_key(window, Key::Escape, Modifiers::NONE);
            }
            "outside" => {
                let scrim = ui.hit_test(window, 390.0, 290.0).unwrap();
                ui.click_id(scrim);
            }
            _ => ui.click("Done"),
        }
        assert_eq!(ui.find_by_test_id("inside"), None, "{how}: closed");
        assert_eq!(
            ui.focused(),
            Some(anchor),
            "{how}: focus is back on the anchor"
        );
    }
}

/// #96's review: the anchor removed while its popover is open gets no focus
/// when the popover closes, then or later: remounted after the user put the
/// focus elsewhere, it does not take it.
#[test]
fn a_popovers_removed_anchor_does_not_take_focus_when_it_comes_back() {
    let window = WindowId(1);
    let present = Rc::new(Cell::new(None));
    let slot = present.clone();
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Gone", move || {
                let anchor = FocusHandle::new();
                let present = signal(true);
                slot.set(Some(present));
                let (a, b) = (anchor.clone(), anchor.clone());
                Column::new()
                    .child(Button::new("Info").on_click(move || {
                        aluminium_core::Popover::new(|| {
                            TextInput::new().autofocus().test_id("inside").into()
                        })
                        .anchor(&a)
                        .show();
                    }))
                    .child(Dyn::new(move || {
                        if present.get() {
                            Button::new("Anchor")
                                .focus_handle(&b)
                                .test_id("anchor")
                                .into()
                        } else {
                            Text::new("gone").into()
                        }
                    }))
                    .child(TextInput::new().test_id("other"))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let present = present.get().unwrap();
    ui.click("Info");
    let inside = ui.find_by_test_id("inside").unwrap();
    assert_eq!(ui.focused(), Some(inside));
    present.set(false);
    ui.flush();
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(ui.find_by_test_id("inside"), None, "closed");
    let other = ui.find_by_test_id("other").unwrap();
    ui.focus(other);
    present.set(true);
    ui.flush();
    assert!(ui.find_by_test_id("anchor").is_some(), "back");
    assert_eq!(
        ui.focused(),
        Some(other),
        "the focus stays where the user put it"
    );
}

#[test]
fn focus_moved_on_purpose_stays_where_it_was_moved_when_a_popover_closes() {
    let mut ui = focus_popover_app(None, true);
    ui.click("Info");
    ui.click("Elsewhere");
    assert_eq!(ui.find_by_test_id("inside"), None);
    assert_eq!(ui.focused(), ui.find_by_test_id("other"));
}

#[test]
fn a_popover_closes_with_focus_where_its_override_says() {
    use aluminium_core::FocusOnClose;
    let window = WindowId(1);
    let mut ui = focus_popover_app(Some(FocusOnClose::Leave), true);
    ui.click("Info");
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(ui.focused(), None, "Leave: on nothing");

    // Without an anchor: back to what had focus when it opened.
    let mut ui = focus_popover_app(None, false);
    let other = ui.find_by_test_id("other").unwrap();
    ui.focus(other);
    ui.click("Info");
    assert_ne!(ui.focused(), Some(other));
    ui.press_key(window, Key::Escape, Modifiers::NONE);
    assert_eq!(ui.focused(), Some(other), "the opener");
}

/// #93's review: in a 300 pt window, a button 600 pt down a scroll view
/// scrolled by 560 pt is on screen at y = 40; its popover opened at the
/// button's layout position (y = 554 and below), outside the window.
#[test]
fn a_popover_anchored_in_a_scrolled_view_opens_at_the_anchor_on_screen() {
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Scrolled", move || {
                let anchor = FocusHandle::new();
                let a = anchor.clone();
                Scroll::new(
                    Column::new()
                        .child(Spacer::fixed(600.0))
                        .child(
                            Button::new("Deep")
                                .focus_handle(&anchor)
                                .test_id("anchor")
                                .on_click(move || {
                                    aluminium_core::Popover::new(|| {
                                        Text::new("Details").test_id("details").into()
                                    })
                                    .anchor(&a)
                                    .show();
                                }),
                        )
                        .child(Spacer::fixed(600.0)),
                )
                .test_id("scroll")
                .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let scroll = ui.find_by_test_id("scroll").unwrap();
    let anchor = ui.find_by_test_id("anchor").unwrap();
    ui.scroll_to(scroll, 0.0, 560.0);
    let a = ui.absolute_frame(anchor);
    assert_eq!(a.y, 40.0, "the anchor is near the top of the window");
    ui.click("Deep");
    let d = ui.absolute_frame(ui.find_by_test_id("details").expect("shown"));
    assert!(
        d.y >= a.y + a.height + aluminium_core::view::POPOVER_GAP && d.y + d.height <= 300.0,
        "{d:?} just below the anchor on screen {a:?}, inside the window"
    );
    assert!(d.y < 150.0, "{d:?} not at the anchor's unscrolled place");
}

/// A popover anchored to a widget scrolled out of view does not open,
/// whether the anchor is below the visible region or scrolled above it: a
/// visible trigger asking for it gets a closed handle, and no scrim covers
/// the window. Scrolled back into view, it opens at the anchor.
#[test]
fn a_popover_whose_anchor_is_scrolled_out_of_view_does_not_open() {
    let shown: Rc<RefCell<Vec<aluminium_core::OverlayHandle>>> = Rc::default();
    let dismissed = Rc::new(Cell::new(0));
    let (s, d) = (shown.clone(), dismissed.clone());
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Scrolled", move || {
                let anchor = FocusHandle::new();
                let (a, s, d) = (anchor.clone(), s.clone(), d.clone());
                Column::new()
                    .child(Button::new("Open").test_id("open").on_click(move || {
                        let d = d.clone();
                        let handle = aluminium_core::Popover::new(|| {
                            Text::new("Details").test_id("details").into()
                        })
                        .anchor(&a)
                        .on_dismiss(move || d.set(d.get() + 1))
                        .show();
                        s.borrow_mut().push(handle);
                    }))
                    .child(
                        Scroll::new(
                            Column::new()
                                .child(Spacer::fixed(600.0))
                                .child(Button::new("Far").focus_handle(&anchor).test_id("far"))
                                .child(Spacer::fixed(600.0)),
                        )
                        .grow()
                        .test_id("scroll"),
                    )
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let scroll = ui.find_by_test_id("scroll").unwrap();
    let open = ui.find_by_test_id("open").unwrap();
    let o = ui.absolute_frame(open);
    let (x, y) = (o.x + o.width / 2.0, o.y + o.height / 2.0);
    let decline = |ui: &mut HeadlessUi, case: &str| {
        ui.click("Open");
        let handle = shown.borrow().last().cloned().unwrap();
        assert!(!handle.is_open(), "{case}: a closed handle");
        assert!(
            ui.find_by_test_id("details").is_none(),
            "{case}: nothing shown"
        );
        assert_eq!(
            ui.hit_test(WindowId(1), x, y),
            Some(open),
            "{case}: no scrim"
        );
    };
    // Below the visible region, never scrolled to.
    decline(&mut ui, "below");
    // Scrolled past: above the visible region (the reviewer's y = -373).
    ui.scroll_to(scroll, 0.0, 1000.0);
    let far = ui.absolute_frame(ui.find_by_test_id("far").unwrap());
    assert!(
        far.y + far.height < o.y + o.height,
        "{far:?} above the view"
    );
    decline(&mut ui, "above");
    assert_eq!(dismissed.get(), 0, "never shown, never dismissed");
    // In view: it opens below the anchor.
    ui.scroll_to(scroll, 0.0, 560.0);
    ui.click("Open");
    assert!(shown.borrow().last().unwrap().is_open());
    let far = ui.absolute_frame(ui.find_by_test_id("far").unwrap());
    let d = ui.absolute_frame(ui.find_by_test_id("details").expect("shown"));
    assert!(d.y >= far.y + far.height, "{d:?} below {far:?}");
}

#[test]
fn an_open_popover_follows_its_anchor_when_the_window_resizes() {
    let built = Rc::new(Cell::new(0));
    let b = built.clone();
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Resize", move || {
                let anchor = FocusHandle::new();
                let (a, b) = (anchor.clone(), b.clone());
                Row::new()
                    .child(Spacer::new())
                    .child(Button::new("More").focus_handle(&anchor).on_click(move || {
                        let b = b.clone();
                        aluminium_core::Popover::new(move || {
                            b.set(b.get() + 1);
                            let count = signal(0);
                            Surface::new()
                                .test_id("inside")
                                .child(Text::dynamic(move || format!("n{}", count.get())))
                                .child(
                                    Button::new("inc").on_click(move || count.update(|n| *n += 1)),
                                )
                                .into()
                        })
                        .anchor(&a)
                        .show();
                    }))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    ui.click("More");
    ui.click("inc");
    let more = ui.find_by_text("More").unwrap();
    let inside = ui.find_by_test_id("inside").unwrap();
    let offset = |ui: &HeadlessUi| {
        let (a, p) = (ui.absolute_frame(more), ui.absolute_frame(inside));
        (p.x + p.width) - (a.x + a.width)
    };
    let before = offset(&ui);

    ui.resize(WindowId(1), 800.0, 300.0);
    assert_eq!(
        offset(&ui),
        before,
        "the popover moved with its right-aligned anchor"
    );
    let p = ui.absolute_frame(inside);
    assert!(p.x + p.width <= 800.0);
    assert!(ui.has_text("n1"), "its content kept its state");
    assert_eq!(built.get(), 1, "and was not rebuilt");
}

/// A Headline label under Fluent's type ramp, for a backend with
/// `capabilities`.
fn fluent_headline(capabilities: Capabilities) -> (Option<FontWeight>, bool) {
    use aluminium_core::theme::TextRole;
    let ui = HeadlessUi::with_capabilities(
        App::new()
            .theme(Theme::fluent())
            .window(Window::new("Ramp", || {
                Text::new("Headline").text_style(TextRole::Headline).into()
            })),
        capabilities,
    );
    let w = &ui.widgets[&ui.find_by_text("Headline").unwrap()];
    (w.chrome.font_weight, w.bold)
}

#[test]
fn a_text_role_sends_the_ramps_numeric_weight_where_the_backend_has_it() {
    use aluminium_core::theme::TextRole;
    let ramp = Theme::fluent().type_scale.get(TextRole::Headline).weight;
    assert_eq!(ramp, FontWeight::SEMIBOLD, "Fluent's headline is semibold");
    assert_eq!(
        fluent_headline(headless_capabilities()),
        (Some(ramp), true),
        "FontWeight(600) reaches the label"
    );
    assert_eq!(
        fluent_headline(caps(|c| c.font_weights = false)),
        (None, true),
        "without numeric weights: Bold"
    );
}

#[test]
fn a_text_role_after_a_numeric_weight_replaces_it_in_measurement_too() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let ui = HeadlessUi::with_measurer(
        App::new().window(Window::new("x", || {
            Column::new()
                .child(
                    Text::new("Role last")
                        .weight(FontWeight::BOLD)
                        .text_style(aluminium_core::theme::TextRole::Body)
                        .test_id("role"),
                )
                .into()
        })),
        WeightMeasurer(seen.clone()),
    );
    let w = &ui.widgets[&ui.find_by_test_id("role").unwrap()];
    assert_eq!(
        w.chrome.font_weight,
        Some(FontWeight::REGULAR),
        "the role's own weight, not the stale bold"
    );
    assert!(!w.bold, "the body role is regular");
    let last = seen
        .borrow()
        .iter()
        .rev()
        .find(|(t, _)| t == "Role last")
        .map(|(_, w)| *w);
    assert_eq!(last, Some(FontWeight::REGULAR));
}

// ---- driver hooks -------------------------------------------------------------

#[test]
fn a_file_panel_answer_can_be_armed_before_the_panel_opens() {
    use aluminium_core::inspect::BackendTestDriver;
    use aluminium_core::{open_file_dialog, FileDialogOptions};
    use std::path::PathBuf;
    let got = Rc::new(RefCell::new(Vec::new()));
    let g = got.clone();
    let mut ui = app(move || {
        let g = g.clone();
        Button::new("Open")
            .on_click(move || {
                let g = g.clone();
                open_file_dialog(FileDialogOptions::new("Open"), move |p| {
                    g.borrow_mut().push(p)
                });
            })
            .into()
    });
    ui.respond_to_next_file_panel(Some(vec!["/a.txt".into()]))
        .unwrap();
    ui.respond_to_next_file_panel(None).unwrap();
    ui.click("Open");
    ui.click("Open");
    assert_eq!(*got.borrow(), [Some(PathBuf::from("/a.txt")), None]);
    assert!(ui.file_dialogs.is_empty());
    // With nothing armed the panel stays for the test to answer.
    ui.click("Open");
    assert_eq!(ui.file_dialogs.len(), 1);
    ui.respond_to_next_file_panel(Some(vec!["/b.txt".into()]))
        .unwrap();
    assert_eq!(got.borrow().last(), Some(&Some(PathBuf::from("/b.txt"))));
}

#[test]
fn a_context_menu_answer_can_be_armed_before_the_menu_opens() {
    use aluminium_core::inspect::BackendTestDriver;
    let events = log();
    let e = events.clone();
    let mut ui = app(move || {
        let e = e.clone();
        Surface::new()
            .height(40.0)
            .test_id("card")
            .context_menu(move || {
                let e = e.clone();
                Menu::new("").item(MenuItem::new("Rename", move || {
                    e.borrow_mut().push("rename".into())
                }))
            })
            .into()
    });
    let card = ui.find_by_test_id("card").unwrap();
    ui.respond_to_next_context_menu(Some(vec!["Rename".into()]))
        .unwrap();
    BackendTestDriver::secondary_click(&mut ui, card, 4.0, 4.0).unwrap();
    assert_eq!(*events.borrow(), ["rename"]);
    assert!(ui.context_menu.is_none());
    ui.respond_to_next_context_menu(None).unwrap();
    BackendTestDriver::secondary_click(&mut ui, card, 4.0, 4.0).unwrap();
    assert!(ui.context_menu.is_none(), "dismissed");
    assert_eq!(*events.borrow(), ["rename"]);
}

#[test]
fn headless_claims_only_the_snapshot_fields_it_fills() {
    use aluminium_core::inspect::{BackendTestDriver, SnapshotFields};
    let ui = app(|| Text::new("x").into());
    let fields = ui.snapshot_fields();
    assert!(fields.contains(SnapshotFields::TOOLTIP));
    assert!(!fields.contains(SnapshotFields::FIRST_BASELINE));
    assert!(!fields.contains(SnapshotFields::ALIGNMENT_RECT));
}

// ---- announcements (WS-1D2, for WS-10B toasts) ------------------------------

#[test]
fn announce_sends_a_polite_message_for_the_current_window() {
    use aluminium_core::{announce, AccessibilityRole};
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Main", || {
        Column::new()
            .child(Button::new("Save").on_click(|| {
                assert!(announce("Saved"));
                assert!(!announce(""), "an empty message is not sent");
            }))
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Status)
                    .a11y_label("Saved")
                    .child(Text::new("Saved").a11y_hidden(true)),
            )
            .into()
    })));
    assert!(ui.chrome.announcements.is_empty());
    ui.click("Save");
    let window = *ui.windows.keys().next().unwrap();
    assert_eq!(
        ui.chrome.announcements,
        [(Some(window), "Saved".to_string())]
    );
    assert!(
        ui.a11y_tree().contains("  status \"Saved\"\n"),
        "{}",
        ui.a11y_tree()
    );
    assert!(!AccessibilityRole::Status.is_interactive());
}

/// The default waits its turn; an app that asks for it goes first.
#[test]
fn announce_with_says_how_urgent_a_message_is() {
    use aluminium_core::{announce, announce_with, AnnouncementPriority};
    let mut ui = HeadlessUi::new(App::new().window(Window::new("Main", || {
        Button::new("Go")
            .on_click(|| {
                assert!(announce("Saved"));
                assert!(announce_with("Offline", AnnouncementPriority::Assertive));
                assert!(!announce_with("", AnnouncementPriority::Assertive));
            })
            .into()
    })));
    ui.click("Go");
    let said = |list: &[(Option<WindowId>, String)]| -> Vec<String> {
        list.iter().map(|(_, text)| text.clone()).collect()
    };
    assert_eq!(said(&ui.chrome.announcements), ["Saved", "Offline"]);
    assert_eq!(said(&ui.chrome.assertive_announcements), ["Offline"]);
}

#[test]
fn announce_without_the_capability_sends_nothing() {
    use aluminium_core::announce;
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.announcements = false;
    let sent = Rc::new(Cell::new(None));
    let s = sent.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("Main", move || {
            let s = s.clone();
            Button::new("Go")
                .on_click(move || s.set(Some(announce("Done"))))
                .into()
        })),
        caps,
    );
    ui.click("Go");
    assert_eq!(sent.get(), Some(false));
    assert!(ui.chrome.announcements.is_empty());
}

/// A full-window modal sheet: `show_modal_overlay(Fill, ..)` gives its
/// content the whole window, as `show_overlay(Fill, ..)` does, rather than
/// collapsing a growing child to its natural (zero) height.
#[test]
fn a_fill_modal_overlay_gives_its_content_the_whole_window() {
    use aluminium_core::view::{show_modal_overlay, show_overlay, OverlayPlacement};
    for modal in [false, true] {
        let ui = HeadlessUi::new(
            App::new().window(
                Window::new("Sheet", move || {
                    let sheet = || Surface::new().grow().test_id("sheet").into();
                    if modal {
                        let _ = show_modal_overlay(OverlayPlacement::Fill, sheet);
                    } else {
                        let _ = show_overlay(OverlayPlacement::Fill, sheet);
                    }
                    Text::new("Behind").into()
                })
                .size(400.0, 300.0),
            ),
        );
        let sheet = ui.find_by_test_id("sheet").expect("shown");
        let frame = ui.absolute_frame(sheet);
        assert_eq!(
            (frame.x, frame.y, frame.width, frame.height),
            (0.0, 0.0, 400.0, 300.0),
            "modal: {modal}"
        );
    }
}

/// A split view fills its window, not its tallest pane: a page of sixty
/// lines in a 640-point window leaves the split 640 tall, with the page's
/// scroll view 640 tall and its content taller, so it scrolls.
#[test]
fn a_split_view_is_as_tall_as_its_window_and_a_tall_pane_scrolls() {
    use aluminium_core::components::layout::Page;
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("t", || {
                let mut page = Page::new();
                for i in 0..60 {
                    page = page.child(Text::new(format!("line {i}")));
                }
                SplitView::new()
                    .pane(Pane::new(Text::new("side")))
                    .pane(Pane::new(page))
                    .into()
            })
            .size(960.0, 640.0),
        ),
    );
    ui.resize(WindowId(1), 960.0, 640.0);
    let find = |kind| {
        *ui.widgets
            .iter()
            .find(|(_, w)| w.kind == kind)
            .expect("present")
            .0
    };
    let split = find(WidgetKind::SplitView);
    assert_eq!(ui.absolute_frame(split).height, 640.0);
    let scroll = find(WidgetKind::Scroll);
    assert_eq!(ui.absolute_frame(scroll).height, 640.0);
    let last = ui.find_by_text("line 59").expect("the last line");
    assert!(
        ui.absolute_frame(last).y > 640.0,
        "the page's content is taller than the window, so it scrolls"
    );
}

// ---- toolbar search control (WS-10B2) ---------------------------------------

/// A window whose toolbar search field shows `query` and is focused
/// through `find`.
fn search_app(query: Signal<String>, find: FocusHandle, caps: Capabilities) -> HeadlessUi {
    HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("Notes", || TextInput::new().test_id("body").into()).toolbar(move || {
                Toolbar::new().item(
                    ToolbarItem::search("Search")
                        .text(move || query.get())
                        .focus_handle(&find)
                        .on_change(move |t| query.set(t)),
                )
            }),
        ),
        caps,
    )
}

fn search_id(ui: &HeadlessUi) -> ToolbarItemId {
    ui.windows[&WindowId(1)]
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
        .id
}

#[test]
fn the_app_writes_and_focuses_a_native_toolbar_search_field() {
    let query = signal("start".to_string());
    let find = FocusHandle::new();
    let mut ui = search_app(query, find.clone(), headless_capabilities());
    let w = WindowId(1);
    assert_eq!(
        ui.toolbar_search_text(w, "Search"),
        Some("start"),
        "sent with the toolbar"
    );
    query.set("milk".into());
    ui.flush();
    assert_eq!(
        ui.toolbar_search_text(w, "Search"),
        Some("milk"),
        "the app's write"
    );
    let writes = ui.windows[&w].toolbar_search_writes;

    // The user's typing reaches the signal and is not sent back.
    let item = search_id(&ui);
    ui.search_toolbar(w, item, "eggs");
    ui.flush();
    assert_eq!(query.get(), "eggs");
    assert_eq!(ui.windows[&w].toolbar_search_writes, writes, "no echo");
    assert_eq!(ui.toolbar_search_text(w, "Search"), Some("eggs"));

    // Focus moves to the field, and back to a widget.
    find.focus();
    ui.flush();
    assert_eq!(ui.windows[&w].focused_toolbar_item, Some(item));
    let body = ui.find_by_test_id("body").unwrap();
    ui.focus(body);
    assert_eq!(ui.windows[&w].focused_toolbar_item, None);
}

#[test]
fn without_search_control_the_core_sends_neither_write_nor_focus() {
    let query = signal("start".to_string());
    let find = FocusHandle::new();
    // The headless backend panics on either mutation without the capability.
    let mut ui = search_app(
        query,
        find.clone(),
        caps(|c| c.toolbar_search_control = false),
    );
    let w = WindowId(1);
    query.set("milk".into());
    find.focus();
    ui.flush();
    assert_eq!(ui.toolbar_search_text(w, "Search"), Some(""));
    assert_eq!(ui.windows[&w].focused_toolbar_item, None);
    // Typing still reports.
    let item = search_id(&ui);
    ui.search_toolbar(w, item, "eggs");
    assert_eq!(query.get(), "eggs");
}

#[test]
fn a_composed_toolbar_search_field_is_written_and_focused_too() {
    let query = signal("start".to_string());
    let find = FocusHandle::new();
    let mut ui = search_app(query, find.clone(), caps(|c| c.toolbars = false));
    let field = ui
        .widgets
        .iter()
        .find(|(_, w)| w.placeholder == "Search")
        .map(|(id, _)| *id)
        .expect("a composed search field");
    assert_eq!(ui.widgets[&field].text, "start");
    query.set("milk".into());
    ui.flush();
    assert_eq!(ui.widgets[&field].text, "milk");
    find.focus();
    ui.flush();
    assert_eq!(ui.focused(), Some(field));
}

/// Review of #57 batch 2: a focus request made before the toolbar exists
/// is sent once its field is on the backend's toolbar, after `SetToolbar`
/// (the backend drops one for an item it has not seen).
#[test]
fn a_search_focus_requested_before_the_toolbar_mounts_follows_it() {
    let find = FocusHandle::new();
    find.focus();
    let ui = search_app(signal(String::new()), find, headless_capabilities());
    assert_eq!(
        ui.windows[&WindowId(1)].focused_toolbar_item,
        Some(search_id(&ui))
    );
}

/// Review of #57 batch 2: one focus owner. Focusing the search field while
/// the document's editor has focus takes focus from the editor, so Return
/// searches instead of submitting the document or pressing the default
/// button; focusing the editor again takes it back.
#[test]
fn focusing_the_search_field_takes_focus_from_the_document() {
    let find = FocusHandle::new();
    let pressed = log();
    let (on_submit, on_save) = (pressed.clone(), pressed.clone());
    let finder = find.clone();
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(
            Window::new("Notes", move || {
                let (on_submit, on_save) = (on_submit.clone(), on_save.clone());
                Column::new()
                    .child(
                        TextInput::new()
                            .test_id("body")
                            .on_submit(move || on_submit.borrow_mut().push("submit".into())),
                    )
                    .child(
                        Button::new("Save")
                            .role(ButtonRole::Default)
                            .on_click(move || on_save.borrow_mut().push("save".into())),
                    )
                    .into()
            })
            .toolbar(move || {
                Toolbar::new().item(ToolbarItem::search("Search").focus_handle(&finder))
            }),
        ),
        headless_capabilities(),
    );
    let w = WindowId(1);
    let body = ui.find_by_test_id("body").unwrap();
    ui.focus(body);
    find.focus();
    ui.flush();
    assert_eq!(ui.windows[&w].focused_toolbar_item, Some(search_id(&ui)));
    assert_eq!(ui.focused(), None, "the editor lost focus");
    assert_eq!(ui.press_key(w, Key::Enter, Modifiers::NONE), None);
    assert!(
        pressed.borrow().is_empty(),
        "Return searched: {:?}",
        pressed.borrow()
    );
    ui.focus(body);
    assert_eq!(ui.windows[&w].focused_toolbar_item, None);
    ui.press_key(w, Key::Enter, Modifiers::NONE);
    assert_eq!(pressed.borrow()[0], "submit", "the editor has Return again");
}
