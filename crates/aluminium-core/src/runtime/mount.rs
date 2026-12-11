//! Mounting and unmounting: views become logical, taffy and native nodes.

use super::context::{CurrentWindowGuard, CURRENT_APPEARANCE, CURRENT_CORE, CURRENT_WINDOW};
use super::focus;
use super::interaction;
use super::order::next_widget_after;
use super::props::set_prop;
use super::reconcile::{keyed_reconcile, reconcile_children};
use super::{CoreInner, HostRole, LKey, LNode};
use crate::layout::{self, MeasureCtx};
use crate::protocol::{FontFamily, Mutation, NativeParent, Prop, WidgetId, WidgetKind};
use crate::reactive::{create_scope, dispose_scope, effect, run_in_scope, Scope};
use crate::style::Style;
use crate::view::{Element, ElementKind, KeyedDriver, ScopedView, View, ViewNode};
use std::cell::RefCell;
use std::rc::Rc;

fn native_kind(kind: ElementKind) -> Option<WidgetKind> {
    match kind {
        ElementKind::Label => Some(WidgetKind::Label),
        ElementKind::Button => Some(WidgetKind::Button),
        ElementKind::TextInput => Some(WidgetKind::TextInput),
        ElementKind::Checkbox => Some(WidgetKind::Checkbox),
        ElementKind::Slider => Some(WidgetKind::Slider),
        ElementKind::Scroll => Some(WidgetKind::Scroll),
        ElementKind::TextArea => Some(WidgetKind::TextArea),
        ElementKind::Image => Some(WidgetKind::Image),
        ElementKind::ProgressBar => Some(WidgetKind::ProgressBar),
        ElementKind::Select => Some(WidgetKind::Select),
        ElementKind::Switch => Some(WidgetKind::Switch),
        ElementKind::RadioGroup => Some(WidgetKind::RadioGroup),
        ElementKind::NumberInput => Some(WidgetKind::NumberInput),
        ElementKind::Divider => Some(WidgetKind::Divider),
        ElementKind::Surface => Some(WidgetKind::Surface),
        ElementKind::SecureInput => Some(WidgetKind::SecureInput),
        ElementKind::Shape => Some(WidgetKind::Shape),
        ElementKind::Column | ElementKind::Row | ElementKind::Spacer => None,
    }
}

fn is_measured(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::RadioGroup
            | WidgetKind::Select
            | WidgetKind::Shape
    )
}

/// Mount a view under `parent`, creating logical nodes, taffy nodes, native
/// widgets, and reactive effects. Borrows `rc.inner` only in short scopes so
/// effects (which run immediately) can re-borrow.
pub(super) fn mount_view(rc: &Rc<RefCell<CoreInner>>, view: View, parent: LKey) {
    mount_view_at(rc, view, parent, None);
}

/// [`mount_view`] at child position `at` of `parent` (appended when
/// `None`). Native widgets are created before their next document-order
/// sibling, so the position decides their native order too.
pub(super) fn mount_view_at(
    rc: &Rc<RefCell<CoreInner>>,
    view: View,
    parent: LKey,
    at: Option<usize>,
) {
    match view.node {
        ViewNode::Element(el) => mount_element(rc, *el, parent, at),
        ViewNode::Dyn(dv) => {
            // Host container: a virtual column with the Dyn's style.
            let host = insert_node(rc, ElementKind::Column, &dv.style, parent, at);
            rc.borrow_mut().nodes[host].host_role = HostRole::Dyn;
            spawn_dyn_effect(rc, host, dv.builder);
        }
        ViewNode::Keyed(kv) => {
            let host = insert_node(rc, ElementKind::Column, &Style::default(), parent, at);
            rc.borrow_mut().nodes[host].host_role = HostRole::Keyed;
            spawn_keyed_effect(rc, host, kv.driver);
        }
        ViewNode::Scoped(sv) => {
            in_view_scope(sv, |child| mount_view_at(rc, child, parent, at));
        }
    }
}

/// Run `f` on a [`ScopedView`]'s child inside the view's reactive scope:
/// the one an earlier attempt created, else a new child of the current
/// scope. The child is built inside the scope. Returns the scope.
pub(super) fn in_view_scope<R>(sv: ScopedView, f: impl FnOnce(View) -> R) -> (Scope, R) {
    let ScopedView { build, scope } = sv;
    match scope.filter(|s| crate::reactive::scope_is_alive(*s)) {
        Some(scope) => (scope, run_in_scope(scope, || f(build()))),
        None => create_scope(|| f(build())),
    }
}

