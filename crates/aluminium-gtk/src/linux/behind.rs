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
//! What had the focus as the dialog opened stays the one set aside: only the
//! app's own request for another control behind it changes that ([`ask`]).
//!
//! The core is told nothing of it: a control behind a dialog keeps the focus
//! it had for the core, which gives it back itself where the dialog had it
//! (`modal_focus.rs` there).
//!
//! What writes to a control without its having the focus (assistive
//! technology, a late answer of the clipboard, a click in the toolbar, which
//! is under no scrim) is `refuse.rs`'s, which asks [`is_covered`].

use super::chrome::ItemWidget;
use super::{focus, ime, keys, number, Shared};
use aluminium_core::protocol::{ModalToolbar, WidgetId, WidgetKind, WindowId};
use gtk4::prelude::*;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::iter::successors;
use std::rc::Rc;

/// What had the focus of a window when a modal surface came over it.
pub(super) struct SetAside {
    window: WindowId,
    /// The topmost modal surface.
    modal: WidgetId,
    /// `None`: nothing behind it had the focus, or it is the core's to give
    /// back, since something in the dialog has had it.
    view: Option<Kept>,
    /// The widget it is, or is in; `None` for a control of the toolbar.
    widget: Option<WidgetId>,
}

impl SetAside {
    fn nothing(window: WindowId, modal: WidgetId) -> Self {
        SetAside {
            window,
            modal,
            view: None,
            widget: None,
        }
    }
}

/// A control that had the focus and is to have it back as it was. GTK selects
/// all of a field that gets the focus, and nothing of a text once another has
/// something selected (the primary selection is one for all); either way the
/// next letter would not go where the user left off, or replace all of it.
pub(super) struct Kept {
    view: gtk4::glib::WeakRef<gtk4::Widget>,
    selected: Option<Selected>,
}

/// What was selected in a text: from where, the caret, and a hash of all of the
/// text, which may be long, or a password.
#[derive(Clone, Copy)]
struct Selected(i32, i32, u64);

/// The selection of `view`, if it is a text: from where, and the caret.
fn selection(view: &gtk4::Widget) -> Option<(i32, i32)> {
    if let Some(text) = view.downcast_ref::<gtk4::Text>() {
        return Some((text.property("selection-bound"), text.position()));
    }
    let buffer = view.downcast_ref::<gtk4::TextView>()?.buffer();
    let at = |mark| buffer.iter_at_mark(&mark).offset();
    Some((at(buffer.selection_bound()), at(buffer.get_insert())))
}

fn hash(view: &gtk4::Widget) -> u64 {
    let mut hasher = DefaultHasher::new();
    if let Some(text) = view.downcast_ref::<gtk4::Text>() {
        text.text().hash(&mut hasher);
    } else if let Some(view) = view.downcast_ref::<gtk4::TextView>() {
        let (start, end) = view.buffer().bounds();
        view.buffer().text(&start, &end, true).hash(&mut hasher);
    }
    hasher.finish()
}

impl Selected {
    fn of(view: &gtk4::Widget) -> Option<Self> {
        let (anchor, caret) = selection(view).filter(|(anchor, caret)| anchor != caret)?;
        Some(Selected(anchor, caret, hash(view)))
    }

    /// Select it in `view` again if that lost it and is the same otherwise.
    fn again(self, view: &gtk4::Widget) {
        let left = selection(view);
        if left.is_none_or(|(anchor, caret)| anchor != caret) {
            return;
        }
        // The display may still have to tell that the dialog's text gave up the
        // primary selection, which would end a new one: after that.
        view.display().sync();
        let weak = view.downgrade();
        gtk4::glib::idle_add_local_once(move || {
            let Some(view) = weak.upgrade() else { return };
            let Selected(anchor, caret, text) = self;
            if selection(&view) != left || hash(&view) != text {
                return;
            }
            if let Some(text) = view.downcast_ref::<gtk4::Text>() {
                text.select_region(anchor, caret);
            } else if let Some(view) = view.downcast_ref::<gtk4::TextView>() {
                let buffer = view.buffer();
                let at = |offset| buffer.iter_at_offset(offset);
                buffer.select_range(&at(caret), &at(anchor));
            }
        });
    }
}

impl Kept {
    pub(super) fn of(view: &gtk4::Widget) -> Self {
        Kept {
            view: view.downgrade(),
            selected: Selected::of(view),
        }
    }

    fn view(&self) -> Option<gtk4::Widget> {
        self.view.upgrade()
    }

