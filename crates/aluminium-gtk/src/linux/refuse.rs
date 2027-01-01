//! What a blocked window, and a disabled control, refuse ("What it
//! blocks" in `docs/BACKEND_CONTRACT.md`).
//!
//! GTK's modal grab, and libadwaita's dialog over its window, keep the
//! pointer and the keyboard from a window under an alert or a file panel.
//! Neither keeps assistive technology from it: AT-SPI presses a button, or
//! sets a value, on the widget itself. Making the window insensitive would
//! stop that, and would draw it disabled, which the desktop does not do
//! under an alert. So the backend refuses here:
//!
//! * **Events.** [`refuses`], which every event passes on its way to the
//!   core, drops what a widget, the toolbar, a menu or the close button of a
//!   blocked window reports, and gives the control the value back that it
//!   had ([`sync`] keeps those values while anything blocks).
//! * **Text** cannot be put back from inside GTK's own edit, so an edit is
//!   stopped before it happens ([`guard_text`], [`guard_buffer`]).
//! * **Lists and menus** assistive technology opens close again
//!   ([`keep_closed`]): an open one would take the alert's input.
//! * **Alerts** that are up under one that blocks the whole app keep their
//!   buttons, which do nothing until it ends ([`sync`]).
//!
//! A **disabled control** refuses assistive technology the same way, and
//! with the same means: GTK keeps the pointer and the keyboard from an
//! insensitive widget, but its AT-SPI text, value and actions write to the
//! widget whatever its state. Disabled is insensitive itself or through a
//! container inside its window (a disabled surface), or, for a text area
//! (kept sensitive to scroll), not editable. A disabled cell of a calendar
//! stays sensitive as well, for the arrow keys: it has its own flag, and
//! refuses every click, wherever that comes from (a tap, a key, assistive
//! technology).
//!
//! A control **behind a modal surface** (an in-window dialog, the contract's
//! "Modal surfaces") refuses them too, at the moment of the change: text a
//! clipboard answers with once the dialog is up comes as late. The scrim
//! keeps the pointer from it and `keys.rs` the keyboard. The toolbar is under
//! no scrim, and behind the dialog all the same: its items refuse a click as
//! well, and are shown insensitive (`chrome::sync_covered`), with the primary
//! menu. The window's own buttons work.
//!
//! [`may_change`] is the one rule for all of these.
//!
//! What is inside a web page is WebKit's, in another process, and is not
//! refused.

