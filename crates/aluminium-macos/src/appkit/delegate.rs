//! The Objective-C delegate: every control action, text notification,
//! window callback and application callback lands here and becomes a
//! protocol event.

use std::rc::{Rc, Weak};

use aluminium_core::protocol::{clamp_to_range, Event};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{
    define_class, msg_send, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSControlStateValueOn,
    NSControlTextEditingDelegate, NSMenu, NSMenuItem, NSMenuItemValidation, NSSecureTextField,
    NSStepper, NSTextDelegate, NSTextField, NSTextFieldDelegate, NSTextView, NSTextViewDelegate,
    NSView, NSWindow, NSWindowDelegate,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSUndoManager};

use super::app::Shared;
use super::text::{AluTextView, Settled};
use super::toolbar::ToolbarDelegate;
use super::widget::{NativeWidget, WidgetEntry};

/// The number `field` holds as typed, within the range of `stepper`; `None`
/// if it is none.
fn typed_number(field: &NSTextField, stepper: &NSStepper) -> Option<f64> {
    let typed = field.stringValue().to_string().trim().parse::<f64>().ok()?;
    // "inf" and "NaN" parse as `f64` but are not numbers a spin box can hold.
    let typed = typed.is_finite().then_some(typed)?;
    let (min, max) = (stepper.minValue(), stepper.maxValue());
    Some(clamp_to_range(typed, min, max))
}

pub(super) struct DelegateIvars {
    /// Weak, because the strong edge already runs `run` -> [`Shared`] ->
    /// `State.delegate` -> [`AluDelegate`]; a strong reference here would
    /// close an `Rc` cycle and leak the core after `run` returns. Every
    /// callback upgrades or returns.
    shared: Weak<Shared>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `AluDelegate` has no
    // `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumDelegate"]
    #[ivars = DelegateIvars]
    /// The single Objective-C object receiving all control actions, text
    /// notifications, and window delegate callbacks.
    pub(super) struct AluDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for AluDelegate {}

    impl AluDelegate {

        // Shared action for every control; dispatched by widget kind.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluAction:))]
        fn alu_action(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            if shared.refuse_action(sender) {
                if !super::pickers::put_back(sender) {
                    shared.restore_control_value(sender);
                }
                return;
            }
            let event = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = sender as *const AnyObject as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(entry) = st.widgets.get(&id) else {
                    return;
                };
                match &entry.widget {
                    NativeWidget::Button(_) => Event::Clicked { id },
                    NativeWidget::Checkbox(button) => Event::Toggled {
                        id,
                        value: button.state() == NSControlStateValueOn,
                    },
                    NativeWidget::Switch(switch) => Event::Toggled {
                        id,
                        value: switch.state() == NSControlStateValueOn,
                    },
                    NativeWidget::Slider(slider) => match slider.settle() {
                        Some(value) => Event::ValueChanged { id, value },
                        None => return, // still on the step it was on
                    },
                    // A text field's action fires on Enter.
                    NativeWidget::TextInput(_) | NativeWidget::SecureInput(_) => Event::Submitted { id },
                    NativeWidget::Select(popup) => {
                        let index = popup.indexOfSelectedItem();
                        if index < 0 {
                            return; // empty popup; nothing was picked
                        }
                        Event::SelectionChanged {
                            id,
                            index: index as usize,
                        }
                    }
                    widget => match super::pickers::action(widget) {
                        Some(event) => event,
                        None => return,
                    },
                }
            };
            shared.dispatch(event);
        }

