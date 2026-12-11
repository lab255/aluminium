//! Keyboard focus: the key-view loop.
//!
//! Tab moves through a window's controls in document order, the order of
//! siblings in the widget tree (see the contract's [Sibling order]). AppKit
//! can work a loop out by itself from the views' positions
//! (`autorecalculatesKeyViewLoop`), but that order is geometric, not the
//! document's: a form whose rows were reordered, or laid out right to
//! left, would tab in the wrong order. So the loop is linked explicitly
//! with `nextKeyView`, walking the native tree in subview order — which
//! `create_widget` and `reorder_widget` keep equal to document order —
//! after every batch that adds, removes or reorders widgets.
//!
//! Every view that can ever take focus is linked, whether or not it can
//! right now: AppKit's `nextValidKeyView` skips hidden and disabled views,
//! and buttons when Full Keyboard Access is off, as it does in any window.
//!
//! [Sibling order]: https://github.com/eliotlim/aluminium/blob/main/docs/BACKEND_CONTRACT.md#sibling-order

use std::collections::HashMap;
use std::rc::Rc;

use aluminium_core::protocol::WidgetId;
use objc2::rc::Retained;
use objc2::Message;
use objc2_app_kit::NSView;

use super::app::Shared;
use super::widget::{NativeWidget, WidgetEntry};

/// The views of a widget that Tab stops on, in order.
pub(super) fn key_views(entry: &WidgetEntry) -> Vec<Retained<NSView>> {
    match &entry.widget {
        NativeWidget::Button(button) | NativeWidget::Checkbox(button) => {
            vec![button.retain().into_super().into_super()]
        }
        NativeWidget::TextInput(field) => vec![field.retain().into_super().into_super()],
        NativeWidget::SecureInput(field) => {
            vec![field.retain().into_super().into_super().into_super()]
        }
        NativeWidget::Slider(slider) => vec![slider.retain().into_super().into_super()],
        NativeWidget::Select(popup) => {
            vec![popup.retain().into_super().into_super().into_super()]
        }
        NativeWidget::Switch(switch) => vec![switch.retain().into_super().into_super()],
        NativeWidget::TextArea { text, .. } => vec![text.retain().into_super().into_super()],
        NativeWidget::RadioGroup { buttons, .. } => buttons
            .iter()
            .map(|b| b.retain().into_super().into_super())
            .collect(),
        NativeWidget::NumberInput { field, stepper, .. } => vec![
            field.retain().into_super().into_super(),
            stepper.retain().into_super().into_super(),
        ],
        NativeWidget::Surface(surface) => vec![surface.retain().into_super()],
        NativeWidget::Label(_)
        | NativeWidget::Scroll { .. }
        | NativeWidget::Image(_)
        | NativeWidget::ProgressBar(_)
        | NativeWidget::Divider(_)
        | NativeWidget::Placeholder(_) => Vec::new(),
    }
}

/// The view a container widget's children are placed in.
fn children_view(entry: &WidgetEntry) -> Option<Retained<NSView>> {
    match &entry.widget {
        NativeWidget::Scroll { content, .. } => Some(content.retain().into_super()),
        NativeWidget::Surface(surface) => Some(surface.content().into_super()),
        _ => None,
    }
}

impl Shared {
    /// Link every window's key-view loop in document order (see the module
    /// docs).
    pub(super) fn rebuild_key_loops(self: &Rc<Self>) {
        let windows = {
            let st = self.state.borrow();
            st.windows
                .values()
                .map(|w| (w.window.clone(), w.root.retain().into_super()))
                .collect::<Vec<_>>()
        };
        for (window, root) in windows {
            let order = {
                let st = self.state.borrow();
                let by_view: HashMap<usize, WidgetId> = st
                    .widgets
                    .iter()
                    .map(|(&id, entry)| (entry.view() as *const NSView as usize, id))
                    .collect();
                let mut order = Vec::new();
                collect(&root, &by_view, &st.widgets, &mut order);
                order
            };
            window.setAutorecalculatesKeyViewLoop(false);
            // SAFETY: `nextKeyView` does not retain its target. Every view
            // linked is in this window's tree now, and a view leaving it
            // is unlinked by AppKit as it deallocates (and relinked here
            // after the batch that removed it).
            unsafe {
                for (i, view) in order.iter().enumerate() {
                    view.setNextKeyView(Some(&order[(i + 1) % order.len()]));
                }
                // From the window itself (nothing focused), Tab starts at
                // the first control.
                root.setNextKeyView(order.first().map(|v| &**v));
            }
            window.setInitialFirstResponder(order.first().map(|v| &**v));
        }
    }
}

/// Append the key views under `parent`, depth first in subview order.
fn collect(
    parent: &NSView,
    by_view: &HashMap<usize, WidgetId>,
    widgets: &HashMap<WidgetId, WidgetEntry>,
    out: &mut Vec<Retained<NSView>>,
) {
    for view in parent.subviews().iter() {
        match by_view.get(&(&*view as *const NSView as usize)) {
            Some(id) => {
                let entry = &widgets[id];
                out.extend(key_views(entry));
                if let Some(children) = children_view(entry) {
                    collect(&children, by_view, widgets, out);
                }
            }
            // Not a widget: a surface's effect view, say. Look inside.
            None => collect(&view, by_view, widgets, out),
        }
    }
}
