//! The keyboard while a modal surface (`Prop::Modal`) is shown: what is
//! behind it is not AppKit's first responder.
//!
//! The dispatch in `keyboard.rs` gives a control behind a dialog no key. But
//! AppKit gives the first responder more than the keys that pass there: what
//! the Edit menu and the emoji viewer insert, dictation, and what an input
//! method was asked for. So such a control does not stay first responder. It
//! is set aside ([`Shared::keep_in_reach`]), and has the focus back, with its
//! selection, when nothing is over it any more and nothing else took the
//! focus meanwhile.
//!
//! The core is told nothing of it: a control behind a dialog keeps the focus
//! it had for the core, which gives it back itself where the dialog had it
//! (`modal_focus.rs` there).
//!
//! Nothing in an app's own dialog has the focus on macOS until the user or
//! the app moves it there. What the user types then goes to the dialog's
//! first text field ([`Shared::type_into_modal`]), and Tab to its first
//! control; without one, the key does nothing.
//!
//! What changes a control without its having the focus (assistive technology;
//! the pointer in the toolbar, which no scrim is over) is refused where it
//! arrives, as under an alert ([`Shared::refuse_change`]), and the control
//! put back as it was. The toolbar's items are disabled as well: so AppKit
//! shows them in a window under a sheet. A page is WebKit's, in another
//! process, and is not refused.

use std::collections::HashSet;

use aluminium_core::protocol::{
    Event, Key, ModalToolbar, Modifiers, WidgetId, WidgetKind, WindowId,
};
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{msg_send, sel, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSTextField, NSTextView, NSView,
    NSWindow,
};
use objc2_foundation::NSRange;

use super::app::Shared;
use super::widget::NativeWidget;

/// What had the focus of a window when a modal surface came over it.
pub(super) struct SetAside {
    window: WindowId,
    view: Weak<NSView>,
    /// The widget it is, or is in; `None` for a toolbar's search field.
    widget: Option<WidgetId>,
    /// What was selected in a field: AppKit selects all as it gets the
    /// focus.
    selected: Option<NSRange>,
}

/// A press of the primary button, until its release.
pub(super) struct Press {
    window: Retained<NSWindow>,
    /// The widget it is on; `None` for the toolbar.
    on: Option<WidgetId>,
    /// A modal surface has come over that: whatever follows is refused, also
    /// when the surface has gone again.
    over: bool,
    /// What the modal surfaces shown since left of the window's toolbar.
    toolbar: Option<ModalToolbar>,
}

/// Whether nothing in `window` has the focus.
pub(super) fn nothing_focused(window: &NSWindow) -> bool {
    let responder = window.firstResponder();
    responder.is_none_or(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), window))
}

/// The field editor that is first responder of `window`.
fn field_editor(window: &NSWindow) -> Option<Retained<NSTextView>> {
    let editor = window.firstResponder()?.downcast::<NSTextView>().ok()?;
    editor.isFieldEditor().then_some(editor)
}

/// Whether a key press writes something: a character, or a dead key or an
/// input method's, which has none yet.
fn writes(event: &NSEvent) -> bool {
    let command = NSEventModifierFlags::Command | NSEventModifierFlags::Control;
    let characters = event.characters().map(|text| text.to_string());
    let first = characters.and_then(|text| text.chars().next());
    // AppKit's function keys are in the private use area.
    !event.modifierFlags().intersects(command)
        && first.is_none_or(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c))
}

impl Shared {
    /// `Prop::Modal` was set on `id`.
    pub(super) fn may_be_modal(&self, id: WidgetId) {
        let mut modals = self.modals.borrow_mut();
        if !modals.contains(&id) {
            modals.push(id);
        }
    }

    /// The one rule for what the user may change now: whether a change to
    /// `view`, or anything else done to it, is refused. It is where an alert
    /// blocks its window, or behind a modal surface. The app's own changes,
    /// and what was typed before the surface came, are not refused.
    pub(super) fn refuse_change(&self, view: &NSView) -> bool {
        let window = view.window();
        self.refuse_input(window.clone())
            || window.is_some_and(|window| {
                let (modal, over) = (self.has_modal(&window), self.widget_of_press_over());
                if !self.by_the_user() || !modal && over.is_none() {
                    return false;
                }
                let Some(id) = self.widget_for_responder(view) else {
                    return modal;
                };
                over == Some(id) || modal && self.is_behind(&window, id)
            })
    }

