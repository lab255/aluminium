//! Native sibling order equals document order: `Create`'s `before`,
//! `Reorder` for keyed moves. The headless backend also asserts the
//! invariant after every batch, so every test in this crate checks it.

mod common;
use aluminium_core::WidgetId;
use common::*;

fn creates(batch: &[Mutation]) -> Vec<(WidgetId, Option<WidgetId>)> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create { id, before, .. } => Some((*id, *before)),
            _ => None,
        })
        .collect()
}

fn reorders(batch: &[Mutation]) -> Vec<(WidgetId, Option<WidgetId>)> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Reorder { id, before } => Some((*id, *before)),
            _ => None,
        })
        .collect()
}

fn count(batch: &[Mutation], f: impl Fn(&Mutation) -> bool) -> usize {
    batch.iter().filter(|m| f(m)).count()
}

/// The visible texts of a window's direct native children, in native
/// sibling order.
fn native_texts(ui: &HeadlessUi) -> Vec<String> {
    ui.native_children(NativeParent::Window(WindowId(1)))
        .into_iter()
        .map(|id| ui.widget(id).text.clone())
        .collect()
}

fn texts(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A keyed list of labels followed by a trailing button, driven by
/// `items`.
fn keyed_labels(items: Signal<Vec<String>>) -> impl Fn() -> View {
    move || {
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |s| s.clone(),
                |_, s| Text::new(s.clone()).into(),
            ))
            .child(Button::new("end"))
            .into()
    }
}

#[test]
fn keyed_reorder_emits_reorder_without_create_or_destroy() {
    let items = signal(texts(&["a", "b", "c", "d"]));
    let core = UiCore::new(App::new().window(Window::new("t", keyed_labels(items))));
    let init = core.init();
    assert!(
        creates(&init).iter().all(|(_, before)| before.is_none()),
        "an initial mount appends every widget"
    );
    let id_of = |text: &str| {
        init.iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. }
                    if props.contains(&aluminium_core::Prop::Text(text.into())) =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .unwrap()
    };
    let (a, b, c, d) = (id_of("a"), id_of("b"), id_of("c"), id_of("d"));

    // Move the last row to the front: one widget moves, before the first.
    items.set(texts(&["d", "a", "b", "c"]));
    let batch = core.flush();
    assert_eq!(reorders(&batch), vec![(d, Some(a))]);
    assert_eq!(
        count(&batch, |m| matches!(
            m,
            Mutation::Create { .. } | Mutation::Destroy { .. }
        )),
        0,
        "a keyed reorder keeps every widget"
    );

    // d a b c -> c b a d: only one row can stay (`d`), so the other three
    // move, back to front, each before the row that now follows it.
    items.set(texts(&["c", "b", "a", "d"]));
    let batch = core.flush();
    assert_eq!(
        reorders(&batch),
        vec![(a, Some(d)), (b, Some(a)), (c, Some(b))]
    );
    assert_eq!(
        count(&batch, |m| matches!(
            m,
            Mutation::Create { .. } | Mutation::Destroy { .. }
        )),
        0
    );
}

#[test]
fn native_order_equals_document_order_after_keyed_reorders() {
    let items = signal(texts(&["a", "b", "c", "d", "e"]));
    let mut ui = app(keyed_labels(items));
    assert_eq!(native_texts(&ui), texts(&["a", "b", "c", "d", "e", "end"]));
    let ids_before: Vec<WidgetId> = ui.native_children(NativeParent::Window(WindowId(1)));

    for order in [
        &["e", "d", "c", "b", "a"][..],
        &["b", "e", "a", "d", "c"],
        &["a", "b", "c", "d", "e"],
        &["c", "a", "e", "b", "d"],
    ] {
        items.set(texts(order));
        ui.flush();
        let mut expected = texts(order);
        expected.push("end".into());
        assert_eq!(native_texts(&ui), expected);
    }
    let mut ids_after = ui.native_children(NativeParent::Window(WindowId(1)));
    let mut ids_before = ids_before;
    ids_before.sort();
    ids_after.sort();
    assert_eq!(
        ids_before, ids_after,
        "reorders keep every widget's identity"
    );
}

