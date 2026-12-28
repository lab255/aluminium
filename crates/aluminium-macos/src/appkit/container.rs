//! Structural widgets: `Scroll`, `Divider`, and the placeholder for kinds
//! this backend does not implement.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSBox, NSBoxType, NSScrollView, NSTitlePosition, NSView};

use aluminium_core::protocol::{NativeGeometry, WidgetId};

use super::widget::NativeWidget;
use super::window::FlippedView;

pub(super) fn create_scroll(mtm: MainThreadMarker) -> NativeWidget {
    let scroll = NSScrollView::new(mtm);
    scroll.setBorderType(objc2_app_kit::NSBorderType::NoBorder);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(false);
    scroll.setAutohidesScrollers(true);
    let content = FlippedView::new(mtm);
    scroll.setDocumentView(Some(&content));
    NativeWidget::Scroll { scroll, content }
}

/// The core's questions about native widgets ([`NativeGeometry`]).
pub(super) struct MacGeometry(pub(super) std::rc::Weak<super::app::Shared>);

impl NativeGeometry for MacGeometry {
    /// The clip view's bounds origin: the document view is flipped, so
    /// its `y` grows down from the content's top, as the core's does.
    fn scroll_offset(&self, scroll: WidgetId) -> Option<(f32, f32)> {
        let shared = self.0.upgrade()?;
        let st = shared.state.try_borrow().ok()?;
        match &st.widgets.get(&scroll)?.widget {
            NativeWidget::Scroll { scroll, .. } => {
                let origin = scroll.contentView().bounds().origin;
                Some((origin.x as f32, origin.y as f32))
            }
            // A table's rows' offset, less its header (`table/`, W6-G).
            NativeWidget::Table(_) => shared.table_geometry_offset(scroll),
            _ => None,
        }
    }
}

pub(super) fn create_divider(mtm: MainThreadMarker) -> NativeWidget {
    // A separator-type `NSBox` draws itself horizontal or
    // vertical from its own frame aspect, so `SetFrame` alone
    // handles orientation — including a later flip.
    let separator = NSBox::new(mtm);
    separator.setBoxType(NSBoxType::Separator);
    separator.setTitlePosition(NSTitlePosition::NoTitle);
    NativeWidget::Divider(separator)
}

pub(super) fn create_placeholder(mtm: MainThreadMarker) -> NativeWidget {
    NativeWidget::Placeholder(NSView::new(mtm))
}

impl super::app::Shared {
    /// `ScrollToVisible`: remember the widget; it is scrolled to once the
    /// whole batch is applied, so its frame is current.
    pub(super) fn queue_scroll_to_visible(&self, id: aluminium_core::protocol::WidgetId) {
        let mut st = self.state.borrow_mut();
        if st.widgets.contains_key(&id) {
            st.scroll_requests.push(id);
        } else {
            drop(st);
            super::violation(format_args!("ScrollToVisible for unknown widget {id}"));
        }
    }

    /// Scroll to each queued widget, in order: `scrollRectToVisible:` with
    /// its bounds asks every enclosing clip view, innermost first, for the
    /// least scroll that shows it, and does nothing for a widget already
    /// in view or in no scroll view.
    pub(super) fn scroll_queued_to_visible(&self) {
        let ids = std::mem::take(&mut self.state.borrow_mut().scroll_requests);
        for id in ids {
            let view = {
                let st = self.state.borrow();
                st.widgets.get(&id).map(|entry| {
                    use objc2::Message;
                    entry.view().retain()
                })
            };
            if let Some(view) = view {
                let slot = super::pickers::field_outsets(&view).slot(view.bounds());
                view.scrollRectToVisible(slot);
            }
        }
    }
}
