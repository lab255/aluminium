//! Keyboard focus: `Mutation::Focus` and `Event::FocusChanged`.
//!
//! GTK keeps one focus widget per window. The backend maps it to the core's
//! widget (the innermost widget whose native root contains it) and reports
//! every change, whatever caused it: Tab, a click, a `Focus` request, or a
//! widget being hidden, disabled or destroyed.
//!
//! Reports go out one at a time and are reconciled with GTK's state after
//! each, so the core's reply to a report can redirect the move in progress
//! (the contract's "reports agree with the final state" rules): `focused:
//! false` for the old widget is sent first, its reply is applied, and only
//! then is whatever GTK has focused *now* reported as gaining focus, if it
//! can take focus at that point. A newer `Focus` in the reply therefore
//! wins, and a target the reply disabled, hid or destroyed is never
//! reported.

use super::native::Native;
use super::{dispatch, Shared, State, WidgetEntry};
use aluminium_core::protocol::{
    Event, NativeParent, WidgetId, WidgetKind, WindowActivation, WindowId,
};
use gtk4::prelude::*;
use std::rc::Rc;

/// Most reports one [`sync`] delivers before giving up on a reply loop
/// (focus handlers that keep moving focus).
const MAX_REPORTS: usize = 64;

/// Follow `window`'s focus widget, and whether it is the active window:
/// the reported focus is the active window's, so switching windows moves
/// it (a loss in the old window, then a gain in the new one) even though
/// neither window's own focus widget changes.
pub(super) fn watch(shared: &Rc<Shared>, window: &gtk4::ApplicationWindow) {
    let on_change = {
        let weak = Rc::downgrade(shared);
        move || {
            if let Some(shared) = weak.upgrade() {
                // Changes made while a batch is applied are reconciled when
                // it ends.
                if !shared.suppress.get() {
                    sync(&shared);
                }
            }
        }
    };
    let on_active = on_change.clone();
    window.connect_focus_widget_notify(move |_| on_change());
    let weak = Rc::downgrade(shared);
    window.connect_is_active_notify(move |window| {
        if let Some(shared) = weak.upgrade().filter(|_| window.is_active()) {
            super::alerts::follow_active(&shared, window);
        }
        on_active()
    });
}

/// Report focus changes until the reported focus agrees with GTK's.
pub(super) fn sync(shared: &Rc<Shared>) {
    if shared.syncing_focus.replace(true) {
        return;
    }
    for _ in 0..MAX_REPORTS {
        super::behind::keep_in_reach(shared);
        let actual = current(shared);
        let reported = shared.focus_reported.get();
        if actual == reported {
            break;
        }
        if let Some(old) = reported {
            shared.focus_reported.set(None);
            dispatch(
                shared,
                Event::FocusChanged {
                    id: old,
                    focused: false,
                },
            );
            // The reply may have moved focus: look again before reporting
            // a gain.
            continue;
        }
        if let Some(new) = actual {
            shared.focus_reported.set(Some(new));
            if takes_text(shared, new) {
                shared.last_text.set(Some(new));
            }
            dispatch(
                shared,
                Event::FocusChanged {
                    id: new,
                    focused: true,
                },
            );
        }
    }
    shared.syncing_focus.set(false);
    super::ring::sync(shared);
}

fn takes_text(shared: &Shared, id: WidgetId) -> bool {
    use WidgetKind as K;
    let state = shared.state.borrow();
    let kind = state.widgets.get(&id).map(|entry| entry.kind);
    matches!(
        kind,
        Some(K::TextInput | K::SecureInput | K::NumberInput | K::TextArea)
    )
}

/// Forget a widget that is being destroyed: its focus loss is not reported.
/// GTK's focus is taken off it first, so it does not land on an ancestor
/// the contract would not focus.
pub(super) fn forget(shared: &Shared, id: WidgetId) {
    if shared.focus_reported.get() == Some(id) {
        shared.focus_reported.set(None);
    }
    let root = shared
        .state
        .borrow()
        .widgets
        .get(&id)
        .map(|entry| entry.native.root());
    if let Some(root) = root {
        clear_inside(&root);
    }
}

