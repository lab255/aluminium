//! Who has the focus of a window while a page's `prompt` is there, and who has
//! it afterwards.
//!
//! UIKit's own dialogs do this for themselves; a `prompt` is only a view
//! ([`PromptView`]). What had the focus is kept for the window, not for the
//! dialog, so that it outlives any dialog and whatever covers one.
//!
//! | The `prompt` is | has the focus | when that ends |
//! |---|---|---|
//! | shown | the `prompt` | as below |
//! | covered by something presented later | what covers it | the `prompt` again; what was kept, if it went meanwhile |
//! | shown, and the app is away | as it was | the `prompt`, or what was kept |
//! | in a window behind | as it was, and the window in front has the keyboard | the `prompt`, once the window is the key one; or what was kept, then too |
//! | leaving or gone, and another waits | the next one | what was kept |
//! | leaving or gone | what was kept, or nothing | |
//!
//! What was kept changes in three ways only: the app gives the focus to a
//! control, which then has it afterwards; the control loses it for good; or it
//! goes away. Something presented has a focus of its own, so there is one to
//! keep for each layer of the window.
//!
//! The app hears nothing of the focus that a `prompt` takes and gives back, as
//! with an `alert`: for the app the control has it all the time. So no handler
//! of the app's runs for it, which could answer with a change of its own.
//!
//! The same goes for the app's own dialogs, drawn in the window's content
//! (`Prop::Modal`), where nothing in one can take the focus: what is behind it
//! has the focus for the app still, but not the keyboard
//! ([`Shared::keep_in_reach`]).

use super::input::is_hidden;
use super::prompt::PromptView;
use super::*;
use objc2::rc::Weak as WeakView;
use objc2::Message;

/// By window, what had the focus: one view for each layer. A window is in it
/// for as long as something keeps the focus from its views, also with none.
pub(super) type KeptFocus = RefCell<HashMap<u32, Vec<WeakView<UIView>>>>;

/// By window, what had the keyboard when a modal surface came over it.
pub(super) type SetAside = RefCell<HashMap<u32, WeakView<UIView>>>;

impl Shared {
    /// Nothing behind a modal surface is the first responder: that has what
    /// the on-screen keyboard types, and what the edit menu pastes, without a
    /// key that passes the dispatcher. It is it again when nothing is over it
    /// any more, unless something else took the focus.
    pub(super) fn keep_in_reach(&self) {
        let windows: Vec<_> = self.windows.borrow().keys().copied().collect();
        for window in windows.into_iter().map(WindowId) {
            // UIKit's dialogs and a `prompt` see to it themselves.
            if self.is_covered(window) || self.kept_focus.borrow().contains_key(&window.0) {
                continue;
            }
            self.keep_window_in_reach(window);
        }
    }

    fn keep_window_in_reach(&self, window: WindowId) {
        let Some(native) = self.native_window(window) else {
            self.set_aside.borrow_mut().remove(&window.0);
            return;
        };
        let has = first_responder(&native);
        let has = has.filter(|view| !std::ptr::eq::<UIView>(&**view, &**native));
        let aside = self.set_aside.borrow().get(&window.0).map(WeakView::load);
        if has.is_none() && aside.is_none() {
            return;
        }
        let order = self.order(window);
        let modal = self.top_modal(&order).is_some();
        let reached = |id| !modal || order.contains(&id);
        if let Some(view) = has {
            let behind = self.widget_around(&view).is_some_and(|id| !reached(id));
            // Before UIKit says that it lost the focus: see `is_set_aside`.
            let mut aside = self.set_aside.borrow_mut();
            aside.remove(&window.0);
            if behind {
                aside.insert(window.0, WeakView::from_retained(&view));
                drop(aside);
                native.becomeFirstResponder();
            }
            return;
        }
        let view = aside.flatten().filter(|view| is_in(view, &native));
        let its = view.and_then(|view| Some((self.widget_around(&view)?, view)));
        // A field has the focus for the app too, a page never has.
        let still = its.filter(|(id, view)| {
            let field = self.widgets.borrow()[&id.0].editor().is_some();
            !is_hidden(view) && self.focused.get() == field.then_some(*id)
        });
        match still {
            Some((id, _)) if !reached(id) => {}
            still => {
                self.set_aside.borrow_mut().remove(&window.0);
                if let Some((_, view)) = still {
                    view.becomeFirstResponder();
                }
            }
        }
    }

