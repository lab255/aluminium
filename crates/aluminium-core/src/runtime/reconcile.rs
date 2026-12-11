//! Reconciliation: patch live subtrees against freshly built views.

use super::interaction;
use super::mount::{
    in_view_scope, mount_view, mount_view_at, remove_subtree, spawn_dyn_effect, spawn_keyed_effect,
    unmount_tail,
};
use super::order::emit_reorders;
use super::props::set_prop;
use super::{CoreInner, HostRole, LKey};
use crate::layout;
use crate::protocol::Prop;
use crate::reactive::effect;
use crate::style::Style;
use crate::view::{Element, ElementKind, ScopedView, View, ViewNode};
use std::cell::RefCell;
use std::rc::Rc;

/// Positionally reconcile the children of `host` against freshly built
/// views. A child whose shape matches the view at the same index is patched
/// in place — same taffy node, same native widget, style/props/handlers
/// updated, children reconciled recursively. At the first mismatch the
/// remaining old children are unmounted and the remaining views mounted
/// fresh (positional prefix semantics).
pub(super) fn reconcile_children(rc: &Rc<RefCell<CoreInner>>, host: LKey, views: Vec<View>) {
    let old: Vec<LKey> = rc.borrow().nodes[host].children.clone();
    let parent_is_row = rc.borrow().nodes[host].kind == ElementKind::Row;
    let new_len = views.len();
    let mut fell_back = false;
    for (idx, view) in views.into_iter().enumerate() {
        if !fell_back && idx < old.len() {
            match try_patch(rc, old[idx], view, parent_is_row) {
                Ok(()) => continue,
                Err(view) => {
                    unmount_tail(rc, host, idx);
                    fell_back = true;
                    mount_view(rc, *view, host);
                }
            }
        } else {
            mount_view(rc, view, host);
        }
    }
    if !fell_back {
        unmount_tail(rc, host, new_len);
    }
}

/// Attempt to reuse the existing node `key` for `view`. Returns the view
/// back on a structural mismatch so the caller can mount it fresh.
fn try_patch(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    view: View,
    parent_is_row: bool,
) -> Result<(), Box<View>> {
    let (kind, role) = {
        let inner = rc.borrow();
        let node = &inner.nodes[key];
        (node.kind, node.host_role)
    };
    match view.node {
        ViewNode::Element(el) if role == HostRole::None && el.kind == kind => {
            patch_element(rc, key, *el, parent_is_row).map_err(|el| {
                Box::new(View {
                    node: ViewNode::Element(el),
                })
            })
        }
        ViewNode::Dyn(dv) if role == HostRole::Dyn => {
            // Reuse the host container. The new builder's effect disposes
            // whatever remains of the old subtree scope and reconciles the
            // host's existing children on its first run, so reuse cascades
            // through nested Dyns.
            patch_style(rc, key, ElementKind::Column, &dv.style, parent_is_row);
            spawn_dyn_effect(rc, key, dv.builder);
            Ok(())
        }
        ViewNode::Scoped(sv) => {
            // Patch the child in place, inside the view's scope. If it
            // cannot be reused, hand it back still bound to that scope so
            // the fresh mount happens inside it too.
            let (scope, result) =
                in_view_scope(sv, |child| try_patch(rc, key, child, parent_is_row));
            result.map_err(|child| {
                Box::new(View {
                    node: ViewNode::Scoped(ScopedView {
                        build: Box::new(move || *child),
                        scope: Some(scope),
                    }),
                })
            })
        }
        ViewNode::Keyed(kv) if role == HostRole::Keyed => {
            // A fresh driver has no key memory; its first plan degrades to
            // the positional pass — the soundest reuse available when the
            // keyed host itself was rebuilt by an ancestor.
            spawn_keyed_effect(rc, key, kv.driver);
            Ok(())
        }
        node => Err(Box::new(View { node })),
    }
}

