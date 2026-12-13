//! Layout cost (WS-9 Phase D): operation counts that must not grow with
//! the depth of the tree.

use crate::protocol::{HeuristicMeasurer, Size, TextMeasurer, TextStyle};
use crate::reactive::signal;
use crate::view::{Column, Row, Text, TextInput, View};
use crate::{App, UiCore, Window};
use std::cell::Cell;
use std::rc::Rc;

/// The heuristic measurer, counting its calls.
struct Counting(Rc<Cell<u64>>);

impl TextMeasurer for Counting {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.0.set(self.0.get() + 1);
        HeuristicMeasurer.measure(text, style, max_width)
    }
}

/// Text measurements the first layout of `view` makes, wrapped in `depth`
/// default (stretching) columns.
fn measurements(depth: usize, view: fn() -> View) -> u64 {
    let app = App::new().window(Window::new("t", move || {
        let mut v = view();
        for _ in 0..depth {
            v = Column::new().child(v).into();
        }
        v
    }));
    let core = UiCore::new(app);
    let count = Rc::new(Cell::new(0));
    core.set_measurer(Counting(count.clone()));
    core.init();
    count.get()
}

fn text() -> View {
    Text::new("hello").into()
}

fn fields() -> View {
    let name = signal(String::new());
    Column::new()
        .child(
            Row::new()
                .child(Text::new("Name"))
                .child(TextInput::new().bind(name)),
        )
        .child(Text::new("A longer note that wraps when the window is narrow.").wrap())
        .into()
}

/// Taffy 0.12.2's measure cache kept one entry per slot, and a stretched
/// flex item is measured under two parent widths in the same slot, so every
/// level of nesting measured its whole subtree again: 4, 10, 22, ... 382
/// measurements for one label in 0 to 6 columns. The vendored cache patch
/// (`vendor/taffy/README.md`) keeps both; the count no longer depends on
/// depth.
#[test]
fn text_measurements_do_not_grow_with_nesting_depth() {
    for (name, view) in [("text", text as fn() -> View), ("fields", fields)] {
        let shallow = measurements(1, view);
        for depth in [2, 6, 12] {
            assert_eq!(
                measurements(depth, view),
                shallow,
                "{name}: {depth} nested columns measure more than one"
            );
        }
    }
}

/// Layouts that ran again because the semantic pass moved a child, so far
/// on this thread.
fn extra_layouts() -> u64 {
    crate::layout::SEMANTIC_ROUNDS_RUN.with(|n| n.get())
}

/// One layout per update when nothing moves. The alignment-rect margins
/// need no layout, so they are placed before it: a rebuilt subtree of
/// controls in stacks and forms (new nodes, with only their style's
/// margins) used to cost a second layout every time, all the way to the
/// root.
#[test]
fn a_rebuild_that_moves_nothing_lays_out_once() {
    use crate::components::{Field, Form, VStack};
    use crate::view::{Button, Dyn};
    let again = signal(0u32);
    let mut ui = crate::headless::HeadlessUi::new(App::new().window(Window::new("t", move || {
        VStack::new()
            .child(Dyn::new(move || {
                again.get();
                VStack::new()
                    .child(Text::new("A label"))
                    .child(TextInput::new())
                    .child(Button::new("A button"))
                    .child(
                        Form::new()
                            .field(Field::new("Name", TextInput::new))
                            .field(Field::new("Go", || Button::new("Go"))),
                    )
                    .into()
            }))
            .into()
    })));
    let before = ui
        .widget(ui.find_by_text("A button").expect("button"))
        .frame;
    let start = extra_layouts();
    again.set(1);
    ui.flush();
    assert_eq!(
        ui.widget(ui.find_by_text("A button").expect("button"))
            .frame,
        before
    );
    assert_eq!(extra_layouts(), start, "the rebuild laid out again");
}

