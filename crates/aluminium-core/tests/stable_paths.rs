//! The review's probes: whose widget is whose where keys, scopes and lists
//! meet (W6-Q).

mod common;
use aluminium_core::components::layout::ControlSizeScope;
use aluminium_core::protocol::WidgetId;
use common::*;
use std::cell::Cell;
use std::rc::Rc;
fn harness(build: fn(u32) -> View) -> (HeadlessUi, Signal<u32>) {
    harness_of(build)
}
fn harness_of(build: impl Fn(u32) -> View + Copy + 'static) -> (HeadlessUi, Signal<u32>) {
    let t = Rc::new(Cell::new(None));
    let out = t.clone();
    let ui = app(move || {
        let s = signal(0);
        out.set(Some(s));
        Dyn::new(move || build(s.get())).into()
    });
    (ui, t.get().unwrap())
}
fn editor(id: &'static str) -> TextInput {
    TextInput::new().test_id(id)
}
fn scope(id: &'static str) -> View {
    ThemeScope::modify_with(
        |_| {},
        move || ThemeScope::modify_with(|_| {}, move || editor(id).key("inner")),
    )
    .into()
}
#[test]
fn a_new_sibling_with_the_same_inner_key_leaves_the_owners_editor() {
    let (mut ui, s) = harness(|i| {
        let mut col = Column::new();
        if i > 0 {
            col = col.child(scope("new"));
        }
        col.child(scope("old").key("owner")).into()
    });
    let old = ui.find_by_test_id("old").unwrap();
    ui.focus(old);
    ui.compose_text(old, "my draft");
    s.set(1);
    ui.flush();
    let now = ui.find_by_test_id("new").unwrap();
    assert_ne!(old, now);
    assert_eq!(ui.find_by_test_id("old"), Some(old));
}
#[test]
fn another_key_in_a_scope_built_late_is_another_editor() {
    let (mut ui, s) =
        harness(|i| ThemeScope::modify_with(|_| {}, move || editor("old").key(i)).into());
    let old = ui.find_by_test_id("old").unwrap();
    ui.compose_text(old, "secret");
    s.set(1);
    ui.flush();
    assert_ne!(ui.find_by_test_id("old"), Some(old));
}
#[test]
fn list_keys_of_another_type_are_other_rows() {
    let (mut ui, s) = harness(|i| {
        if i == 0 {
            list_keyed(|| vec![1], |v| *v, |_, _| editor("old").into())
        } else {
            list_keyed(|| vec!["1"], |v| *v, |_, _| editor("new").into())
        }
    });
    let old = ui.find_by_test_id("old").unwrap();
    ui.compose_text(old, "secret");
    s.set(1);
    ui.flush();
    assert_ne!(ui.find_by_test_id("new"), Some(old));
}
#[test]
fn a_move_inside_a_surface_beside_a_text() {
    let (mut ui, s) = harness(|i| {
        let keys = if i == 0 {
            ["A", "B", "C"]
        } else {
            ["B", "C", "A"]
        };
        Column::new()
            .child(
                Surface::new()
                    .children(keys.map(|k| editor(k).key(k)))
                    .child(Column::new()),
            )
            .child(Text::new("outside"))
            .into()
    });
    let id = ui.find_by_test_id("A").unwrap();
    s.set(1);
    ui.flush();
    assert_eq!(ui.find_by_test_id("A"), Some(id));
}
#[test]
fn a_key_around_a_scope_does_not_hide_the_one_in_it() {
    for build in [true, false] {
        let slot = Rc::new(Cell::new(None));
        let to = slot.clone();
        let mut ui = app(move || {
            let s = signal(1);
            to.set(Some(s));
            Dyn::new(move || {
                let i = s.get();
                if build {
                    ThemeScope::modify_with(|_| {}, move || editor("field").key(i)).key("outer")
                } else {
                    ThemeScope::modify(|_| {}, editor("field").key(i)).key("outer")
                }
            })
            .into()
        });
        let id = ui.find_by_test_id("field").unwrap();
        ui.focus(id);
        ui.type_text(id, "secret");
        slot.get().unwrap().set(2);
        ui.flush();
        let now = ui.find_by_test_id("field").unwrap();
        assert_ne!(id, now);
    }
}
#[test]
fn panes_moves_and_a_separator_that_comes_and_goes() {
    use aluminium_core::components::content::{Field, Form, Group, Section};
    let (mut ui, s) = harness(|i| {
        let row = Field::new("name", || editor("kept"));
        let mut section = Section::new("X").field(row);
        if i % 2 == 1 {
            section = section.field(Field::new("other", || editor("last")));
        }
        let mut col = Column::new();
        for k in if i % 2 == 1 {
            ["B", "C", "A"]
        } else {
            ["A", "B", "C"]
        } {
            col = col.child(Group::untitled().child(editor(k)).key(k));
        }
        SplitView::new()
            .pane(Pane::new(
                Column::new()
                    .child(col)
                    .child(Column::new())
                    .child(Text::new("hidden").hidden(true)),
            ))
            .pane(Pane::new(Form::new().section(section)))
            .into()
    });
    let id = ui.find_by_test_id("kept").unwrap();
    ui.focus(id);
    ui.compose_text(id, "abcdef");
    ui.select_text(id, 1..4);
    for i in 1..10 {
        s.set(i);
        ui.flush();
        assert_eq!(ui.find_by_test_id("kept"), Some(id));
        assert_eq!(ui.widget(id).text_selection, 1..4);
        for (parent, expected) in ui.core().document_order() {
            assert_eq!(ui.native_children(parent), expected);
        }
    }
}
#[test]
fn the_keys_of_one_kind_of_list_are_none_of_anothers() {
    let (mut ui, s) = harness(|i| {
        if i == 0 {
            list_keyed(
                || vec![(7u32, 0usize)],
                |v| *v,
                |_, _| Dyn::new(|| editor("pair").into()).into(),
            )
        } else {
            list_keyed_with(|| vec![7u32], |v| *v, |_| editor("number").into())
        }
    });
    let old = ui.find_by_test_id("pair").unwrap();
    ui.focus(old);
    ui.compose_text(old, "private");
    s.set(1);
    ui.flush();
    let now = ui.find_by_test_id("number").unwrap();
    assert_ne!(old, now);
}
#[test]
fn the_caret_is_in_the_text_after_a_composition() {
    let mut valid = true;
    for commit in [false, true] {
        let mut ui = app(|| editor("e").into());
        let id = ui.find_by_test_id("e").unwrap();
        ui.focus(id);
        ui.compose_text(id, "abcdef");
        ui.select_text(id, 4..6);
        if commit {
            ui.commit_text(id, "x")
        } else {
            ui.cancel_composition(id)
        };
        let w = ui.widget(id);
        valid &= w.text_selection.end <= w.text.chars().count();
    }
    assert!(valid);
}

