//! The recorder mirrors what it advertises: toolbar search text and focus
//! (`toolbar_search_control`), with the headless reference's rules.

use aluminium_core::prelude::*;
use aluminium_core::runtime::FocusHandle;
use aluminium_core::view::{Toolbar, ToolbarItem};
use aluminium_core::WindowId;
use aluminium_testkit::RecordingTarget;

/// Review of #57 batch 2: an app whose search field starts with text (and
/// is focused) used to panic the recorder ("no model for
/// SetToolbarSearchText"). The field takes focus from the document's
/// editor, focused first.
#[test]
fn the_recorder_mirrors_toolbar_search_text_and_focus() {
    let query = signal("initial".to_string());
    let (body, find) = (FocusHandle::new(), FocusHandle::new());
    body.focus();
    find.focus();
    let (b, f) = (body.clone(), find.clone());
    let app = App::new().window(
        Window::new("Notes", move || {
            TextInput::new().test_id("body").focus_handle(&b).into()
        })
        .toolbar(move || {
            Toolbar::new().item(
                ToolbarItem::search("Search")
                    .text(move || query.get())
                    .focus_handle(&f)
                    .on_change(move |t| query.set(t)),
            )
        }),
    );
    let recorder = RecordingTarget::new(app);
    let w = WindowId(1);
    let item = recorder.mirror.toolbars[&w].items[0].id;
    assert_eq!(
        recorder
            .mirror
            .toolbar_search_text
            .get(&(w, item))
            .map(String::as_str),
        Some("initial")
    );
    assert_eq!(recorder.mirror.focused_toolbar_item.get(&w), Some(&item));
    assert_eq!(recorder.mirror.focused, None, "one focus owner");
}
