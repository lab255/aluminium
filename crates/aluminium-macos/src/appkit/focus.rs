//! Keyboard focus: the key-view loop, and `Focus` and `FocusChanged`.
//!
//! # The focused widget
//!
//! The focused widget is the one whose view (or the field editor working
//! for it) is the first responder of the *focus window*: the key window, or
//! the last of this app's windows that was key while none is. So exactly
//! one widget is focused at a time, and focus does not move when the user
//! switches to another app and back.
//!
//! Whatever moves the first responder — a click, Tab, a `Focus` request,
//! AppKit itself when a view hides — goes through `makeFirstResponder:` of
//! the window (`AluWindow`), or changes the focus window, and both call
//! [`Shared::sync_focus`]. That compares the native focus with the last
//! one reported and reports the difference: the loss first, then, once the
//! core's reply to it is applied, the gain of whatever has focus *then*.
//! So a reply that moves focus elsewhere wins, and a reply that disables,
//! hides or destroys the target leaves focus cleared with nothing reported
//! for it, as the contract requires. A disabled or hidden widget never
//! counts as focused: when one keeps first responder, focus is cleared.
//! While a batch is being applied, the sync waits for the end of it.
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

use aluminium_core::protocol::{Event, WidgetId, WidgetKind};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSResponder, NSTextView, NSView, NSWindow};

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
        NativeWidget::Slider(slider) => vec![Retained::into_super(Retained::into_super(
            Retained::into_super(slider.clone()),
        ))],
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
        NativeWidget::DatePicker(picker) => vec![Retained::into_super(Retained::into_super(
            Retained::into_super(picker.clone()),
        ))],
        NativeWidget::ColorWell(well) => vec![Retained::into_super(Retained::into_super(
            Retained::into_super(well.clone()),
        ))],
        NativeWidget::Surface(surface) => vec![surface.retain().into_super()],
        NativeWidget::CellGrid(grid) => vec![grid.view.retain().into_super()],
        // A table is one tab stop; its hosted cells are their own
        // (`table/`, W6-G).
        NativeWidget::Table(table) => {
            vec![table.view.retain().into_super().into_super().into_super()]
        }
        // Not tab stops in the core's focus order (a page's own controls
        // are the engine's).
        NativeWidget::WebView(_) | NativeWidget::LogView(_) => Vec::new(),
        // The panes' widgets are their own key views.
        NativeWidget::SplitView(_) => Vec::new(),
        NativeWidget::Label(_)
        | NativeWidget::Scroll { .. }
        | NativeWidget::Image(_)
        | NativeWidget::ProgressBar(_)
        | NativeWidget::Divider(_)
        | NativeWidget::Placeholder(_)
        | NativeWidget::Shape(_) => Vec::new(),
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
            let order: Vec<Retained<NSView>> = {
                let st = self.state.borrow();
                widgets_under(&root, &st.widgets, &[])
                    .into_iter()
                    .flat_map(|id| key_views(&st.widgets[&id]))
                    .collect()
            };
            window.setAutorecalculatesKeyViewLoop(false);
            // SAFETY: `nextKeyView` does not retain its target. Every view
            // linked is in this window's tree now, and a view leaving it
            // is unlinked by AppKit as it deallocates (and relinked here
            // after the batch that removed it).
            //
            // The root view is in the cycle, between the last control and
            // the first: from the window itself (nothing focused) Tab
            // starts at the first control, and since `setNextKeyView:` also
            // sets the target's `previousKeyView`, Shift-Tab from the first
            // control reaches the last (AppKit skips the root, which cannot
            // become key). Linked from outside the cycle instead, the root
            // would become the first control's only predecessor, and
            // Shift-Tab would stop there.
            let cycle: Vec<&NSView> = std::iter::once(&*root)
                .chain(order.iter().map(|v| &**v))
                .collect();
            unsafe {
                for (i, view) in cycle.iter().enumerate() {
                    let next = cycle[(i + 1) % cycle.len()];
                    view.setNextKeyView((next != *view).then_some(next));
                }
            }
            // Without an initial first responder AppKit focuses the first
            // key view when the window first becomes key. The root view
            // declines first responder, so the window opens with nothing
            // focused.
            window.setInitialFirstResponder(Some(&root));
        }
    }

    /// Every widget of `window`, in document order; not those in the cells of
    /// a table.
    pub(super) fn widgets_in_order(&self, window: &NSWindow) -> Vec<WidgetId> {
        self.in_order(window, &[])
    }

    /// [`widgets_in_order`](Self::widgets_in_order), and those in the rows
    /// in view of every table, each after its table.
    pub(super) fn widgets_in_view(&self, window: &NSWindow) -> Vec<WidgetId> {
        self.in_order(window, &self.hosts_in_view())
    }

    /// [`widgets_in_order`](Self::widgets_in_order), and those in the rows
    /// that `from` is in, each after its table: a table is one stop, and only
    /// the row someone is in has more (`WAVE6.md` §3.5).
    pub(super) fn tab_order_around(&self, window: &NSWindow, from: WidgetId) -> Vec<WidgetId> {
        let mut rows = Vec::new();
        let mut at = from;
        while let Some(cell) = self.cell_around(at) {
            rows.push((cell.table, self.hosts_of_row(cell)));
            at = cell.table;
        }
        self.in_order(window, &rows)
    }

    fn in_order(&self, window: &NSWindow, rows: &[OpenRow]) -> Vec<WidgetId> {
        let st = self.state.borrow();
        let Some(root) = st
            .windows
            .values()
            .find(|w| std::ptr::eq(&*w.window, window))
            .map(|w| w.root.clone())
        else {
            return Vec::new();
        };
        widgets_under(&root, &st.widgets, rows)
    }

    /// The window a widget's view is in.
    pub(super) fn window_of(&self, id: WidgetId) -> Option<Retained<NSWindow>> {
        self.state.borrow().widgets.get(&id)?.view().window()
    }

    /// Whether `id` can take focus now: a focusable kind (a surface only
    /// with `Focusable`), enabled, and neither it nor an ancestor hidden.
    pub(super) fn can_focus(&self, id: WidgetId) -> bool {
        let st = self.state.borrow();
        let Some(entry) = st.widgets.get(&id) else {
            return false;
        };
        let enabled = match &entry.widget {
            NativeWidget::Surface(surface) => surface.is_focusable(),
            NativeWidget::TextArea { text, .. } => text.isEditable(),
            NativeWidget::RadioGroup {
                enabled, buttons, ..
            } => *enabled && !buttons.is_empty(),
            NativeWidget::NumberInput { field, .. } => field.isEnabled(),
            NativeWidget::CellGrid(grid) => grid.view.acceptsFirstResponder(),
            NativeWidget::Table(table) => table.view.isEnabled(),
            NativeWidget::Label(_)
            | NativeWidget::Scroll { .. }
            | NativeWidget::Image(_)
            | NativeWidget::ProgressBar(_)
            | NativeWidget::Divider(_)
            | NativeWidget::Placeholder(_)
            | NativeWidget::Shape(_) => false,
            _ => entry.control().is_some_and(|c| c.isEnabled()),
        };
        enabled && !entry.view().isHiddenOrHasHiddenAncestor()
    }

    /// The widget a responder belongs to: the widget whose view it is, is
    /// inside, or (a field editor) is editing for.
    pub(super) fn widget_for_responder(&self, responder: &NSResponder) -> Option<WidgetId> {
        let mut view: Retained<NSView> = match responder.downcast_ref::<NSTextView>() {
            Some(editor) if editor.isFieldEditor() => {
                // SAFETY: `delegate` returns the text's delegate or nil.
                let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![editor, delegate] };
                delegate?.downcast::<NSView>().ok()?
            }
            _ => responder.retain().downcast::<NSView>().ok()?,
        };
        let st = self.state.borrow();
        let by_view: HashMap<usize, WidgetId> = st
            .widgets
            .iter()
            .map(|(&id, entry)| (entry.view() as *const NSView as usize, id))
            .collect();
        loop {
            if let Some(&id) = by_view.get(&(Retained::as_ptr(&view) as usize)) {
                return Some(id);
            }
            // SAFETY: `superview` is a plain property read on the main
            // thread.
            view = match unsafe { view.superview() } {
                Some(parent) => parent,
                // Perhaps in the calendar over a date field.
                None => return super::pickers::field_under(&*view.window()?, &st.widgets),
            };
        }
    }

    /// The widget that has focus natively in `window`, if any: its first
    /// responder's widget, when that can take focus.
    pub(super) fn focused_in(&self, window: &NSWindow) -> Option<WidgetId> {
        let id = self.widget_for_responder(&*window.firstResponder()?)?;
        self.can_focus(id).then_some(id)
    }

    /// The widget that has focus natively (see the module docs). A
    /// disabled or hidden widget holding first responder loses it here, and
    /// one behind a modal surface is set aside (`behind.rs`).
    fn native_focus(self: &Rc<Self>) -> Option<WidgetId> {
        let window = self.focus_window()?;
        self.keep_in_reach(&window);
        let responder = window.firstResponder()?;
        let Some(id) = self.widget_for_responder(&responder) else {
            return self.focused_behind(&window);
        };
        let kind = self.state.borrow().widgets.get(&id)?.kind;
        if self.can_focus(id) {
            return Some(id);
        }
        // A selectable label, a web view (its page's own fields and
        // keyboard handling) and a log view (selecting and copying) hold
        // first responder natively without being a focus target of the
        // core's; anything else is disabled or hidden while focused, so
        // nothing has focus.
        if !matches!(
            kind,
            WidgetKind::Label | WidgetKind::WebView | WidgetKind::LogView
        ) {
            window.makeFirstResponder(None);
        }
        None
    }

    fn focus_window(&self) -> Option<Retained<NSWindow>> {
        let st = self.state.borrow();
        Some(st.windows.get(&st.focus_window?)?.window.clone())
    }

    /// Report the difference between the native focus and the last one
    /// reported (see the module docs).
    pub(super) fn sync_focus(self: &Rc<Self>) {
        {
            let mut st = self.state.borrow_mut();
            if st.applying || st.focus_syncing || st.in_event > 0 {
                st.focus_dirty = true;
                return;
            }
        }
        self.report_focus();
    }

    /// Report the difference between the native focus and the last one
    /// reported now, whatever is in progress: a `Focus` request's change is
    /// reported before the batch's next request is looked at, as headless
    /// does. A sync already reporting (this one is nested in its dispatch)
    /// re-reads the focus when its dispatch returns.
    fn report_focus(self: &Rc<Self>) {
        let nested = {
            let mut st = self.state.borrow_mut();
            st.focus_dirty = false;
            std::mem::replace(&mut st.focus_syncing, true)
        };
        // Each round reports one change; replies can keep moving focus, so
        // stop after enough rounds rather than chase an app that never
        // settles.
        for _ in 0..16 {
            let actual = self.native_focus();
            let reported = self.state.borrow().focused;
            if actual == reported {
                break;
            }
            let event = match reported {
                Some(old) => {
                    self.state.borrow_mut().focused = None;
                    let requests = self.state.borrow().focus_requests_applied;
                    self.dispatch(Event::FocusChanged {
                        id: old,
                        focused: false,
                    });
                    // The reply ran app code. Unless it asked for focus
                    // itself, a move AppKit made on its own since — to the
                    // next key view, when the reply disabled or hid the
                    // target — is not the user's: focus stays cleared.
                    let asked = self.state.borrow().focus_requests_applied != requests;
                    if !asked && actual.is_some() {
                        let now = self.native_focus();
                        if now.is_some() && now != actual {
                            if let Some(window) = self.focus_window() {
                                window.makeFirstResponder(None);
                            }
                        }
                    }
                    continue;
                }
                None => {
                    let new = actual.expect("differs from None");
                    self.state.borrow_mut().focused = Some(new);
                    Event::FocusChanged {
                        id: new,
                        focused: true,
                    }
                }
            };
            self.dispatch(event);
        }
        let mut st = self.state.borrow_mut();
        st.focus_syncing = nested;
        if !nested {
            st.focus_dirty = false;
        }
    }

    /// Apply the batch's `Focus` requests, then report what changed.
    /// Called once a batch is fully applied.
    pub(super) fn finish_focus(self: &Rc<Self>) {
        let requests = std::mem::take(&mut self.state.borrow_mut().focus_requests);
        if requests.is_empty() {
            let (dirty, focused) = {
                let mut st = self.state.borrow_mut();
                (std::mem::take(&mut st.focus_dirty), st.focused.is_some())
            };
            // A focused widget the batch disabled or hid loses focus even
            // when AppKit left it first responder. Where there is a modal
            // surface, the batch may have changed what is behind it.
            if dirty || focused || self.has_modals() {
                self.sync_focus();
            }
            return;
        }
        // As headless applies them (`HeadlessUi::apply`): a focused widget
        // the batch disabled or hid loses focus first; then the requests in
        // order, each one's change reported — and the reply applied — before
        // the next is looked at against the state that left. One for a
        // widget that cannot take focus then (disabled, hidden, gone) is
        // ignored.
        //
        // In a reply to a sync's report (a loss), the move that sync is
        // reporting is not reported here: the requests take it over, as a
        // request in headless's loss reply does.
        if !self.state.borrow().focus_syncing {
            self.report_focus();
        }
        for id in requests {
            let current = self.state.borrow().focused;
            if self.can_focus(id) && current != Some(id) {
                self.request_focus(id);
                self.report_focus();
            }
        }
    }

    /// Make `id`'s view the first responder of its window, and that window
    /// the focus window.
    fn request_focus(self: &Rc<Self>, id: WidgetId) {
        let target = {
            let st = self.state.borrow();
            st.widgets.get(&id).map(focus_view)
        };
        let (Some(target), Some(window)) = (target, self.window_of(id)) else {
            return;
        };
        let window_id = self
            .state
            .borrow()
            .window_by_ptr
            .get(&(Retained::as_ptr(&window) as usize))
            .copied();
        if let Some(window_id) = window_id {
            self.state.borrow_mut().focus_window = Some(window_id);
        }
        if window.isVisible()
            && !window.isKeyWindow()
            && NSApplication::sharedApplication(window.mtm()).isActive()
        {
            window.makeKeyWindow();
        }
        if !self.repay(&window, &target) {
            window.makeFirstResponder(Some(&target));
        }
        self.state.borrow_mut().focus_requests_applied += 1;
    }

    /// The window finished handling an event: report the focus changes it
    /// made (see the module docs).
    pub(super) fn event_done(self: &Rc<Self>) {
        let dirty = {
            let mut st = self.state.borrow_mut();
            st.in_event -= 1;
            st.in_event == 0 && st.focus_dirty
        };
        if dirty {
            self.sync_focus();
        }
    }

    /// `window` became key: it is now the focus window.
    pub(super) fn window_became_key(self: &Rc<Self>, window: &NSWindow) {
        let id = self
            .state
            .borrow()
            .window_by_ptr
            .get(&(window as *const NSWindow as usize))
            .copied();
        if let Some(id) = id {
            self.state.borrow_mut().focus_window = Some(id);
            self.sync_focus();
        }
    }
}