/// The path is what counts, not whose part of it a key is; and a scope
/// without a key is not in it, whether there is one or not.
#[test]
fn an_editor_stays_while_its_path_does_whatever_scopes_there_are() {
    type Build = fn() -> View;
    fn field() -> View {
        editor("field").into()
    }
    let ways: [(&str, Build); 9] = [
        ("its own key", || field().key("A")),
        ("a scope's key", || {
            ThemeScope::modify(|_| {}, field()).key("A")
        }),
        ("a late scope's key", || {
            ThemeScope::modify_with(|_| {}, field).key("A")
        }),
        ("in a scope", || {
            ThemeScope::modify(|_| {}, field().key("A")).into()
        }),
        ("in a late scope", || {
            ThemeScope::modify_with(|_| {}, || field().key("A")).into()
        }),
        ("in a control size", || {
            ControlSizeScope::new(ControlSize::Small, field().key("A")).into()
        }),
        ("a control size's key", || {
            ControlSizeScope::new(ControlSize::Small, field()).key("A")
        }),
        ("in both", || {
            let sized = ControlSizeScope::new(ControlSize::Small, field().key("A"));
            ThemeScope::modify(|_| {}, sized).into()
        }),
        ("in both, late", || {
            let sized = || ControlSizeScope::new(ControlSize::Small, field()).key("A");
            ThemeScope::modify_with(|_| {}, sized).into()
        }),
    ];
    for (from, before) in ways {
        for (to, after) in ways {
            for alone in [true, false] {
                let turn = Rc::new(Cell::new(None));
                let out = turn.clone();
                let mut ui = app(move || {
                    let s = signal(false);
                    out.set(Some(s));
                    Dyn::new(move || {
                        let view = if s.get() { after() } else { before() };
                        match alone {
                            true => view,
                            false => Column::new().child(Text::new("")).child(view).into(),
                        }
                    })
                    .into()
                });
                let id = ui.find_by_test_id("field").unwrap();
                ui.focus(id);
                ui.compose_text(id, "draft");
                turn.get().unwrap().set(true);
                ui.flush();
                let now = ui.find_by_test_id("field");
                assert_eq!(now, Some(id), "{from}, then {to}, alone: {alone}");
                assert_eq!(ui.widget(id).text, "draft");
            }
        }
    }
}

