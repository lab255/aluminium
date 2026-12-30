//! The keyboard while a modal surface (`Prop::Modal`) is shown: what is
//! behind it is not GTK's focus widget.
//!
//! The dispatch in `keys.rs` gives a control behind a dialog no key. But the
//! focus widget gets text without one: what an input method composes and
//! commits, what the emoji chooser and the context menu it has open insert.
//! So such a control does not keep GTK's focus. It is set aside
//! ([`keep_in_reach`]), and has the focus back, with its selection and caret,
//! when nothing is over it any more and nothing else took the focus.
//!
//! The core is told nothing of it: a control behind a dialog keeps the focus
//! it had for the core, which gives it back itself where the dialog had it
//! (`modal_focus.rs` there).

use super::chrome::ItemWidget;
use super::{focus, keys, Shared};
use aluminium_core::protocol::{WidgetId, WidgetKind, WindowId};
use gtk4::prelude::*;
use std::iter::successors;
use std::rc::Rc;

/// What had the focus of a window when a modal surface came over it.
pub(super) struct SetAside {
    window: WindowId,
    view: gtk4::glib::WeakRef<gtk4::Widget>,
    /// The widget it is, or is in; `None` for a toolbar's search field.
    widget: Option<WidgetId>,
}

/// Set aside the focus widget of each window when it is behind a modal
/// surface, or give the focus back to what was, when it no longer is.
pub(super) fn keep_in_reach(shared: &Rc<Shared>) {
    let windows: Vec<(WindowId, gtk4::Window)> = {
        let state = shared.state.borrow();
        let modals = state.widgets.values().any(|entry| entry.state.modal);
        if !modals && shared.set_aside.borrow().is_empty() {
            return;
        }
        let mut aside = shared.set_aside.borrow_mut();
        aside.retain(|aside| state.windows.contains_key(&aside.window));
        let windows = state.windows.iter();
        windows
            .map(|(id, entry)| (*id, entry.window.clone().upcast()))
            .collect()
    };
    for (id, window) in windows {
        // GTK leaves the focus in a menu that has closed.
        let focus = gtk4::prelude::RootExt::focus(&window);
        match focus.filter(|focus| focus.is_mapped()) {
            Some(focus) => {
                let widget = focus::widget_for(&shared.state.borrow(), &focus);
                if widget.is_none() && !in_search_field(shared, id, &focus) {
                    // An alert's, or a menu's: neither is behind.
                    continue;
                }
                take(shared, id);
                if keys::is_behind_modal(shared, id, &focus) {
                    set_aside(shared, id, &window, focus, widget);
                }
            }
            None => {
                let Some(aside) = take(shared, id) else {
                    continue;
                };
                let view = aside.view.upgrade().filter(|view| {
                    view.root().is_some_and(|root| root == window)
                        && view.is_sensitive()
                        && aside.widget.is_none_or(|id| may_keep_focus(shared, id))
                });
                // Disabled or hidden meanwhile, it has lost the focus.
                let Some(view) = view else { continue };
                if keys::is_behind_modal(shared, id, &view) {
                    shared.set_aside.borrow_mut().push(aside);
                } else {
                    give_back(&view);
                }
            }
        }
    }
}

fn take(shared: &Shared, window: WindowId) -> Option<SetAside> {
    let mut all = shared.set_aside.borrow_mut();
    let at = all.iter().position(|aside| aside.window == window)?;
    Some(all.remove(at))
}

fn set_aside(
    shared: &Shared,
    id: WindowId,
    window: &gtk4::Window,
    focus: gtk4::Widget,
    widget: Option<WidgetId>,
) {
    // The focus may be in something the control has open.
    let up = successors(Some(focus.clone()), |w| w.parent());
    let popovers = up.filter_map(|w| w.downcast::<gtk4::Popover>().ok());
    let outer = popovers.last().and_then(|popover| popover.parent());
    let view = outer.unwrap_or(focus);
    shared.set_aside.borrow_mut().push(SetAside {
        window: id,
        view: view.downgrade(),
        widget,
    });
    // An emoji chooser or a context menu writes without the focus too.
    let children = successors(view.first_child(), |w| w.next_sibling());
    for popover in children.filter_map(|w| w.downcast::<gtk4::Popover>().ok()) {
        popover.popdown();
    }
    gtk4::prelude::GtkWindowExt::set_focus(window, None::<&gtk4::Widget>);
    // After: GTK leaves out a reset it thinks is not needed, and it always
    // is once the focus has gone.
    end_composition(&view);
}

/// Without the focus an input method may keep what it is composing, and
/// commit it later.
fn end_composition(view: &gtk4::Widget) {
    if let Some(view) = view.downcast_ref::<gtk4::TextView>() {
        view.reset_im_context();
    } else if let Some(text) = view.downcast_ref::<gtk4::Text>() {
        // GTK resets the input method of a text that cannot be edited, and
        // has no call for it alone.
        if text.is_editable() {
            text.set_editable(false);
            text.set_editable(true);
        }
    }
}

fn give_back(view: &gtk4::Widget) {
    let still = focus::followed_by(view);
    for viewport in &still {
        viewport.set_scroll_to_focus(false);
    }
    match view.downcast_ref::<gtk4::Text>() {
        // `grab_focus` selects all.
        Some(text) => text.grab_focus_without_selecting(),
        None => view.grab_focus(),
    };
    for viewport in &still {
        viewport.set_scroll_to_focus(true);
    }
}

/// Whether widget `id`, which had the focus, could have it still.
fn may_keep_focus(shared: &Shared, id: WidgetId) -> bool {
    let state = shared.state.borrow();
    state.widgets.get(&id).is_some_and(|entry| {
        // The core does not hear of the focus of these.
        let unheard = [WidgetKind::Label, WidgetKind::WebView, WidgetKind::LogView];
        let up = successors(Some(entry.native.root()), |w| w.parent());
        let shown = || {
            up.take_while(|w| !w.is::<gtk4::Window>())
                .all(|w| w.is_visible())
        };
        (unheard.contains(&entry.kind) && shown()) || focus::can_take_focus(entry)
    })
}

/// Whether `focus` is in a search field of `window`'s toolbar.
fn in_search_field(shared: &Shared, window: WindowId, focus: &gtk4::Widget) -> bool {
    let state = shared.state.borrow();
    let Some(entry) = state.windows.get(&window) else {
        return false;
    };
    let field = focus.ancestor(gtk4::SearchEntry::static_type());
    field.is_some_and(|field| {
        let items = entry.chrome.items();
        let is_it = |item: &ItemWidget| matches!(item, ItemWidget::Search(s) if *s == field);
        items.iter().any(|(_, item)| is_it(item))
    })
}

/// The widget of `window` that is set aside, which has the focus for the core
/// still.
pub(super) fn focused(shared: &Shared, window: WindowId) -> Option<WidgetId> {
    let all = shared.set_aside.borrow();
    all.iter().find(|aside| aside.window == window)?.widget
}
