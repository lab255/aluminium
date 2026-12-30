//! The record a widget shows and acts on ([`Op::SetRecord`]), and what becomes
//! of the widget when a part of it does not arrive: it is stale until a whole
//! one comes.

use super::build::CompositeState;
use super::host::{
    another_subject, bump, composite_of, recount, selection_touched, set_prop, MAYBE_SUBJECT,
    SUBJECT,
};
use super::{Composite, CompositeSpec, RowsWrite, Value};
use crate::protocol::{Event, Prop};
use crate::reactive::{batch, untrack};
use crate::runtime::tree::{AppEvent, CallbackId, NodeId, Op, OpError};
use crate::runtime::CoreInner;
use std::cell::RefCell;
use std::collections::HashSet;
use std::mem::discriminant;
use std::rc::{Rc, Weak};

type Core = Rc<RefCell<CoreInner>>;

/// A widget that may show another record than the client has: a part of it was
/// refused.
#[derive(Default)]
pub(crate) struct Stale {
    /// The parts that were refused or passed over: the client has others.
    owed: HashSet<&'static str>,
    /// What was selected before that. The user may go on selecting on the
    /// screen, and nobody hears of it.
    selected: Option<Value>,
    /// The callbacks that those parts name. Where no row has them in the end,
    /// they are retired: the client counts on that.
    callbacks: HashSet<CallbackId>,
    /// One of those records was surely another one's. The client says so once:
    /// the record that arrives in the end is another one's too.
    sure: bool,
}

/// A control in a stale widget that the user changed, and what it showed before.
/// Nobody hears of the change, and it does not stay ([`settle`]).
#[derive(Default)]
pub(super) struct Touched {
    props: Vec<Prop>,
    values: Vec<(&'static str, Value)>,
    /// The number of its text edits then: that is what the client answers to.
    seq: Option<u64>,
}

/// All parts of a record but what the user sets as well (a selection, a date):
/// of those a client may hold none, and knows whether it does.
fn written(spec: &CompositeSpec) -> impl Iterator<Item = &'static str> {
    let bound = |part: &&str| spec.prop(part).is_some_and(|prop| prop.bound);
    let parts = spec.record.iter().copied();
    parts
        .filter(move |part| !bound(part))
        .collect::<Vec<_>>()
        .into_iter()
}

/// The widget whose record `op` writes to, and the part, where it is one: the
/// menu is none, as every record has it.
fn target(inner: &CoreInner, op: &Op) -> Option<(NodeId, Option<&'static str>)> {
    let spec = |id: &NodeId| {
        let spec = inner.composite.composites.get(id)?.spec;
        (!spec.record.is_empty()).then_some(spec)
    };
    let part = |id: &NodeId, name: &str| {
        let spec = spec(id)?;
        match name {
            SUBJECT | MAYBE_SUBJECT => Some((*id, None)),
            name => Some((*id, Some(spec.part(name)?))),
        }
    };
    match op {
        Op::SetCompositeProp { id, name, .. } => part(id, name),
        Op::SetContextMenu { id, .. } | Op::SetRecord { id, .. } => spec(id).map(|_| (*id, None)),
        Op::Unreadable { op, prop, node, .. } => {
            let id = node.as_ref()?;
            match (op.as_str(), prop) {
                ("SetCompositeProp", Some(name)) => part(id, name),
                _ => spec(id).filter(|_| writes_records(op)).map(|_| (*id, None)),
            }
        }
        _ => None,
    }
}

/// Whether an op of the name `op` may write to a record: nobody knows what one
/// without a known name was to do.
fn writes_records(op: &str) -> bool {
    let known = crate::runtime::tree::OP_NAMES.contains(&op);
    !known || matches!(op, "SetCompositeProp" | "SetContextMenu" | "SetRecord")
}

/// Collect the callbacks that rows in `value` name.
fn callbacks_in(value: &Value, out: &mut HashSet<CallbackId>) {
    match value {
        Value::List(items) => items.iter().for_each(|v| callbacks_in(v, out)),
        Value::Record(fields) => {
            for (name, value) in fields {
                match value {
                    Value::Int(id) if name == "accessory" || name == "view" => {
                        out.extend(u64::try_from(*id).ok().map(CallbackId));
                    }
                    value => callbacks_in(value, out),
                }
            }
        }
        _ => {}
    }
}

