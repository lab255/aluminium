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
    one_row_change_on(rows, false)
}

/// [`one_row_change`], on a platform whose scroll bars take a 17pt gutter
/// when `gutter` is set (the list overflows, so it has one).
fn one_row_change_on(rows: usize, gutter: bool) -> (Vec<String>, Vec<crate::protocol::Mutation>) {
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
    if gutter {
        core.set_metrics(SCROLLBARS);
    }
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

/// The same with a non-overlay scroll bar: the list overflows and keeps
/// its 17pt gutter, and the changed row keeps its height, so the gutter is
/// not decided again and no other row is laid out at another width (a
/// one-row edit measured all 500 rows, 7,000 calls, when the gutter was
/// dropped and restored around every layout). At most three leaves.
#[test]
fn changing_one_row_beside_a_scroll_bar_measures_only_that_row() {
    let (long, batch) = one_row_change_on(500, true);
    let mut leaves = long.clone();
    leaves.sort();
    leaves.dedup();
    assert!(
        leaves.iter().all(|t| t == "a changed row" || t.is_empty()) && leaves.len() <= 3,
        "measured other rows: {} calls, {leaves:?}",
        long.len()
    );
    assert_eq!(
        one_row_change_on(50, true).0.len(),
        long.len(),
        "cost grows with the list"
    );
    assert!(
        batch
            .iter()
            .all(|m| matches!(m, crate::protocol::Mutation::SetProp { .. })),
        "{batch:?}"
    );
}

/// Semantic-pass node visits so far on this thread.
fn visits() -> u64 {
    crate::layout::SEMANTIC_VISITS.with(|n| n.get())
}

/// What one layout walks, so far on this thread: semantic-pass visits,
/// margins looked at, scroll-ancestor relaxation and frame emission.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Walked {
    visits: u64,
    margins: u64,
    relaxed: u64,
    emitted: u64,
    /// Looked at for room beside an overlay scroll thumb.
    cleared: u64,
    /// Layouts of the whole window.
    computes: u64,
}

fn walked() -> Walked {
    use crate::runtime::tree::layout_pass::{COMPUTES, EMIT_VISITS, RELAX_VISITS};
    Walked {
        visits: visits(),
        margins: crate::layout::MARGINS_SET.with(|n| n.get()),
        relaxed: RELAX_VISITS.with(|n| n.get()),
        emitted: EMIT_VISITS.with(|n| n.get()),
        cleared: crate::clearance::CLEAR_VISITS.with(|n| n.get()),
        computes: COMPUTES.with(|n| n.get()),
    }
}

/// The layout walks the path to the change, not the list: one changed row
/// of 500 costs the same as one of 50, and little, in the semantic passes,
/// in the margins they look at, in the scroll-ancestor relaxation and in
/// the frame emission. (Before, the margins were looked at 1,008 times
/// for 500 rows and 108 for 50, and the relaxation and the emission each
/// walked 505 nodes against 55.)
#[test]
fn changing_one_row_of_a_long_list_visits_only_its_path() {
    let change = change_visits(500, None, false);
    assert_eq!(
        change,
        change_visits(50, None, false),
        "the walk grows with the list"
    );
    assert_eq!(change.cleared, 0, "no thumb to clear");
    few(change);
}

/// The same with an overlay thumb whose room every row keeps clear of: only
/// the changed row is laid out without the room and given it again.
#[test]
fn changing_one_row_beside_a_scroll_thumb_visits_only_its_path() {
    for nested in [false, true] {
        let change = change_visits(500, Some(THUMB), nested);
        assert_eq!(
            change,
            change_visits(50, Some(THUMB), nested),
            "the walk grows with the list"
        );
        assert!(change.cleared > 0, "the row reaches under the thumb");
        few(change);
        // The window is laid out no more often than without the room.
        let without = change_visits(500, None, nested);
        assert_eq!(change.computes, without.computes, "{change:?}");
    }
}

fn few(change: Walked) {
    for (what, n) in [
        ("visits for a thumb's room", change.cleared),
        ("semantic visits", change.visits),
        ("margins", change.margins),
        ("relaxation visits", change.relaxed),
        ("emission visits", change.emitted),
    ] {
        assert!(n <= 16, "{n} {what} for one changed row: {change:?}");
    }
}