    /// Give it the focus again.
    pub(super) fn give_back(&self) {
        let Some(view) = self.view() else { return };
        give_back(&view);
        if let Some(selected) = self.selected {
            selected.again(&view);
        }
    }
}

/// What lost the focus to something else of its window, as it was.
pub(super) struct Lent {
    window: WindowId,
    kept: Kept,
    /// What took it: a popover's panel, which has the focus first. Once that
    /// has gone, the other has it back as it was. `None` for a dialog, which
    /// covers what is behind it.
    taker: Option<gtk4::glib::WeakRef<gtk4::Widget>>,
}

impl Lent {
    /// The popover is there still.
    fn is_open(&self) -> bool {
        let taker = self.taker.as_ref().and_then(|taker| taker.upgrade());
        taker.is_some_and(|taker| taker.root().is_some())
    }
}

/// Something else of `target`'s window is about to have the focus: what has it
/// now has it back later as it was ([`repay`]), if that is a dialog's, or gone
/// by then.
pub(super) fn lend(shared: &Shared, target: &gtk4::Widget) {
    let window = target.root().and_downcast::<gtk4::ApplicationWindow>();
    let Some(window) = window else { return };
    let Some(focus) = gtk4::prelude::RootExt::focus(&window) else {
        return;
    };
    let id = {
        let state = shared.state.borrow();
        let mut windows = state.windows.iter();
        windows.find(|(_, w)| w.window == window).map(|(id, _)| *id)
    };
    let Some(id) = id else { return };
    let taker = match has_modals(shared) && keys::is_behind_modal(shared, id, &focus) {
        true => None,
        false if focus.is::<gtk4::Text>() || focus.is::<gtk4::TextView>() => {
            Some(target.downgrade())
        }
        false => return,
    };
    let kept = Kept::of(&focus);
    let mut lent = shared.lent.borrow_mut();
    lent.retain(|lent| lent.kept.view().as_ref() != Some(&focus));
    lent.push(Lent {
        window: id,
        kept,
        taker,
    });
}

/// Give the focus to `target` as it had it, if a dialog or a popover, now
/// closed, took it from there. Whether one did.
pub(super) fn repay(shared: &Shared, target: &gtk4::Widget) -> bool {
    let view = inner(target);
    let kept = {
        let mut lent = shared.lent.borrow_mut();
        let ours = |lent: &Lent| lent.kept.view().as_ref() == Some(&view);
        let Some(at) = lent.iter().position(ours) else {
            return false;
        };
        let lent = lent.remove(at);
        if lent.is_open() {
            return false;
        }
        lent.kept
    };
    kept.give_back();
    true
}

/// Whether a modal surface may be shown.
pub(super) fn has_modals(shared: &Shared) -> bool {
    let state = shared.state.borrow();
    state.widgets.values().any(|entry| entry.state.modal)
}

/// The widgets behind the modal surfaces of all windows.
pub(super) fn covered(shared: &Shared) -> HashSet<WidgetId> {
    if !has_modals(shared) {
        return HashSet::new();
    }
    let windows: Vec<WindowId> = shared.state.borrow().windows.keys().copied().collect();
    let behind = |window| {
        let modal = keys::topmost_modal(shared, window)?;
        Some(keys::before(shared, window, modal))
    };
    windows.into_iter().filter_map(behind).flatten().collect()
}

/// Whether `widget` is behind a modal surface, so that the user can do
/// nothing to it: it is in the content, or in the header bar.
pub(super) fn is_covered(shared: &Shared, widget: &gtk4::Widget) -> bool {
    if !has_modals(shared) || number::shows(widget) {
        return false;
    }
    let window = {
        let state = shared.state.borrow();
        let root = widget.root().and_downcast::<gtk4::ApplicationWindow>();
        let mut windows = state.windows.iter();
        root.and_then(|root| windows.find(|(_, w)| w.window == root).map(|(id, _)| *id))
    };
    window.is_some_and(|window| keys::is_behind_modal(shared, window, widget))
}

/// Whether a modal surface ends what the user is doing with `widget`. As
/// [`is_covered`], but a dialog may leave the toolbar's buttons alive, though
/// not its search fields, and never has the window's own buttons.
pub(super) fn is_ended(shared: &Shared, widget: &gtk4::Widget) -> bool {
    let in_header = {
        let state = shared.state.borrow();
        let mut windows = state.windows.iter();
        windows.find_map(|(id, entry)| {
            let inside = widget.is_ancestor(&entry.chrome.header());
            inside.then(|| (*id, entry.chrome.has(widget)))
        })
    };
    let Some((window, item)) = in_header else {
        return is_covered(shared, widget);
    };
    let over = || keys::over_toolbar(shared, window);
    match item {
        Some(ItemWidget::Search(_)) => over().is_some(),
        Some(_) => over().is_some_and(|toolbar| toolbar != ModalToolbar::Active),
        None => false,
    }
}

