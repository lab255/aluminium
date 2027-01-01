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
use std::hash::{DefaultHasher, Hash, Hasher};

use aluminium_core::protocol::{
    Event, Key, ModalToolbar, Modifiers, PointerButton, SurfaceRole, WidgetId, WidgetKind, WindowId,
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
use super::surface::SurfaceView;
use super::widget::NativeWidget;

/// What had the focus of a window when a modal surface came over it.
pub(super) struct SetAside {
    window: WindowId,
    view: Weak<NSView>,
    /// The widget it is, or is in; `None` for a toolbar's search field.
    widget: Option<WidgetId>,
    /// What was selected in a field: AppKit selects all as it gets the
    /// focus.
    selected: Option<Selected>,
}

/// What was selected in a field, and a hash of its text, which may be a
/// password.
#[derive(Clone, Copy)]
struct Selected(NSRange, u64);

impl Selected {
    fn of(editor: &NSTextView) -> Self {
        Selected(editor.selectedRange(), hash(editor))
    }

    /// Select it again; in another text, which the app has set since, nothing.
    fn again(self, editor: &NSTextView) {
        let same = hash(editor) == self.1;
        let end = NSRange::new(editor.string().length(), 0);
        editor.setSelectedRange(if same { self.0 } else { end });
    }
}

fn hash(editor: &NSTextView) -> u64 {
    let mut hasher = DefaultHasher::new();
    editor.string().to_string().hash(&mut hasher);
    hasher.finish()
}

/// A field that lost the focus to something in a surface the core shows over
/// it. The core asks for the focus back as that closes, and the field has it
/// as it was; a field the user or the app moves to is AppKit's to select.
pub(super) struct Lent {
    view: Weak<NSView>,
    selected: Selected,
    /// The popover; `None` for a dialog, which covers all behind it.
    popover: Option<Weak<NSView>>,
}

/// What the user does with a button of the pointer: from its press, before
/// anything of it reaches the app, to the last event it can cause, once AppKit
/// is done with its release. One that is over never begins again: the next
/// press does.
pub(super) struct Press {
    /// AppKit's number of the button, and the protocol's name for it.
    number: isize,
    button: PointerButton,
    window: Option<WindowId>,
    /// The widget it is on and those around that, innermost first.
    on: Vec<WidgetId>,
    /// A modal surface has come over that, or its capture was cancelled:
    /// whatever follows is refused, also when the surface has gone again.
    over: bool,
    /// What the modal surfaces shown since left of the window's toolbar.
    toolbar: Option<ModalToolbar>,
    /// Its window lost the keyboard, and no release may come: what is being
    /// handled is the last of it.
    last: bool,
}

/// What [`Shared::finish_input`] goes back to.
pub(super) struct Before {
    handling: Option<Handling>,
    event: Option<Retained<NSEvent>>,
}

/// The event being handled: the number of its button, and whether it presses
/// that.
#[derive(Clone, Copy)]
pub(super) struct Handling {
    number: isize,
    down: bool,
}

/// The number of the button `event` presses, drags with or lets go.
fn button_number(event: &NSEvent) -> Option<isize> {
    use NSEventType as T;
    match event.r#type() {
        T::LeftMouseDown | T::LeftMouseDragged | T::LeftMouseUp => Some(0),
        T::RightMouseDown | T::RightMouseDragged | T::RightMouseUp => Some(1),
        T::OtherMouseDown | T::OtherMouseDragged | T::OtherMouseUp => Some(event.buttonNumber()),
        _ => None,
    }
}

fn is_down(event: &NSEvent) -> bool {
    use NSEventType as T;
    matches!(
        event.r#type(),
        T::LeftMouseDown | T::RightMouseDown | T::OtherMouseDown
    )
}

fn is_up(event: &NSEvent) -> bool {
    use NSEventType as T;
    matches!(
        event.r#type(),
        T::LeftMouseUp | T::RightMouseUp | T::OtherMouseUp
    )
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

/// The field `editor` works for.
fn edited_by(editor: &NSTextView) -> Option<Retained<NSView>> {
    // SAFETY: `delegate` returns the text's delegate or nil.
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![editor, delegate] };
    delegate?.downcast::<NSView>().ok()
}

