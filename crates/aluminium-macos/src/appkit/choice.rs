//! Exclusive choices: `Select` and `RadioGroup`.

use aluminium_core::protocol::Prop;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{sel, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSButton, NSControlStateValueOff, NSControlStateValueOn, NSMenuItem, NSPopUpButton,
};
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString};

use super::delegate::AluDelegate;
use super::widget::{NativeWidget, WidgetEntry};
use super::window::FlippedView;
use crate::measure::system_font;

pub(super) fn create_select(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Option<Sel>,
) -> NativeWidget {
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
        false,
    );
    // SAFETY: `aluAction:` is defined on `AluDelegate` (the target), taking
    // a single object argument.
    unsafe {
        popup.setTarget(Some(target));
        popup.setAction(action);
    }
    NativeWidget::Select(popup)
}

pub(super) fn create_radio_group(mtm: MainThreadMarker, delegate: &AluDelegate) -> NativeWidget {
    // A dedicated per-group container: the window's shared
    // content view hosts unrelated widgets, so AppKit's
    // same-superview + same-action auto-grouping cannot be
    // relied on there. The rows live in their own plain view
    // and selection is managed explicitly (see `aluRadio:`).
    // Rows themselves are created when `Prop::Items` lands.
    NativeWidget::RadioGroup {
        container: FlippedView::new(mtm),
        buttons: Vec::new(),
        selected: 0,
        enabled: true,
        target: delegate.retain(),
    }
}

/// Apply a choice prop: `Items` and `Selected`. Other props do not apply.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let (font_size, weight, family, figures) =
        (entry.font_size, entry.weight, entry.family, entry.figures);
    match prop {
        Prop::Items(items) => match &mut entry.widget {
            NativeWidget::Select(popup) => {
                // Keep the selection when its index survives the new
                // list, else clamp to the last item (none while the
                // list is empty) — silently: neither the menu edits nor
                // `selectItemAtIndex:` fire the popup's action.
                let previous = popup.indexOfSelectedItem();
                popup.removeAllItems();
                if let Some(menu) = popup.menu() {
                    for title in &items {
                        // Appended as plain menu items rather than via
                        // `addItemWithTitle:`, which silently removes an
                        // existing item with an equal title and would
                        // corrupt the indices of duplicate entries.
                        // SAFETY: a nil action is valid; picks are
                        // reported through the control's target/action
                        // instead.
                        let item = unsafe {
                            NSMenuItem::initWithTitle_action_keyEquivalent(
                                NSMenuItem::alloc(popup.mtm()),
                                &NSString::from_str(title),
                                None,
                                ns_string!(""),
                            )
                        };
                        menu.addItem(&item);
                    }
                }
                let count = popup.numberOfItems();
                // `selectItemAtIndex:` treats -1 as "no selection".
                let index = if count == 0 {
                    -1
                } else {
                    previous.clamp(0, count - 1)
                };
                popup.selectItemAtIndex(index);
            }
            NativeWidget::RadioGroup {
                container,
                buttons,
                selected,
                enabled,
                target,
            } => {
                // Rebuild the rows under the same keep-or-clamp rule as
                // `Select`, applied to the owner-managed selection. The
                // whole rebuild is silent: programmatic `setState` never
                // fires an action.
                for button in buttons.drain(..) {
                    button.removeFromSuperview();
                }
                let mtm = container.mtm();
                let target: &AnyObject = target;
                let font = system_font(font_size, weight, family, figures);
                for title in &items {
                    // SAFETY: `aluRadio:` is defined on `AluDelegate`
                    // (the target), taking a single object argument.
                    let button = unsafe {
                        NSButton::radioButtonWithTitle_target_action(
                            &NSString::from_str(title),
                            Some(target),
                            Some(sel!(aluRadio:)),
                            mtm,
                        )
                    };
                    button.setFont(Some(&font));
                    button.setEnabled(*enabled);
                    container.addSubview(&button);
                    buttons.push(button);
                }
                *selected = (*selected).min(items.len().saturating_sub(1));
                reflect_radio_selection(buttons, *selected);
                super::a11y::refresh_inner(entry);
                // Sizes the new rows, then lays them out at that size.
                super::widget::apply_control_size(entry);
            }
            _ => {}
        },
        Prop::Selected(index) => match &mut entry.widget {
            NativeWidget::Select(popup) => {
                let count = popup.numberOfItems();
                if count > 0 {
                    // Clamped silently, per the contract; the core orders
                    // `Items` before `Selected` within a `Create`. Clamp in
                    // usize space: an `index` above `isize::MAX` would wrap
                    // negative under a plain cast and deselect instead.
                    popup.selectItemAtIndex(index.min((count - 1) as usize) as isize);
                }
            }
            NativeWidget::RadioGroup {
                buttons, selected, ..
            } => {
                // Same silent clamp against the owner-managed selection;
                // an empty group records index 0, as the reference does.
                *selected = index.min(buttons.len().saturating_sub(1));
                reflect_radio_selection(buttons, *selected);
            }
            _ => {}
        },
        _ => {}
    }
}

/// Turn row `selected` on and every other row off. Programmatic `setState`
/// fires no actions.
pub(super) fn reflect_radio_selection(buttons: &[Retained<NSButton>], selected: usize) {
    for (i, button) in buttons.iter().enumerate() {
        button.setState(if i == selected {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
    }
}

/// Place a radio group's rows on the core's measure model: row `i` starts at
/// `i × (row_h + RADIO_ROW_GAP)`, where `row_h` is the tallest button's
/// natural height — exactly the core's per-row height (one text line; the
/// group's vertical chrome inset is zero). Each button is centered in its
/// row on an integer offset. Rows are top-aligned: a frame taller than
/// measured leaves the slack at the bottom rather than drifting rows onto
/// fractional offsets.
pub(super) fn layout_radio_rows(buttons: &[Retained<NSButton>]) {
    let mut row_h = 0.0f64;
    for button in buttons {
        button.sizeToFit();
        row_h = row_h.max(button.frame().size.height);
    }
    let pitch = row_h + f64::from(aluminium_core::layout::RADIO_ROW_GAP);
    for (i, button) in buttons.iter().enumerate() {
        let height = button.frame().size.height;
        // The container is flipped, so row `i` spans y = i * pitch down.
        let top = pitch * i as f64;
        button.setFrameOrigin(NSPoint::new(0.0, (top + (row_h - height) / 2.0).round()));
    }
}
