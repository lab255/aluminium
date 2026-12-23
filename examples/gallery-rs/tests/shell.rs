//! The gallery's shell: commands reachable on every idiom, the sidebar's
//! search and collapse, the window title and the appearance commands
//! (WAVE4B §3.2).

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;
mod support;

use aluminium::components::shell::command_reachability;
use aluminium::headless::HeadlessUi;
use aluminium::WindowAppearance;
use gallery::{Destination, Gallery};
use support::{go, mount, mount_on, show_sidebar, PLATFORMS, W};

/// The (id, title) of every command the gallery declares.
fn declared() -> Vec<(String, String)> {
    gallery::commands(Gallery::new())
        .iter()
        .map(|c| (c.props.id.clone(), c.props.title.clone()))
        .collect()
}

/// The visible sidebar rows' titles, in the order the sidebar shows them.
fn sidebar_rows(ui: &HeadlessUi) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = Destination::ALL
        .iter()
        .filter_map(|d| {
            // The page heading shows the same title: a sidebar row is the
            // label that is not the heading.
            let heading = ui.find_by_test_id(&format!("nav.{}", d.id()));
            let (id, _) = ui.widgets.iter().find(|(id, w)| {
                w.text == d.title() && !ui.is_hidden(**id) && Some(**id) != heading
            })?;
            Some((ui.absolute_frame(*id).y, d.title().to_string()))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, t)| t).collect()
}

#[test]
fn every_command_is_reachable_on_every_idiom_with_and_without_a_menu_bar() {
    for (name, platform) in PLATFORMS {
        for menu_bar in [true, false] {
            let mut ui = mount_on(platform, menu_bar);
            assert_eq!(
                command_reachability(&mut ui, W, &declared()),
                Vec::<String>::new(),
                "{name}, menu bar {menu_bar}"
            );
        }
    }
}

#[test]
fn every_destination_has_its_page_and_test_id() {
    let mut ui = mount();
    for page in Destination::ALL {
        go(&mut ui, page);
        assert_eq!(
            ui.windows[&W].title,
            page.title(),
            "the window title follows the page"
        );
    }
}

#[test]
fn the_search_field_filters_the_sidebar_case_insensitively() {
    let mut ui = mount();
    assert_eq!(sidebar_rows(&ui).len(), Destination::ALL.len());
    let search = ui.windows[&W]
        .toolbar
        .as_ref()
        .and_then(|t| {
            t.items
                .iter()
                .find(|i| matches!(i.kind, aluminium::protocol::ToolbarItemKind::Search { .. }))
        })
        .map(|i| i.id)
        .expect("a search field in the toolbar");
    ui.search_toolbar(W, search, "LI");
    assert_eq!(sidebar_rows(&ui), vec!["Lists".to_string()]);
    // The selection is kept while filtered out.
    assert!(ui.find_by_test_id("nav.controls").is_some());
    ui.search_toolbar(W, search, "zzz");
    assert!(ui.has_text("No Results"));
    ui.search_toolbar(W, search, "");
    assert_eq!(sidebar_rows(&ui).len(), Destination::ALL.len());
}

#[test]
fn at_the_minimum_size_the_sidebar_collapses_and_keeps_its_selection() {
    let mut ui = mount();
    go(&mut ui, Destination::Lists);
    ui.resize(W, 480.0, 400.0);
    assert!(sidebar_rows(&ui).is_empty(), "the sidebar is collapsed");
    assert!(
        ui.find_by_test_id("nav.lists").is_some(),
        "the page is kept"
    );
    // The sidebar comes back over the content, with Lists still chosen.
    show_sidebar(&mut ui);
    assert_eq!(sidebar_rows(&ui).len(), Destination::ALL.len());
    go(&mut ui, Destination::Forms);
    assert!(
        sidebar_rows(&ui).is_empty(),
        "choosing a page hides it again"
    );
    ui.resize(W, 960.0, 640.0);
    assert_eq!(sidebar_rows(&ui).len(), Destination::ALL.len());
    assert!(ui.find_by_test_id("nav.forms").is_some());
}

#[test]
fn the_appearance_commands_force_the_window_appearance() {
    let mut ui = mount();
    assert_eq!(ui.windows[&W].appearance, WindowAppearance::System);
    for (title, expected) in [
        ("Dark", WindowAppearance::Dark),
        ("Light", WindowAppearance::Light),
        ("Automatic", WindowAppearance::System),
    ] {
        ui.choose_menu_item(&["View", title])
            .expect("the View menu");
        assert_eq!(ui.windows[&W].appearance, expected, "{title}");
        assert_eq!(
            ui.menu_item(&["View", title]).map(|i| i.checked),
            Some(Some(true)),
            "{title} is checked"
        );
    }
}

