//! "The ring follows what was used last" (`docs/BACKEND_CONTRACT.md`), for a
//! key that takes what has the focus away and moves the focus to what comes in
//! its place: it closes no surface, so it counts. And for one that closes a
//! dialog, whose app moves the focus then: it does not. The backends' native tests
//! include this file beside `ring_rule.rs`.

use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::inspect::NativeAction;
use aluminium_core::prelude::*;
use std::time::{Duration, Instant};

use super::ring_rule::{find, Rings, EMPTY};

/// A page with a button of the platform's and a surface that is pressed: both
/// bring the next page, and focus its first part. `ring`: of the surfaces.
pub fn app(ring: FocusRingVisibility) -> App {
    let window = move || {
        let next = signal(false);
        let page = move || {
            if next.get() {
                let first = Surface::new()
                    .width(200.0)
                    .height(40.0)
                    .focusable(true)
                    .focus_ring(ring);
                return first.a11y_label("First").autofocus().into();
            }
            let go = Surface::new()
                .width(200.0)
                .height(40.0)
                .focusable(true)
                .focus_ring(ring);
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

/// A dialog whose app moves the focus to a field as it closes. `ring`: of the
/// field.
pub fn closing_app(ring: FocusRingVisibility) -> App {
    let window = move || {
        let field = FocusHandle::new();
        let to = field.clone();
        let ask = move || {
            let to = to.clone();
            let dialog = Dialog::new("Sure?", || Text::new("Really?"));
            let dialog = dialog.action(AlertAction::cancel());
            dialog.on_action(move |_| to.focus()).show();
        };
        let open = Surface::new().padding(6.0).child(Text::new("Open"));
        let surface = Surface::new()
            .width(200.0)
            .height(40.0)
            .focusable(true)
            .focus_ring(ring);
        Column::new()
            .padding(16.0)
            .gap(12.0)
            .child(open.focusable(false).on_click(ask))
            .child(surface.a11y_label("Field").focus_handle(&field))
            .into()
    };
    App::new().window(Window::new("Close", window).size(600.0, 420.0))
}

/// Open the dialog with the pointer and close it with Escape, or with `key` on
/// its button: the app moves the focus, but that key does not count.
/// `d`: a new driver of [`closing_app`].
pub fn check_close(d: &mut impl Rings, key: Key) {
    let id = find(d, "Open").expect("it");
    let r = d.in_window(id);
    d.click((r.x + r.width / 2.0, r.y + r.height / 2.0));
    d.pump(Duration::from_millis(250));
    let button = find(d, "Cancel").expect("the dialog");
    if key != Key::Escape {
        d.perform(button, NativeAction::Focus);
        d.pump(Duration::from_millis(250));
    }
    d.key(key, Modifiers::NONE);
    let field = find(d, "Field").expect("the field");
    let end = Instant::now() + Duration::from_secs(5);
    while d.focus() != Some(field) || find(d, "Cancel").is_some() {
        assert!(Instant::now() < end, "{key:?}: the field has no focus");
        d.pump(Duration::from_millis(100));
    }
    d.pump(Duration::from_millis(250));
    assert_eq!(d.ring(), None, "{key:?}: it closed the dialog");
    // The next one counts again.
    d.key(Key::Tab, Modifiers::NONE);
    d.key(Key::Tab, Modifiers::SHIFT);
    d.pump(Duration::from_millis(250));
    assert_eq!(d.ring(), d.focus(), "{key:?}: Tab");
}