        // A row click in a radio group. Row buttons come and go with
        // `Items`, so they are never in `widget_by_ptr`; the sender is
        // resolved through its superview — the group's dedicated
        // container, which is registered.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluRadio:))]
        fn alu_radio(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            // SAFETY: every `aluRadio:` sender is a radio `NSButton`, hence
            // an `NSView`; `superview` returns `NSView *` or nil.
            let superview: Option<Retained<NSView>> = unsafe { msg_send![sender, superview] };
            let Some(superview) = superview else {
                return;
            };
            let picked = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&superview) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(WidgetEntry {
                    widget: NativeWidget::RadioGroup { buttons, selected, .. },
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                let sender_ptr = sender as *const AnyObject as usize;
                let Some(index) = buttons
                    .iter()
                    .position(|button| Retained::as_ptr(button) as usize == sender_ptr)
                else {
                    return;
                };
                (id, index, *selected, buttons.clone())
            };
            let (id, index, selected, buttons) = picked;
            if shared.refuse_action(sender) {
                super::choice::reflect_radio_selection(&buttons, selected);
                return;
            }
            // Owner-managed selection: record and reflect the pick
            // explicitly rather than relying on AppKit's same-superview
            // auto-grouping. Programmatic `setState` fires no actions.
            {
                let mut st = shared.state.borrow_mut();
                if let Some(WidgetEntry {
                    widget: NativeWidget::RadioGroup { selected, .. },
                    ..
                }) = st.widgets.get_mut(&id)
                {
                    *selected = index;
                }
            }
            super::choice::reflect_radio_selection(&buttons, index);
            shared.dispatch(Event::SelectionChanged { id, index });
        }

        // An arrow click on a number input's stepper. AppKit has already
        // stepped `doubleValue` from the last committed number, clamped to
        // the range. A number that is typed and not committed yet comes
        // first, and is what the click steps from. Nothing is emitted at the
        // end of the range.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluStep:))]
        fn alu_step(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let refused = shared.refuse_action(sender);
            let (id, up, typed) = {
                let st = shared.state.borrow();
                if st.applying {
                    return;
                }
                let ptr = sender as *const AnyObject as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(NativeWidget::NumberInput {
                    field,
                    stepper,
                    value,
                    ..
                }) = st.widgets.get(&id).map(|entry| &entry.widget)
                else {
                    return;
                };
                let stepped = stepper.doubleValue();
                // (At an end, the arrow that changes nothing is the one that
                // leads out.)
                let up = stepped > *value || stepped == *value && stepped >= stepper.maxValue();
                stepper.setDoubleValue(*value);
                if refused {
                    return;
                }
                let typed = typed_number(field, stepper).filter(|typed| typed != value);
                (id, up, typed)
            };
            if let Some(value) = typed {
                shared.set_committed_number(id, value);
                shared.dispatch(Event::ValueChanged { id, value });
                // The app's answer may have taken the control away.
                if shared.refuse_action(sender) {
                    return;
                }
            }
            let stepped = {
                let st = shared.state.borrow();
                let Some(NativeWidget::NumberInput { stepper, value, .. }) =
                    st.widgets.get(&id).map(|entry| &entry.widget)
                else {
                    return;
                };
                if !stepper.isEnabled() {
                    return;
                }
                let step = stepper.increment();
                let to = if up { *value + step } else { *value - step };
                let to = clamp_to_range(to, stepper.minValue(), stepper.maxValue());
                (to != *value).then_some(to)
            };
            if let Some(value) = stepped {
                shared.set_committed_number(id, value);
                shared.dispatch(Event::ValueChanged { id, value });
            }
        }

