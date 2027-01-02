//! "The ring follows what was used last" (`docs/BACKEND_CONTRACT.md`), for a
//! key that takes what has the focus away and moves the focus to what comes in
//! its place: it closes no surface, so it counts. The backends' native tests
//! include this file beside `ring_rule.rs`.

use aluminium_core::inspect::NativeAction;
use aluminium_core::prelude::*;
use std::time::{Duration, Instant};

use super::ring_rule::{find, Rings, EMPTY};

/// A page with a button of the platform's and a surface that is pressed: both
/// bring the next page, and focus its first part.
pub fn app() -> App {
    let window = || {
        let next = signal(false);
        let page = move || {
            if next.get() {
                let first = Surface::new().width(200.0).height(40.0).focusable(true);
                return first.a11y_label("First").autofocus().into();
            }
            let go = Surface::new().width(200.0).height(40.0).focusable(true);
            Column::new()
                .gap(12.0)
                .child(Button::new("Button").on_click(move || next.set(true)))
                .child(go.a11y_label("Surface").on_click(move || next.set(true)))
                .into()
        };
        let pages = Column::new().padding(16.0).child(Dyn::new(page));
        pages.into()
    };
    App::new().window(Window::new("Pages", window).size(600.0, 420.0))
}

/// Focus `name` without a key, press `key` there, and look at the next page.
/// `d`: a new driver of [`app`].
pub fn check_next_page(d: &mut impl Rings, name: &str, key: Key) {
    let id = find(d, name).expect("it");
    d.click(EMPTY);
    d.perform(id, NativeAction::Focus);
    d.pump(Duration::from_millis(250));
    assert_eq!(d.focus(), Some(id), "{name}");
    assert_eq!(d.ring(), None, "{name}: no key was used");
    d.key(key, Modifiers::NONE);
    // Some buttons click a while after the key.
    let end = Instant::now() + Duration::from_secs(5);
    let first = loop {
        d.pump(Duration::from_millis(100));
        match find(d, "First") {
            Some(first) if d.focus() == Some(first) => break first,
            _ => assert!(Instant::now() < end, "{name}, {key:?}: no next page"),
        }
    };
    d.pump(Duration::from_millis(250));
    assert!(d.snapshot(id).is_none(), "{name}: it is gone");
    assert_eq!(d.ring(), Some(first), "{name}, {key:?}: the next page");
}