/// What the change alone in [`one_row_change`] walks.
/// `nested`: with a scroll view after the rows, so that every node round
/// them holds one.
fn change_visits(rows: usize, platform: Option<Scroller>, nested: bool) -> Walked {
    use crate::view::{list_keyed, Scroll};
    let texts = signal((0..rows).map(|i| format!("row {i}")).collect::<Vec<_>>());
    let app = App::new().window(Window::new("t", move || {
        let mut page = Column::new().child(list_keyed(
            move || (0..rows).collect::<Vec<_>>(),
            |i| *i,
            move |_, i| {
                let i = *i;
                Text::dynamic(move || texts.with(|t| t[i].clone())).into()
            },
        ));
        if nested {
            page = page.child(Scroll::new(Text::new("log")).height(40.0));
        }
        Scroll::new(page).into()
    }));
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer);
    if let Some(platform) = platform {
        core.set_metrics(platform);
    }
    core.init();
    let start = walked();
    texts.update(|t| t[rows / 2] = "a changed row".into());
    core.flush();
    let end = walked();
    Walked {
        visits: end.visits - start.visits,
        margins: end.margins - start.margins,
        relaxed: end.relaxed - start.relaxed,
        emitted: end.emitted - start.emitted,
        cleared: end.cleared - start.cleared,
        computes: end.computes - start.computes,
    }
}

/// Rows already aligned are left alone: changing one label of 500
/// two-label baseline rows measures that row, not the other 499 (which the
/// baseline prediction used to measure).
#[test]
fn changing_one_label_of_aligned_rows_measures_only_that_label() {
    use crate::components::{HStack, VStack};
    use crate::view::{list_keyed, Scroll};
    let rows = 500;
    let texts = signal((0..rows).map(|i| format!("row {i}")).collect::<Vec<_>>());
    let app = App::new().window(Window::new("t", move || {
        Scroll::new(VStack::new().child(list_keyed(
            move || (0..rows).collect::<Vec<_>>(),
            |i| *i,
            move |_, i| {
                let i = *i;
                HStack::new()
                    .child(Text::new(format!("label {i}")))
                    .child(Text::dynamic(move || texts.with(|t| t[i].clone())))
                    .into()
            },
        )))
        .into()
    }));
    let core = UiCore::new(app);
    let measured = Rc::new(std::cell::RefCell::new(Vec::new()));
    core.set_measurer(Recording(measured.clone()));
    core.init();
    measured.borrow_mut().clear();
    let start = visits();
    texts.update(|t| t[rows / 2] = "a changed row".into());
    core.flush();
    let mut texts = measured.borrow().clone();
    texts.sort();
    texts.dedup();
    // The changed row's other label is measured again by taffy (the row
    // gives it new room); no other row is.
    let partner = format!("label {}", rows / 2);
    assert!(
        texts
            .iter()
            .all(|t| t == "a changed row" || *t == partner || t.is_empty()),
        "measured other rows: {texts:?}"
    );
    let visited = visits() - start;
    assert!(visited <= 16, "{visited} visits for one changed label");
}

/// A platform whose scroll bars take 17pt from the viewport.
const SCROLLBARS: Scroller = Scroller(crate::metrics::ScrollMetrics::new(17.0, false));

/// One whose thumb lies over the content and asks for 9pt of room.
const THUMB: Scroller = Scroller(crate::metrics::ScrollMetrics::new(0.0, true).with_clearance(9.0));

struct Scroller(crate::metrics::ScrollMetrics);

impl crate::metrics::PlatformMetrics for Scroller {
    fn control_metrics(
        &self,
        kind: crate::protocol::WidgetKind,
        size: crate::protocol::ControlSize,
    ) -> crate::metrics::ControlMetrics {
        crate::metrics::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        crate::metrics::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: crate::protocol::SystemColor,
        appearance: crate::protocol::Appearance,
    ) -> crate::protocol::Rgba {
        crate::metrics::DefaultMetrics.system_color(color, appearance)
    }
    fn scroll_metrics(&self) -> crate::metrics::ScrollMetrics {
        self.0
    }
}

