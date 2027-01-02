//! When the focus ring shows (`linux/cues.rs`): the cases every backend has
//! (`aluminium-core/tests/common/ring_rule.rs`), and GTK's own 3
//! seconds.

use crate::harness::Case;
use crate::ring_pages;
use crate::ring_rule::{
    app, check, check_arrows, check_said, find, saying_app, Over, Rings, EMPTY, MAIN,
};
use aluminium_core::components::shell::{Alert, AlertAction};
use aluminium_core::controls::Segmented;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{FocusRingVisibility, Rect, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CASES: &[Case] = &[
    (
        "the_ring_of_a_sidebars_row_follows_what_was_used_last",
        || all(true),
    ),
    ("the_ring_of_a_lists_row_follows_what_was_used_last", || {
        all(false)
    }),
    ("a_surface_has_the_ring_that_the_app_says", || {
        check_said(&mut driver(saying_app()));
    }),
    (
        "the_ring_goes_after_gtks_time_and_a_key_brings_it_again",
        times_out,
    ),
    ("the_ring_is_on_the_next_page_that_a_key_brings", next_page),
    (
        "a_key_that_closes_a_dialog_brings_no_ring_to_where_the_app_goes",
        closes_and_goes,
    ),
    (
        "a_click_on_an_option_or_a_segment_gives_the_focus_without_a_ring",
        clicked_parts,
    ),
    (
        "a_key_that_is_let_go_in_another_window_is_over",
        let_go_elsewhere,
    ),
    (
        "a_key_that_closes_a_drop_down_or_an_alert_brings_no_ring",
        closes_what_gtk_has,
    ),
];

fn driver(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.activate_window(MAIN);
    driver.pump(Duration::from_millis(300));
    driver
}

fn all(side: bool) {
    let mut driver = driver(app(FocusRingVisibility::Platform));
    check_arrows(&mut driver, side);
    let wrong: Vec<String> = [Over::Dialog, Over::Popover, Over::Menu]
        .into_iter()
        .flat_map(|over| check(&mut driver, side, over))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

impl Rings for GtkTestDriver {
    fn ids(&self) -> Vec<WidgetId> {
        self.widgets().into_iter().map(|(id, _)| id).collect()
    }
    fn focus(&self) -> Option<WidgetId> {
        self.focused()
    }
    fn ring(&self) -> Option<WidgetId> {
        let on = self.native_widget(self.focused()?)?;
        let visible = on.state_flags().contains(gtk4::StateFlags::FOCUS_VISIBLE);
        visible.then(|| self.focus_ring())?
    }
    fn in_window(&self, id: WidgetId) -> Rect {
        let widget = self.native_widget(id).expect("a widget");
        let content = self.content_root(MAIN).expect("a content root");
        let at = widget.compute_bounds(&content).expect("in the window");
        Rect::new(at.x(), at.y(), at.width(), at.height())
    }
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        if !self.menu_is_open() {
            return self.key_press(MAIN, key, modifiers);
        }
        // To the menu, which has the keyboard.
        self.hold_key(key, true).expect("the key");
        self.hold_key(key, false).expect("the key");
    }
    fn menu_is_open(&self) -> bool {
        self.context_menu().is_some()
    }
}

fn times_out() {
    let mut driver = driver(app(FocusRingVisibility::Platform));
    for _ in 0..2 {
        driver.key(Key::Tab, Modifiers::NONE);
        driver.pump(Duration::from_millis(300));
        assert!(driver.ring().is_some(), "a key shows it");
        // GTK counts whole seconds, and GLib may take up to one more.
        let end = Instant::now() + Duration::from_secs(6);
        while driver.ring().is_some() {
            assert!(Instant::now() < end, "3 seconds later");
            driver.run_for(Duration::from_millis(100));
        }
    }
}

fn next_page() {
    for name in ["Button", "Surface"] {
        for key in [Key::Enter, Key::Space] {
            ring_pages::check_next_page(
                &mut driver(ring_pages::app(FocusRingVisibility::Platform)),
                name,
                key,
            );
        }
    }
}

fn closes_and_goes() {
    for key in [Key::Escape, Key::Enter, Key::Space] {
        ring_pages::check_close(
            &mut driver(ring_pages::closing_app(FocusRingVisibility::Platform)),
            key,
        );
    }
}

/// A press on a part of a drawn control gives the whole the focus. That is the
/// pointer's doing, also where a key was used before it, and an arrow key in there
/// counts again.
fn clicked_parts() {
    let window = || {
        let group = RadioGroup::new(["Small", "Medium", "Large"]).bind(signal(0));
        let segments = Segmented::new(["List", "Grid", "Map"]).bind(signal(0));
        Column::new()
            .gap(12.0)
            .padding(16.0)
            .child(TextInput::new())
            .child(group.control_style(ControlStyle::Themed))
            .child(segments)
            .into()
    };
    let mut driver = driver(App::new().window(Window::new("Parts", window).size(600.0, 420.0)));
    for (part, key) in [("Medium", Key::ArrowDown), ("Grid", Key::ArrowRight)] {
        // Keys were used last, and the field has the focus.
        let field = driver.ids().into_iter().find(|id| {
            let snapshot = driver.snapshot(*id);
            snapshot.is_some_and(|s| s.kind == WidgetKind::TextInput)
        });
        driver.perform(field.expect("the field"), NativeAction::Focus);
        driver.key(Key::Tab, Modifiers::NONE);
        driver.key(Key::Tab, Modifiers::SHIFT);
        driver.pump(SETTLE);
        assert_eq!(driver.focus(), field, "{part}");
        assert!(driver.ring().is_some(), "{part}: Tab");
        let id = find(&driver, part).expect("the part");
        let r = driver.in_window(id);
        driver.click((r.x + r.width / 2.0, r.y + r.height / 2.0));
        driver.pump(SETTLE);
        let on = driver.focus();
        assert!(on.is_some() && on != field, "{part}: clicked, {on:?}");
        assert_eq!(driver.ring(), None, "{part}: clicked");
        driver.key(key, Modifiers::NONE);
        driver.pump(SETTLE);
        assert_eq!(driver.focus(), on, "{part}: {key:?}");
        assert!(driver.ring().is_some(), "{part}: {key:?}");
    }
}

const SETTLE: Duration = Duration::from_millis(300);

/// A key goes down in the window, the window loses the keyboard, and the key
/// is let go in another. Pressed again, it is a new press: what was open and
/// focused the first time does not matter to it.
fn let_go_elsewhere() {
    let open = Rc::new(Cell::new(None::<OverlayHandle>));
    let (kept, field) = (open.clone(), FocusHandle::new());
    let (to, armed) = (field.clone(), Rc::new(Cell::new(false)));
    let arms = armed.clone();
    let main = move || {
        let kept = kept.clone();
        let quiet = Surface::new().padding(6.0).focusable(false);
        let (to, ready) = (to.clone(), armed.clone());
        Column::new()
            .padding(16.0)
            .child(quiet.child(Text::new("Popover")).on_click(move || {
                kept.set(Some(Popover::new(|| Button::new("In it").into()).show()));
            }))
            .child(
                Button::new("To the field")
                    .shortcut(Shortcut::new(Key::F(5), Modifiers::NONE))
                    .on_click(move || {
                        if ready.get() {
                            to.focus();
                        }
                    }),
            )
            .child(
                Surface::new()
                    .width(200.0)
                    .height(40.0)
                    .focusable(true)
                    .a11y_label("Field")
                    .focus_handle(&field),
            )
            .into()
    };
    let app = App::new()
        .window(Window::new("One", main).size(600.0, 420.0))
        .window(Window::new("Two", || Text::new("Two").into()).size(200.0, 100.0));
    let mut d = driver(app);
    let other = WindowId(2);
    let at = {
        let r = d.in_window(find(&d, "Popover").expect("it"));
        (r.x + r.width / 2.0, r.y + r.height / 2.0)
    };
    d.click(at);
    assert!(find(&d, "In it").is_some(), "it opens");
    d.hold_key(Key::F(5), true).unwrap();
    d.pump(SETTLE);
    d.activate_window(other);
    d.pump(SETTLE);
    d.hold_key(Key::F(5), false).unwrap();
    open.take().expect("a popover").close();
    d.pump(SETTLE);
    d.activate_window(MAIN);
    d.pump(SETTLE);
    assert!(find(&d, "In it").is_none(), "it is closed");
    assert_eq!(d.ring(), None, "that key moved nothing");
    arms.set(true);
    d.key(Key::F(5), Modifiers::NONE);
    d.pump(SETTLE);
    let field = find(&d, "Field");
    assert_eq!((d.focus(), d.ring()), (field, field));
}

/// The list of a drop-down is a popover of GTK's, and an alert is
/// libadwaita's: the core counts neither. The app may move the focus as the
/// alert is answered (`Ask and go`).
fn closes_what_gtk_has() {
    let app = || {
        let window = || {
            let alert = || {
                Alert::new("Sure?")
                    .action(AlertAction::cancel())
                    .action(AlertAction::default("Go"))
            };
            let field = FocusHandle::new();
            let to = field.clone();
            let goes = move || {
                let to = to.clone();
                alert().on_choose(move |_| to.focus()).show();
            };
            let surface = Surface::new().width(200.0).height(40.0).focusable(true);
            let drop = Select::new(["One", "Two"]).a11y_label("Drop");
            Column::new()
                .padding(16.0)
                .gap(12.0)
                .child(drop)
                .child(Button::new("Ask").on_click(move || alert().show()))
                .child(Button::new("Ask and go").on_click(goes))
                .child(surface.a11y_label("Field").focus_handle(&field))
                .into()
        };
        App::new().window(Window::new("Close", window).size(600.0, 420.0))
    };
    for name in ["Drop", "Ask", "Ask and go"] {
        for key in [Key::Enter, Key::Space, Key::Escape] {
            let mut d = driver(app());
            d.click(EMPTY);
            let id = find(&d, name).expect("it");
            let r = d.in_window(id);
            d.click((r.x + r.width / 2.0, r.y + r.height / 2.0));
            d.pump(SETTLE);
            d.key(key, Modifiers::NONE);
            d.run_for(Duration::from_millis(900));
            let on = match name {
                "Ask and go" => find(&d, "Field"),
                _ => Some(id),
            };
            assert_eq!(d.focus(), on, "{name}, {key:?}: it is closed");
            assert_eq!(d.ring(), None, "{name}, {key:?}");
        }
    }
}
