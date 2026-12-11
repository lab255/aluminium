//! Widgets the Win32 backend declined to create.
//!
//! Win32 child windows need a parent HWND, so a `Create` under a
//! `NativeParent` variant this backend does not know creates nothing. The
//! core still sends the `SetFrame`, `SetProp`, `SetScrollContentSize` and
//! `Destroy` for that id, and `Create`s under its content area. Those would
//! otherwise hit the backend's unknown-widget assertions, so they are
//! filtered here before dispatch.
//!
//! The filter does not depend on the `windows` crate, so it is unit-tested
//! on every host.

use std::collections::HashSet;

use aluminium_core::protocol::{Mutation, NativeParent, WidgetId};

#[derive(Default)]
pub(crate) struct SkippedWidgets {
    ids: HashSet<WidgetId>,
}

impl SkippedWidgets {
    /// Record that `id` was not created natively.
    pub(crate) fn skip(&mut self, id: WidgetId) {
        self.ids.insert(id);
    }

    /// Decide whether `mutation` should reach the native tree, updating the
    /// record as a side effect. Returns `false` for any mutation addressed to
    /// a skipped widget. A `Create` whose parent is a skipped widget's content
    /// area is skipped too, and a skipped widget's `Destroy` forgets it.
    pub(crate) fn admit(&mut self, mutation: &Mutation) -> bool {
        if self.ids.is_empty() {
            return true;
        }
        match mutation {
            Mutation::Create { id, parent, .. } => {
                let skipped_parent = match parent {
                    NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => {
                        self.ids.contains(p)
                    }
                    _ => false,
                };
                if skipped_parent {
                    self.ids.insert(*id);
                }
                !skipped_parent
            }
            Mutation::SetProp { id, .. }
            | Mutation::SetFrame { id, .. }
            | Mutation::SetScrollContentSize { id, .. } => !self.ids.contains(id),
            Mutation::Destroy { id } => !self.ids.remove(id),
            _ => true,
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.ids.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::protocol::WidgetKind;
    use aluminium_core::{
        signal, App, Button, Column, Event, Scroll, Surface, Text, UiCore, Window, WindowId,
    };

    // Mutations come from a real core rather than literals, and patterns
    // use `..`, so new fields on protocol variants cannot break this test.

    /// A window holding `Scroll > Surface > Text("deep")` next to an
    /// unrelated `Button("sibling")`. Clicking the button changes the deep
    /// label's text reactively, so the core sends it a `SetProp`.
    fn core() -> UiCore {
        UiCore::new(App::new().window(Window::new("t", || {
            let bumped = signal(false);
            Column::new()
                .child(Scroll::new(Surface::new().child(Text::dynamic(
                    move || if bumped.get() { "deeper" } else { "deep" }.to_string(),
                ))))
                .child(Button::new("sibling").on_click(move || bumped.set(true)))
                .into()
        })))
    }

    fn target(m: &Mutation) -> Option<WidgetId> {
        match m {
            Mutation::Create { id, .. }
            | Mutation::SetProp { id, .. }
            | Mutation::SetFrame { id, .. }
            | Mutation::SetScrollContentSize { id, .. }
            | Mutation::Destroy { id, .. } => Some(*id),
            _ => None,
        }
    }

    fn created(batch: &[Mutation], kind: WidgetKind) -> WidgetId {
        batch
            .iter()
            .find_map(|m| match m {
                Mutation::Create { id, kind: k, .. } if *k == kind => Some(*id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {kind:?} created"))
    }

    fn label(batch: &[Mutation], text: &str) -> WidgetId {
        batch
            .iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. }
                    if props.contains(&aluminium_core::Prop::Text(text.into())) =>
                {
                    Some(*id)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no label {text:?} created"))
    }

    #[test]
    fn nothing_is_filtered_until_a_widget_is_skipped() {
        let core = core();
        let mut skipped = SkippedWidgets::default();
        let init = core.init();
        assert!(init.iter().all(|m| skipped.admit(m)));
        let close = core.handle_event(Event::WindowCloseRequested {
            window: WindowId(1),
        });
        assert!(close.iter().any(|m| matches!(m, Mutation::Destroy { .. })));
        assert!(close.iter().all(|m| skipped.admit(m)));
    }

    #[test]
    fn a_skipped_widget_and_its_content_never_reach_the_native_tree() {
        let core = core();
        let init = core.init();
        let scroll = created(&init, WidgetKind::Scroll);
        let surface = created(&init, WidgetKind::Surface);
        let deep = label(&init, "deep");
        let sibling = label(&init, "sibling");
        let hidden = [scroll, surface, deep];

        // Replay the batch the way apply_batch does, with the Scroll's
        // Create standing in for one under an unknown NativeParent:
        // create_widget records it as skipped.
        let mut skipped = SkippedWidgets::default();
        let mut native = Vec::new();
        for m in &init {
            if !skipped.admit(m) {
                continue;
            }
            if target(m) == Some(scroll) && matches!(m, Mutation::Create { .. }) {
                skipped.skip(scroll);
                continue;
            }
            native.push(m.clone());
        }

        // Nothing addressed to the skipped Scroll, or to the Surface and
        // label under its content area, reaches the native tree; the
        // unrelated sibling and the window still do.
        assert!(native
            .iter()
            .all(|m| !target(m).is_some_and(|id| hidden.contains(&id))));
        assert!(native
            .iter()
            .any(|m| matches!(m, Mutation::CreateWindow { .. })));
        assert!(native
            .iter()
            .any(|m| matches!(m, Mutation::Create { id, .. } if *id == sibling)));
        assert!(native
            .iter()
            .any(|m| matches!(m, Mutation::SetFrame { id, .. } if *id == sibling)));
        assert_eq!(skipped.len(), 3);

        // A reactive update to the skipped label reaches the backend as a
        // SetProp, which the filter drops.
        let update = core.handle_event(Event::Clicked { id: sibling });
        assert!(
            update
                .iter()
                .any(|m| matches!(m, Mutation::SetProp { id, .. } if *id == deep)),
            "the core sends the hidden label its new text"
        );
        for m in &update {
            if target(m).is_some_and(|id| hidden.contains(&id)) {
                assert!(!skipped.admit(m), "{m:?} must not reach the native tree");
            } else {
                assert!(skipped.admit(m));
            }
        }

        // Leaf-first destroys forget every skipped id, and only the
        // sibling's destroy reaches the native tree.
        let close = core.handle_event(Event::WindowCloseRequested {
            window: WindowId(1),
        });
        let destroys: Vec<_> = close
            .iter()
            .filter(|m| matches!(m, Mutation::Destroy { .. }))
            .filter(|m| skipped.admit(m))
            .filter_map(target)
            .collect();
        assert_eq!(destroys, vec![sibling]);
        assert_eq!(skipped.len(), 0);
    }
}
