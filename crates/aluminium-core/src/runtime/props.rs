//! Prop application with the unchanged-value cutoff and echo suppression.

use super::interaction::update_text_policy;
use super::CoreInner;
use crate::protocol::{Mutation, Prop, WidgetId};
use crate::view::ElementKind;
use std::cell::RefCell;
use std::rc::Rc;

/// Does this prop change the widget's intrinsic size?
fn affects_measure(prop: &Prop) -> bool {
    matches!(
        prop,
        Prop::Text(_)
            | Prop::FontSize(_)
            | Prop::Bold(_)
            | Prop::Wrap(_)
            | Prop::Items(_)
            | Prop::FontFamily(_)
            | Prop::ControlSize(_)
    )
}

/// Apply a (possibly reactive) prop change to a widget.
pub(super) fn set_prop(rc: &Rc<RefCell<CoreInner>>, id: WidgetId, prop: Prop) {
    let mut inner = rc.borrow_mut();
    let Some(&key) = inner.widget_lookup.get(&id) else {
        return; // widget unmounted; the effect will be disposed shortly
    };

    let kind = inner.nodes[key].kind;
    let editable_text = matches!(
        kind,
        ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
    ) && matches!(prop, Prop::Text(_));

    // Controlled-input echo suppression: don't push a text value the native
    // widget already has (it would reset the caret).
    if editable_text {
        if let Prop::Text(t) = &prop {
            inner.wanted_text.insert(id, t.clone());
            // IME: while the user composes, hold programmatic text back;
            // the edit that ends the composition re-sends the wanted text
            // if the input does not show it (events.rs).
            if let Some(composition) = inner.composition.get_mut(&id) {
                composition.held = true;
                return;
            }
            if inner.native_text.get(&id) == Some(t) {
                return;
            }
            inner.native_text.insert(id, t.clone());
        }
    } else {
        // Unchanged-prop cutoff: reactive re-fires routinely recompute an
        // identical value (a timer tick re-rendering a static label); an
        // equal prop must cost nothing — no re-measure, no relayout, no
        // mutation. Editable-text `Text` is excluded because the native
        // value drifts under user edits; `native_text` above is
        // authoritative for it.
        let applied = &mut inner.nodes[key].applied_props;
        match applied
            .iter_mut()
            .find(|p| std::mem::discriminant(&**p) == std::mem::discriminant(&prop))
        {
            Some(p) if *p == prop => return,
            Some(p) => *p = prop.clone(),
            None => applied.push(prop.clone()),
        }
    }

    // Keep the measurement context in sync for size-affecting props. A
    // family the backend does not render leaves the native font, and so the
    // measured one, unchanged; the prop is still sent so the backend can
    // report it.
    let unsupported_family =
        matches!(prop, Prop::FontFamily(f) if !inner.measurer.supports_family(f));
    if affects_measure(&prop) && !unsupported_family {
        let taffy_node = inner.nodes[key].taffy;
        if let Some(ctx) = inner.taffy.get_node_context_mut(taffy_node) {
            match &prop {
                Prop::Text(t) => ctx.text = t.clone(),
                Prop::FontSize(s) => ctx.text_style.size = *s,
                Prop::Bold(b) => ctx.text_style.bold = *b || ctx.reserve_bold,
                Prop::FontFamily(f) => ctx.text_style.family = *f,
                Prop::Wrap(w) => ctx.wrap = *w,
                Prop::Items(i) => ctx.items = i.clone(),
                Prop::ControlSize(s) => ctx.control_size = *s,
                _ => {}
            }
            inner
                .taffy
                .mark_dirty(taffy_node)
                .expect("taffy mark_dirty");
            inner.layout_dirty = true;
        }
    }

    // Line limits and truncation change a label's measured size.
    if update_text_policy(&mut inner, key, &prop) {
        let taffy_node = inner.nodes[key].taffy;
        inner
            .taffy
            .mark_dirty(taffy_node)
            .expect("taffy mark_dirty");
        inner.layout_dirty = true;
    }

    // A backend clamps a selection to the items it has when the selection
    // arrives, and keeps (or clamps again) when the items change. So new
    // items are always followed by the selection the app wants, exactly as
    // in a fresh `Create`, where `Selected` comes after `Items`: otherwise a
    // patched widget would keep a selection clamped to its old items while
    // a fresh mount of the same view clamps to the new ones.
    let reselect = match (&prop, kind) {
        (Prop::Items(_), ElementKind::Select | ElementKind::RadioGroup) => inner.nodes[key]
            .applied_props
            .iter()
            .find(|p| matches!(p, Prop::Selected(_)))
            .cloned(),
        _ => None,
    };

    // Merge into a pending Create for the same widget if one is in flight
    // (initial mount): backends then see a single fully-specified Create.
    if let Some(&idx) = inner.pending_creates.get(&id) {
        if let Mutation::Create { props, .. } = &mut inner.mutations[idx] {
            props.retain(|p| std::mem::discriminant(p) != std::mem::discriminant(&prop));
            props.push(prop);
            if let Some(selected) = reselect {
                props.retain(|p| !matches!(p, Prop::Selected(_)));
                props.push(selected);
            }
            return;
        }
    }
    inner.mutations.push(Mutation::SetProp { id, prop });
    if let Some(selected) = reselect {
        inner
            .mutations
            .push(Mutation::SetProp { id, prop: selected });
    }
}
