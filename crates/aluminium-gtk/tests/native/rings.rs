//! When the focus ring shows (`linux/cues.rs`): the cases every backend has
//! (`aluminium-core/tests/common/ring_rule.rs`), and GTK's own 3
//! seconds.

use crate::harness::Case;
use crate::ring_rule::{app, check, check_arrows, check_said, saying_app, Over, Rings, MAIN};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{FocusRingVisibility, Rect, WidgetId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::Duration;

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
        driver.run_for(Duration::from_millis(3500));
        assert_eq!(driver.ring(), None, "3 seconds later");
    }
}
