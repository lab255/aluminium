//! Locators name what is on screen.

use aluminium_core::components::shell::{
    tags, NavigationSplit, Sidebar, SidebarItem, SidebarSection,
};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::{PointerButton, WindowId};
use aluminium_testkit::headless::tree_of;
use aluminium_testkit::Locator;

/// Review of #57 batch 2: while a collapsed sidebar's overlay is open its
/// rows exist twice; a test id locates the row on screen, not the hidden
/// pane's copy (which it still finds while the overlay is closed).
#[test]
fn a_test_id_locates_the_shown_copy() {
    let current = signal(Some("inbox"));
    let app = App::new().window(
        Window::new("Mail", move || {
            NavigationSplit::new(
                move || {
                    Sidebar::new(current)
                        .section(
                            SidebarSection::untitled()
                                .item(SidebarItem::new("inbox", "Inbox"))
                                .item(SidebarItem::new("sent", "Sent")),
                        )
                },
                || Text::new("content"),
            )
            .into()
        })
        .size(1200.0, 500.0),
    );
    let mut ui = HeadlessUi::new(app);
    let w = WindowId(1);
    ui.resize(w, 500.0, 500.0);
    let sent = Locator::TestId("nav.sent".into());
    assert!(sent.resolve(&tree_of(&ui)).is_ok(), "the hidden pane's row");
    let show = ui
        .widgets
        .keys()
        .copied()
        .find(|id| ui.core().polish_tag(*id) == Some(tags::SIDEBAR_SHOW) && !ui.is_hidden(*id))
        .expect("the Show Sidebar button");
    let f = ui.absolute_frame(show);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    ui.pointer_down(w, x, y, PointerButton::Primary);
    ui.pointer_up(w, x, y, PointerButton::Primary);
    let tree = tree_of(&ui);
    let id = sent.resolve(&tree).unwrap();
    assert!(!tree.effectively_hidden(id), "the overlay's row");
}