impl Stale {
    /// `op`, which writes to the record, does not reach the widget.
    /// The widget shows the record `shown`.
    fn owes(&mut self, state: &CompositeState, shown: u64, op: &Op, part: Option<&'static str>) {
        self.owed.extend(part);
        match op {
            // Of a record that the client has and did not tell.
            Op::SetCompositeProp { .. } if part.is_none() => self.owed.extend(written(state.spec)),
            Op::SetCompositeProp { value, .. } => callbacks_in(value, &mut self.callbacks),
            Op::SetRecord {
                subject,
                maybe,
                props,
                ..
            } => {
                self.sure |= !maybe && *subject != shown;
                for (name, value) in props {
                    self.owed.extend(state.spec.part(name));
                    callbacks_in(value, &mut self.callbacks);
                }
            }
            Op::Unreadable { op, .. } if part.is_none() && op != "SetContextMenu" => {
                self.owed.extend(written(state.spec));
                // It may have said so.
                self.sure = true;
            }
            _ => {}
        }
    }
}

/// Whether `op` is passed over: it writes to a part of a stale widget's record.
pub(crate) fn passes_over(rc: &Core, op: &Op) -> bool {
    let mut inner = rc.borrow_mut();
    let inner = &mut *inner;
    if inner.composite.stale.is_empty() || matches!(op, Op::Unreadable { .. }) {
        return false;
    }
    let Some((id, part)) = target(inner, op) else {
        return false;
    };
    let shown = inner.shell_ops.subject_of(id);
    let host = &mut inner.composite;
    let (Some(stale), Some(state)) = (host.stale.get_mut(&id), host.composites.get(&id)) else {
        return false;
    };
    if let Op::SetRecord { props, .. } = op {
        // Edits are of rows that the widget may not have.
        let edits = |(name, value): &(String, Value)| {
            *value != Value::Null && state.spec.prop(name).is_some_and(|p| p.stream)
        };
        if !props.iter().any(edits) {
            return false;
        }
    }
    stale.owes(state, shown, op, part);
    true
}

/// The core refused `op` of the batch `ops`. The widgets whose record it was
/// about, which are stale from now on.
pub(crate) fn refused(rc: &Core, op: &Op, ops: &[Op]) -> Vec<NodeId> {
    let whose: Vec<(NodeId, Option<&'static str>)> = {
        let inner = rc.borrow();
        match (target(&inner, op), op) {
            (Some(one), _) => vec![one],
            (None, Op::Unreadable { op, node: None, .. }) if writes_records(op) => ops
                .iter()
                .filter_map(|op| target(&inner, op))
                .map(|(id, _)| (id, None))
                .collect(),
            _ => Vec::new(),
        }
    };
    let mut out = Vec::new();
    for (id, part) in whose {
        if out.contains(&id) {
            continue;
        }
        out.push(id);
        let Ok(state) = composite_of(&rc.borrow(), id) else {
            continue;
        };
        let whole = match op {
            Op::SetRecord { .. } => true,
            Op::Unreadable { op, .. } => op == "SetRecord",
            _ => false,
        };
        let before = {
            let mut inner = rc.borrow_mut();
            let shown = inner.shell_ops.subject_of(id);
            let host = &mut inner.composite;
            let before = host.stale.contains_key(&id);
            // In a stale widget the user may have selected something already.
            let touched = host.touched.get_mut(&id).filter(|_| !before);
            let first = touched.and_then(|touched| {
                let at = touched
                    .values
                    .iter()
                    .position(|(of, _)| *of == "selected")?;
                Some(touched.values.remove(at).1)
            });
            let stale = host.stale.entry(id).or_insert_with(|| Stale {
                selected: first.or_else(|| {
                    let signal = state.bound.get("selected")?;
                    Some(untrack(|| signal.get()))
                }),
                ..Stale::default()
            });
            stale.owes(&state, shown, op, part);
            before
        };
        if !before {
            // What the user has open on it is for the record it shows.
            another_subject(rc, &state, true);
        } else if whole && !state.unavailable.replace(true) {
            bump(rc, id);
        }
    }
    out
}

/// Whether the widget `id` is stale.
pub(crate) fn is_stale(inner: &CoreInner, id: NodeId) -> bool {
    inner.composite.stale.contains_key(&id)
}

/// Whether what the user does in the node `id` is for nobody: it is a stale
/// widget, or in one.
pub(crate) fn is_gated(inner: &CoreInner, id: NodeId) -> bool {
    gate(inner, id).is_some()
}