use super::native::Native;
use super::{behind, Shared, WidgetEntry};
use aluminium_core::protocol::{Event, ModalToolbar, Prop, WidgetId, WindowId};
use gtk4::glib;
use gtk4::glib::translate::{IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use std::rc::{Rc, Weak};

/// Whether something blocks the window `widget` is in.
fn blocked(shared: &Shared, widget: &impl IsA<gtk4::Widget>) -> bool {
    let window = widget.root().and_downcast::<gtk4::Window>();
    window.is_some_and(|window| shared.sheets.borrow().blocks(Some(&window)))
}

/// Whether `widget` is disabled: it, or a container around it inside its
/// window, is insensitive (a window a block made insensitive is not
/// counted: that is [`blocked`]'s), or it is a text view that takes no
/// edits.
fn disabled(widget: &impl IsA<gtk4::Widget>) -> bool {
    let widget = widget.upcast_ref::<gtk4::Widget>();
    if widget
        .downcast_ref::<gtk4::TextView>()
        .is_some_and(|view| !view.is_editable())
    {
        return true;
    }
    let mut next = Some(widget.clone());
    while let Some(widget) = next {
        if widget.is::<gtk4::Window>() {
            return false;
        }
        // Its own flag: `is_sensitive` would count the window too.
        if !widget.property::<bool>("sensitive") {
            return true;
        }
        next = widget.parent();
    }
    false
}

/// Whether the user may change `widget` now, or do anything else to it: it
/// is not disabled, not behind a modal surface, and nothing blocks its
/// window. What the input method is `composing` as an alert takes the focus
/// is the user's, from before it, and still goes in; behind a modal surface
/// the composition is over (`behind.rs`).
fn may_change(
    shared: &Shared,
    widget: &impl IsA<gtk4::Widget>,
    composing: impl FnOnce() -> bool,
) -> bool {
    !disabled(widget)
        && !behind::is_covered(shared, widget.upcast_ref())
        && (!blocked(shared, widget) || composing())
}

/// Whether input to widget `id` is refused ([`may_change`]), or is what is
/// left of a drag that a modal surface ended.
pub(super) fn widget_refused(shared: &Shared, id: WidgetId) -> bool {
    root(shared, id)
        .is_some_and(|root| shared.held.is_over(&root) || !may_change(shared, &root, || false))
}

fn root(shared: &Shared, id: WidgetId) -> Option<gtk4::Widget> {
    let state = shared.state.borrow();
    state.widgets.get(&id).map(|entry| entry.native.root())
}

/// Whether widget `id` is a surface that is disabled and stays sensitive.
fn disabled_cell(shared: &Shared, id: WidgetId) -> bool {
    let state = shared.state.borrow();
    state.widgets.get(&id).is_some_and(
        |entry| matches!(&entry.native, Native::Surface { canvas, .. } if canvas.is_disabled()),
    )
}

/// Whether a press in the toolbar of `window` is refused ([`may_change`]). A
/// modal surface may leave its buttons alive.
fn toolbar_refused(shared: &Shared, window: WindowId) -> bool {
    let over = super::behind::has_modals(shared).then(|| super::keys::over_toolbar(shared, window));
    if over.flatten() == Some(ModalToolbar::Active) {
        return window_blocked(shared, window);
    }
    let header = {
        let state = shared.state.borrow();
        state.windows.get(&window).map(|w| w.chrome.header())
    };
    header.is_some_and(|header| !may_change(shared, &header, || false))
}

/// Whether something blocks `window`.
pub(super) fn window_blocked(shared: &Shared, window: WindowId) -> bool {
    let native = {
        let state = shared.state.borrow();
        state.windows.get(&window).map(|entry| entry.window.clone())
    };
    native.is_some_and(|window| blocked(shared, &window))
}

/// Whether `event` is input the user may not give, which is then undone.
pub(super) fn refuses(shared: &Rc<Shared>, event: &Event) -> bool {
    match *event {
        Event::Clicked { id } | Event::AccessibilityAction { id, .. } => {
            widget_refused(shared, id) || disabled_cell(shared, id)
        }
        Event::Submitted { id }
        | Event::AccessibilityAdjusted { id, .. }
        | Event::ContextMenuRequested { id, .. }
        | Event::RowSelectionChanged { id, .. }
        | Event::RowsActivated { id, .. }
        | Event::RowPressed { id, .. }
        | Event::RowMenuRequested { id, .. }
        | Event::SortRequested { id, .. } => widget_refused(shared, id),
        Event::Toggled { id, .. }
        | Event::ValueChanged { id, .. }
        | Event::SelectionChanged { id, .. }
        | Event::DateChanged { id, .. }
        | Event::ColorChanged { id, .. } => settle(shared, id, widget_refused(shared, id)),
        Event::ToolbarAction { window, item } => {
            let refused = toolbar_refused(shared, window)
                || super::chrome::item_widget(shared, window, item)
                    .is_some_and(|item| shared.held.is_over(&item));
            if refused {
                // A toggle flipped itself.
                super::chrome::restore_item(shared, window, item);
            }
            refused
        }
        Event::MenuAction {
            window: Some(window),
            ..
        }
        | Event::WindowCloseRequested { window } => window_blocked(shared, window),
        _ => false,
    }
}

/// [`refuses`] for the number that was typed in field `id`, which it takes as
/// the focus goes: one from before a modal surface came over it is in time.
pub(super) fn refuses_typed(shared: &Rc<Shared>, id: WidgetId) -> bool {
    let root = root(shared, id);
    let refused = root.is_some_and(|root| disabled(&root) || blocked(shared, &root));
    settle(shared, id, refused)
}

/// Undo the change of widget `id`'s value if it is `refused`, which it
/// returns.
fn settle(shared: &Rc<Shared>, id: WidgetId, refused: bool) -> bool {
    if refused {
        restore(shared, id);
    } else {
        keep(shared, id);
    }
    refused
}

/// Give widget `id` the value back that it had when the block began (or it
/// was disabled), or that the app has given it since.
fn restore(shared: &Rc<Shared>, id: WidgetId) {
    let Some(value) = shared.kept_values.borrow().get(&id).cloned() else {
        return;
    };
    let Some(mut entry) = shared.state.borrow_mut().widgets.remove(&id) else {
        return;
    };
    let was = shared.suppress.replace(true);
    super::props::apply(shared, id, &mut entry, value);
    shared.suppress.set(was);
    shared.state.borrow_mut().widgets.insert(id, entry);
}

/// Widget `id` took a value while it refuses others (what was typed in it
/// before): that is the one to give it back.
fn keep(shared: &Shared, id: WidgetId) {
    if let Some(kept) = shared.kept_values.borrow_mut().get_mut(&id) {
        let state = shared.state.borrow();
        if let Some(value) = state.widgets.get(&id).and_then(value) {
            *kept = value;
        }
    }
}

/// What the control holds, as the prop that sets it. Text is not among
/// them: an edit is stopped before it changes any.
fn value(entry: &WidgetEntry) -> Option<Prop> {
    Some(match &entry.native {
        Native::Check { check, .. } => Prop::Checked(check.is_active()),
        Native::Switch { switch, .. } => Prop::Checked(switch.is_active()),
        Native::Scale { scale, .. } => Prop::Value(scale.value()),
        Native::Spin(field) => Prop::Value(field.value()),
        Native::Select { drop_down, .. } => {
            let index = drop_down.selected();
            Prop::Selected((index != gtk4::INVALID_LIST_POSITION).then_some(index as usize)?)
        }
        Native::Radio { rows, .. } => {
            Prop::Selected(rows.iter().position(|(row, _)| row.is_active())?)
        }
        Native::Calendar(calendar) => Prop::DateValue(calendar.shown()),
        Native::ColorWell(well) => Prop::WellColor(well.shown()),
        _ => return None,
    })
}

/// What blocks changed, or a batch was applied while something blocks, a
/// control is disabled or a modal surface is shown: note the values the
/// refusing controls keep, and hold or release the buttons of the alerts
/// under one that blocks the whole app.
pub(super) fn sync(shared: &Shared) {
    let blocking = shared.sheets.borrow().any();
    let looks_disabled = shared.any_disabled.get();
    let over = shared.held.over();
    if blocking || looks_disabled || !over.is_empty() || behind::has_modals(shared) {
        let state = shared.state.borrow();
        let mut any_disabled = false;
        let mut values = std::collections::HashMap::new();
        // Most widgets have no value, and what is behind a dialog is asked
        // for only once one has.
        let covered = std::cell::OnceCell::new();
        for (id, entry) in &state.widgets {
            let value = value(entry);
            if value.is_none() && (!looks_disabled || any_disabled) {
                continue;
            }
            let root = entry.native.root();
            let off = disabled(&root);
            any_disabled |= off;
            let Some(value) = value else { continue };
            let covered = || covered.get_or_init(|| behind::covered(shared));
            // (What is over may still change its control, also when nothing
            // covers that any more.)
            if off
                || over.iter().any(|input| input.is_on(&root))
                || covered().contains(id)
                || (blocking && blocked(shared, &root))
            {
                values.insert(*id, value);
            }
        }
        shared.any_disabled.set(any_disabled);
        shared.kept_values.replace(values);
    } else {
        shared.kept_values.borrow_mut().clear();
    }
    super::alerts::hold_buttons(shared, shared.sheets.borrow().blocks(None));
}

/// Stop edits of `editable` (the text of widget `id`) the user may not make
/// ([`may_change`]).
pub(super) fn guard_text(shared: &Rc<Shared>, id: WidgetId, editable: &impl IsA<gtk4::Editable>) {
    guard_editable(shared, editable, move |shared| {
        super::ime::composing(shared, id)
    });
}

/// [`guard_text`] for a field the core has no widget for.
pub(super) fn guard_editable(
    shared: &Rc<Shared>,
    editable: &impl IsA<gtk4::Editable>,
    composing: impl Fn(&Shared) -> bool + Clone + 'static,
) {
    // The edits' signals are the inner `GtkText`'s.
    let text = editable
        .delegate()
        .unwrap_or_else(|| editable.clone().upcast());
    let stops = move |shared: &Weak<Shared>, text: &gtk4::Editable| {
        shared.upgrade().is_some_and(|shared| {
            let Some(text) = text.dynamic_cast_ref::<gtk4::Widget>() else {
                return false;
            };
            !shared.suppress.get() && !may_change(&shared, text, || composing(&shared))
        })
    };
    let (weak, stop) = (Rc::downgrade(shared), stops.clone());
    text.connect_insert_text(move |text, _, _| {
        if stop(&weak, text) {
            text.stop_signal_emission_by_name("insert-text");
        }
    });
    let weak = Rc::downgrade(shared);
    text.connect_delete_text(move |text, _, _| {
        if stops(&weak, text) {
            text.stop_signal_emission_by_name("delete-text");
        }
    });
}

/// [`guard_text`] for a text area.
pub(super) fn guard_buffer(shared: &Rc<Shared>, id: WidgetId, view: &gtk4::TextView) {
    let stops = {
        let (weak, view) = (Rc::downgrade(shared), view.downgrade());
        move || {
            let (Some(shared), Some(view)) = (weak.upgrade(), view.upgrade()) else {
                return false;
            };
            let composing = || super::ime::composing(&shared, id);
            !shared.suppress.get() && !may_change(&shared, &view, composing)
        }
    };
    let stop = stops.clone();
    view.buffer().connect_insert_text(move |buffer, _, _| {
        if stop() {
            buffer.stop_signal_emission_by_name("insert-text");
        }
    });
    view.buffer().connect_delete_range(move |buffer, _, _| {
        if stops() {
            buffer.stop_signal_emission_by_name("delete-range");
        }
    });
}

/// Close `popover` again when it opens in a blocked window, or by what a
/// modal surface has ended; whether it does. (Behind a modal surface `behind.rs` does, as it takes the focus.)
pub(super) fn keep_closed(shared: &Shared, popover: &gtk4::Popover) -> bool {
    let of = popover.parent();
    let refused = blocked(shared, popover) || of.is_some_and(|of| shared.held.is_over(&of));
    if refused {
        let popover = popover.clone();
        // Not inside its own `map`.
        glib::idle_add_local_full(glib::Priority::HIGH, move || {
            popover.popdown();
            glib::ControlFlow::Break
        });
    }
    refused
}

/// Stop (or let through again) every button inside `root`: its `clicked`
/// handlers do not run. Its look stays.
pub(super) fn hold(root: &gtk4::Widget, held: bool) {
    if let Some(button) = root.downcast_ref::<gtk4::Button>() {
        use glib::gobject_ffi as gobject;
        let object = button.upcast_ref::<glib::Object>().to_glib_none();
        let change = match held {
            true => gobject::g_signal_handlers_block_matched,
            false => gobject::g_signal_handlers_unblock_matched,
        };
        // SAFETY: `button` is alive for the calls; `clicked` is a signal of
        // every `GtkButton`; matching by the signal's id alone reads none of
        // the null arguments.
        unsafe {
            let clicked = gobject::g_signal_lookup(
                c"clicked".as_ptr(),
                gtk4::Button::static_type().into_glib(),
            );
            change(
                object.0,
                gobject::G_SIGNAL_MATCH_ID,
                clicked,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        return;
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        hold(&widget, held);
        child = widget.next_sibling();
    }
}