#[test]
fn keyed_rows_with_several_widgets_move_as_a_block() {
    let items = signal(texts(&["a", "b", "c"]));
    let mut ui = app(move || {
        list_keyed(
            move || items.get(),
            |s| s.clone(),
            |_, s| {
                Row::new()
                    .child(Text::new(s.clone()))
                    .child(Button::new(format!("{s}!")))
                    .into()
            },
        )
    });
    items.set(texts(&["c", "a", "b"]));
    ui.flush();
    assert_eq!(native_texts(&ui), texts(&["c", "c!", "a", "a!", "b", "b!"]));
}

#[test]
fn widget_inserted_mid_list_is_created_before_its_next_sibling() {
    let items = signal(texts(&["a", "b", "d"]));
    let core = UiCore::new(App::new().window(Window::new("t", keyed_labels(items))));
    let init = core.init();
    let id_of = |batch: &[Mutation], text: &str| {
        batch
            .iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. }
                    if props.contains(&aluminium_core::Prop::Text(text.into())) =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .unwrap()
    };
    let d = id_of(&init, "d");
    let end = id_of(&init, "end");

    items.set(texts(&["a", "b", "c", "d"]));
    let batch = core.flush();
    let c = id_of(&batch, "c");
    assert_eq!(creates(&batch), vec![(c, Some(d))]);
    assert!(reorders(&batch).is_empty());

    // Appending to the list still lands before the trailing button.
    items.set(texts(&["a", "b", "c", "d", "e"]));
    let batch = core.flush();
    let e = id_of(&batch, "e");
    assert_eq!(creates(&batch), vec![(e, Some(end))]);
}

#[test]
fn positional_rebuilds_insert_before_following_siblings() {
    // A `Dyn` in the middle of a column: whatever it mounts goes before the
    // widgets that follow it.
    let show_extra = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(Text::new("first"))
            .child(Dyn::new(move || {
                if show_extra.get() {
                    Column::new()
                        .child(Text::new("x"))
                        .child(Text::new("y"))
                        .into()
                } else {
                    Column::new().into()
                }
            }))
            .child(Text::new("last"))
            .into()
    });
    show_extra.set(true);
    ui.flush();
    assert_eq!(native_texts(&ui), texts(&["first", "x", "y", "last"]));
    show_extra.set(false);
    ui.flush();
    assert_eq!(native_texts(&ui), texts(&["first", "last"]));
}

#[test]
fn surface_content_has_its_own_sibling_order() {
    let items = signal(texts(&["a", "b"]));
    let mut ui = app(move || {
        Column::new()
            .child(Text::new("outside"))
            .child(
                Surface::new()
                    .child(list_keyed(
                        move || items.get(),
                        |s| s.clone(),
                        |_, s| Text::new(s.clone()).into(),
                    ))
                    .child(Text::new("inside end")),
            )
            .into()
    });
    items.set(texts(&["c", "b", "a"]));
    ui.flush();
    let surface = ui.only(WidgetKind::Surface);
    let inside: Vec<String> = ui
        .native_children(NativeParent::SurfaceContent(surface))
        .into_iter()
        .map(|id| ui.widget(id).text.clone())
        .collect();
    assert_eq!(inside, texts(&["c", "b", "a", "inside end"]));
    assert_eq!(native_texts(&ui), texts(&["outside", ""]));
}

#[test]
fn document_order_lists_every_native_parent() {
    let core = UiCore::new(App::new().window(Window::new("t", || {
        Column::new()
            .child(Text::new("a"))
            .child(Scroll::new(Column::new().child(Text::new("b"))))
            .child(Text::new("c"))
            .into()
    })));
    let init = core.init();
    let ids: Vec<WidgetId> = creates(&init).into_iter().map(|(id, _)| id).collect();
    let [a, scroll, b, c] = ids[..] else {
        panic!("expected four widgets, got {ids:?}")
    };
    assert_eq!(
        core.document_order(),
        vec![
            (NativeParent::Window(WindowId(1)), vec![a, scroll, c]),
            (NativeParent::ScrollContent(scroll), vec![b]),
        ]
    );
}