/// Patch an existing same-kind node from a freshly built element: style,
/// props (routed through the equality cutoff, so unchanged values are
/// free), event handlers, and children. Returns the element back if its
/// prop shape doesn't cover everything the node already has applied —
/// reuse would then freeze a prop the new element never sets (e.g. a
/// conditional `.bold()` that is gone this time), so the caller remounts.
fn patch_element(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    el: Element,
    parent_is_row: bool,
) -> Result<(), Box<Element>> {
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
    patch_style(rc, key, kind, &style, parent_is_row);
    patch_measure_policy(rc, key, reserve_bold, min_lines);
    let widget = rc.borrow().nodes[key].widget;
    if let Some(id) = widget {
        let mut implicit_focusable = false;
        if kind == ElementKind::Surface {
            if handlers.on_click.is_some() {
                props.push(Prop::Clickable(true));
            }
            // See `mount_element`: clickable surfaces and surfaces with a
            // key handler are focusable unless the app opted out.
            if (handlers.on_click.is_some() || handlers.on_key_down.is_some())
                && !props.iter().any(|p| matches!(p, Prop::Focusable(_)))
            {
                props.push(Prop::Focusable(true));
                implicit_focusable = true;
            }
            if handlers.on_hover.is_some() {
                props.push(Prop::Hoverable(true));
            }
        }
        // Rebind events to the new closures.
        rc.borrow_mut().handlers.insert(id, handlers);
        // Prop discriminants supplied by THIS build; dyn-prop effects report
        // theirs during their first run (which executes synchronously below).
        let seen: Rc<RefCell<Vec<std::mem::Discriminant<Prop>>>> = Rc::new(RefCell::new(
            Vec::with_capacity(props.len() + dyn_props.len()),
        ));
        for prop in &props {
            seen.borrow_mut().push(std::mem::discriminant(prop));
            set_prop(rc, id, prop.clone());
        }
        for dyn_prop in &dyn_props {
            let rc = rc.clone();
            let dyn_prop = dyn_prop.clone();
            let mut report = Some(seen.clone());
            effect(move || {
                let prop = dyn_prop.eval();
                if let Some(seen) = report.take() {
                    seen.borrow_mut().push(std::mem::discriminant(&prop));
                }
                set_prop(&rc, id, prop);
            });
        }
        let stale = {
            let seen = seen.borrow();
            let inner = rc.borrow();
            let node = &inner.nodes[key];
            let missing = node
                .applied_props
                .iter()
                .any(|p| !seen.contains(&std::mem::discriminant(p)));
            // Editable text is tracked in `native_text`, not `applied_props`.
            let editable = matches!(
                kind,
                ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
            );
            missing
                || (editable
                    && inner.native_text.contains_key(&id)
                    && !seen.contains(&std::mem::discriminant(&Prop::Text(String::new()))))
        };
        if stale {
            // Give the element back for a fresh mount. Props patched so far
            // are transient (this widget is about to be destroyed), and the
            // effects created above go inert once the id is unmounted.
            let handlers = rc.borrow_mut().handlers.remove(&id).unwrap_or_default();
            props.retain(|p| !matches!(p, Prop::Clickable(_) | Prop::Hoverable(_)));
            if implicit_focusable {
                props.retain(|p| !matches!(p, Prop::Focusable(_)));
            }
            return Err(Box::new(Element {
                kind,
                style,
                props,
                dyn_props,
                handlers,
                children,
                reserve_bold,
                min_lines,
                interaction,
            }));
        }
    } else {
        // Virtual node: children only; dynamic props/handlers don't apply.
        debug_assert!(dyn_props.is_empty());
    }
    interaction::attach(rc, key, widget, interaction, false);
    reconcile_children(rc, key, children);
    Ok(())
}

/// Update the taffy style of an existing node, calling `set_style` (which
/// invalidates taffy's caches for the subtree) only on an actual change.
fn patch_style(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    kind: ElementKind,
    style: &Style,
    parent_is_row: bool,
) {
    let mut inner = rc.borrow_mut();
    let CoreInner {
        taffy,
        nodes,
        measurer,
        metrics,
        layout_dirty,
        ..
    } = &mut *inner;
    let mut new_style = layout::to_taffy(kind, style, &**metrics);
    if kind == ElementKind::Scroll {
        new_style.scrollbar_width = measurer.scrollbar_inset();
    }
    if kind == ElementKind::Divider {
        layout::divider_axis(&mut new_style, style, parent_is_row);
    }
    let node = &mut nodes[key];
    // Visibility is the runtime's, not the style's: keep a hidden node
    // hidden (`interaction::attach` updates it after this).
    new_style.display = interaction::display_for(node.hidden);
    let new_relax = style.min_height == crate::style::Dim::Auto;
    let needs_update = {
        let current = taffy.style(node.taffy).expect("taffy style");
        // The pre-layout scroll pass may have relaxed this node's auto
        // minimum height to 0; keep whatever it decided (it re-decides on
        // every relayout) so an unchanged style compares equal here.
        if node.relax_min_height
            && new_relax
            && matches!(kind, ElementKind::Column | ElementKind::Row)
        {
            new_style.min_size.height = current.min_size.height;
        }
        *current != new_style
    };
    node.relax_min_height = new_relax;
    if needs_update {
        taffy
            .set_style(node.taffy, new_style)
            .expect("taffy set_style");
        *layout_dirty = true;
    }
}