        /// The system's fonts changed (installed fonts, or the
        /// accessibility display options that scale them): control
        /// metrics are measured again.
        #[unsafe(method(aluSystemFontsChanged:))]
        fn alu_system_fonts_changed(&self, _notification: &NSNotification) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                if let Some(metrics) = &shared.metrics {
                    metrics.cache.clear();
                }
                for measurer in &shared.text_measurers {
                    measurer.clear();
                }
            }
        }

        #[unsafe(method(aluTimer:))]
        fn alu_timer(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else { return };
            let id = {
                let st = shared.state.borrow();
                if st.applying || st.timers_held { return; }
                st.timer_by_ptr
                    .get(&(sender as *const AnyObject as usize))
                    .copied()
            };
            if let Some(id) = id {
                shared.dispatch(Event::Tick { id });
            }
        }

        // An app menu item that reports actions was chosen, from the bar
        // or from a context menu (reported once that menu has closed).
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluMenuItem:))]
        fn alu_menu_item(&self, sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            if shared.state.borrow().applying {
                return;
            }
            match shared.menu_item_id(sender) {
                Some((id, Some(opening))) => shared.context_item_chosen(id, opening),
                Some((id, None)) => shared.menu_bar_item_chosen(id),
                None => {}
            }
        }

        // The clip view of a scroll view moved or changed size
        // (`row_step.rs`).
        #[unsafe(method(aluClipChanged:))]
        fn alu_clip_changed(&self, _notification: &NSNotification) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.run_row_step_outside_batch();
            }
        }

        // Any menu of the process came on screen, or closed
        // (`menu_tracking.rs`).
        #[unsafe(method(aluMenuOpened:))]
        fn alu_menu_opened(&self, notification: &NSNotification) {
            if let Some((shared, menu)) = self.tracked_menu(notification) {
                shared.menu_opened(&menu);
            }
        }

        #[unsafe(method(aluMenuClosed:))]
        fn alu_menu_closed(&self, notification: &NSNotification) {
            if let Some((shared, menu)) = self.tracked_menu(notification) {
                shared.menu_closed(&menu);
            }
        }

        // Quit menu item: ask the core to close every window; it responds
        // with `CloseWindow`s and a final `Quit`.
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluActiveChanged:))]
        fn alu_active_changed(&self, _notification: &NSNotification) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.level_notices();
            }
        }

        #[unsafe(method(aluQuit:))]
        fn alu_quit(&self, _sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            shared.request_app_quit();
        }
    }

    // SAFETY: `NSMenuItemValidation` has no safety requirements.
    unsafe impl NSMenuItemValidation for AluDelegate {
        // AppKit asks before showing an item that targets the delegate, and
        // before performing its key equivalent: the model's `enabled`.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            self.ivars()
                .shared
                .upgrade()
                .is_some_and(|shared| shared.menu_item_enabled(item))
        }
    }

    // SAFETY: `NSControlTextEditingDelegate` has no safety requirements.
    unsafe impl NSControlTextEditingDelegate for AluDelegate {
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let Some(object) = notification.object() else {
                return;
            };
            // An edit no text view was asked about (a secure field's
            // editor, an assistive app setting a field's value).
            if shared.refuse_action(&object) {
                shared.restore_text(&object);
                return;
            }
            let event = {
                let mut st = shared.state.borrow_mut();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&object) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(entry) = st.widgets.get_mut(&id) else {
                    return;
                };
                // Inside an input-method call the call reports the edit,
                // once, when it returns. Otherwise the edit reports the
                // field's current text, which also resynchronizes the core
                // after a held `Text` (dropped by the commit).
                if super::text::defer_edit(id) {
                    return;
                }
                if !matches!(entry.widget, NativeWidget::TextInput(_) | NativeWidget::SecureInput(_)) {
                    return;
                }
                let settled = super::text::settle_composition(entry);
                let Some(text) = super::text::native_text(&entry.widget) else {
                    return;
                };
                super::text::edit_event(id, text, settled, false)
            };
            shared.dispatch(event);
        }

        // A number input's typed-edit commit: Enter and focus loss both
        // end the field's editing session and land here. Parseable text is
        // clamped to the range and emitted; unparsable text reverts the
        // display to the last committed value and emits nothing. A commit
        // that lands on the current value (out-of-range typing clamping
        // back to it, or a blur with no real edit) only normalizes the
        // display — an unchanged value is not a change. `TextInput` fields
        // also end editing through here; they fall through the widget
        // match, keeping `Submitted` (their action) the only Enter signal.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidEndEditing:))]
        fn control_text_did_end_editing(&self, notification: &NSNotification) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let Some(object) = notification.object() else {
                return;
            };
            let committed = {
                let mut st = shared.state.borrow_mut();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&object) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                // Ending the edit commits any composition (the field editor
                // has settled it already; a secure field's own editor has
                // not). A held `Text` is dropped and the core told what the
                // field holds.
                // Inside an input-method call, the call settles it.
                let settled = if super::text::in_input_call(id) {
                    None
                } else {
                    st.widgets
                        .get_mut(&id)
                        .and_then(super::text::settle_composition)
                };
                if settled == Some(Settled::Discarded) {
                    let text = st.widgets.get(&id).and_then(|entry| super::text::native_text(&entry.widget));
                    drop(st);
                    if let Some(text) = text {
                        shared.dispatch(super::text::edit_event(id, text, settled, false));
                    }
                    return;
                }
                let Some(WidgetEntry {
                    widget:
                        NativeWidget::NumberInput {
                            field,
                            stepper,
                            value,
                            ..
                        },
                    ..
                }) = st.widgets.get(&id)
                else {
                    return;
                };
                match typed_number(field, stepper) {
                    Some(new) => (id, new, new != *value),
                    None => (id, *value, false), // revert, silently
                }
            };
            let (id, value, emit) = committed;
            shared.set_committed_number(id, value);
            if emit {
                shared.dispatch(Event::ValueChanged { id, value });
            }
        }
    }

    // SAFETY: `NSTextFieldDelegate` has no safety requirements.
    unsafe impl NSTextFieldDelegate for AluDelegate {}

    // SAFETY: `NSTextDelegate` has no safety requirements.
    unsafe impl NSTextDelegate for AluDelegate {
        // The text-area counterpart of `controlTextDidChange:` — a text
        // view is not a control, so edits arrive through the plain text
        // delegate instead. The notification object is the inner
        // `NSTextView`, which is what `widget_by_ptr` registers.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, notification: &NSNotification) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let Some(object) = notification.object() else {
                return;
            };
            let area = object.downcast_ref::<AluTextView>();
            if area.is_some_and(AluTextView::in_history) {
                return;
            }
            let event = {
                let mut st = shared.state.borrow_mut();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&object) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                let Some(entry) = st.widgets.get_mut(&id) else {
                    return;
                };
                if super::text::defer_edit(id) {
                    return;
                }
                if !matches!(entry.widget, NativeWidget::TextArea { .. }) {
                    return;
                }
                let settled = super::text::settle_composition(entry);
                let Some(text) = super::text::native_text(&entry.widget) else {
                    return;
                };
                super::text::edit_event(id, text, settled, false)
            };
            shared.dispatch(event);
        }

        // Ending a text area's edit ends any composition; settle a `Text`
        // that waited for it (see `text::settle_composition`).
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(textDidEndEditing:))]
        fn text_did_end_editing(&self, notification: &NSNotification) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let Some(object) = notification.object() else {
                return;
            };
            let resync = {
                let mut st = shared.state.borrow_mut();
                if st.applying {
                    return;
                }
                let ptr = Retained::as_ptr(&object) as usize;
                let Some(&id) = st.widget_by_ptr.get(&ptr) else {
                    return;
                };
                if super::text::in_input_call(id) {
                    return;
                }
                st.widgets.get_mut(&id).and_then(|entry| {
                    match super::text::settle_composition(entry) {
                        settled @ Some(Settled::Discarded) => super::text::native_text(&entry.widget)
                            .map(|text| super::text::edit_event(id, text, settled, false)),
                        None => None,
                    }
                })
            };
            if let Some(event) = resync {
                shared.dispatch(event);
            }
        }
    }

    // SAFETY: `NSTextViewDelegate` has no safety requirements.
    unsafe impl NSTextViewDelegate for AluDelegate {
        // SAFETY: the signature matches the protocol method; the manager is
        // returned autoreleased.
        #[unsafe(method_id(undoManagerForTextView:))]
        fn undo_manager_for(&self, view: &NSTextView) -> Option<Retained<NSUndoManager>> {
            view.downcast_ref::<AluTextView>()
                .and_then(AluTextView::history)
        }
    }

    // SAFETY: `NSWindowDelegate` has no safety requirements.
    unsafe impl NSWindowDelegate for AluDelegate {
        // Text and number inputs edit in an `AluTextView`, which sees the
        // input method end a composition (see `text::AluTextView`).
        // SAFETY: the signature matches the protocol method; the editor is
        // returned autoreleased.
        #[unsafe(method(windowWillReturnFieldEditor:toObject:))]
        fn window_will_return_field_editor(
            &self,
            sender: &NSWindow,
            client: Option<&AnyObject>,
        ) -> *mut NSTextView {
            self.field_editor_for(sender, client)
                .map_or(std::ptr::null_mut(), Retained::autorelease_return)
        }

        // Contract: report the request and let the core decide; never close
        // the window ourselves. When the core answers with `CloseWindow`,
        // the window is already closed by the time the dispatch returns;
        // say YES then, because `performClose:` (Cmd+W) plays the alert
        // sound when the delegate says NO. AppKit's own `close` on the
        // already-closed window is a no-op, and the delegate is detached
        // by then, so nothing calls back. Otherwise (the core kept the
        // window open) say NO.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, sender: &NSWindow) -> bool {
            let Some(shared) = self.ivars().shared.upgrade() else {
                // The macro converts only the tail expression to `Bool`.
                return false.into();
            };
            let id = {
                let st = shared.state.borrow();
                let ptr = sender as *const NSWindow as usize;
                if st.applying {
                    None
                } else {
                    st.window_by_ptr.get(&ptr).copied()
                }
            };
            let Some(window) = id else {
                return false.into();
            };
            if shared.refuse_input(Some(sender.retain())) {
                return false.into();
            }
            // Closing drops the controller's reference to the window; keep
            // it alive until AppKit is done with it.
            let _alive = sender.retain();
            shared.dispatch(Event::WindowCloseRequested { window });
            let closed = !shared.state.borrow().windows.contains_key(&window);
            closed
        }

        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, notification: &NSNotification) {
            self.notify_resized(notification);
        }

        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowDidEndLiveResize:))]
        fn window_did_end_live_resize(&self, notification: &NSNotification) {
            self.notify_resized(notification);
        }

        // Full screen hides the title bar: the insets change.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowDidEnterFullScreen:))]
        fn window_did_enter_full_screen(&self, _notification: &NSNotification) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.report_chrome();
            }
        }

        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(windowDidExitFullScreen:))]
        fn window_did_exit_full_screen(&self, _notification: &NSNotification) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.report_chrome();
            }
        }
    }

    // SAFETY: `NSApplicationDelegate` has no safety requirements.
    unsafe impl NSApplicationDelegate for AluDelegate {
        // Dock "Quit", logout, restart, and quit Apple events arrive as
        // `terminate:` rather than the menu item's `aluQuit:`. Route them
        // through the core exactly like Cmd-Q: it closes every window and,
        // with the last one gone, quits. Then answer `TerminateNow`, and
        // AppKit finishes terminating the process. Answering
        // `TerminateCancel` would tell logout and restart that the app
        // refused to quit, cancelling them. The cost is that `Backend::run`
        // does not return in this case: AppKit exits the process, as for
        // every Mac app. Only a window the core kept open is a real
        // refusal, and only that answers `TerminateCancel`.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: &NSApplication,
        ) -> NSApplicationTerminateReply {
            let Some(shared) = self.ivars().shared.upgrade() else {
                // The controller is gone, so `run` has already returned;
                // nothing is left to shut down in order.
                return NSApplicationTerminateReply::TerminateNow;
            };
            // With no window left open the app agreed, even when its policy
            // kept the core running without windows: `request_app_quit`
            // then asks the core to quit. Only a window the core kept open
            // is a refusal.
            if shared.request_app_quit() {
                NSApplicationTerminateReply::TerminateNow
            } else {
                NSApplicationTerminateReply::TerminateCancel
            }
        }

        // A click on the Dock icon, or the app launched again while it
        // runs: report `Reopen`. Answering YES keeps AppKit's own part
        // (deminiaturizing a minimized window); the app's `on_reopen` does
        // the rest, such as opening a window when none is visible.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn application_should_handle_reopen(
            &self,
            _sender: &NSApplication,
            has_visible_windows: bool,
        ) -> bool {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.dispatch(Event::Reopen { has_visible_windows });
            }
            true
        }

        // Zero windows is a running state: the core, not AppKit, decides
        // when the app quits after its last window closes.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn application_should_terminate_after_last_window_closed(
            &self,
            _sender: &NSApplication,
        ) -> bool {
            false
        }
    }
);