/// Set aside the focus widget of each window when it is behind a modal
/// surface, or give the focus back to what was, when it no longer is.
pub(super) fn keep_in_reach(shared: &Rc<Shared>) {
    shared.lent.borrow_mut().retain(|lent| match lent.taker {
        Some(_) => lent.is_open(),
        None => keys::topmost_modal(shared, lent.window).is_some(),
    });
    if !has_modals(shared) && shared.set_aside.borrow().is_empty() {
        return;
    }
    let windows: Vec<(WindowId, gtk4::Window)> = {
        let state = shared.state.borrow();
        let mut aside = shared.set_aside.borrow_mut();
        aside.retain(|aside| state.windows.contains_key(&aside.window));
        let windows = state.windows.iter();
        windows
            .map(|(id, entry)| (*id, entry.window.clone().upcast()))
            .collect()
    };
    for (id, window) in windows {
        let focus = gtk4::prelude::RootExt::focus(&window).filter(|f| !in_closed_menu(f));
        if focus.as_ref().is_some_and(|f| over_all(shared, id, f)) {
            continue;
        }
        let was = take(shared, id);
        let modal = keys::topmost_modal(shared, id);
        let behind = |view: &gtk4::Widget| keys::is_behind_modal(shared, id, view);
        let now = match (modal, focus) {
            (Some(modal), Some(focus)) if behind(&focus) => {
                let view = control(&focus);
                // The first stays, or what a dialog had that another covers.
                let first = match was {
                    Some(was) if was.view.is_some() || was.modal == modal => {
                        SetAside { modal, ..was }
                    }
                    _ => SetAside {
                        view: Some(Kept::of(&view)),
                        widget: focus::widget_for(&shared.state.borrow(), &focus),
                        ..SetAside::nothing(id, modal)
                    },
                };
                leave(shared, &window, &view);
                Some(first)
            }
            (Some(modal), Some(_)) => {
                let kept = was.and_then(|was| was.view);
                let mut lent = shared.lent.borrow_mut();
                lent.extend(kept.map(|kept| Lent {
                    window: id,
                    kept,
                    taker: None,
                }));
                Some(SetAside::nothing(id, modal))
            }
            (modal, None) => {
                let view = was.as_ref().and_then(|was| usable(shared, &window, was));
                match (view, modal) {
                    (Some(view), Some(modal)) if behind(&view) => {
                        was.map(|was| SetAside { modal, ..was })
                    }
                    (view, modal) => {
                        let kept = was.and_then(|was| was.view);
                        if let Some(kept) = kept.filter(|_| view.is_some()) {
                            kept.give_back();
                        }
                        modal.map(|modal| SetAside::nothing(id, modal))
                    }
                }
            }
            (None, Some(_)) => None,
        };
        shared.set_aside.borrow_mut().extend(now);
    }
}

/// Whether GTK left `focus` in a menu that has closed, or on its title in a
/// menu bar.
fn in_closed_menu(focus: &gtk4::Widget) -> bool {
    let title = || {
        let mut children = successors(focus.first_child(), |w| w.next_sibling());
        let open = children.any(|w| w.is::<gtk4::Popover>() && w.is_visible());
        focus
            .parent()
            .is_some_and(|bar| bar.is::<gtk4::PopoverMenuBar>())
            && !open
    };
    !focus.is_mapped() || title()
}

/// The app asks for the focus for widget `id`, whose control is `target`:
/// whether that is behind a modal surface, and so has it once nothing is
/// over it. What is set aside already stays as it is, selection and all.
pub(super) fn ask(shared: &Shared, id: WidgetId, target: &gtk4::Widget) -> bool {
    let window = {
        let state = shared.state.borrow();
        let root = target.root().and_downcast::<gtk4::ApplicationWindow>();
        let mut windows = state.windows.iter();
        root.and_then(|root| windows.find(|(_, w)| w.window == root).map(|(id, _)| *id))
    };
    let Some(window) = window else { return false };
    let modal = keys::topmost_modal(shared, window);
    let Some(modal) = modal.filter(|_| keys::is_behind_modal(shared, window, target)) else {
        return false;
    };
    let was = take(shared, window);
    let now = was
        .filter(|was| was.widget == Some(id))
        .unwrap_or(SetAside {
            view: Some(Kept::of(&inner(target))),
            widget: Some(id),
            ..SetAside::nothing(window, modal)
        });
    shared.set_aside.borrow_mut().push(now);
    true
}