pub(super) fn spawn_dyn_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: LKey,
    builder: Rc<dyn Fn() -> View>,
) {
    spawn_rebuild_effect(rc, host, move |rc, host| {
        let view = builder();
        reconcile_children(rc, host, vec![view]);
    });
}

pub(super) fn spawn_keyed_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: LKey,
    driver: Rc<RefCell<dyn KeyedDriver>>,
) {
    spawn_rebuild_effect(rc, host, move |rc, host| {
        let plan = driver.borrow_mut().plan();
        keyed_reconcile(rc, host, plan);
    });
}

/// Install the reactive effect that (re)builds a `Dyn`/keyed host's subtree.
/// On every run the previous subtree's reactive scope is disposed first —
/// its dyn-prop effects, nested rebuild effects, and signals die and its
/// cleanups run, exactly as a full unmount — while the native widgets stay
/// alive for the reconciler, which then patches them against the freshly
/// built views instead of tearing the subtree down.
fn spawn_rebuild_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: LKey,
    body: impl Fn(&Rc<RefCell<CoreInner>>, LKey) + 'static,
) {
    let rc = rc.clone();
    // The scope that owns this host (and its effect). Rebuilds run during a
    // reactive flush, where no scope is current — the fresh subtree scope
    // must still be parented HERE so that disposing an ancestor (outer Dyn
    // rebuild, window close) reaches it.
    let owner = crate::reactive::current_scope();
    effect(move || {
        let old_scope = {
            let mut inner = rc.borrow_mut();
            let Some(node) = inner.nodes.get_mut(host) else {
                return; // host was unmounted; effect will be disposed
            };
            node.dyn_scope.take()
        };
        // Dispose the old subtree's reactive state before building the new
        // one (a reused host's scope may already be dead from an ancestor's
        // rebuild; disposing again is a no-op).
        if let Some(scope) = old_scope {
            dispose_scope(scope);
        }
        // Rebuild inside a fresh scope. Reads inside the builder body track
        // as dependencies of *this* effect; reads inside child effects
        // don't (they switch the observer).
        let (window_signal, appearance, window) = {
            let inner = rc.borrow();
            let win = inner.nodes[host].window;
            let state = inner.windows.iter().find(|w| w.id == win);
            (
                state.map(|w| w.size_signal),
                state.map(|w| w.appearance_signal),
                win,
            )
        };
        let prev_window =
            CURRENT_WINDOW.with(|w| std::mem::replace(&mut *w.borrow_mut(), window_signal));
        let prev_appearance =
            CURRENT_APPEARANCE.with(|v| std::mem::replace(&mut *v.borrow_mut(), appearance));
        let prev_core = CURRENT_CORE.with(|v| v.borrow_mut().replace(Rc::downgrade(&rc)));
        let _current_window = CurrentWindowGuard::enter(Some(window));
        let build = || create_scope(|| body(&rc, host));
        let (scope, ()) = match owner {
            Some(o) if crate::reactive::scope_is_alive(o) => run_in_scope(o, build),
            _ => build(),
        };
        CURRENT_WINDOW.with(|w| *w.borrow_mut() = prev_window);
        CURRENT_APPEARANCE.with(|v| *v.borrow_mut() = prev_appearance);
        CURRENT_CORE.with(|v| *v.borrow_mut() = prev_core);
        if let Some(node) = rc.borrow_mut().nodes.get_mut(host) {
            node.dyn_scope = Some(scope);
        }
        // Note: no unconditional relayout. Structural changes and real prop
        // or style changes each mark `layout_dirty` themselves, so a rebuild
        // that reconciles to an identical tree costs nothing further.
    });
}

