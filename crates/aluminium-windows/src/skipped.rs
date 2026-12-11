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
    use aluminium_core::protocol::{Prop, Rect, WidgetKind, WindowId};

    fn create(id: u64, parent: NativeParent) -> Mutation {
        Mutation::Create {
            id: WidgetId(id),
            kind: WidgetKind::Label,
            parent,
            props: Vec::new(),
        }
    }

    fn frame(id: u64) -> Mutation {
        Mutation::SetFrame {
            id: WidgetId(id),
            frame: Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        }
    }

    #[test]
    fn nothing_is_filtered_until_a_widget_is_skipped() {
        let mut skipped = SkippedWidgets::default();
        for m in [
            create(1, NativeParent::Window(WindowId(1))),
            frame(1),
            Mutation::Destroy { id: WidgetId(1) },
        ] {
            assert!(skipped.admit(&m));
        }
    }

    #[test]
    fn a_skipped_widget_and_its_content_never_reach_the_native_tree() {
        let mut skipped = SkippedWidgets::default();
        // What create_widget does for an unknown NativeParent.
        skipped.skip(WidgetId(5));

        // The core's follow-up mutations for the skipped id are dropped
        // instead of tripping the unknown-widget assertions.
        assert!(!skipped.admit(&frame(5)));
        assert!(!skipped.admit(&Mutation::SetProp {
            id: WidgetId(5),
            prop: Prop::Enabled(false),
        }));
        assert!(!skipped.admit(&Mutation::SetScrollContentSize {
            id: WidgetId(5),
            width: 1.0,
            height: 1.0,
        }));

        // Children of its content area are skipped transitively, but
        // unrelated widgets pass through.
        assert!(!skipped.admit(&create(6, NativeParent::ScrollContent(WidgetId(5)))));
        assert!(!skipped.admit(&create(7, NativeParent::SurfaceContent(WidgetId(6)))));
        assert!(!skipped.admit(&frame(7)));
        assert!(skipped.admit(&create(8, NativeParent::Window(WindowId(1)))));
        assert!(skipped.admit(&frame(8)));
        assert_eq!(skipped.len(), 3);

        // Leaf-first destroys forget each id, and the native tree only sees
        // the destroy for the widget it actually created.
        for id in [7, 6, 5] {
            assert!(!skipped.admit(&Mutation::Destroy { id: WidgetId(id) }));
        }
        assert!(skipped.admit(&Mutation::Destroy { id: WidgetId(8) }));
        assert_eq!(skipped.len(), 0);

        // Once forgotten, an id is no longer filtered.
        assert!(skipped.admit(&frame(5)));
    }
}