/// The same for rows that align first baselines, which need computed
/// frames: a rebuilt row's children are new, with no baseline margin yet,
/// so it is predicted from their natural sizes before the layout (and the
/// pass after it checks the prediction). Labels, fields, buttons and
/// checkboxes beside each other, a label in a column beside a control (a
/// form row's line), a row with a switch centred on the text, and a grid.
#[test]
fn a_rebuilt_baseline_row_lays_out_once() {
    use crate::components::{Grid, GridColumn, GridItem, HStack, VStack};
    use crate::view::{Button, Checkbox, Dyn, Switch};
    let again = signal(0u32);
    let mut ui = crate::headless::HeadlessUi::new(App::new().window(Window::new("t", move || {
        VStack::new()
            .child(Dyn::new(move || {
                again.get();
                VStack::new()
                    .child(
                        HStack::new()
                            .child(Text::new("Big").font_size(30.0))
                            .child(TextInput::new())
                            .child(Button::new("A button"))
                            .child(Checkbox::new("A checkbox")),
                    )
                    .child(
                        HStack::new()
                            .child(VStack::new().child(Text::new("Label")))
                            .child(Button::new("Beside")),
                    )
                    .child(
                        HStack::new()
                            .child(Text::new("Switch"))
                            .child(Switch::new()),
                    )
                    .child(
                        Grid::new()
                            .columns([GridColumn::fit(), GridColumn::fill()])
                            .row([
                                GridItem::new(Text::new("Name")),
                                GridItem::new(TextInput::new()),
                            ]),
                    )
                    .into()
            }))
            .into()
    })));
    let frames = |ui: &crate::headless::HeadlessUi| {
        [
            "Big",
            "A button",
            "A checkbox",
            "Label",
            "Beside",
            "Switch",
            "Name",
        ]
        .map(|t| ui.widget(ui.find_by_text(t).expect(t)).frame)
    };
    let before = frames(&ui);
    let start = extra_layouts();
    again.set(1);
    ui.flush();
    assert_eq!(frames(&ui), before);
    assert_eq!(
        extra_layouts(),
        start,
        "the rebuilt baseline rows laid out again"
    );
}

/// The heuristic measurer, recording what it measured.
struct Recording(Rc<std::cell::RefCell<Vec<String>>>);

impl TextMeasurer for Recording {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        self.0.borrow_mut().push(text.to_owned());
        HeuristicMeasurer.measure(text, style, max_width)
    }
}

/// The texts measured when row `rows / 2` of a `rows`-row list in a
/// scroll view changes its text, and the mutations that change emits.
fn one_row_change(rows: usize) -> (Vec<String>, Vec<crate::protocol::Mutation>) {
    use crate::view::{list_keyed, Scroll};
    let texts = signal((0..rows).map(|i| format!("row {i}")).collect::<Vec<_>>());
    let app = App::new().window(Window::new("t", move || {
        Scroll::new(Column::new().child(list_keyed(
            move || (0..rows).collect::<Vec<_>>(),
            |i| *i,
            move |_, i| {
                let i = *i;
                Text::dynamic(move || texts.with(|t| t[i].clone())).into()
            },
        )))
        .into()
    }));
    let core = UiCore::new(app);
    let measured = Rc::new(std::cell::RefCell::new(Vec::new()));
    core.set_measurer(Recording(measured.clone()));
    core.init();
    measured.borrow_mut().clear();
    texts.update(|t| t[rows / 2] = "a changed row".into());
    let batch = core.flush();
    let measured = measured.borrow().clone();
    (measured, batch)
}

/// Changing one row of a long list in a scroll view measures that row and
/// nothing else, however long the list is: the other rows' measurements
/// come from taffy's cache.
#[test]
fn changing_one_row_of_a_long_list_measures_only_that_row() {
    let (long, batch) = one_row_change(500);
    let mut texts = long.clone();
    texts.sort();
    texts.dedup();
    assert!(
        texts.iter().all(|t| t == "a changed row" || t.is_empty()),
        "measured other rows: {texts:?}"
    );
    assert_eq!(
        one_row_change(50).0.len(),
        long.len(),
        "cost grows with the list"
    );
    // The row keeps its height, so nothing moves: the text is the change.
    assert!(
        batch
            .iter()
            .all(|m| matches!(m, crate::protocol::Mutation::SetProp { .. })),
        "{batch:?}"
    );
}