/// Take GTK's focus away when it is on `root` or inside it (the widget is
/// being hidden, disabled or destroyed). The change is reported at the end
/// of the batch.
pub(super) fn clear_inside(root: &gtk4::Widget) {
    let Some(window) = root.root().and_then(|r| r.downcast::<gtk4::Window>().ok()) else {
        return;
    };
    if let Some(focus) = gtk4::prelude::RootExt::focus(&window) {
        if focus == *root || focus.is_ancestor(root) {
            gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
        }
    }
}

/// Apply a `Focus` request: ignored for a widget that is gone, hidden,
/// disabled or cannot take focus.
pub(super) fn request(shared: &Rc<Shared>, id: WidgetId) {
    let target = {
        let state = shared.state.borrow();
        let Some(entry) = state.widgets.get(&id) else {
            return;
        };
        if !can_take_focus(entry) {
            return;
        }
        focus_target(entry)
    };
    let Some(target) = target else {
        return;
    };
    // Make its window the active one, then focus inside it.
    if let Some(window) = target
        .root()
        .and_then(|r| r.downcast::<gtk4::Window>().ok())
    {
        if !window.is_active() {
            window.present();
        }
    }
    if super::behind::ask(shared, id, &target) || super::behind::repay(shared, &target) {
        return;
    }
    super::behind::lend(shared, &target);
    // GTK scrolls to what gets the focus. Not to what a press is on: that
    // would move under the pointer (a colour picker's square, taller than
    // the flyout it scrolls in).
    let still = match pressed(shared, &target) {
        true => followed_by(&target),
        false => Vec::new(),
    };
    for viewport in &still {
        viewport.set_scroll_to_focus(false);
    }
    // `grab_focus` selects all of a field: right for the first time, and from another
    // field. After a button it would lose what the user selected, and the next letter
    // would take all of the text away.
    let was_there = shared.last_text.get() == Some(id);
    let field = target.downcast_ref::<gtk4::Editable>();
    let text = field.filter(|_| was_there).and_then(|field| {
        let inner = field.delegate().and_downcast::<gtk4::Text>();
        inner.or_else(|| target.downcast_ref::<gtk4::Text>().cloned())
    });
    let takes = match text {
        Some(text) => text.grab_focus_without_selecting(),
        None => target.grab_focus(),
    };
    if !takes {
        target.child_focus(gtk4::DirectionType::TabForward);
    }
    for viewport in &still {
        viewport.set_scroll_to_focus(true);
    }
}

/// Whether the pointer is held on `target`, on something it is in, or on
/// something in it: a row of a radio group that the press gives the focus.
fn pressed(shared: &Shared, target: &gtk4::Widget) -> bool {
    let state = shared.state.borrow();
    let mut widgets = state.widgets.values();
    widgets.any(|entry| {
        let held = entry.pointer.as_ref().is_some_and(|p| p.captured());
        let root = held.then(|| entry.native.root());
        root.is_some_and(|root| {
            *target == root || target.is_ancestor(&root) || root.is_ancestor(target)
        })
    })
}

/// The viewports `target` is in that scroll to the focus.
pub(super) fn followed_by(target: &gtk4::Widget) -> Vec<gtk4::Viewport> {
    let parents = std::iter::successors(target.parent(), |w| w.parent());
    let viewports = parents.filter_map(|w| w.downcast::<gtk4::Viewport>().ok());
    viewports.filter(|v| v.is_scroll_to_focus()).collect()
}

/// Raise and focus a window the app asked for, restored if it is minimised.
/// A desktop that guards against focus stealing may only mark it as asking
/// for attention.
pub(super) fn bring_to_front(shared: &Shared, window: &gtk4::ApplicationWindow) {
    shared.activations.set(shared.activations.get() + 1);
    // On Wayland only a token says the request follows from something the
    // user did. GTK takes one from the app's own last input, which a click
    // in the tray is not: the tray host sends that click's token. Used
    // once; a compositor refuses one that has expired.
    let wayland = gtk4::prelude::WidgetExt::display(window).type_().name() == "GdkWaylandDisplay";
    if let Some(token) = shared.activation_token.take().filter(|_| wayland) {
        // Activates the window with it, and presents it.
        window.set_startup_id(&token);
        return;
    }
    // On X11, `present` dates the request with the last input event GTK saw.
    // A choice from the status menu comes over D-Bus and is not one, so that
    // date may be older than the user's last focus change, and the request
    // ignored: date it now.
    match window.surface().and_then(|s| super::xtest::server_time(&s)) {
        #[allow(deprecated)] // `present` takes no time.
        Some(now) => window.present_with_time(now),
        None => window.present(),
    }
}

