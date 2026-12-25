//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.
//!
//! List and keyed-list reconciliation: widget reuse, minimal mutations, identity.

mod common;
use common::*;

#[test]
fn identical_list_refire_emits_nothing() {
    // A list Dyn re-firing with structurally identical rows must reuse every
    // node: zero mutations of any kind and zero text re-measures.
    let items = signal(vec![
        "alpha".to_string(),
        "beta".to_string(),
        "gamma".to_string(),
        "delta".to_string(),
        "epsilon".to_string(),
    ]);
    let core = UiCore::new(App::new().window(Window::new("list", move || {
        Column::new()
            .child(list(
                move || items.get(),
                |i, item| {
                    Row::new()
                        .child(Text::new(item.clone()))
                        .child(Button::new(format!("open {i}")))
                        .into()
                },
            ))
            .child(Button::new("refresh").on_click(move || items.set(items.get_untracked())))
            .into()
    })));
    let measures = std::rc::Rc::new(std::cell::Cell::new(0));
    core.set_measurer(CountingMeasurer(measures.clone()));
    let init = core.init();
    let refresh = find_button(&init, "refresh");
    let baseline = measures.get();
    let batch = core.handle_event(Event::Clicked { id: refresh });
    assert_eq!(batch, Vec::new(), "identical rebuild must be free");
    assert_eq!(
        measures.get(),
        baseline,
        "identical rebuild re-measured text"
    );
}

#[test]
fn filtering_list_destroys_only_removed_rows() {
    // Positional prefix semantics: when the surviving rows line up with the
    // old prefix, no Create is emitted and exactly the dropped suffix rows
    // are destroyed.
    let items = signal(vec![
        "apple".to_string(),
        "avocado".to_string(),
        "banana".to_string(),
        "blueberry".to_string(),
        "cherry".to_string(),
    ]);
    let core = UiCore::new(App::new().window(Window::new("filter", move || {
        Column::new()
            .child(list(
                move || items.get(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("filter").on_click(move || {
                items.set(vec!["apple".to_string(), "avocado".to_string()]);
            }))
            .into()
    })));
    let init = core.init();
    let filter = find_button(&init, "filter");
    let batch = core.handle_event(Event::Clicked { id: filter });
    let creates = batch
        .iter()
        .filter(|m| matches!(m, Mutation::Create { .. }))
        .count();
    let destroys = batch
        .iter()
        .filter(|m| matches!(m, Mutation::Destroy { .. }))
        .count();
    assert_eq!(
        creates, 0,
        "surviving prefix rows were recreated: {batch:?}"
    );
    assert_eq!(
        destroys, 3,
        "expected exactly the dropped rows destroyed: {batch:?}"
    );
}

#[test]
fn reused_button_dispatches_new_closure() {
    let gen = signal(0);
    let last = signal(-1);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                let g = gen.get();
                Button::new("act").on_click(move || last.set(g)).into()
            }))
            .child(Button::new("bump").on_click(move || gen.update(|g| *g += 1)))
            .into()
    });
    let before = ui.find_by_text("act").unwrap();
    ui.click("act");
    assert_eq!(last.get(), 0);
    ui.click("bump");
    let after = ui.find_by_text("act").unwrap();
    assert_eq!(before, after, "button must be reused, not rebuilt");
    ui.click("act");
    assert_eq!(last.get(), 1, "reused button dispatched a stale closure");
}

#[test]
fn reused_row_dyn_props_track_new_data_and_disposed_rows_stay_dead() {
    use std::cell::Cell;
    use std::rc::Rc;

    let items = signal(vec!["a".to_string()]);
    let suffix = signal(0);
    let runs = Rc::new(Cell::new(0usize));
    let runs2 = runs.clone();
    let mut ui = app(move || {
        let runs3 = runs2.clone();
        Column::new()
            .child(list(
                move || items.get(),
                move |_, item| {
                    let item = item.clone();
                    let runs = runs3.clone();
                    Text::dynamic(move || {
                        runs.set(runs.get() + 1);
                        format!("{item}-{}", suffix.get())
                    })
                    .into()
                },
            ))
            .child(Button::new("swap").on_click(move || items.set(vec!["b".to_string()])))
            .child(Button::new("tick").on_click(move || suffix.update(|s| *s += 1)))
            .child(Button::new("clear").on_click(move || items.set(Vec::new())))
            .into()
    });
    assert!(ui.has_text("a-0"));
    let label = ui.find_by_text("a-0").unwrap();
    ui.click("swap");
    // The label node is reused, but its dynamic closure is the NEW one,
    // capturing the new item.
    assert_eq!(ui.find_by_text("b-0"), Some(label), "row must be reused");
    ui.click("tick");
    assert!(
        ui.has_text("b-1"),
        "reused row lost its subscription: {:?}",
        ui.texts()
    );
    ui.click("clear");
    let baseline = runs.get();
    ui.click("tick");
    assert_eq!(runs.get(), baseline, "disposed row effects fired again");
}