impl AluDelegate {
    /// The field editor for `client` in `window`: the window's
    /// [`AluTextView`] for this backend's text and number fields, or `None`
    /// (AppKit's default) for anything else. A secure field needs AppKit's
    /// secure editor.
    ///
    /// AppKit asks for it from inside calls the backend makes with the
    /// state borrowed, so this reads only the editors' own map.
    fn field_editor_for(
        &self,
        window: &NSWindow,
        client: Option<&AnyObject>,
    ) -> Option<Retained<NSTextView>> {
        let shared = self.ivars().shared.upgrade()?;
        let field = client?.downcast_ref::<NSTextField>()?;
        if field.isKindOfClass(NSSecureTextField::class()) {
            return None;
        }
        // This backend's fields have this object as their delegate, and its
        // toolbars' search fields their toolbar's.
        let delegate = field.delegate()?;
        let ours = std::ptr::eq(
            Retained::as_ptr(&delegate).cast::<u8>(),
            (self as *const Self).cast::<u8>(),
        );
        let delegate: &AnyObject = (*delegate).as_ref();
        if !ours && delegate.downcast_ref::<ToolbarDelegate>().is_none() {
            return None;
        }
        let editor = shared
            .field_editors
            .borrow_mut()
            .entry(window as *const NSWindow as usize)
            .or_insert_with(|| {
                let editor = AluTextView::new(self.mtm(), Rc::downgrade(&shared));
                editor.setFieldEditor(true);
                editor
            })
            .clone();
        Some(editor.into_super())
    }

