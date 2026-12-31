//! The views that fill the space left in their column or row: a grow factor
//! that the app says wins, 0 too; then a size that it says; and only where it
//! says neither does the view fill. `composite::tests::surface` has the same
//! for a client, with the views whose size only a client can say.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::protocol::WidgetKind;
use aluminium_core::{
    App, Column, LogHandle, LogView, Row, Scroll, Surface, Text, View, WebView, Window,
};

/// What an app says of a view's size.
#[derive(Clone, Copy, Debug, Default)]
struct Said {
    width: Option<f32>,
    height: Option<f32>,
    grow: Option<f32>,
}

macro_rules! say {
    ($view:expr, $said:expr) => {{
        let mut view = $view;
        if let Some(width) = $said.width {
            view = view.width(width);
        }
        if let Some(height) = $said.height {
            view = view.height(height);
        }
        if let Some(grow) = $said.grow {
            view = view.flex_grow(grow);
        }
        view.into()
    }};
}

type Make = fn(Said) -> View;

const VIEWS: [(WidgetKind, Make); 3] = [
    (WidgetKind::Scroll, |said| {
        say!(Scroll::new(Text::new("a line")), said)
    }),
    (WidgetKind::WebView, |said| {
        say!(WebView::new("about:blank"), said)
    }),
    (WidgetKind::LogView, |said| {
        say!(LogView::new(&LogHandle::new()), said)
    }),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum In {
    Column,
    Row,
    Window,
}

/// The size of the view in a line of 600 by 400 points, of which another view
/// has 100, or as all that is in a window of that size.
fn size((kind, make): (WidgetKind, Make), said: Said, place: In) -> (f32, f32) {
    let root = move || -> View {
        let other = Surface::new().width(100.0).height(100.0).flex_shrink(0.0);
        let line: View = match place {
            In::Window => return make(said),
            In::Row => (Row::new().width(600.0).height(400.0))
                .children(vec![make(said), other.into()])
                .into(),
            In::Column => (Column::new().width(600.0).height(400.0))
                .children(vec![make(said), other.into()])
                .into(),
        };
        Column::new().child(line).into()
    };
    let ui = HeadlessUi::new(App::new().window(Window::new("t", root).size(600.0, 400.0)));
    let frame = ui.widget(ui.only(kind)).frame;
    (frame.width, frame.height)
}

#[test]
fn a_grow_factor_wins_over_a_size_and_a_size_over_filling() {
    for view in VIEWS {
        for place in [In::Column, In::Row] {
            // Along the line.
            let along = |size: Option<f32>, grow: Option<f32>| {
                let said = match place {
                    In::Row => Said {
                        width: size,
                        height: None,
                        grow,
                    },
                    _ => Said {
                        width: None,
                        height: size,
                        grow,
                    },
                };
                let (width, height) = self::size(view, said, place);
                if place == In::Row {
                    width
                } else {
                    height
                }
            };
            let what = format!("{:?} in a {place:?}", view.0);
            let filled = if place == In::Row { 500.0 } else { 300.0 };
            assert_eq!(along(None, None), filled, "{what}");
            assert_eq!(along(Some(120.0), None), 120.0, "{what}");
            assert_eq!(along(Some(120.0), Some(1.0)), filled, "{what}");
            assert_eq!(along(Some(120.0), Some(0.0)), 120.0, "{what}");
            assert!(along(None, Some(0.0)) < filled, "{what}");
        }
    }
}

/// A size across the line has no say in the filling along it.
#[test]
fn a_size_across_the_line_leaves_the_view_filling_it() {
    for view in VIEWS {
        let said = Said {
            width: Some(200.0),
            ..Said::default()
        };
        assert_eq!(size(view, said, In::Column), (200.0, 300.0), "{:?}", view.0);
        let said = Said {
            height: Some(120.0),
            ..Said::default()
        };
        assert_eq!(size(view, said, In::Row), (500.0, 120.0), "{:?}", view.0);
    }
}

/// All that a window shows fills it, whatever height it says.
#[test]
fn a_view_that_is_all_of_a_window_has_the_windows_height() {
    for view in VIEWS {
        for height in [None, Some(120.0)] {
            let said = Said {
                height,
                ..Said::default()
            };
            let (_, shown) = size(view, said, In::Window);
            assert_eq!(shown, 400.0, "{:?} with {height:?}", view.0);
        }
    }
}
