//! Structural widgets: `Scroll`, `Divider`, and the placeholder for kinds
//! this backend does not implement.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSBox, NSBoxType, NSScrollView, NSTitlePosition, NSView};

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