/// Show Form Rows opens the Forms page on its icon and subtitle rows and,
/// chosen again, puts the form styles back; the other pages ignore it.
#[test]
fn the_form_rows_command_swaps_the_forms_page() {
    let mut ui = mount();
    let checked = |ui: &aluminium::headless::HeadlessUi| {
        ui.menu_item(&["View", "Show Form Rows"])
            .and_then(|i| i.checked)
    };
    assert_eq!(checked(&ui), Some(false));
    ui.choose_menu_item(&["View", "Show Form Rows"])
        .expect("the command");
    assert_eq!(checked(&ui), Some(true));
    assert!(ui.find_by_test_id("nav.forms").is_some());
    assert!(ui.has_text("Icons and subtitles"));
    assert!(!ui.has_text("Validation"));
    go(&mut ui, Destination::Lists);
    assert!(!ui.has_text("Icons and subtitles"));
    go(&mut ui, Destination::Forms);
    ui.choose_menu_item(&["View", "Show Form Rows"])
        .expect("the command");
    assert_eq!(checked(&ui), Some(false));
    assert!(ui.has_text("Validation"));
    assert!(!ui.has_text("Icons and subtitles"));
}

/// Show Pickers opens the Controls page on the date pickers and, chosen
/// again, puts the controls back.
#[test]
fn the_pickers_command_swaps_the_controls_page() {
    let mut ui = mount();
    go(&mut ui, Destination::Lists);
    ui.choose_menu_item(&["View", "Show Pickers"])
        .expect("the command");
    assert!(ui.find_by_test_id("nav.pickers").is_some());
    assert!(ui.has_text("October 2024"));
    ui.choose_menu_item(&["View", "Show Pickers"])
        .expect("the command");
    assert!(ui.find_by_test_id("nav.controls").is_some());
    assert!(!ui.has_text("October 2024"));
}

/// Show Terminal opens the Text page on the terminal, which replays the
/// recorded session; chosen again, it puts the text page back.
#[test]
fn the_terminal_command_swaps_the_text_page() {
    let mut ui = mount();
    go(&mut ui, Destination::Lists);
    ui.choose_menu_item(&["View", "Show Terminal"])
        .expect("the command");
    assert!(ui.find_by_test_id("nav.terminal").is_some());
    let grid = ui.find_by_test_id("terminal.grid").expect("the grid");
    let rows = ui.grid(grid).state.viewport.rows_text();
    assert_eq!(rows[0].trim_end(), "gallery:~$ palette");
    assert!(rows
        .iter()
        .any(|r| r.contains("│ 日本語.txt │ 2 KB   │ text   │")));
    let cursor = ui.grid(grid).state.viewport.cursor.expect("the cursor");
    assert_eq!(rows[cursor.row as usize].trim_end(), "gallery:~$");
    assert_eq!(cursor.column, 11);
    // What is typed is echoed.
    ui.focus(grid);
    ui.type_cells(grid, "ls");
    ui.flush();
    ui.advance_timers(16);
    let rows = ui.grid(grid).state.viewport.rows_text();
    assert_eq!(rows[cursor.row as usize].trim_end(), "gallery:~$ ls");
    ui.choose_menu_item(&["View", "Show Terminal"])
        .expect("the command");
    assert!(ui.find_by_test_id("nav.text").is_some());
}

