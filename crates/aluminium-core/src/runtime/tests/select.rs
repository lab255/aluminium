//! Oracle seed 26: a patched `Select` or `RadioGroup` must clamp its
//! selection against its new items, as a fresh mount of the same view does.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Mutation, Prop};
use crate::WidgetKind;

fn app(kind: WidgetKind, grown: bool) -> App {
    App::new().window(Window::new("select", move || {
        let grown = signal(grown);
        Column::new()
            .child(Button::new("grow").on_click(move || grown.set(true)))
            .child(Dyn::new(move || {
                let items: Vec<&str> = if grown.get() { vec!["x", "x"] } else { vec![] };
                match kind {
                    WidgetKind::Select => Select::new(items).selected(|| 2).into(),
                    _ => RadioGroup::new(items).selected(|| 2).into(),
                }
            }))
            .into()
    }))
}

#[test]
fn a_rebuilt_select_or_radio_group_clamps_its_selection_like_a_fresh_one() {
    for kind in [WidgetKind::Select, WidgetKind::RadioGroup] {
        let mut rebuilt = HeadlessUi::new(app(kind, false));
        let id = rebuilt.only(kind);
        assert_eq!(rebuilt.widget(id).selected, 0, "{kind:?}: no items yet");
        rebuilt.click("grow");
        let fresh = HeadlessUi::new(app(kind, true));
        assert_eq!(rebuilt.only(kind), id, "{kind:?}: patched, not remounted");
        assert_eq!(fresh.widget(fresh.only(kind)).selected, 1, "{kind:?}");
        assert_eq!(rebuilt.widget(id).selected, 1, "{kind:?}");
    }
}

/// The selection follows every `Items` change, in the same batch, whether
/// the change patches a live widget or lands in its pending `Create`.
#[test]
fn new_items_are_followed_by_the_wanted_selection() {
    let core = crate::UiCore::new(App::new().window(Window::new("select", || {
        let items = signal(vec!["a".to_string()]);
        let picked = signal(1usize);
        Column::new()
            .child(Button::new("more").on_click(move || {
                items.set(vec!["a".into(), "b".into(), "c".into()]);
            }))
            .child(
                Select::dynamic(move || items.get())
                    .selected(move || picked.get())
                    .on_select(move |_| {}),
            )
            .child(Dyn::new(move || {
                // Items set again while the Create is pending.
                let late = signal(vec!["p".to_string()]);
                let select = Select::dynamic(move || late.get()).selected(|| 3);
                late.set(vec!["p".into(), "q".into()]);
                select.into()
            }))
            .into()
    })));
    let init = core.init();
    let creates: Vec<&Vec<Prop>> = init
        .iter()
        .filter_map(|m| match m {
            Mutation::Create {
                kind: WidgetKind::Select,
                props,
                ..
            } => Some(props),
            _ => None,
        })
        .collect();
    for props in &creates {
        let items = props.iter().position(|p| matches!(p, Prop::Items(_)));
        let selected = props.iter().position(|p| matches!(p, Prop::Selected(_)));
        assert!(items < selected, "Selected must follow Items: {props:?}");
    }
    let more = super::panic_safety::widget_with_text(&init, "more");
    let batch = core.handle_event(crate::protocol::Event::Clicked { id: more });
    let props: Vec<&Prop> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetProp { prop, .. } => Some(prop),
            _ => None,
        })
        .collect();
    assert_eq!(
        props,
        [
            &Prop::Items(vec!["a".into(), "b".into(), "c".into()]),
            &Prop::Selected(1)
        ]
    );
}