    pub(super) fn new(mtm: MainThreadMarker, shared: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { shared });
        // SAFETY: `NSObject`'s `init` called on an allocated instance with
        // initialized ivars.
        unsafe { msg_send![super(this), init] }
    }

    /// The menu a tracking notification is about, and the backend.
    fn tracked_menu(
        &self,
        notification: &NSNotification,
    ) -> Option<(Rc<Shared>, Retained<NSMenu>)> {
        let shared = self.ivars().shared.upgrade()?;
        let menu = notification.object()?.downcast::<NSMenu>().ok()?;
        Some((shared, menu))
    }

    /// Deliver `WindowResized` with the window's current content-area size.
    fn notify_resized(&self, notification: &NSNotification) {
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        let Some(object) = notification.object() else {
            return;
        };
        let Ok(window) = object.downcast::<NSWindow>() else {
            return;
        };
        let event = {
            let st = shared.state.borrow();
            if st.applying {
                return;
            }
            let ptr = Retained::as_ptr(&window) as usize;
            let Some(&id) = st.window_by_ptr.get(&ptr) else {
                return;
            };
            let content = super::window::content_size(&window);
            Event::WindowResized {
                window: id,
                width: content.width as f32,
                height: content.height as f32,
            }
        };
        shared.dispatch(event);
        // A resize can change what the title bar covers (a toolbar that
        // wraps, full screen).
        shared.report_chrome();
    }
}