#[test]
fn dropped_conditional_prop_forces_rebuild_not_stale_reuse() {
    // A prop the old element applied but the new one never sets (conditional
    // `.bold()`) must not survive reuse: the node is remounted instead.
    let strong = signal(true);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                if strong.get() {
                    Text::new("styled").bold().into()
                } else {
                    Text::new("styled").into()
                }
            }))
            .child(Button::new("toggle").on_click(move || strong.update(|v| *v = !*v)))
            .into()
    });
    let id = ui.find_by_text("styled").unwrap();
    assert!(ui.widget(id).bold);
    ui.click("toggle");
    let id = ui.find_by_text("styled").unwrap();
    assert!(!ui.widget(id).bold, "stale Bold prop survived node reuse");
    ui.click("toggle");
    let id = ui.find_by_text("styled").unwrap();
    assert!(ui.widget(id).bold);
}

#[test]
fn keyed_list_preserves_row_identity_across_reorder_and_edits() {
    let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    let mut ui = app(move || {
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |item: &String| item.clone(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("rev").on_click(move || {
                items.update(|v| v.reverse());
            }))
            .child(Button::new("drop-b").on_click(move || {
                items.update(|v| v.retain(|s| s != "b"));
            }))
            .child(Button::new("insert-d").on_click(move || {
                items.update(|v| v.insert(1, "d".to_string()));
            }))
            .into()
    });
    let id_a = ui.find_by_text("a").unwrap();
    let id_b = ui.find_by_text("b").unwrap();
    let id_c = ui.find_by_text("c").unwrap();
    assert!(ui.widget(id_a).frame.y < ui.widget(id_b).frame.y);
    assert!(ui.widget(id_b).frame.y < ui.widget(id_c).frame.y);

    ui.click("rev"); // c, b, a — same widgets, new frames
    assert_eq!(
        ui.find_by_text("a"),
        Some(id_a),
        "reorder must keep identity"
    );
    assert_eq!(ui.find_by_text("b"), Some(id_b));
    assert_eq!(ui.find_by_text("c"), Some(id_c));
    assert!(ui.widget(id_c).frame.y < ui.widget(id_b).frame.y);
    assert!(ui.widget(id_b).frame.y < ui.widget(id_a).frame.y);

    ui.click("drop-b"); // c, a
    assert!(!ui.has_text("b"));
    assert_eq!(
        ui.find_by_text("a"),
        Some(id_a),
        "removal must keep survivors"
    );
    assert_eq!(ui.find_by_text("c"), Some(id_c));

    ui.click("insert-d"); // c, d, a
    assert_eq!(
        ui.find_by_text("a"),
        Some(id_a),
        "insert must keep survivors"
    );
    assert_eq!(ui.find_by_text("c"), Some(id_c));
    let id_d = ui.find_by_text("d").unwrap();
    assert!(ui.widget(id_c).frame.y < ui.widget(id_d).frame.y);
    assert!(ui.widget(id_d).frame.y < ui.widget(id_a).frame.y);
}

#[test]
fn keyed_reorder_emits_no_creates_or_destroys() {
    let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    let core = UiCore::new(App::new().window(Window::new("keyed", move || {
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |item: &String| item.clone(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("rev").on_click(move || items.update(|v| v.reverse())))
            .into()
    })));
    let init = core.init();
    let rev = find_button(&init, "rev");
    let batch = core.handle_event(Event::Clicked { id: rev });
    assert!(
        !batch
            .iter()
            .any(|m| matches!(m, Mutation::Create { .. } | Mutation::Destroy { .. })),
        "reorder must move, not rebuild: {batch:?}"
    );
    assert!(
        batch.iter().any(|m| matches!(m, Mutation::SetFrame { .. })),
        "reorder must reposition rows: {batch:?}"
    );
}