/// What GTK focuses in `target`: a text field's text.
fn inner(target: &gtk4::Widget) -> gtk4::Widget {
    let editable = target.dynamic_cast_ref::<gtk4::Editable>();
    let text = editable.and_then(|e| e.delegate());
    let text = text.and_then(|text| text.dynamic_cast().ok());
    text.unwrap_or_else(|| target.clone())
}

fn take(shared: &Shared, window: WindowId) -> Option<SetAside> {
    let mut all = shared.set_aside.borrow_mut();
    let at = all.iter().position(|aside| aside.window == window)?;
    Some(all.remove(at))
}

/// The control `aside` keeps, unless it was disabled or hidden meanwhile, or
/// is gone: then it has lost the focus.
fn usable(shared: &Shared, window: &gtk4::Window, aside: &SetAside) -> Option<gtk4::Widget> {
    let view = aside.view.as_ref()?.view()?;
    let usable = view.root().is_some_and(|root| root == *window)
        && match aside.widget {
            Some(id) => view.is_sensitive() && may_keep_focus(shared, id),
            // In the toolbar, all insensitive under the modal surface: what
            // the app disabled there does not take the focus as it is given.
            None => view.is_mapped(),
        };
    usable.then_some(view)
}

/// The control `focus` is, or that has it in something it has open.
fn control(focus: &gtk4::Widget) -> gtk4::Widget {
    let up = successors(Some(focus.clone()), |w| w.parent());
    let popovers = up.filter_map(|w| w.downcast::<gtk4::Popover>().ok());
    let outer = popovers.last().and_then(|popover| popover.parent());
    outer.unwrap_or_else(|| focus.clone())
}

/// Take the focus from `view`, in `window`.
fn leave(shared: &Shared, window: &gtk4::Window, view: &gtk4::Widget) {
    // An emoji chooser or a context menu writes without the focus too.
    let children = successors(view.first_child(), |w| w.next_sibling());
    for popover in children.filter_map(|w| w.downcast::<gtk4::Popover>().ok()) {
        popover.popdown();
    }
    gtk4::prelude::GtkWindowExt::set_focus(window, None::<&gtk4::Widget>);
    // After: GTK leaves out a reset it thinks is not needed, and it always
    // is once the focus has gone.
    end_composition(shared, view);
}

/// Without the focus an input method may keep what it is composing, and
/// commit it later. A control that composes nothing is not touched.
fn end_composition(shared: &Shared, view: &gtk4::Widget) {
    let id = focus::widget_for(&shared.state.borrow(), view);
    if !ime::marked(view) && !id.is_some_and(|id| ime::composing(shared, id)) {
        return;
    }
    if let Some(view) = view.downcast_ref::<gtk4::TextView>() {
        view.reset_im_context();
    } else if let Some(text) = view.downcast_ref::<gtk4::Text>() {
        // GTK has no call for it alone, but resets the input method of a
        // text whose selection is set: to what it is. (Making it not
        // editable does too, and forgets what could be undone.)
        let caret = text.position();
        let anchor = match text.selection_bounds() {
            Some((start, end)) if end == caret => start,
            Some((_, end)) => end,
            None => caret,
        };
        text.select_region(anchor, caret);
    }
}

/// Give the focus to `view`, which had it: nothing scrolls, and a field's
/// selection stays.
pub(super) fn give_back(view: &gtk4::Widget) {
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

/// Whether `focus` is in an alert or an open menu of `window`, which no
/// modal surface is over. The menu of a text field is that field's.
fn over_all(shared: &Shared, window: WindowId, focus: &gtk4::Widget) -> bool {
    let has = |kind| focus.ancestor(kind).is_some();
    #[cfg(feature = "libadwaita")]
    let in_alert = has(libadwaita::Dialog::static_type());
    // GTK's own is a window.
    #[cfg(not(feature = "libadwaita"))]
    let in_alert = false;
    let of_a_control = || {
        focus::widget_for(&shared.state.borrow(), focus).is_some()
            || in_search_field(shared, window, focus)
    };
    (in_alert || has(gtk4::PopoverMenu::static_type()) || has(gtk4::PopoverMenuBar::static_type()))
        && !of_a_control()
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