/// The stale widget that the node `id` is, or is in.
fn gate(inner: &CoreInner, id: NodeId) -> Option<NodeId> {
    if inner.composite.stale.is_empty() {
        return None;
    }
    around(inner, id).find(|node| is_stale(inner, *node))
}

/// The node `id` and what it is in, from the inside out.
fn around(inner: &CoreInner, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let tree = &inner.tree;
    let next = |key: &crate::tree::store::LKey| match tree.nodes[*key].slot_owner {
        Some(owner) => tree.key(owner).ok(),
        None => tree.nodes[*key].parent,
    };
    std::iter::successors(tree.key(id).ok(), next).map(|key| tree.nodes[key].id)
}

/// Tell the client of `event`, unless it comes of a stale widget.
pub(crate) fn hear(inner: &mut CoreInner, event: AppEvent) {
    let gated = matches!(event, AppEvent::Node { id, .. } if is_gated(inner, id));
    if !gated {
        inner.app_events.push(event);
    }
}

/// The record of what the user changes in the control `id`, if that is, or is in,
/// a stale widget.
fn touch(inner: &mut CoreInner, id: NodeId) -> Option<&mut Touched> {
    gate(inner, id)?;
    Some(inner.composite.touched.entry(id).or_default())
}

/// The user changes a control of the client's with `event`: it still shows what it
/// did before.
pub(crate) fn user_changes(inner: &mut CoreInner, event: &Event) {
    if inner.composite.stale.is_empty() {
        return;
    }
    let (widget, prop) = match event {
        Event::TextEdited(edit) => (edit.id, Prop::Text(String::new())),
        Event::Toggled { id, value } => (*id, Prop::Checked(!value)),
        Event::ValueChanged { id, .. } => (*id, Prop::Value(0.0)),
        Event::SelectionChanged { id, .. } => (*id, Prop::Selected(0)),
        _ => return,
    };
    let Some(key) = inner.tree.widget_lookup.get(&widget).copied() else {
        return;
    };
    let node = &inner.tree.nodes[key];
    let (id, seq) = (node.id, node.text_seq);
    let shown = match prop {
        Prop::Text(_) => inner.tree.native_text.get(&widget).cloned().map(Prop::Text),
        _ => {
            let same = |p: &&Prop| discriminant(*p) == discriminant(&prop);
            node.applied_props.iter().find(same).cloned()
        }
    };
    let Some(touched) = touch(inner, id) else {
        return;
    };
    let shown = shown.unwrap_or(prop);
    if matches!(shown, Prop::Text(_)) {
        touched.seq.get_or_insert(seq);
    }
    let kind = discriminant(&shown);
    if !touched.props.iter().any(|p| discriminant(p) == kind) {
        touched.props.push(shown);
    }
}

/// The control of the composite `id` writes its bound prop `name`, which was
/// `before`.
pub(super) fn control_writes(
    core: &Weak<RefCell<CoreInner>>,
    id: NodeId,
    name: &'static str,
    before: impl FnOnce() -> Value,
) {
    let Some(rc) = core.upgrade() else {
        return;
    };
    let mut inner = rc.borrow_mut();
    // What is selected in the stale widget itself is a part of its record.
    if name == "selected" && is_stale(&inner, id) {
        return;
    }
    if let Some(touched) = touch(&mut inner, id) {
        if !touched.values.iter().any(|(of, _)| *of == name) {
            touched.values.push((name, before()));
        }
    }
}

/// The text composite `id` counts an edit of the user's as `seq`.
pub(super) fn counted(inner: &mut CoreInner, id: NodeId, seq: u64) {
    if let Some(touched) = touch(inner, id) {
        touched.seq.get_or_insert(seq.saturating_sub(1));
    }
}

/// `op` is next. Where it writes to a control that the user changed unheard, it
/// counts, as the client does not know of the change.
pub(super) fn before_write(rc: &Core, op: &Op) {
    if rc.borrow().composite.touched.is_empty() {
        return;
    }
    if let Op::SetText { id, .. }
    | Op::SetProp { id, .. }
    | Op::SetCompositeProp { id, .. }
    | Op::SetRecord { id, .. } = op
    {
        let touched = rc.borrow_mut().composite.touched.remove(id);
        if let Some(touched) = touched {
            undo(rc, *id, touched);
        }
    }
}