/// Rows of one list key are told apart by the whole path; only those that
/// have all of it in common go by their order.
#[test]
fn rows_of_one_list_key_go_by_the_whole_path() {
    let (mut ui, s) = harness(|i| {
        let rows = [
            vec!["A", "B", "B", "C"],
            vec!["B", "C", "A", "B"],
            vec!["B", "A"],
        ];
        list_keyed(
            move || rows[i as usize].clone(),
            |_| 7,
            |_, key| editor("row").placeholder(*key).key(*key),
        )
    });
    // The widgets, in the order of the list.
    let fields = |ui: &HeadlessUi, name: &str| -> Vec<WidgetId> {
        let order = ui.core().document_order().into_iter();
        let mut all: Vec<_> = order.flat_map(|(_, ids)| ids).collect();
        all.retain(|id| ui.widget(*id).placeholder == name);
        all
    };
    ui.flush();
    let before = ["A", "B", "C"].map(|name| fields(&ui, name));
    assert_eq!(before[1].len(), 2);
    ui.compose_text(before[0][0], "draft");
    s.set(1);
    ui.flush();
    assert_eq!(["A", "B", "C"].map(|name| fields(&ui, name)), before);
    s.set(2);
    ui.flush();
    assert_eq!(fields(&ui, "A"), before[0]);
    assert_eq!(fields(&ui, "B"), before[1][..1]);
}

/// A control in a form row and a scope of a control size around it, or none.
fn in_a_row(content: bool, size: Option<ControlSize>) -> View {
    use aluminium_core::components::content::{Field, Form, LabeledContent, Section};
    let control = move || match size {
        Some(size) => ControlSizeScope::new(size, editor("field")).into(),
        None => View::from(editor("field")),
    };
    let section = Section::new("Account");
    let section = match content {
        true => section.content(LabeledContent::new("Name", control)),
        false => section.field(Field::new("Name", control)),
    };
    Form::new().section(section).into()
}

/// The way to change the size without losing the editor: a scope that is
/// always there.
#[test]
fn an_editor_stays_in_a_scope_whose_size_changes() {
    type Build = fn(ControlSize) -> View;
    let ways: [(&str, Build); 5] = [
        ("built", |size| {
            ControlSizeScope::new(size, editor("field")).into()
        }),
        ("with a key", |size| {
            ControlSizeScope::new(size, editor("field").key("A")).into()
        }),
        ("late", |size| {
            ControlSizeScope::new_with(size, || editor("field")).into()
        }),
        ("the control of a field", |size| in_a_row(false, Some(size))),
        ("the control of a row", |size| in_a_row(true, Some(size))),
    ];
    for (way, build) in ways {
        let (mut ui, s) =
            harness_of(move |i| build([ControlSize::Regular, ControlSize::Small][i as usize]));
        let id = ui.find_by_test_id("field").unwrap();
        ui.focus(id);
        ui.compose_text(id, "draft");
        assert_eq!(ui.widget(id).control_size, ControlSize::Regular, "{way}");
        s.set(1);
        ui.flush();
        assert_eq!(ui.find_by_test_id("field"), Some(id), "{way}");
        assert_eq!(ui.widget(id).text, "draft", "{way}");
        assert_eq!(ui.widget(id).control_size, ControlSize::Small, "{way}");
    }
}

/// The exception (docs/REACTIVITY.md): a field alone is laid out in a form
/// row in another way than one in a scope, so it is another one.
#[test]
fn the_control_of_a_form_row_is_mounted_again_where_a_scope_comes_or_goes() {
    for content in [false, true] {
        for first in [0, 1] {
            let (mut ui, s) =
                harness_of(move |i| in_a_row(content, (i == first).then_some(ControlSize::Small)));
            let id = ui.find_by_test_id("field").unwrap();
            ui.type_text(id, "draft");
            s.set(1);
            ui.flush();
            let now = ui.find_by_test_id("field").unwrap();
            assert_ne!(now, id);
            assert_eq!(ui.widget(now).text, "");
        }
    }
}