/// A Dyn as a split pane's whole content rebuilds in place: its new
/// widgets are ordered among the pane's own children (WS-11C3's repro).
#[test]
fn a_dyn_in_a_split_pane_rebuilds() {
    use aluminium_core::view::{Pane, SplitView};
    let n = signal(2usize);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        SplitView::new()
            .pane(Pane::new(Dyn::new(move || {
                let mut c = Column::new();
                for i in 0..n.get() {
                    c = c.child(Button::new(format!("b{i}")));
                }
                c.into()
            })))
            .pane(Pane::new(Text::new("x")))
            .into()
    })));
    for count in [1, 3, 0, 2] {
        n.set(count);
        ui.flush();
        for i in 0..count {
            assert!(ui.has_text(&format!("b{i}")), "{count}: b{i}");
        }
        assert!(!ui.has_text(&format!("b{count}")));
    }
}

/// The same Dyn in a row, for comparison.
#[test]
fn a_dyn_in_a_row_rebuilds() {
    let n = signal(2usize);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        Row::new()
            .child(Dyn::new(move || {
                let mut c = Column::new();
                for i in 0..n.get() {
                    c = c.child(Button::new(format!("b{i}")));
                }
                c.into()
            }))
            .child(Text::new("x"))
            .into()
    })));
    for count in [1, 3, 0, 2] {
        n.set(count);
        ui.flush();
        assert_eq!(ui.has_text(&format!("b{}", count.max(1) - 1)), count > 0);
    }
}

/// A client's node no composite of which is in any window.
fn detached_client(ui: &HeadlessUi) {
    use aluminium_core::tree::{composite, NodeId, Op};
    let kind = composite::lookup("VStack").unwrap().kind.node_kind();
    let id = NodeId(1);
    ui.core().apply_ops(&[Op::CreateNode { id, kind }]).unwrap();
}

/// What a scope builds is built after the views before it are mounted, with
/// an ops client around or without: here it reloads the web view it follows.
#[test]
fn a_scope_is_built_after_the_views_before_it() {
    scope_after_views(false);
}

#[test]
fn a_scope_is_built_after_the_views_before_it_with_a_client() {
    scope_after_views(true);
}

fn scope_after_views(client: bool) {
    use aluminium_core::view::{WebView, WebViewHandle};
    let shown = signal(false);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        Dyn::new(move || {
            let mut column = Column::new().child(Text::new("first"));
            if shown.get() {
                let handle = WebViewHandle::new();
                let page = WebView::new("https://example.com/").handle(&handle);
                column =
                    column
                        .child(page)
                        .child(ThemeScope::new_with(Theme::system(), move || {
                            handle.reload();
                            Text::new("second")
                        }));
            }
            column.into()
        })
        .into()
    })));
    if client {
        detached_client(&ui);
    }
    shown.set(true);
    let batch = ui.core().flush();
    let reload = |m: &&Mutation| matches!(m, Mutation::ReloadWebView { .. });
    assert_eq!(batch.iter().filter(reload).count(), 1, "client: {client}");
    ui.apply_mutations(batch);
}

/// An input that no longer sets a prop is another input: what the user
/// typed into the one before is not in it.
#[test]
fn an_input_without_the_label_of_the_last_is_a_new_one() {
    input_without_the_label(false);
}

#[test]
fn an_input_without_the_label_of_the_last_is_a_new_one_with_a_client() {
    input_without_the_label(true);
}

fn input_without_the_label(client: bool) {
    let second = signal(false);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        Dyn::new(move || match second.get() {
            false => TextInput::new().a11y_label("First account").into(),
            true => TextInput::new().into(),
        })
        .into()
    })));
    if client {
        detached_client(&ui);
    }
    let first = ui.only(WidgetKind::TextInput);
    ui.type_text(first, "first account");
    ui.focus(first);
    second.set(true);
    ui.flush();
    let input = ui.only(WidgetKind::TextInput);
    assert_ne!(input, first, "client: {client}");
    assert_eq!(ui.widget(input).text, "", "client: {client}");
    assert_eq!(ui.focused(), None, "client: {client}");
}