/// The view that takes first responder to focus a widget.
pub(super) fn focus_view(entry: &WidgetEntry) -> Retained<NSView> {
    match &entry.widget {
        NativeWidget::RadioGroup {
            buttons, selected, ..
        } => buttons
            .get(*selected)
            .or(buttons.first())
            .map(|b| b.retain().into_super().into_super())
            .unwrap_or_else(|| entry.view().retain()),
        NativeWidget::NumberInput { field, .. } => field.retain().into_super().into_super(),
        NativeWidget::TextArea { text, .. } => text.retain().into_super().into_super(),
        NativeWidget::CellGrid(grid) => grid.view.retain().into_super(),
        NativeWidget::Table(table) => table.view.retain().into_super().into_super().into_super(),
        _ => entry.view().retain(),
    }
}

/// A table, and what holds the content of each cell of one of its rows, in
/// column order.
type OpenRow = (WidgetId, Vec<Retained<NSView>>);

/// The widgets under `parent`, depth first in subview order: document
/// order, parents before their content (a split view's panes in pane
/// order, hosted or not; a table's cells only as `rows` names them).
fn widgets_under(
    parent: &NSView,
    widgets: &HashMap<WidgetId, WidgetEntry>,
    rows: &[OpenRow],
) -> Vec<WidgetId> {
    fn walk(
        parent: &NSView,
        by_view: &HashMap<usize, WidgetId>,
        widgets: &HashMap<WidgetId, WidgetEntry>,
        rows: &[OpenRow],
        out: &mut Vec<WidgetId>,
    ) {
        for view in parent.subviews().iter() {
            match by_view.get(&(&*view as *const NSView as usize)) {
                Some(&id) => {
                    out.push(id);
                    match &widgets[&id].widget {
                        // A split view's panes, in order, wherever their
                        // containers are: in the split view, or in the
                        // items of the controller hosting it (`sidebar.rs`).
                        NativeWidget::SplitView(split) => {
                            for pane in split.panes() {
                                walk(&pane, by_view, widgets, rows, out);
                            }
                        }
                        NativeWidget::Table(_) => {
                            let cells = rows.iter().find(|(table, _)| *table == id);
                            for cell in cells.iter().flat_map(|(_, cells)| cells) {
                                walk(cell, by_view, widgets, rows, out);
                            }
                        }
                        _ => {
                            if let Some(children) = children_view(&widgets[&id]) {
                                walk(&children, by_view, widgets, rows, out);
                            }
                        }
                    }
                }
                // Not a widget: a surface's effect view, say. Look inside.
                None => walk(&view, by_view, widgets, rows, out),
            }
        }
    }
    let by_view: HashMap<usize, WidgetId> = widgets
        .iter()
        .map(|(&id, entry)| (entry.view() as *const NSView as usize, id))
        .collect();
    let mut out = Vec::new();
    walk(parent, &by_view, widgets, rows, &mut out);
    out
}