/// Show a window its batch created (`CreateWindow`'s `activation`). What
/// follows is the window manager's decision, which X11 lets an app ask for:
/// by a fresh time for `Always`, by the time 0 ("do not focus") for `Never`
/// unless the app is the active one.
pub(super) fn show_new(
    shared: &Shared,
    window: &gtk4::ApplicationWindow,
    activation: WindowActivation,
) {
    let active = shared
        .state
        .borrow()
        .windows
        .values()
        .any(|entry| entry.window.is_active());
    if activation == WindowActivation::Never && !active {
        gtk4::prelude::WidgetExt::realize(window);
        if let Some(surface) = window.surface() {
            super::xtest::set_user_time(&surface, 0);
        }
        // Not `present`, which would ask for the focus.
        window.set_visible(true);
        return;
    }
    window.present();
    if activation == WindowActivation::Always {
        bring_to_front(shared, window);
    }
}

/// The widget GTK focuses for a core widget: the control itself, inside
/// any wrapper the backend placed around it.
fn focus_target(entry: &WidgetEntry) -> Option<gtk4::Widget> {
    Some(match &entry.native {
        Native::Switch { switch, .. } => switch.clone().upcast(),
        Native::Scale { scale, .. } => scale.clone().upcast(),
        Native::TextArea { view, .. } => view.clone().upcast(),
        Native::Log(log) => log.view.clone().upcast(),
        Native::CellGrid(grid) => grid.view.clone().upcast(),
        Native::Table(table) => super::table::view_widget(table),
        Native::Spin(field) => field.widget().clone().upcast(),
        Native::ColorWell(well) => well.button(),
        Native::Radio { rows, .. } => {
            let row = rows
                .iter()
                .find(|(row, _)| row.is_active())
                .or(rows.first())?;
            row.0.clone().upcast()
        }
        other => other.root(),
    })
}

/// Whether the contract lets this widget take focus now: an interactive
/// kind (or a `Focusable` surface) that is visible and enabled.
pub(super) fn can_take_focus(entry: &WidgetEntry) -> bool {
    let kind_can = match entry.kind {
        WidgetKind::Surface => entry.state.focusable,
        WidgetKind::Button
        | WidgetKind::TextInput
        | WidgetKind::SecureInput
        | WidgetKind::TextArea
        | WidgetKind::Checkbox
        | WidgetKind::Switch
        | WidgetKind::Slider
        | WidgetKind::Select
        | WidgetKind::RadioGroup
        | WidgetKind::NumberInput
        | WidgetKind::CellGrid
        | WidgetKind::DatePicker
        | WidgetKind::ColorWell
        | WidgetKind::Table => true,
        _ => false,
    };
    if !kind_can {
        return false;
    }
    let root = entry.native.root();
    // Visible here and in every ancestor (a hidden surface hides its
    // content), and enabled.
    let visible = std::iter::successors(Some(root.clone()), |w| w.parent())
        .take_while(|w| !w.is::<gtk4::Window>())
        .all(|w| w.is_visible());
    let enabled = match &entry.native {
        Native::TextArea { view, .. } => view.is_editable(),
        _ => root.is_sensitive(),
    };
    visible && enabled
}