/// The gutter is decided at the gutter-less width, so a scroll bar cannot
/// keep itself on screen: a wrapping label that fits a 100 × 96 viewport
/// lays out the same whether the window opened at that size or grew to it
/// from 100 × 20, where it overflowed and took the gutter.
#[test]
fn a_scroll_bar_does_not_keep_itself_on_screen() {
    use crate::headless::HeadlessUi;
    use crate::metrics::PlatformMetrics as _;
    use crate::view::Scroll;
    // 95pt tall at 100pt wide, 114pt at 83 (with the gutter).
    const TEXT: &str = "ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab";
    let app = |w: f32, h: f32| {
        App::new().window(
            Window::new("t", || {
                Scroll::new(Column::new().child(Text::new(TEXT).wrap())).into()
            })
            .size(w, h),
        )
    };
    let label = |ui: &HeadlessUi| ui.widget(ui.find_by_text(TEXT).expect("label")).frame;
    let opened = HeadlessUi::with_metrics(app(100.0, 96.0), SCROLLBARS);
    let fits = label(&opened);
    assert!(fits.width > 90.0 && fits.height <= 96.0, "{fits:?}");
    let mut grown = HeadlessUi::with_metrics(app(100.0, 20.0), SCROLLBARS);
    let narrow = label(&grown);
    assert!(
        narrow.width < 90.0,
        "a 20pt viewport overflows and takes the gutter: {narrow:?}"
    );
    grown.resize(crate::WindowId(1), 100.0, 96.0);
    assert_eq!(label(&grown), fits);
    let _ = SCROLLBARS.scroll_metrics();
}

/// Nor after the content got shorter: the same label, first doubled so it
/// overflows at any width, then cut to the text that fits the viewport
/// only without the gutter, lays out as a window opened with that text.
#[test]
fn a_scroll_bar_goes_when_the_content_gets_shorter() {
    use crate::headless::HeadlessUi;
    use crate::view::Scroll;
    const TEXT: &str = "ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab ab";
    let app = |text: crate::reactive::Signal<String>| {
        App::new().window(
            Window::new("t", move || {
                Scroll::new(Column::new().child(Text::dynamic(move || text.get()).wrap())).into()
            })
            .size(100.0, 96.0),
        )
    };
    let label = |ui: &HeadlessUi| ui.widget(ui.find_by_text(TEXT).expect("label")).frame;
    let opened = HeadlessUi::with_metrics(app(signal(TEXT.to_owned())), SCROLLBARS);
    let fits = label(&opened);
    let text = signal(format!("{TEXT} {TEXT}"));
    let mut cut = HeadlessUi::with_metrics(app(text), SCROLLBARS);
    text.set(TEXT.to_owned());
    cut.flush();
    assert_eq!(label(&cut), fits);
}

/// The same viewport lays the same grid out the same way, however the
/// window got there: a collapsing grid of ten rows in a scroll view with a
/// 17pt gutter, opened at each size, and resized to it from a narrow tall
/// window and from a wide short one, gives the same frames (the grid's
/// columns, and the gutter). The gutter is decided once the grid has its
/// shape for the full width (a resize to 258 x 320 used to keep the grid
/// stacked, and one to 420 x 320 a gutter it did not need).
#[test]
fn a_resized_window_lays_a_grid_out_as_a_fresh_one() {
    use crate::components::{Grid, GridCollapse, GridColumn, GridItem};
    use crate::headless::HeadlessUi;
    use crate::view::Scroll;
    let app = |w: f32, h: f32| {
        App::new().window(
            Window::new("t", || {
                let mut grid = Grid::new()
                    .collapse(GridCollapse::Stack)
                    .columns([GridColumn::fit(), GridColumn::fill()]);
                for i in 0..10 {
                    grid = grid.row([
                        GridItem::new(Text::new(format!("Label {i}:"))),
                        GridItem::new(TextInput::new().width(160.0)),
                    ]);
                }
                Scroll::new(Column::new().child(grid)).into()
            })
            .size(w, h),
        )
    };
    // Every widget's frame, in tree order.
    let frames = |ui: &HeadlessUi| {
        use crate::protocol::NativeParent;
        let mut all = Vec::new();
        let mut stack = ui.native_children(NativeParent::Window(crate::WindowId(1)));
        stack.reverse();
        while let Some(id) = stack.pop() {
            all.push(ui.widget(id).frame);
            let mut children = ui.native_children(NativeParent::ScrollContent(id));
            children.extend(ui.native_children(NativeParent::SurfaceContent(id)));
            children.reverse();
            stack.extend(children);
        }
        all
    };
    for (w, h) in [
        (258.0, 320.0),
        (420.0, 320.0),
        (250.0, 320.0),
        (241.0, 320.0),
    ] {
        let fresh = frames(&HeadlessUi::with_metrics(app(w, h), SCROLLBARS));
        for (from_w, from_h) in [(150.0, 600.0), (600.0, 150.0)] {
            let mut resized = HeadlessUi::with_metrics(app(from_w, from_h), SCROLLBARS);
            resized.resize(crate::WindowId(1), w, h);
            assert_eq!(
                frames(&resized),
                fresh,
                "{from_w}x{from_h} resized to {w}x{h} differs from a fresh {w}x{h}"
            );
        }
    }
}