/// An op was carried out: the controls that are in no stale widget any more show
/// again what they did before the user changed them unheard.
pub(crate) fn settle(rc: &Core) {
    if rc.borrow().composite.touched.is_empty() {
        return;
    }
    let mut free: Vec<NodeId> = {
        let inner = rc.borrow();
        let ids = inner.composite.touched.keys().copied();
        ids.filter(|id| !is_gated(&inner, *id)).collect()
    };
    free.sort();
    for id in free {
        let touched = rc.borrow_mut().composite.touched.remove(&id);
        undo(rc, id, touched.unwrap_or_default());
    }
}

fn undo(rc: &Core, id: NodeId, touched: Touched) {
    let mut inner = rc.borrow_mut();
    let Ok(key) = inner.tree.key(id) else {
        return;
    };
    let Some(state) = inner.composite.composites.get(&id).cloned() else {
        for prop in touched.props {
            inner.tree.set_prop(key, prop);
        }
        if let Some(seq) = touched.seq {
            inner.tree.nodes[key].text_seq = seq;
        }
        return;
    };
    if let Some(seq) = touched.seq {
        recount(&inner, &state, seq);
    }
    drop(inner);
    for (name, value) in touched.values {
        // It was accepted before.
        let _ = set_prop(rc, id, name, value);
    }
}

/// Why `op` must not be carried out on a stale widget: it is no write of its
/// record but acts on it (a message to a web view's page, a scroll to a row),
/// so it is meant for the record that did not arrive. Every op says here which
/// of the two it is.
pub(crate) fn bars(inner: &CoreInner, op: &Op) -> Option<OpError> {
    if inner.composite.stale.is_empty() {
        return None;
    }
    match op {
        Op::SetCompositeProp { id, name, .. } if is_stale(inner, *id) => {
            let spec = inner.composite.composites.get(id)?.spec;
            let acts = spec.prop(name)?.stream && spec.part(name).is_none();
            let why = || format!("{}: {name} is for a record that was refused", spec.name);
            acts.then(|| OpError::BadRecord(why()))
        }
        // Writes of its record are passed over or bring a whole one.
        Op::SetCompositeProp { .. } | Op::SetRecord { .. } | Op::SetContextMenu { .. } => None,
        // Names a question that its page has asked: of the record shown then.
        Op::AnswerDownload { .. } | Op::CancelDownload { .. } | Op::EndDownloads => None,
        // Moves the keyboard; what the user types is for nobody.
        Op::Focus { .. } => None,
        // How it looks, where it is, what is in it, and what is heard of it.
        Op::CreateNode { .. }
        | Op::SetProp { .. }
        | Op::SetStyle { .. }
        | Op::InsertChild { .. }
        | Op::InsertSlotChild { .. }
        | Op::AttachCell { .. }
        | Op::RemoveNode { .. }
        | Op::RemoveChildren { .. }
        | Op::Listen { .. }
        | Op::SetTheme { .. }
        | Op::SetText { .. } => None,
        // About no widget with a record.
        Op::OpenWindow { .. }
        | Op::CloseWindow { .. }
        | Op::StartTimer { .. }
        | Op::StopTimer { .. }
        | Op::ShowAlert { .. }
        | Op::ShowFileDialog { .. }
        | Op::ShowDialog { .. }
        | Op::CloseDialog { .. }
        | Op::ShowToast { .. }
        | Op::Announce { .. }
        | Op::SetCommands { .. }
        | Op::SetCommandState { .. }
        | Op::SetToolbar { .. }
        | Op::SetWindowTitle { .. }
        | Op::SetWindowAppearance { .. }
        | Op::FocusWindow { .. }
        | Op::UpdateCells { .. }
        | Op::RegisterFont { .. }
        | Op::Batch { .. }
        | Op::Unreadable { .. } => None,
    }
}

/// Make every row new, as if all had been written again.
fn renew_rows(rc: &Core, state: &Rc<CompositeState>) {
    if let Some(rows) = state.spec.rows {
        let composite = Composite {
            state: state.clone(),
            core: Rc::downgrade(rc),
        };
        rows(&composite, RowsWrite::Again);
    }
}