/// Reconcile a keyed host: `plan` pairs each new slot with the old child
/// index that carried the same key (if any). Reused subtrees are patched in
/// place and moved, logically (taffy child order) and natively (`Reorder`
/// for the widgets that change position), so native sibling order follows
/// document order without recreating anything. New slots are mounted
/// directly at their position, so their `Create`s carry the right `before`.
pub(super) fn keyed_reconcile(
    rc: &Rc<RefCell<CoreInner>>,
    host: LKey,
    plan: Vec<(Option<usize>, View)>,
) {
    let old: Vec<LKey> = rc.borrow().nodes[host].children.clone();
    // No key memory at all (first run, or a fresh driver after an ancestor
    // rebuilt this host): the positional pass is the soundest reuse.
    if !old.is_empty() && plan.iter().all(|(from, _)| from.is_none()) {
        let views = plan.into_iter().map(|(_, view)| view).collect();
        return reconcile_children(rc, host, views);
    }
    enum Slot {
        Reused(usize),
        Fresh(View),
    }
    let mut used = vec![false; old.len()];
    let mut slots: Vec<Slot> = Vec::with_capacity(plan.len());
    for (from, view) in plan {
        let reusable = from.filter(|&i| i < old.len() && !used[i]);
        let slot = match reusable {
            Some(i) => match try_patch(rc, old[i], view, false) {
                Ok(()) => {
                    used[i] = true;
                    Slot::Reused(i)
                }
                Err(view) => Slot::Fresh(*view),
            },
            None => Slot::Fresh(view),
        };
        slots.push(slot);
    }
    {
        let mut inner = rc.borrow_mut();
        for (i, &child) in old.iter().enumerate() {
            if !used[i] {
                remove_subtree(&mut inner, child);
            }
        }
        // Install the surviving children in their new order, then move
        // their native widgets to match.
        let old_index: Vec<usize> = slots
            .iter()
            .filter_map(|slot| match slot {
                Slot::Reused(i) => Some(*i),
                Slot::Fresh(_) => None,
            })
            .collect();
        let reused: Vec<LKey> = old_index.iter().map(|&i| old[i]).collect();
        let CoreInner {
            taffy,
            nodes,
            layout_dirty,
            ..
        } = &mut *inner;
        if nodes[host].children != reused {
            let taffy_children: Vec<taffy::NodeId> =
                reused.iter().map(|k| nodes[*k].taffy).collect();
            let host_taffy = nodes[host].taffy;
            taffy
                .set_children(host_taffy, &taffy_children)
                .expect("taffy set_children");
            nodes[host].children = reused;
            *layout_dirty = true;
        }
        emit_reorders(&mut inner, host, &old_index);
    }
    // Fresh views go straight to their slot; everything before it is
    // already in place.
    for (index, slot) in slots.into_iter().enumerate() {
        if let Slot::Fresh(view) = slot {
            mount_view_at(rc, view, host, Some(index));
        }
    }
}

/// Keep measurement-only text policies in sync when a reconciled label is
/// reused. These flags never reach a backend; they affect only intrinsic size.
fn patch_measure_policy(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
    reserve_bold: bool,
    min_lines: usize,
) {
    let mut inner = rc.borrow_mut();
    let live_bold = inner.nodes[key]
        .applied_props
        .iter()
        .find_map(|prop| match prop {
            Prop::Bold(value) => Some(*value),
            _ => None,
        })
        .unwrap_or(false);
    let taffy_node = inner.nodes[key].taffy;
    let Some(ctx) = inner.taffy.get_node_context_mut(taffy_node) else {
        return;
    };
    let measured_bold = live_bold || reserve_bold;
    if ctx.reserve_bold == reserve_bold
        && ctx.min_lines == min_lines
        && ctx.text_style.bold == measured_bold
    {
        return;
    }
    ctx.reserve_bold = reserve_bold;
    ctx.min_lines = min_lines;
    ctx.text_style.bold = measured_bold;
    inner
        .taffy
        .mark_dirty(taffy_node)
        .expect("taffy mark_dirty");
    inner.layout_dirty = true;
}
