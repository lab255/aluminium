//! Marked text is provisional. While UIKit owns it, remember whether
//! the core sent a value, and report that at the end of composition.
use super::*;
use aluminium_core::TextEdit;
use objc2_foundation::NSRange;
use objc2_ui_kit::UITextInput;

#[derive(Default)]
pub(super) struct Edit {
    last: String,
    composing: bool,
    in_call: bool,
    discarded: bool,
}

impl WidgetEntry {
    pub(super) fn marked(&self) -> bool {
        match &self.native {
            NativeWidget::TextInput(field) | NativeWidget::NumberInput { field, .. } => {
                field.markedTextRange().is_some()
            }
            NativeWidget::TextArea(area) => area.markedTextRange().is_some(),
            _ => false,
        }
    }

    pub(super) fn hold_text(&mut self, text: &str) -> bool {
        if !matches!(
            self.native,
            NativeWidget::TextInput(_) | NativeWidget::TextArea(_)
        ) {
            return false;
        }
        if self.marked() {
            self.edit.discarded = true;
            return true;
        }
        text.clone_into(&mut self.edit.last);
        false
    }
}

impl Shared {
    pub(super) fn edited(self: &Rc<Self>, id: WidgetId) {
        self.report_edit(id, false);
    }

    fn report_edit(self: &Rc<Self>, id: WidgetId, clearing_mark: bool) {
        let edit = {
            // Programmatic changes (including a font change) can call
            // unmarkText synchronously. They are not user edits.
            let Ok(mut widgets) = self.widgets.try_borrow_mut() else {
                return;
            };
            let Some(entry) = widgets.get_mut(&id.0) else {
                return;
            };
            if entry.edit.in_call {
                return;
            }
            let text = match &entry.native {
                NativeWidget::TextInput(field) => {
                    field.text().map(|s| s.to_string()).unwrap_or_default()
                }
                NativeWidget::TextArea(area) => area.text().to_string(),
                _ => return,
            };
            let composing = entry.marked();
            let e = &mut entry.edit;
            if e.last == text && composing == e.composing {
                return;
            }
            let mut edit = TextEdit::new(id, &text).composing(composing);
            if !composing {
                edit = edit
                    .cancelled(e.composing && clearing_mark)
                    .discarded_text(std::mem::take(&mut e.discarded));
            }
            e.composing = composing;
            e.last = text;
            edit
        };
        self.dispatch(Event::TextEdited(edit));
    }
}

// UIKit can nest calls and send change notifications before the
// outer call has settled the marked range. Report only its final state.
// Clearing the mark via setMarkedText cancels. Both insertText and
// unmarkText commit, even when reconverting to the original text.
fn input_call(view: &UIView, setting_mark: bool, perform: impl FnOnce()) {
    let outer = RUNNING.get().and_then(|state| {
        let id = state.widget_for(view)?;
        let mut widgets = state.widgets.try_borrow_mut().ok()?;
        let edit = &mut widgets.get_mut(&id.0)?.edit;
        (!std::mem::replace(&mut edit.in_call, true)).then_some((state, id))
    });
    perform();
    if let Some((state, id)) = outer {
        if let Some(entry) = state.widgets.borrow_mut().get_mut(&id.0) {
            entry.edit.in_call = false;
        }
        state.report_edit(id, setting_mark);
    }
}

macro_rules! editor {
    ($name:ident, $base:ident, $class:literal) => {
        define_class!(
            // SAFETY: no storage or deallocation changes. Forward the
            // UITextInput method to the original UIKit implementation.
            #[unsafe(super($base))]
            #[thread_kind = MainThreadOnly]
            #[name = $class]
            pub(super) struct $name;

            impl $name {
                #[unsafe(method(setMarkedText:selectedRange:))]
                fn mark(&self, text: Option<&NSString>, selected: NSRange) {
                    input_call(self, true, || {
                        // SAFETY: forward the original UITextInput arguments.
                        unsafe {
                            let _: () = msg_send![super(self), setMarkedText: text, selectedRange: selected];
                        }
                    });
                }

                #[unsafe(method(unmarkText))]
                fn unmark(&self) {
                    input_call(self, false, || {
                        // SAFETY: the superclass implements UITextInput.
                        unsafe { let _: () = msg_send![super(self), unmarkText]; }
                    });
                }

                #[unsafe(method(insertText:))]
                fn insert(&self, text: &NSString) {
                    input_call(self, false, || {
                        // SAFETY: forward the original UIKeyInput argument.
                        unsafe { let _: () = msg_send![super(self), insertText: text]; }
                    });
                }
            }
        );
        impl $name {
            pub(super) fn make(mtm: MainThreadMarker) -> Retained<$base> {
                // SAFETY: inherited default initializer of the UIKit control.
                let view: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), init] };
                view.into_super()
            }
        }
    }
}
editor!(Field, UITextField, "AluminiumField");
editor!(Area, UITextView, "AluminiumArea");