/// [`Op::SetRecord`].
pub(super) fn set_record(rc: &Core, op: Op) -> Result<(), OpError> {
    let Op::SetRecord {
        id,
        subject,
        maybe,
        mut props,
        menu,
    } = op
    else {
        unreachable!("the op was matched")
    };
    let state = composite_of(&rc.borrow(), id)?;
    let spec = state.spec;
    let bad = |why: String| Err(OpError::BadRecord(format!("{}: {why}", spec.name)));
    let (another, maybe) = {
        let inner = rc.borrow();
        if spec.record.is_empty() {
            return bad("the kind has no record".into());
        }
        let mut given = HashSet::new();
        for (name, value) in &props {
            let name = name.clone();
            let Some((prop, part)) = spec.prop(&name).zip(spec.part(&name)) else {
                return Err(OpError::UnknownProp { id, name });
            };
            if !prop.ty.accepts(value) {
                return Err(OpError::BadPropValue { id, name });
            }
            if !given.insert(part) {
                return bad(format!("{part} is there twice"));
            }
        }
        let another = subject != inner.shell_ops.subject_of(id);
        let stale = inner.composite.stale.get(&id);
        let owed = stale.map(|stale| &stale.owed);
        let maybe = maybe && !stale.is_some_and(|stale| stale.sure);
        for part in spec.record {
            let needs = owed.is_some_and(|owed| owed.contains(part));
            // What the user has set may go on, or it is known that it does not.
            let bound = spec.prop(part).is_some_and(|prop| prop.bound);
            let open = *part == "selected" || (maybe && bound);
            if !given.contains(part) && (needs || (another && !open)) {
                return bad(format!("{part} is missing"));
            }
        }
        crate::runtime::shell_ops::check_menu(&inner, id, &menu)?;
        (another, maybe)
    };
    // The rows first: only edits of rows that are not there are refused now,
    // and nothing else is written then.
    let is_rows = |name: &str| spec.prop(name).is_some_and(|p| p.stream);
    // `Null` is a part that is empty: no rows, not no edits of them.
    for (name, value) in &mut props {
        let edits = spec.prop(name).and_then(|prop| prop.edits);
        if let (Value::Null, Some(rows)) = (&value, edits) {
            *name = rows.into();
        }
    }
    // The rows a list has are not among its props: they are always written.
    let kept_apart = |name: &str| {
        spec.rows.is_some()
            && spec
                .props
                .iter()
                .any(|p| p.edits.is_some_and(|of| of == name))
    };
    props.sort_by_key(|(name, _)| !is_rows(name));
    let healed = batch(|| {
        let mut healed = None;
        let mut writes = props.into_iter().peekable();
        if let Some((name, value)) = writes.next_if(|(name, _)| is_rows(name)) {
            let edits = spec.prop(&name).is_some_and(|p| p.stream);
            set_prop(rc, id, &name, value)?;
            // Rows in full are all new. Those that edits leave are not, and no
            // view of A's goes on in B.
            if edits && another && !maybe {
                renew_rows(rc, &state);
            }
        }
        {
            let mut inner = rc.borrow_mut();
            inner.shell_ops.set_subject(id, subject);
            if let Some(stale) = inner.composite.stale.remove(&id) {
                healed = Some(stale);
            }
        }
        let mut selects = false;
        for (name, value) in writes {
            selects |= name == "selected";
            // Most parts are as they were, and a write is a render.
            if name != "selected" && !kept_apart(&name) && state.value(&name) == value {
                continue;
            }
            set_prop(rc, id, &name, value)?;
        }
        // The user's own selection: what it was while the widget was in step.
        // It was in A, so none of it is in B.
        let own = match another && !maybe {
            true => state.bound.contains_key("selected").then_some(Value::Null),
            false => healed.as_mut().and_then(|stale| stale.selected.take()),
        };
        if let Some(own) = own.filter(|_| !selects) {
            state.bound["selected"].set(own);
            selection_touched(&Rc::downgrade(rc), id, true);
        }
        crate::runtime::shell_ops::set_context_menu(rc, id, menu)?;
        if state.unavailable.replace(false) {
            bump(rc, id);
        }
        Ok(healed)
    })?;
    if another {
        another_subject(rc, &state, maybe);
    }
    if let Some(stale) = healed {
        let core = rc.borrow();
        for callback in stale.callbacks {
            // Of those that no row names, this is the last registration.
            drop(core.shell_ops.registration(callback));
        }
    }
    Ok(())
}

impl Stale {
    /// The callbacks to retire with the widget.
    pub(crate) fn into_callbacks(self) -> HashSet<CallbackId> {
        self.callbacks
    }
}
