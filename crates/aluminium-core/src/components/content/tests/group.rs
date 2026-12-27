use crate::components::content::Group;
use crate::components::layout::{edit_style, Grid, HStack, Page, VStack};
use crate::headless::HeadlessUi;
use crate::view::{Column, Row, Scroll, Text, View, ViewNode};
use crate::{App, Window};

/// A group without a title is laid out as its box alone, whatever is
/// around it.
#[test]
fn without_a_title_it_is_its_box() {
    /// What a group is in, by name.
    type Around = (&'static str, fn(View) -> View);
    let around: [Around; 9] = [
        ("the window", |group| group),
        ("a page", |group| Page::new().child(group).into()),
        ("a stack", |group| {
            VStack::new().child(Text::new("a")).child(group).into()
        }),
        ("a row", |group| {
            HStack::new().child(Text::new("a")).child(group).into()
        }),
        ("a row that stretches", |group| {
            Row::new()
                .child(Column::new().height(90.0))
                .child(group)
                .into()
        }),
        ("a grid", |group| {
            let cells: [View; 2] = [Text::new("a").into(), group];
            Grid::new().row(cells).into()
        }),
        ("a scroll view", |group| Scroll::new(group).into()),
        ("a part of its parent", |group| {
            let half = edit_style(group, |s| s.width = crate::style::Dim::Percent(50.0));
            Column::new().child(half).into()
        }),
        ("all of its parent", |group| {
            let all = edit_style(group, |s| {
                s.flex_grow = 1.0;
                s.margin.top = 7.0;
            });
            Column::new().grow().child(all).into()
        }),
    ];
    for (what, around) in around {
        let frames = |alone: bool| {
            let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
                let content = ["Connected", "Strong signal"].map(Text::new);
                let mut group: View = Group::untitled().children(content).into();
                if alone {
                    let ViewNode::Element(el) = &mut group.node else {
                        unreachable!("a column");
                    };
                    group = el.children.remove(0);
                }
                around(group)
            })));
            let mut widgets: Vec<_> = ui.widgets.iter().collect();
            widgets.sort_by_key(|(id, _)| **id);
            let frames = widgets.iter().map(|(_, w)| (w.kind, w.frame));
            frames.collect::<Vec<_>>()
        };
        assert_eq!(frames(false), frames(true), "in {what}");
    }
}