/// The overlay's bands are clear while it is off and tinted while it is
/// on (each band's background: a fully transparent band passed when only
/// the frames and the legend were checked), and keep their space.
#[test]
fn the_metrics_overlay_tints_bands_that_always_take_their_space() {
    let tints = |ui: &aluminium::headless::HeadlessUi| {
        ["windowmargin", "control", "group", "rowinsethorizontal"].map(|name| {
            let band = ui
                .find_by_test_id(&format!("layout.metrics.{name}"))
                .unwrap_or_else(|| panic!("no {name} band"));
            ui.widgets[&band].background.map_or(0, |c| c.a)
        })
    };
    let mut ui = mount();
    go(&mut ui, Destination::Layout);
    let band = ui
        .find_by_test_id("layout.metrics.windowmargin")
        .expect("a band");
    let before = ui.absolute_frame(band);
    assert!(!ui.texts().iter().any(|t| t.starts_with("WindowMargin:")));
    assert_eq!(tints(&ui), [0; 4], "clear while off");
    ui.choose_menu_item(&["View", "Show Metrics Overlay"])
        .expect("the command");
    let band = ui
        .find_by_test_id("layout.metrics.windowmargin")
        .expect("a band");
    assert_eq!(
        ui.absolute_frame(band),
        before,
        "turning it on moves nothing"
    );
    assert!(
        ui.texts().iter().any(|t| t.starts_with("WindowMargin:")),
        "the legend shows"
    );
    assert!(
        tints(&ui).iter().all(|a| *a > 0),
        "tinted while on: {:?}",
        tints(&ui)
    );
}

/// The sidebar fills its pane's height, so its background and scroll
/// view reach the bottom of the window. (Its pane, the split view, is held
/// to the window by the core: see the request to WS-3 in the PR.)
#[test]
fn the_sidebar_fills_its_pane() {
    let mut ui = mount();
    let (width, height) = gallery::DEFAULT_SIZE;
    ui.resize(W, width, height);
    let of_kind = |kind: aluminium::WidgetKind| {
        ui.widgets
            .iter()
            .filter(|(_, w)| w.kind == kind)
            .map(|(id, _)| *id)
            .min()
            .expect("a widget of the kind")
    };
    let split = of_kind(aluminium::WidgetKind::SplitView);
    let sidebar = ui
        .widgets
        .iter()
        .find(|(_, w)| w.a11y_label.as_deref() == Some("Gallery"))
        .map(|(id, _)| *id)
        .expect("the sidebar");
    assert_eq!(
        ui.absolute_frame(sidebar).height,
        ui.absolute_frame(split).height,
        "the sidebar"
    );
}

/// The Feedback page's toast buttons show their toasts in the window's
/// queue, after the page was rebuilt by a sidebar choice.
#[test]
fn the_toast_buttons_show_their_toasts() {
    let mut ui = mount();
    go(&mut ui, Destination::Feedback);
    ui.click("Show Undo Toast");
    assert!(ui.find_by_text("Note deleted").is_some(), "the undo toast");
    // One toast at a time: the next waits in the queue, so the plain toast
    // is checked in a window of its own.
    let mut ui = mount();
    go(&mut ui, Destination::Feedback);
    ui.click("Show Toast");
    assert!(
        ui.find_by_text("Your note was shared.").is_some(),
        "the toast"
    );
}

/// The window opens with nothing focused (the backend contract: Tab
/// starts at the top); choosing a page in the sidebar focuses its list.
#[test]
fn the_window_opens_with_nothing_focused_and_a_sidebar_choice_focuses_the_list() {
    let mut ui = mount();
    assert_eq!(ui.focused(), None, "at open");
    go(&mut ui, Destination::Forms);
    let focused = ui.focused().expect("a sidebar choice focuses its list");
    assert_eq!(
        ui.widgets[&focused].a11y_label.as_deref(),
        Some("Components")
    );
}

/// No page lays anything out past the content pane's right edge: a state
/// matrix's fields and bars fill their columns rather than keep their
/// natural width (four 180pt text fields overflowed a 539pt pane and
/// overlapped each other). Checked beside the sidebar at 760pt and at the
/// default width; widgets inside a nested scroll view are its business.
#[test]
fn no_page_runs_past_the_content_pane() {
    use aluminium::metrics::{DefaultMetrics, PlatformMetrics};
    use aluminium::protocol::{NativeParent, WidgetKind};
    for width in [760.0, gallery::DEFAULT_SIZE.0] {
        let mut ui = mount();
        ui.resize(W, width, 560.0);
        for destination in Destination::ALL {
            go(&mut ui, destination);
            // The content pane: the widest visible scroll view.
            let (pane, pane_width) = ui
                .widgets
                .iter()
                .filter(|(id, w)| w.kind == WidgetKind::Scroll && !ui.is_hidden(**id))
                .map(|(id, w)| (*id, w.frame.width))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .expect("a scroll view");
            for (&id, widget) in &ui.widgets {
                if ui.is_hidden(id) {
                    continue;
                }
                // The widget's frame in the pane's content, if it is there
                // and not inside a nested scroll view.
                let mut frame = widget.frame;
                let mut parent = widget.parent;
                let inside = loop {
                    match parent {
                        NativeParent::ScrollContent(p) if p == pane => break true,
                        NativeParent::SurfaceContent(p) => {
                            let up = ui.widget(p);
                            frame.x += up.frame.x;
                            parent = up.parent;
                        }
                        _ => break false,
                    }
                };
                if !inside {
                    continue;
                }
                // A label's frame stands out by its text inset.
                let inset = DefaultMetrics
                    .control_metrics(widget.kind, widget.control_size)
                    .alignment_insets
                    .right;
                let right = frame.x + frame.width - inset;
                assert!(
                    right <= pane_width + 0.5,
                    "{destination:?} at {width}: {:?} {id:?} ends at {right}, past the \
                     {pane_width}pt pane",
                    widget.kind
                );
            }
        }
    }
}