    /// Whether `view` lost the keyboard to a modal surface over it only.
    pub(super) fn is_set_aside(&self, view: &UIView) -> bool {
        let aside = self.set_aside.borrow();
        let mut aside = aside.values().filter_map(WeakView::load);
        aside.any(|other| std::ptr::eq(&*other, view))
    }

    /// The widget that `view` is, or is in.
    fn widget_around(&self, view: &UIView) -> Option<WidgetId> {
        let views = self.by_ptr.borrow();
        let mut up = Some(view.retain());
        while let Some(view) = up {
            if let Some(id) = views.get(&ptr_key(&view)) {
                return Some(*id);
            }
            up = view.superview();
        }
        None
    }

    /// A `prompt` is about to take the focus of `window`.
    pub(super) fn keep_focus(&self, window: WindowId) {
        let Some(native) = self.native_window(window) else {
            return;
        };
        let Some(had) = first_responder(&native) else {
            return;
        };
        let (layer, top) = (layer_of(&native, &had), top_layer(&native));
        // The window itself is it for a button; under what is presented, it is
        // for want of anything else.
        let is_window = std::ptr::eq::<UIView>(&*had, &**native);
        if prompt_of(&had).is_some() || (is_window && top.is_some()) {
            return;
        }
        let mut kept = self.kept_focus.borrow_mut();
        let kept = kept.entry(window.0).or_default();
        kept.retain(|view| view.load().is_some_and(|view| is_in(&view, &native)));
        let known = |view: &WeakView<UIView>| {
            view.load()
                .is_some_and(|view| layer_of(&native, &view) == layer)
        };
        if !kept.iter().any(known) {
            kept.push(WeakView::from_retained(&had));
        }
    }

    /// The app gives the focus to `view` while the window has something to
    /// keep it from: it gets it afterwards. False if there is no such thing.
    pub(super) fn focus_later(&self, window: WindowId, view: &UIView) -> bool {
        let Some(native) = self.native_window(window) else {
            return false;
        };
        let mut all = self.kept_focus.borrow_mut();
        if !all.contains_key(&window.0) && self.prompt_in(window).is_none() {
            return false;
        }
        let kept = all.entry(window.0).or_default();
        let layer = layer_of(&native, view);
        kept.retain(|other| {
            other
                .load()
                .is_some_and(|other| layer_of(&native, &other) != layer)
        });
        kept.push(WeakView::from_retained(&view.retain()));
        true
    }

    /// Whether `view` is to have the focus back.
    pub(super) fn is_kept(&self, view: &UIView) -> bool {
        let kept = self.kept_focus.borrow();
        let mut kept = kept.values().flatten();
        kept.any(|other| {
            other
                .load()
                .is_some_and(|other| std::ptr::eq(&*other, view))
        })
    }

    /// `view` is not to have the focus back.
    pub(super) fn forget_focus(&self, view: &UIView) {
        for kept in self.kept_focus.borrow_mut().values_mut() {
            kept.retain(|other| {
                other
                    .load()
                    .is_some_and(|other| !std::ptr::eq(&*other, view))
            });
        }
    }

    /// `window` is closing.
    pub(super) fn forget_window_focus(&self, window: WindowId) {
        self.kept_focus.borrow_mut().remove(&window.0);
    }

    /// Whether the focus of a window waits for what covers it to go, or for the
    /// window to come to the front.
    pub(super) fn focus_waits(&self) -> bool {
        !self.kept_focus.borrow().is_empty()
    }