/// The core widget GTK's focus is on, if it may be reported: the focus
/// widget of the active window (or, when no window is active, as under a
/// display without a window manager, the window holding the reported
/// focus, else the first window with any focus).
pub(super) fn current(shared: &Shared) -> Option<WidgetId> {
    let state = shared.state.borrow();
    let mut windows: Vec<(WindowId, &gtk4::ApplicationWindow)> = state
        .windows
        .iter()
        .map(|(id, w)| (*id, &w.window))
        .collect();
    windows.sort_by_key(|(id, _)| *id);
    let focus_of = |(id, window): &(WindowId, &gtk4::ApplicationWindow)| {
        let focus = gtk4::prelude::RootExt::focus(*window);
        // Where nothing has it, what is behind a dialog has it still.
        focus.map_or_else(
            || super::behind::focused(shared, *id),
            |focus| widget_for(&state, &focus),
        )
    };
    let chosen = windows
        .iter()
        .find(|(_, w)| w.is_active())
        .map(focus_of)
        .or_else(|| {
            let reported = shared.focus_reported.get()?;
            windows.iter().map(focus_of).find(|f| *f == Some(reported))
        })
        .or_else(|| windows.iter().map(focus_of).find(Option::is_some))
        .flatten()?;
    let entry = state.widgets.get(&chosen)?;
    can_take_focus(entry).then_some(chosen)
}

/// The innermost core widget whose native root is `widget` or contains it.
pub(super) fn widget_for(state: &State, widget: &gtk4::Widget) -> Option<WidgetId> {
    std::iter::successors(Some(widget.clone()), |w| w.parent())
        .find_map(|w| state.roots.get(&w).copied())
}

/// The core widgets of `window` in document order: a depth-first walk of
/// the native tree, read from GTK, through scroll content, surfaces, split
/// panes and the cells of tables, in the order of the headless reference.
/// `visible_only` skips hidden widgets and everything inside them.
pub(super) fn document_order(
    shared: &Shared,
    window: WindowId,
    visible_only: bool,
) -> Vec<WidgetId> {
    let state = shared.state.borrow();
    let Some(root) = state.windows.get(&window).map(|w| w.root.clone()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk(&state, &root, visible_only, false, &mut out);
    out
}

/// The visible widgets of [`document_order`], without those in the rows a
/// table keeps ready outside its view.
pub(super) fn order_in_view(shared: &Shared, window: WindowId) -> Vec<WidgetId> {
    let state = shared.state.borrow();
    let mut out = Vec::new();
    if let Some(entry) = state.windows.get(&window) {
        walk(&state, &entry.root, true, true, &mut out);
    }
    out
}

fn walk(
    state: &State,
    canvas: &super::canvas::Canvas,
    visible_only: bool,
    rows_in_view: bool,
    out: &mut Vec<WidgetId>,
) {
    for child in canvas.children() {
        let Some(id) = state.roots.get(&child).copied() else {
            continue;
        };
        if visible_only && !child.is_visible() {
            continue;
        }
        out.push(id);
        let Some(entry) = state.widgets.get(&id) else {
            continue;
        };
        let mut parents = vec![
            NativeParent::ScrollContent(id),
            NativeParent::SurfaceContent(id),
        ];
        if let super::native::Native::Split(split) = &entry.native {
            parents.extend(
                (0..split.panes().len()).map(|pane| NativeParent::SplitPane {
                    split: id,
                    pane: pane as u32,
                }),
            );
        }
        let mut contents: Vec<_> = parents
            .into_iter()
            .filter_map(|parent| entry.native.child_canvas(parent))
            .collect();
        if let super::native::Native::Table(table) = &entry.native {
            contents.extend(table.hosts_in_order(rows_in_view));
        }
        for content in contents {
            if visible_only && !content.is_visible() {
                continue;
            }
            walk(state, &content, visible_only, rows_in_view, out);
        }
    }
}

/// The web or log view GTK's focus is in, in `window`. Neither is among
/// the contract's focusable kinds, so focus there is never reported, but
/// it keeps the focus it takes (a click into a page or a log) and the keys
/// it owns (see `keys`).
pub(super) fn focused_content_view(
    shared: &Shared,
    window: WindowId,
) -> Option<(WidgetId, WidgetKind)> {
    let state = shared.state.borrow();
    let gtk_window = state.windows.get(&window)?.window.clone();
    let focus = gtk4::prelude::RootExt::focus(&gtk_window)?;
    let id = widget_for(&state, &focus)?;
    let entry = state.widgets.get(&id)?;
    matches!(entry.kind, WidgetKind::WebView | WidgetKind::LogView).then_some((id, entry.kind))
}