/// The Dialogs page's trigger buttons keep their own width: "Show
/// Popover" sat straight in its group's column and stretched across the
/// page.
#[test]
fn the_dialog_triggers_keep_their_width() {
    let mut ui = mount();
    go(&mut ui, Destination::Dialogs);
    let width = |title: &str| {
        let id = *ui
            .widgets
            .iter()
            .find(|(id, w)| w.text == title && !ui.is_hidden(**id))
            .unwrap_or_else(|| panic!("no {title:?}"))
            .0;
        ui.absolute_frame(id).width
    };
    let (popover, alert) = (width("Show Popover"), width("Show Alert"));
    assert!(
        popover < 2.0 * alert,
        "\"Show Popover\" is {popover}pt wide beside \"Show Alert\" at {alert}pt"
    );
}

/// The Controls page's state matrices keep their cells apart at every
/// width on every platform: no visible control overlaps another that is
/// neither inside it nor around it. At 600pt the sidebar comes back and
/// takes its width from the detail pane, and four state columns of
/// 112pt segmented controls overlapped by 50pt there (10pt at 760pt):
/// the column count follows the detail pane's width, not the window's
/// breakpoint alone.
#[test]
fn the_state_matrices_keep_their_cells_apart_across_the_breakpoint() {
    use aluminium::protocol::{NativeParent, WidgetId, WidgetKind};
    let ancestors = |ui: &aluminium::headless::HeadlessUi, id: WidgetId| {
        let mut out = Vec::new();
        let mut parent = ui.widget(id).parent;
        loop {
            let up = match parent {
                NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => p,
                NativeParent::SplitPane { split, .. } => split,
                _ => break,
            };
            out.push(up);
            parent = ui.widget(up).parent;
        }
        out
    };
    for (name, platform) in PLATFORMS {
        let mut width = gallery::MIN_SIZE.0;
        while width <= gallery::DEFAULT_SIZE.0 {
            for destination in [Destination::Controls, Destination::Kit] {
                let mut ui = mount_on(platform, true);
                ui.resize(W, width, gallery::DEFAULT_SIZE.1);
                // The window opens on Controls.
                if destination != Destination::Controls {
                    if width < 600.0 {
                        // The sidebar is collapsed: show it, choose, and
                        // it hides again.
                        show_sidebar(&mut ui);
                    }
                    go(&mut ui, destination);
                }
                // The controls of the matrices: everything visible but the
                // containers and the labels.
                let controls: Vec<(WidgetId, aluminium::Rect, Vec<WidgetId>)> = ui
                    .widgets
                    .iter()
                    .filter(|(id, w)| {
                        !ui.is_hidden(**id)
                            && !matches!(
                                w.kind,
                                WidgetKind::Scroll | WidgetKind::Label | WidgetKind::SplitView
                            )
                            && w.frame.width > 0.0
                    })
                    .map(|(id, _)| (*id, ui.absolute_frame(*id), ancestors(&ui, *id)))
                    .collect();
                for (i, (a, fa, up_a)) in controls.iter().enumerate() {
                    for (b, fb, up_b) in &controls[i + 1..] {
                        if up_a.contains(b) || up_b.contains(a) {
                            continue;
                        }
                        // A backdrop (an error row's tint, a group's card) lies
                        // behind what it holds without being its parent.
                        let holds = |o: &aluminium::Rect, i: &aluminium::Rect| {
                            o.x <= i.x + 0.5
                                && o.y <= i.y + 0.5
                                && o.x + o.width >= i.x + i.width - 0.5
                                && o.y + o.height >= i.y + i.height - 0.5
                        };
                        if holds(fa, fb) || holds(fb, fa) {
                            continue;
                        }
                        let dx = (fa.x + fa.width).min(fb.x + fb.width) - fa.x.max(fb.x);
                        let dy = (fa.y + fa.height).min(fb.y + fb.height) - fa.y.max(fb.y);
                        assert!(
                            dx <= 0.5 || dy <= 0.5,
                            "{name} at {width}pt: {:?} {a:?} {fa:?} overlaps {:?} {b:?} {fb:?}",
                            ui.widget(*a).kind,
                            ui.widget(*b).kind,
                        );
                    }
                }
            }
            width += 20.0;
        }
    }
}