    pub(super) fn give_all_focus_back(&self) {
        let windows: Vec<_> = self.kept_focus.borrow().keys().copied().collect();
        for window in windows {
            self.give_focus_back(WindowId(window));
        }
    }

    /// Give the focus of `window` to what had it, if there is no `prompt` any
    /// more, nothing covers it and it is in front.
    pub(super) fn give_focus_back(&self, window: WindowId) {
        let Some(native) = self.native_window(window) else {
            self.forget_window_focus(window);
            return;
        };
        if self.prompt_in(window).is_some() || self.taking_focus.get() {
            return;
        }
        let has = first_responder(&native);
        let left = has.as_deref().and_then(prompt_of);
        // The user is in another window, and so is the focus for the app: this
        // one has its own back once it is in front.
        if !native.isKeyWindow() {
            if let Some(left) = left {
                left.endEditing(true);
                left.resignFirstResponder();
            }
            return;
        }
        let top = top_layer(&native);
        let kept = self.kept_focus.borrow_mut().remove(&window.0);
        let waits = kept.is_some() && top.is_some();
        let alive = kept.into_iter().flatten().filter_map(|view| view.load());
        let alive = alive.filter(|view| is_in(view, &native) && !is_hidden(view));
        let (now, later): (Vec<_>, Vec<_>) = alive.partition(|view| layer_of(&native, view) == top);
        if waits {
            let later = later.iter().map(WeakView::from_retained).collect();
            self.kept_focus.borrow_mut().insert(window.0, later);
        }
        // Unless something has it already, such as what the user touched.
        let free = left.is_some() || has.is_none_or(|has| std::ptr::eq::<UIView>(&*has, &**native));
        let back = now.first().filter(|_| free);
        if back.is_some_and(|view| view.becomeFirstResponder()) {
            // A dialog of the app's may have come over it meanwhile.
            self.keep_in_reach();
            return;
        }
        if let Some(left) = left {
            left.endEditing(true);
            left.resignFirstResponder();
        }
    }

    fn native_window(&self, window: WindowId) -> Option<Retained<UIWindow>> {
        let windows = self.windows.borrow();
        windows.get(&window.0).map(|entry| entry.window.clone())
    }
}

pub(super) fn first_responder(view: &UIView) -> Option<Retained<UIView>> {
    if view.isFirstResponder() {
        return Some(view.retain());
    }
    view.subviews()
        .iter()
        .find_map(|view| first_responder(&view))
}

/// The `prompt` that `view` belongs to.
fn prompt_of(view: &UIView) -> Option<Retained<PromptView>> {
    let mut up = Some(view.retain());
    while let Some(view) = up {
        up = view.superview();
        if let Ok(prompt) = view.downcast::<PromptView>() {
            return Some(prompt);
        }
    }
    None
}

fn is_in(view: &UIView, window: &UIWindow) -> bool {
    std::ptr::eq::<UIView>(view, &**window) || view.isDescendantOfView(window)
}

/// What `window` presents, from the lowest to the topmost.
fn presented(window: &UIWindow) -> Vec<Retained<UIViewController>> {
    let mut all = Vec::new();
    let mut top = window.rootViewController();
    while let Some(over) = top.and_then(|top| top.presentedViewController()) {
        all.push(over.clone());
        top = Some(over);
    }
    all
}

/// The presented controller that `view` belongs to; none for the window's own
/// content. Only to be compared.
fn layer_of(window: &UIWindow, view: &UIView) -> Option<usize> {
    let over = presented(window).into_iter().rev().find(|over| {
        let its = over.viewIfLoaded();
        its.is_some_and(|its| view.isDescendantOfView(&its))
    });
    over.map(|over| Retained::as_ptr(&over) as usize)
}

fn top_layer(window: &UIWindow) -> Option<usize> {
    let top = presented(window).pop();
    top.map(|top| Retained::as_ptr(&top) as usize)
}
