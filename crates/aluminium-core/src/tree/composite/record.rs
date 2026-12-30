//! The record a widget shows and acts on ([`Op::SetRecord`]), and what becomes
//! of the widget when a part of it does not arrive: it is stale until a whole
//! one comes.

use super::build::CompositeState;
use super::host::{
    another_subject, bump, composite_of, selection_touched, set_prop, MAYBE_SUBJECT, SUBJECT,
};
use super::{Composite, RowsWrite, Value};
use crate::reactive::{batch, untrack};
use crate::runtime::tree::{CallbackId, NodeId, Op, OpError};
use crate::runtime::CoreInner;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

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
            Op::SetCompositeProp { .. } if part.is_none() => self.owed.extend(state.spec.record),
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
                self.owed.extend(state.spec.record);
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
        let edits = |(name, _): &(String, Value)| state.spec.prop(name).is_some_and(|p| p.stream);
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
            let stale = host.stale.entry(id).or_insert_with(|| Stale {
                selected: state
                    .bound
                    .get("selected")
                    .map(|signal| untrack(|| signal.get())),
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
    if inner.composite.stale.is_empty() {
        return false;
    }
    let mut key = inner.tree.key(id).ok();
    while let Some(at) = key {
        let node = &inner.tree.nodes[at];
        if is_stale(inner, node.id) {
            return true;
        }
        key = match node.slot_owner {
            Some(owner) => inner.tree.key(owner).ok(),
            None => node.parent,
        };
    }
    false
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
        for part in spec.record {
            let needs = owed.is_some_and(|owed| owed.contains(part));
            if !given.contains(part) && (needs || (another && *part != "selected")) {
                return bad(format!("{part} is missing"));
            }
        }
        crate::runtime::shell_ops::check_menu(&inner, id, &menu)?;
        (another, maybe && !stale.is_some_and(|stale| stale.sure))
    };
    // The rows first: only edits of rows that are not there are refused now,
    // and nothing else is written then.
    let is_rows = |name: &str| spec.prop(name).is_some_and(|p| p.stream);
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
            if name != "selected" && state.value(&name) == value {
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
