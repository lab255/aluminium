//! Native sibling order equals document order: `Create`'s `before`,
//! `Reorder` for keyed moves. The headless backend also asserts the
//! invariant after every batch, so every test in this crate checks it.

mod common;
use aluminium_core::components::content::BuildRows;
use aluminium_core::theme::{ControlStyle, ThemeScope};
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

/// `UiCore::native_parent` knows the parent of every widget, those in a
/// table's cells too: the label of a drawn button is on its surface there as
/// anywhere else.
#[test]
fn every_widget_has_its_native_parent_in_a_hosted_cell_too() {
    let ui = app(|| {
        let list = List::new(
            || vec!["row"],
            |r| *r,
            |r| ListRow::new(*r).accessory(Button::new("in a row")),
        );
        ThemeScope::control_style(
            ControlStyle::Themed,
            Column::new()
                .child(Button::new("outside"))
                .child(list.build_rows(BuildRows::Visible).height(100.0)),
        )
        .into()
    });
    for (id, widget) in &ui.widgets {
        assert_eq!(ui.core().native_parent(*id), Some(widget.parent), "{id}");
    }
    for label in ["outside", "in a row"] {
        let label = ui.find_by_text(label).unwrap();
        let on = ui.core().native_parent(label).and_then(|p| p.container());
        assert!(ui.widget(on.expect("on a surface")).clickable);
    }
    let surface = ui.widget(ui.find_by_text("in a row").unwrap()).parent;
    let cell = ui.core().native_parent(surface.container().unwrap());
    assert!(matches!(cell, Some(NativeParent::TableCell(_))), "{cell:?}");
    assert_eq!(ui.core().native_parent(WidgetId(9999)), None);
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

/// xorshift64: deterministic, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// What a random tree is made of: a leaf, or a host of keyed children.
#[derive(Clone, Debug)]
struct Nest {
    key: u32,
    kind: usize,
    children: Vec<Nest>,
}

const LEAVES: usize = 2;
const HOSTS: usize = 12;

impl Nest {
    fn random(rng: &mut Rng, next: &mut u32, depth: usize) -> Nest {
        *next += 1;
        let key = *next;
        let leaf = depth == 0 || rng.below(3) == 0;
        let kind = match leaf {
            true => rng.below(LEAVES),
            false => LEAVES + rng.below(HOSTS),
        };
        let count = if leaf { 0 } else { rng.below(5) };
        let children = (0..count)
            .map(|_| Nest::random(rng, next, depth - 1))
            .collect();
        Nest {
            key,
            kind,
            children,
        }
    }

    /// Move, insert or remove some of the children, here and further in.
    fn change(&mut self, rng: &mut Rng, next: &mut u32, depth: usize) {
        if self.kind < LEAVES {
            return;
        }
        for _ in 0..rng.below(4) {
            let count = self.children.len();
            match rng.below(4) {
                0 if count < 7 => {
                    let new = Nest::random(rng, next, depth.saturating_sub(1));
                    self.children.insert(rng.below(count + 1), new);
                }
                1 if count > 0 => {
                    self.children.remove(rng.below(count));
                }
                _ if count > 1 => {
                    let moved = self.children.remove(rng.below(count));
                    self.children.insert(rng.below(count), moved);
                }
                _ => {}
            }
        }
        for child in &mut self.children {
            child.change(rng, next, depth.saturating_sub(1));
        }
    }

    fn view(&self) -> View {
        use aluminium_core::components::content::{Field, Form, Group, Section};
        use aluminium_core::components::layout::{Grid, Page, VStack};
        use aluminium_core::theme::ThemeScope;
        let key = self.key;
        let nests = self.children.clone();
        let views = || self.children.iter().map(Nest::view);
        let view: View = match self.kind {
            0 => Text::new(key.to_string()).into(),
            1 => TextInput::new().into(),
            2 => Column::new().children(views()).into(),
            3 => Surface::new().children(views()).into(),
            4 => Scroll::new(Surface::new().children(views())).into(),
            5 => {
                let column = move || Column::new().children(nests.iter().map(Nest::view)).into();
                Dyn::new(column).into()
            }
            6 => list_keyed(move || nests.clone(), |n| n.key, |_, n| n.view()),
            7 => Surface::new()
                .child(list_keyed(
                    move || nests.clone(),
                    |n| n.key,
                    |_, n| n.view(),
                ))
                .into(),
            8 => {
                let surface = move || Surface::new().children(nests.iter().map(Nest::view));
                ThemeScope::modify_with(|_| {}, surface).into()
            }
            9 => {
                let (one, two) = self.children.split_at(self.children.len() / 2);
                let pane = |nests: &[Nest]| {
                    let views = nests.iter().map(Nest::view);
                    Pane::new(Surface::new().children(views))
                };
                SplitView::new().pane(pane(one)).pane(pane(two)).into()
            }
            10 => Group::untitled().children(views()).into(),
            11 => Page::new()
                .child(VStack::new().children(views()))
                .child(Text::new("below"))
                .into(),
            12 => {
                let rows = |grid: Grid, n: &Nest| {
                    grid.keyed_row(n.key, [Text::new("row").into(), n.view()])
                };
                self.children.iter().fold(Grid::new(), rows).into()
            }
            _ => {
                let field = |n: &Nest| {
                    let (label, n) = (n.key.to_string(), n.clone());
                    Field::new(label, move || n.view()).key(key)
                };
                let section = self.children.iter().map(field);
                let section = section.fold(Section::untitled(), Section::field);
                Form::new().section(section).into()
            }
        };
        view.key(key)
    }
}

/// Every `before` of a batch is a sibling in the same native parent, however
/// the hosts are nested and whatever moves in them. The headless backend
/// panics on another, and on an order that is not the document's.
#[test]
fn random_nested_changes_never_name_a_widget_elsewhere() {
    let mut reordered = 0;
    for seed in 1..=80_u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut next = 0;
        let mut root = Nest {
            key: 0,
            kind: 2,
            children: (0..3)
                .map(|_| Nest::random(&mut rng, &mut next, 4))
                .collect(),
        };
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let (to, first) = (slot.clone(), root.clone());
        let mut ui = app(move || {
            let nest = signal(first.clone());
            to.set(Some(nest));
            Dyn::new(move || nest.with(Nest::view)).into()
        });
        ui.flush();
        let nest = slot.get().expect("built");
        for turn in 0..8 {
            root.change(&mut rng, &mut next, 4);
            nest.set(root.clone());
            let batch = ui.core().flush();
            reordered += reorders(&batch).len();
            let apply = std::panic::AssertUnwindSafe(|| ui.apply_mutations(batch));
            if let Err(panic) = std::panic::catch_unwind(apply) {
                eprintln!("seed {seed}, turn {turn}: {root:?}");
                std::panic::resume_unwind(panic);
            }
        }
    }
    assert!(reordered > 500, "only {reordered} moves");
}

/// A row that moves to the end of a surface is the last there, and not
/// before what is behind the surface.
#[test]
fn a_move_to_the_end_of_a_native_container_has_no_anchor() {
    let order = signal(vec!["a", "b", "c"]);
    let mut ui = app(move || {
        Dyn::new(move || {
            let inputs = order.get().into_iter();
            let inputs = inputs.map(|name| TextInput::new().test_id(name).key(name));
            Column::new()
                .child(Surface::new().children(inputs))
                .child(Text::new("outside"))
                .into()
        })
        .into()
    });
    let a = ui.find_by_test_id("a").expect("the first");
    order.set(vec!["b", "c", "a"]);
    let batch = ui.core().flush();
    assert_eq!(reorders(&batch), vec![(a, None)]);
    ui.apply_mutations(batch);
}