    /// Run `native`, which has AppKit handle `event` of `window`. Many a
    /// control follows the pointer from inside the press, to the release;
    /// others have each event sent to them.
    pub(super) fn while_pressed(
        &self,
        window: &NSWindow,
        event: &NSEvent,
        native: impl FnOnce() -> bool,
    ) {
        match event.r#type() {
            NSEventType::LeftMouseDown => {}
            // What the release does belongs to the press.
            NSEventType::LeftMouseUp => {
                native();
                self.press.take();
                return;
            }
            kind => {
                // (Its release may have gone elsewhere.)
                if kind == NSEventType::KeyDown {
                    self.press.take();
                }
                native();
                return;
            }
        }
        let on = self.hit_view(window, event);
        let press = Press {
            window: window.retain(),
            on: on.and_then(|view| self.widget_for_responder(&view)),
            over: false,
            toolbar: None,
        };
        self.press.replace(Some(press));
        // Something came over it as the press was routed.
        self.end_covered_press();
        let app = NSApplication::sharedApplication(window.mtm());
        let before = app.currentEvent();
        native();
        // The control took the release from the queue.
        let last = app
            .currentEvent()
            .filter(|last| Some(last) != before.as_ref());
        if last.is_some_and(|last| last.r#type() == NSEventType::LeftMouseUp) {
            self.press.take();
        }
    }

    /// After a batch: a modal surface may have come over what is pressed.
    pub(super) fn end_covered_press(&self) {
        let pressed = {
            let press = self.press.borrow();
            press.as_ref().map(|press| (press.window.clone(), press.on))
        };
        let Some((window, on)) = pressed.filter(|_| self.may_have_modal()) else {
            return;
        };
        let covered = on.is_some_and(|id| self.not_covered(vec![id]).is_empty());
        let toolbar = self.over_toolbar(&window);
        if let Some(press) = self.press.borrow_mut().as_mut() {
            press.over |= covered;
            press.toolbar = ModalToolbar::together(press.toolbar.into_iter().chain(toolbar));
        }
    }

    /// The widget that is pressed, when that press is over.
    pub(super) fn widget_of_press_over(&self) -> Option<WidgetId> {
        let press = self.press.borrow();
        press.as_ref().filter(|press| press.over)?.on
    }

    /// What the modal surfaces shown since the toolbar of `window` was
    /// pressed left of it.
    fn over_pressed_toolbar(&self, window: &NSWindow) -> Option<ModalToolbar> {
        let press = self.press.borrow();
        let on_it = |press: &&Press| press.on.is_none() && std::ptr::eq(&*press.window, window);
        press.as_ref().filter(on_it)?.toolbar
    }

    /// [`refuse_change`](Self::refuse_change) for the view `sender`.
    pub(super) fn refuse_action(&self, sender: &AnyObject) -> bool {
        match sender.downcast_ref::<NSView>() {
            Some(view) => self.refuse_change(view),
            None => self.refuse_input(None),
        }
    }

    /// [`refuse_change`](Self::refuse_change) for an item of `window`'s
    /// toolbar (`search`: a search field).
    pub(super) fn refuse_toolbar(&self, window: WindowId, search: bool) -> bool {
        let window = self.native_window(window);
        let through = |over| ModalToolbar::lets_through(over, search);
        self.refuse_input(window.clone())
            || window.is_some_and(|w| {
                let now = self.over_toolbar(&w);
                self.by_the_user() && !(through(now) && through(self.over_pressed_toolbar(&w)))
            })
    }

    /// Whether what changes now is the user's doing: not the app's, nor what
    /// was typed before a modal surface came.
    fn by_the_user(&self) -> bool {
        !self.setting_aside.get() && !self.state.borrow().applying
    }

    /// What the modal surfaces shown in `window` leave of its toolbar;
    /// `None` when none is shown.
    fn over_toolbar(&self, window: &NSWindow) -> Option<ModalToolbar> {
        if !self.may_have_modal() {
            return None;
        }
        let ids = self.widgets_in_order(window);
        let st = self.state.borrow();
        let surfaces = ids
            .iter()
            .filter_map(|id| match &st.widgets.get(id)?.widget {
                NativeWidget::Surface(surface) => Some(surface),
                _ => None,
            });
        let shown = surfaces.filter(|s| s.is_modal() && !s.isHiddenOrHasHiddenAncestor());
        ModalToolbar::together(shown.map(|s| s.modal_toolbar()))
    }

    /// Whether `event` is something done to a widget that is refused, and has
    /// changed nothing yet that would have to be put back.
    pub(super) fn refuses(&self, event: &Event) -> bool {
        let id = match event {
            Event::ContextMenuRequested { id, .. }
            | Event::RowSelectionChanged { id, .. }
            | Event::RowSelectIntent { id, .. }
            | Event::RowsActivated { id, .. }
            | Event::RowMenuRequested { id, .. }
            | Event::SortRequested { id, .. } => *id,
            _ => return false,
        };
        let view = {
            let st = self.state.borrow();
            st.widgets.get(&id).map(|entry| entry.view().retain())
        };
        view.is_some_and(|view| self.refuse_change(&view))
    }

    /// Whether `window` shows a modal surface.
    fn has_modal(&self, window: &NSWindow) -> bool {
        self.may_have_modal() && self.topmost_modal(window).is_some()
    }

    /// Whether widget `id` of `window` is behind a modal surface.
    fn is_behind(&self, window: &NSWindow, id: WidgetId) -> bool {
        self.before_modal(window).contains(&self.outermost(id))
    }

    /// The widgets of `window` before its topmost modal surface in document
    /// order, hidden ones too, but not those in a table's cells.
    fn before_modal(&self, window: &NSWindow) -> HashSet<WidgetId> {
        let Some(modal) = self.topmost_modal(window) else {
            return HashSet::new();
        };
        let mut order = self.widgets_in_order(window);
        order.truncate(self.position_of(&modal, &order));
        order.into_iter().collect()
    }

    /// Widget `id`, or the table around it.
    fn outermost(&self, id: WidgetId) -> WidgetId {
        let mut outer = id;
        while let Some(cell) = self.cell_around(outer) {
            outer = cell.table;
        }
        outer
    }

    /// Whether a window may show a modal surface.
    pub(super) fn may_have_modal(&self) -> bool {
        !self.modals.borrow().is_empty()
    }

    /// Those of the widgets `ids` that no modal surface is over.
    pub(super) fn not_covered(&self, mut ids: Vec<WidgetId>) -> Vec<WidgetId> {
        if ids.is_empty() || !self.may_have_modal() {
            return ids;
        }
        let windows: Vec<_> = {
            let st = self.state.borrow();
            st.windows.values().map(|w| w.window.clone()).collect()
        };
        let behind = windows.iter().flat_map(|w| self.before_modal(w));
        let behind: HashSet<_> = behind.collect();
        ids.retain(|id| !behind.contains(&self.outermost(*id)));
        ids
    }

    /// Enable the toolbars nothing is over any more, or (`covered`) disable
    /// what a modal surface covers of those it has come over.
    pub(super) fn sync_toolbars_behind(&self, covered: bool) {
        let toolbars: Vec<_> = {
            let st = self.state.borrow();
            let with = st.windows.values().filter_map(|w| {
                let toolbar = w.toolbar.as_ref()?;
                Some((w.window.clone(), toolbar.delegate.clone()))
            });
            with.collect()
        };
        for (window, delegate) in toolbars {
            let over = self.over_toolbar(&window);
            if over.is_some() == covered {
                delegate.set_covered(over);
            }
        }
    }

    /// Whether [`keep_in_reach`](Self::keep_in_reach) may have to do
    /// something: a modal surface is there, or something is set aside.
    pub(super) fn has_modals(&self) -> bool {
        let st = self.state.borrow();
        let mut aside = self.set_aside.borrow_mut();
        aside.retain(|aside| st.windows.contains_key(&aside.window));
        !self.modals.borrow().is_empty() || !aside.is_empty()
    }

    /// Set aside the first responder of `window` when it is behind a modal
    /// surface, or give the focus back to what was, when it no longer is.
    pub(super) fn keep_in_reach(&self, window: &NSWindow) {
        if !self.has_modals() {
            return;
        }
        let Some(id) = self.id_of_window(window) else {
            return;
        };
        let modal = self.topmost_modal(window);
        // The toolbar is behind every modal surface.
        let reached = |widget: Option<WidgetId>| match widget {
            Some(widget) => self.in_reach(window, modal.as_deref(), widget),
            None => modal.is_none(),
        };
        let take_aside = || {
            let mut all = self.set_aside.borrow_mut();
            let at = all.iter().position(|aside| aside.window == id);
            at.map(|at| all.remove(at))
        };
        if nothing_focused(window) {
            let Some(aside) = take_aside() else { return };
            // Disabled or hidden meanwhile, it has lost the focus for good.
            if aside.widget.is_some_and(|id| !self.may_keep_focus(id)) {
                return;
            }
            if reached(aside.widget) {
                self.give_back(window, &aside);
            } else {
                self.set_aside.borrow_mut().push(aside);
            }
            return;
        }
        let Some(responder) = window.firstResponder() else {
            return;
        };
        let widget = self.widget_for_responder(&responder);
        // It has the focus now, whatever had it before.
        take_aside();
        if reached(widget) {
            return;
        }
        let editor = field_editor(window);
        let view = match &editor {
            // SAFETY: `delegate` returns the text's delegate or nil.
            Some(editor) => unsafe {
                let delegate: Option<Retained<AnyObject>> = msg_send![&**editor, delegate];
                delegate.and_then(|delegate| delegate.downcast::<NSView>().ok())
            },
            None => responder.downcast::<NSView>().ok(),
        };
        if let Some(picker) = widget.and_then(|id| self.date_picker(id)) {
            super::pickers::close_calendar_in(&picker);
        }
        if let Some(view) = view {
            self.set_aside.borrow_mut().push(SetAside {
                window: id,
                view: Weak::from_retained(&view),
                widget,
                selected: editor.map(|editor| editor.selectedRange()),
            });
        }
        self.setting_aside.set(true);
        window.makeFirstResponder(None);
        self.setting_aside.set(false);
    }

    fn give_back(&self, window: &NSWindow, aside: &SetAside) {
        let view = aside.view.load().filter(|view| {
            let its = view.window();
            its.is_some_and(|its| std::ptr::eq(&*its, window))
                && !view.isHiddenOrHasHiddenAncestor()
        });
        let Some(view) = view else { return };
        window.makeFirstResponder(Some(&view));
        if let (Some(selected), Some(editor)) = (aside.selected, field_editor(window)) {
            let length = editor.string().length();
            if selected.location + selected.length <= length {
                editor.setSelectedRange(selected);
            }
        }
    }

    /// Whether widget `id`, which had the focus, could have it still. The
    /// core does not hear of the focus of some kinds
    /// ([`can_focus`](Self::can_focus) is about the others).
    fn may_keep_focus(&self, id: WidgetId) -> bool {
        let kind = self.state.borrow().widgets.get(&id).map(|e| e.kind);
        match kind {
            Some(WidgetKind::Label | WidgetKind::WebView | WidgetKind::LogView) => true,
            _ => self.can_focus(id),
        }
    }

    /// The widget of `window` that is set aside and has the focus for the
    /// core still: while nothing else has, and it could.
    pub(super) fn focused_behind(&self, window: &NSWindow) -> Option<WidgetId> {
        if self.set_aside.borrow().is_empty() || !nothing_focused(window) {
            return None;
        }
        let id = self.id_of_window(window)?;
        let all = self.set_aside.borrow();
        let aside = all.iter().find(|aside| aside.window == id)?;
        aside.widget.filter(|id| self.can_focus(*id))
    }

    fn id_of_window(&self, window: &NSWindow) -> Option<WindowId> {
        let st = self.state.borrow();
        let at = window as *const NSWindow as usize;
        st.window_by_ptr.get(&at).copied()
    }

    /// A key nothing took, while `modal` is shown and nothing has the focus:
    /// one that writes gives it to the first text field in reach, the caret
    /// at its end, and AppKit then types it there. One that moves the caret
    /// or deletes does nothing: the user cannot know where. Whether it is
    /// done with here.
    pub(super) fn type_into_modal(
        &self,
        window: &NSWindow,
        modal: Option<&NSView>,
        event: &NSEvent,
        key: Option<(Key, Modifiers)>,
    ) -> bool {
        let pastes = key == Some((Key::Character('v'), Modifiers::PRIMARY));
        if modal.is_none() || !nothing_focused(window) || !(pastes || writes(event)) {
            return false;
        }
        let Some(view) = self.first_text_field(window, modal) else {
            return false;
        };
        if !window.makeFirstResponder(Some(&view)) {
            return false;
        }
        // The field editor, or a text area's own text view, which has the
        // selection it was left with.
        let editor = window.firstResponder();
        if let Some(editor) = editor.and_then(|r| r.downcast::<NSTextView>().ok()) {
            editor.setSelectedRange(NSRange::new(editor.string().length(), 0));
        }
        if pastes {
            let app = NSApplication::sharedApplication(self.state.borrow().mtm);
            // SAFETY: a standard one-argument action, sent up the responder
            // chain.
            unsafe { app.sendAction_to_from(sel!(paste:), None, None) };
        }
        pastes
    }

    /// The first field of what `modal` leaves in reach that takes text now.
    fn first_text_field(
        &self,
        window: &NSWindow,
        modal: Option<&NSView>,
    ) -> Option<Retained<NSView>> {
        let order = self.reach(window, modal);
        let id = order.into_iter().find(|id| {
            let field = |field: &NSTextField| field.isEditable();
            let writable = match self.state.borrow().widgets.get(id).map(|e| &e.widget) {
                Some(NativeWidget::TextInput(input)) => field(input),
                Some(NativeWidget::SecureInput(input)) => field(input),
                Some(NativeWidget::NumberInput { field: input, .. }) => field(input),
                Some(NativeWidget::TextArea { text, .. }) => text.isEditable(),
                _ => false,
            };
            writable && self.can_focus(*id)
        })?;
        let st = self.state.borrow();
        Some(super::focus::focus_view(st.widgets.get(&id)?))
    }
}