/// Whether `weak` is `view`.
fn is(weak: &Weak<NSView>, view: &NSView) -> bool {
    weak.load().is_some_and(|its| std::ptr::eq(&*its, view))
}

/// The popover `view` is, or is in.
fn popover_around(view: &NSView) -> Option<Retained<NSView>> {
    let mut next = Some(view.retain());
    while let Some(view) = next {
        let surface = view.downcast_ref::<SurfaceView>();
        if surface.is_some_and(|s| s.surface_role() == Some(SurfaceRole::Popover)) {
            return Some(view);
        }
        // SAFETY: a plain property read on the main thread.
        next = unsafe { view.superview() };
    }
    None
}

/// A field the focus is about to leave.
pub(super) struct Leaving(Retained<NSView>, Selected);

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
                let modal = self.has_modal(&window);
                if !self.by_the_user() || !modal && self.handling.get().is_none() {
                    return false;
                }
                let Some(id) = self.widget_for_responder(view) else {
                    return modal;
                };
                self.press_is_over(id) || modal && self.is_behind(&window, id)
            })
    }

    /// `event` of `window` comes, before anything handles it: a press begins
    /// here, and what the app is told until [`finish_input`](Self::finish_input)
    /// belongs to the button it is of. Many a control follows the pointer from
    /// inside the press to the release, others have each event sent to them.
    pub(super) fn begin_input(&self, window: &NSWindow, event: &NSEvent) -> Before {
        let number = button_number(event);
        let app = NSApplication::sharedApplication(window.mtm());
        let before = Before {
            handling: self.handling.replace(number.map(|number| Handling {
                number,
                down: is_down(event),
            })),
            event: app.currentEvent(),
        };
        if let Some(number) = number.filter(|_| is_down(event)) {
            let hit = self.hit_view(window, event);
            let press = Press {
                number,
                button: match number {
                    0 => PointerButton::Primary,
                    1 => PointerButton::Secondary,
                    _ => PointerButton::Middle,
                },
                window: self.id_of_window(window),
                on: hit.map_or_else(Vec::new, |view| self.widgets_around(&view)),
                over: false,
                toolbar: None,
                last: false,
            };
            self.forgotten.borrow_mut().clear();
            let mut presses = self.presses.borrow_mut();
            presses.retain(|press| press.number != number);
            presses.push(press);
        }
        before
    }

    /// AppKit is done with `event`, and the app was told everything of it.
    pub(super) fn finish_input(&self, window: &NSWindow, event: &NSEvent, before: Before) {
        self.handling.set(before.handling);
        let Some(number) = button_number(event) else {
            return;
        };
        let of_it = |press: &Press| press.number == number;
        self.presses
            .borrow_mut()
            .retain(|press| !(of_it(press) && press.last));
        // A control that followed the press took the release from the queue.
        let taken = || {
            let last = NSApplication::sharedApplication(window.mtm()).currentEvent();
            let last = last.filter(|last| Some(last) != before.event.as_ref());
            last.is_some_and(|last| is_up(&last) && button_number(&last) == Some(number))
        };
        if is_up(event) || is_down(event) && taken() {
            let mut presses = self.presses.borrow_mut();
            presses.retain(|press| !of_it(press));
        }
    }

    /// The widget `view` is in and those around that, innermost first.
    fn widgets_around(&self, view: &NSView) -> Vec<WidgetId> {
        // (A calendar's is the field it belongs to.)
        let mut all: Vec<WidgetId> = self.widget_for_responder(view).into_iter().collect();
        let st = self.state.borrow();
        let mut next = Some(view.retain());
        while let Some(view) = next {
            let id = st.widget_by_view.get(&(Retained::as_ptr(&view) as usize));
            all.extend(id.filter(|id| !all.contains(id)).copied());
            // SAFETY: a plain property read on the main thread.
            next = unsafe { view.superview() };
        }
        all
    }

    /// A batch is applied: count the modal surfaces that came and went, before
    /// the app is told anything.
    pub(super) fn note_modals(&self) {
        if !self.may_have_modal() && self.modal_changes.none_shown() {
            return;
        }
        let windows: Vec<_> = {
            let st = self.state.borrow();
            let all = st.windows.iter();
            all.map(|(id, w)| (*id, w.window.clone())).collect()
        };
        let shown = windows.into_iter().map(|(id, window)| {
            let topmost = self.topmost_modal(&window);
            (
                id,
                topmost.and_then(|view| self.widget_for_responder(&view)),
            )
        });
        self.modal_changes.note(shown);
    }

    /// How often the topmost modal surface of `window` has changed. What
    /// differs after the app has answered a key took that key with it.
    pub(super) fn modal_changes(&self, window: &NSWindow) -> u64 {
        let id = self.id_of_window(window);
        id.map_or(0, |id| self.modal_changes.count(id))
    }

    /// A batch is applied: mark the presses a modal surface has come over.
    /// Before the app is told anything, which may have it take the surface
    /// away again.
    pub(super) fn mark_covered_presses(&self) {
        if !self.may_have_modal() {
            return;
        }
        // The colour panel is a window of its own, which no press here is on.
        let wells: Vec<_> = {
            let st = self.state.borrow();
            let all = st.widgets.iter();
            all.filter_map(|(id, entry)| match &entry.widget {
                NativeWidget::ColorWell(well) => Some((*id, well.clone())),
                _ => None,
            })
            .collect()
        };
        for (id, well) in wells {
            if self.not_covered(vec![id]).is_empty() {
                well.end_choice();
            }
        }
        if self.presses.borrow().is_empty() {
            return;
        }
        let pressed: Vec<_> = {
            let presses = self.presses.borrow();
            let all = presses.iter();
            all.map(|press| (press.window, press.on.first().copied()))
                .collect()
        };
        let marks: Vec<_> = pressed
            .into_iter()
            .map(|(window, on)| {
                let covered = on.is_some_and(|id| self.not_covered(vec![id]).is_empty());
                let window = window.and_then(|window| self.native_window(window));
                (covered, window.and_then(|w| self.over_toolbar(&w)))
            })
            .collect();
        for (press, (covered, toolbar)) in self.presses.borrow_mut().iter_mut().zip(marks) {
            press.over |= covered;
            press.toolbar = ModalToolbar::together(press.toolbar.into_iter().chain(toolbar));
        }
    }

    /// The press the event being handled belongs to.
    fn current_press<T>(&self, of: impl FnOnce(&Press) -> T) -> Option<T> {
        let number = self.handling.get()?.number;
        let presses = self.presses.borrow();
        presses.iter().find(|press| press.number == number).map(of)
    }

    /// Whether what the user does now to widget `id` is the rest of a press
    /// that is over, or that was forgotten with its window.
    pub(super) fn press_is_over(&self, id: WidgetId) -> bool {
        match self.current_press(|press| press.over && press.on.contains(&id)) {
            Some(over) => over,
            None => self.handling.get().is_some_and(|event| !event.down),
        }
    }

    /// Whether the press being handled still is one: not over, nor taken away
    /// with its window.
    pub(super) fn press_goes_on(&self) -> bool {
        self.handling.get().is_none() || self.current_press(|press| !press.over) == Some(true)
    }

    /// Whether the press of `button` is over.
    pub(super) fn is_press_over(&self, button: PointerButton) -> bool {
        let presses = self.presses.borrow();
        presses
            .iter()
            .any(|press| press.button == button && press.over)
    }

    /// The press of `button` was cancelled.
    pub(super) fn end_press(&self, button: PointerButton) {
        let mut presses = self.presses.borrow_mut();
        for press in presses.iter_mut().filter(|press| press.button == button) {
            press.over = true;
        }
    }

    /// The system took the pointer away from `window`: no release may come.
    /// Should one, it is of no press.
    pub(super) fn forget_presses(&self, window: &NSWindow) {
        let window = self.id_of_window(window);
        let over = self.widgets_of_presses_over();
        self.forgotten.borrow_mut().extend(over);
        let handling = self.handling.get().map(|event| event.number);
        self.presses.borrow_mut().retain_mut(|press| {
            let its = press.window == window;
            press.last |= its;
            !its || handling == Some(press.number)
        });
    }

    /// How many presses there are a record of.
    pub(super) fn presses_held(&self) -> usize {
        self.presses.borrow().len()
    }

    /// The widgets of the presses that are over.
    pub(super) fn widgets_of_presses_over(&self) -> Vec<WidgetId> {
        let presses = self.presses.borrow();
        let over = presses.iter().filter(|press| press.over);
        over.flat_map(|press| press.on.iter().copied()).collect()
    }

    /// What the modal surfaces shown since the press being handled left of the
    /// toolbar. (Where a press on the toolbar is does not say so: the content
    /// may reach up under it.)
    fn over_pressed_toolbar(&self) -> Option<ModalToolbar> {
        self.current_press(|press| press.toolbar).flatten()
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
                self.by_the_user() && !(through(now) && through(self.over_pressed_toolbar()))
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
            | Event::RowPressed { id, .. }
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
    pub(super) fn is_behind(&self, window: &NSWindow, id: WidgetId) -> bool {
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
        let was = take_aside();
        if reached(widget) {
            let was = was.filter(|was| !reached(was.widget));
            let was = was.and_then(|was| Some((was.view.load()?, was.selected?)));
            if let Some((view, selected)) = was {
                self.lend(&view, selected, None);
            }
            return;
        }
        let editor = field_editor(window);
        let view = match &editor {
            Some(editor) => edited_by(editor),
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
                selected: editor.map(|editor| Selected::of(&editor)),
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
            selected.again(&editor);
        }
    }

    fn lend(&self, view: &NSView, selected: Selected, popover: Option<&NSView>) {
        let mut lent = self.lent.borrow_mut();
        lent.retain(|lent| !is(&lent.view, view));
        lent.push(Lent {
            view: Weak::from(view),
            selected,
            popover: popover.map(Weak::from),
        });
    }

    /// The core asks for the focus for `view`: give it back as it was, if
    /// something shown over it had taken it. Whether that is so.
    pub(super) fn repay(&self, window: &NSWindow, view: &NSView) -> bool {
        let selected = {
            let mut lent = self.lent.borrow_mut();
            let at = lent.iter().position(|lent| is(&lent.view, view));
            at.map(|at| lent.remove(at).selected)
        };
        let Some(selected) = selected else {
            return false;
        };
        window.makeFirstResponder(Some(view));
        if let Some(editor) = field_editor(window) {
            selected.again(&editor);
        }
        true
    }

    /// A batch is applied, its focus too: what was lent to a surface that has
    /// closed is a field like another.
    pub(super) fn forget_lent(&self) {
        if self.lent.borrow().is_empty() {
            return;
        }
        let open = |popover: &Weak<NSView>| {
            let popover = popover.load();
            popover.is_some_and(|p| p.window().is_some() && !p.isHiddenOrHasHiddenAncestor())
        };
        let covered = |lent: &Lent| {
            let view = lent.view.load()?;
            let window = view.window()?;
            let id = self.widget_for_responder(&view);
            Some(self.has_modal(&window) && id.is_none_or(|id| self.is_behind(&window, id)))
        };
        self.lent.borrow_mut().retain(|lent| {
            lent.popover.as_ref().is_some_and(open) || covered(lent).unwrap_or(false)
        });
    }

    /// The field `window`'s field editor works for, before the focus moves.
    pub(super) fn field_before(&self, window: &NSWindow) -> Option<Leaving> {
        let editor = field_editor(window)?;
        Some(Leaving(edited_by(&editor)?, Selected::of(&editor)))
    }

    /// The focus of `window` has moved from `before`, perhaps into a popover.
    pub(super) fn focus_moved(&self, window: &NSWindow, before: Option<Leaving>) {
        let Some(responder) = window.firstResponder() else {
            return;
        };
        let now = match field_editor(window) {
            Some(editor) => edited_by(&editor),
            None => responder.downcast::<NSView>().ok(),
        };
        let Some(now) = now else { return };
        self.lent.borrow_mut().retain(|lent| !is(&lent.view, &now));
        if let (Some(Leaving(view, selected)), Some(over)) = (before, popover_around(&now)) {
            if !view.isDescendantOf(&over) {
                self.lend(&view, selected, Some(&over));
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