fn mount_element(rc: &Rc<RefCell<CoreInner>>, el: Element, parent: LKey, at: Option<usize>) {
    let Element {
        kind,
        style,
        mut props,
        dyn_props,
        handlers,
        children,
        reserve_bold,
        min_lines,
        interaction,
    } = el;

    let key = insert_node(rc, kind, &style, parent, at);
    let widget_kind = native_kind(kind);
    let mut widget = None;

    if let Some(wkind) = widget_kind {
        if wkind == WidgetKind::Surface {
            if handlers.on_click.is_some() {
                props.push(Prop::Clickable(true));
            }
            // A clickable surface is a button to assistive technology, and a
            // key handler needs focus, so the keyboard must reach either:
            // focusable unless the app opted out with `.focusable(false)`,
            // wherever that appears in the chain.
            if (handlers.on_click.is_some() || handlers.on_key_down.is_some())
                && !props.iter().any(|p| matches!(p, Prop::Focusable(_)))
            {
                props.push(Prop::Focusable(true));
            }
            if handlers.on_hover.is_some() {
                props.push(Prop::Hoverable(true));
            }
        }
        let id = {
            let mut inner = rc.borrow_mut();
            let id = WidgetId(inner.next_widget);
            inner.next_widget += 1;
            let native_parent = inner.nodes[key].native_parent;
            inner.nodes[key].widget = Some(id);
            inner.widget_lookup.insert(id, key);
            if let Some(Prop::Text(t)) = props.iter().find(|p| matches!(p, Prop::Text(_))) {
                if matches!(
                    wkind,
                    WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea
                ) {
                    inner.native_text.insert(id, t.clone());
                }
            }
            // Attach measurement context for text-sized widgets.
            if is_measured(wkind) {
                let text = props
                    .iter()
                    .find_map(|p| match p {
                        Prop::Text(t) => Some(t.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let items = props
                    .iter()
                    .find_map(|p| match p {
                        Prop::Items(i) => Some(i.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let mut text_style = style.text_style(&*inner.metrics);
                text_style.bold |= reserve_bold;
                // The backend applies the create props in order and skips
                // families it does not support (see set_prop), so the font on
                // screen is the last supported family, else its default.
                text_style.family = props
                    .iter()
                    .rev()
                    .find_map(|p| match p {
                        Prop::FontFamily(f) if inner.measurer.supports_family(*f) => Some(*f),
                        _ => None,
                    })
                    .unwrap_or(FontFamily::System);
                let view_box = props.iter().rev().find_map(|p| match p {
                    Prop::Path(path) => Some(path.view_box),
                    _ => None,
                });
                let ctx = MeasureCtx {
                    view_box,
                    kind: wkind,
                    text,
                    items,
                    text_style,
                    wrap: style.wrap,
                    reserve_bold,
                    min_lines,
                    word_floor: Default::default(),
                    control_size: style.control_size,
                };
                let taffy_node = inner.nodes[key].taffy;
                inner
                    .taffy
                    .set_node_context(taffy_node, Some(ctx))
                    .expect("taffy set_node_context");
                for p in &props {
                    interaction::update_text_policy(&mut inner, key, p);
                }
            }
            inner.handlers.insert(id, handlers);
            // Seed the per-prop cutoff with the mount-time props (last
            // occurrence wins, matching backend apply order) so a reactive
            // re-fire recomputing an identical value is a no-op — and so
            // the reconciler knows exactly what this node has applied.
            // Editable-text `Text` stays out: `native_text` is authoritative
            // for it.
            let editable = matches!(
                kind,
                ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
            );
            let mut seeded: Vec<Prop> = Vec::with_capacity(props.len());
            for p in &props {
                if editable && matches!(p, Prop::Text(_)) {
                    continue;
                }
                match seeded
                    .iter_mut()
                    .find(|q| std::mem::discriminant(&**q) == std::mem::discriminant(p))
                {
                    Some(q) => *q = p.clone(),
                    None => seeded.push(p.clone()),
                }
            }
            inner.nodes[key].applied_props = seeded;
            let before = next_widget_after(&inner.nodes, key);
            let create_index = inner.mutations.len();
            inner.mutations.push(Mutation::Create {
                id,
                kind: wkind,
                parent: native_parent,
                props,
                before,
            });
            inner.pending_creates.insert(id, create_index);
            inner.layout_dirty = true;
            id
        };

        // One effect per dynamic prop: tracks its closure's reads and patches
        // the native widget (merging into a pending Create when possible).
        for dyn_prop in dyn_props {
            let rc = rc.clone();
            effect(move || {
                let prop = dyn_prop.eval();
                set_prop(&rc, id, prop);
            });
        }
        widget = Some(id);
    } else {
        // Virtual node: children only; dynamic props/handlers don't apply.
        debug_assert!(dyn_props.is_empty());
    }
    interaction::attach(rc, key, widget, interaction, true);

    for child in children {
        mount_view(rc, child, key);
    }
}

/// Insert a logical + taffy node under `parent`, at child position `at`
/// (appended when `None`).
fn insert_node(
    rc: &Rc<RefCell<CoreInner>>,
    kind: ElementKind,
    style: &Style,
    parent: LKey,
    at: Option<usize>,
) -> LKey {
    let mut inner = rc.borrow_mut();
    let mut taffy_style = layout::to_taffy(kind, style, &*inner.metrics);
    if kind == ElementKind::Scroll {
        // Reserve the platform's permanent scrollbar gutter (0 on overlay-
        // scroller platforms) so content never lays out under the bar.
        taffy_style.scrollbar_width = inner.measurer.scrollbar_inset();
    }
    if kind == ElementKind::Divider {
        // 1pt thick along the parent stack's main axis, stretched across
        // the cross axis.
        let parent_is_row = inner.nodes[parent].kind == ElementKind::Row;
        layout::divider_axis(&mut taffy_style, style, parent_is_row);
    }
    let taffy_node = inner.taffy.new_leaf(taffy_style).expect("taffy new_leaf");
    let (parent_taffy, native_parent, window) = {
        let p = &inner.nodes[parent];
        let native_parent = if p.kind == ElementKind::Scroll {
            NativeParent::ScrollContent(p.widget.expect("scroll node has a widget"))
        } else if p.kind == ElementKind::Surface {
            NativeParent::SurfaceContent(p.widget.expect("surface node has a widget"))
        } else {
            p.native_parent
        };
        (p.taffy, native_parent, p.window)
    };
    let index = at.unwrap_or(inner.nodes[parent].children.len());
    inner
        .taffy
        .insert_child_at_index(parent_taffy, index, taffy_node)
        .expect("taffy insert_child_at_index");
    let key = inner.nodes.insert(LNode {
        parent: Some(parent),
        children: Vec::new(),
        taffy: taffy_node,
        kind,
        widget: None,
        native_parent,
        window,
        dyn_scope: None,
        host_role: HostRole::None,
        relax_min_height: style.min_height == crate::style::Dim::Auto,
        applied_props: Vec::new(),
        hidden: false,
    });
    inner.nodes[parent].children.insert(index, key);
    inner.layout_dirty = true;
    key
}

/// Remove all children of `host`: destroy native widgets leaf-first, drop
/// logical + taffy nodes, and clear lookup entries. `host` itself survives.
pub(super) fn unmount_children(rc: &Rc<RefCell<CoreInner>>, host: LKey) {
    unmount_tail(rc, host, 0);
}

/// Remove the children of `host` from index `start` on (see
/// [`unmount_children`]). No-op when `start` is past the last child.
pub(super) fn unmount_tail(rc: &Rc<RefCell<CoreInner>>, host: LKey, start: usize) {
    let mut inner = rc.borrow_mut();
    let node = &mut inner.nodes[host];
    if start >= node.children.len() {
        return;
    }
    let removed = node.children.split_off(start);
    for child in removed {
        remove_subtree(&mut inner, child);
    }
    // Any removal reshapes the taffy tree, whether or not a native widget
    // was involved (virtual columns and spacers still occupy layout space).
    inner.layout_dirty = true;
    drop(inner);
    super::context::drop_discarded(rc);
}

pub(super) fn remove_subtree(inner: &mut CoreInner, key: LKey) {
    let Some(node) = inner.nodes.get_mut(key) else {
        return;
    };
    let children = std::mem::take(&mut node.children);
    for child in children {
        remove_subtree(inner, child);
    }
    let node = inner.nodes.remove(key).expect("node exists");
    if let Some(id) = node.widget {
        inner.mutations.push(Mutation::Destroy { id });
        inner.widget_lookup.remove(&id);
        // App closures (and what they capture) are dropped after the core
        // is released: their `Drop` may touch the UI.
        if let Some(handlers) = inner.handlers.remove(&id) {
            inner.presentation.discard(Box::new(handlers));
        }
        inner.native_text.remove(&id);
        inner.frames.remove(&id);
        inner.scroll_content.remove(&id);
        inner.hidden_applied.remove(&id);
        inner.composition.remove(&id);
        inner.wanted_text.remove(&id);
        if let Some(handle) = inner.focus_handles.remove(&id) {
            focus::unbind(&handle, id);
        }
        if inner.focused == Some(id) {
            inner.focused = None;
        }
    }
    inner.text_policies.remove(&node.taffy);
    // Detach from the taffy parent then drop the taffy node. Children were
    // already removed recursively above, so this removes a leaf. taffy's
    // `remove` does not invalidate the parent's cached layout (unlike
    // `remove_child`), so dirty the parent here: otherwise every ancestor
    // keeps the removed node's space.
    let parent = inner.taffy.parent(node.taffy);
    let _ = inner.taffy.remove(node.taffy);
    if let Some(parent) = parent {
        inner.taffy.mark_dirty(parent).expect("taffy mark_dirty");
        inner.layout_dirty = true;
    }
}