/// At its default size the gallery shows every state of a matrix side by
/// side on every platform (the narrower count is for narrower panes).
#[test]
fn the_default_window_shows_every_state_side_by_side() {
    for (name, platform) in PLATFORMS {
        let ui = mount_on(platform, true);
        let row = |state: &str| {
            let id = ui
                .find_by_test_id(&format!(
                    "controls.button-bordered.{}",
                    state.to_lowercase()
                ))
                .unwrap_or_else(|| panic!("{name}: no {state} cell"));
            ui.absolute_frame(id).y
        };
        let rest = row("Rest");
        for state in ["Focused", "Disabled", "Small"] {
            assert_eq!(row(state), rest, "{name}: {state} is not beside Rest");
        }
    }
}

/// "Don't ask again" holds: once it is checked and Empty Trash chosen,
/// the trigger empties the Trash without asking (the click handler
/// asked again: it never read the stored suppression).
#[test]
fn dont_ask_again_does_not_ask_again() {
    let mut ui = mount();
    go(&mut ui, Destination::Dialogs);
    ui.click("Show Alert with Suppression");
    let window = aluminium::WindowId(1);
    let alert = ui.front_alert(window).expect("it asks first");
    assert_eq!(ui.alerts[&alert].title, "Empty the Trash?");
    ui.toggle_alert_suppression(alert);
    let buttons = &ui.alerts[&alert].buttons;
    let empty = buttons.iter().position(|b| b.title == "Empty Trash");
    ui.complete_alert(alert, empty);
    let result = |ui: &aluminium::headless::HeadlessUi| {
        let id = ui
            .find_by_test_id("dialogs.alert-suppression.result")
            .expect("the result");
        ui.widgets[&id].text.clone()
    };
    assert_eq!(result(&ui), "Chose Empty Trash, won’t ask again");
    ui.click("Show Alert with Suppression");
    assert_eq!(ui.front_alert(window), None, "it asked again");
    assert_eq!(result(&ui), "Chose Empty Trash without asking");
}

/// A text entry focused below the fold scrolls itself into view, so the
/// `controls-focus-text` capture shows its focus (the capture showed the
/// page at rest: the Text entry group is below the window's height).
#[test]
fn a_focused_entry_scrolls_into_view() {
    let mut ui = mount();
    let field = ui
        .find_by_test_id("controls.text-field.focused")
        .expect("the focused-column text field");
    ui.focus(field);
    assert!(
        ui.chrome.scrolled_into_view.contains(&field),
        "no ScrollToVisible for the focused field: {:?}",
        ui.chrome.scrolled_into_view
    );
}

/// The Design kit page's controls keep their edits across a visit to
/// another page (each specimen built fresh state inside the page). The
/// platform specimen's checkbox is read back; the kits' themed ones share
/// the same kept state, but a themed checkbox reports no checked state
/// headless.
#[test]
fn the_kit_controls_keep_their_edits() {
    let mut ui = mount();
    go(&mut ui, Destination::Kit);
    for id in [
        "kit.platform.checkbox-off.rest",
        "kit.platform.switch-off.rest",
    ] {
        let checkbox = ui.find_by_test_id(id).expect("the checkbox");
        ui.perform(checkbox, &aluminium::inspect::NativeAction::Toggle)
            .expect("a click");
        assert!(ui.widgets[&checkbox].checked, "{id}: the click checks it");
    }
    go(&mut ui, Destination::Forms);
    go(&mut ui, Destination::Kit);
    for id in [
        "kit.platform.checkbox-off.rest",
        "kit.platform.switch-off.rest",
    ] {
        let checkbox = ui.find_by_test_id(id).expect("the checkbox");
        assert!(ui.widgets[&checkbox].checked, "{id}: the edit was lost");
    }
}
