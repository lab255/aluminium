//! The named batches of an ops client ([`Op::Batch`]): the core skips an op it
//! refuses, and only that, and says which it was and what it was about.

use super::tree::composite::record;
use super::tree::{AppEvent, BatchId, NodeId, Op, OpError};
use super::CoreInner;
use crate::protocol::WindowId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Why a batch was not applied, or not all of it.
pub(super) struct Refusal {
    pub(super) error: OpError,
    pub(super) batch: Option<BatchId>,
    /// The place of the refused op in the batch.
    pub(super) op: usize,
    pub(super) node: Option<NodeId>,
    pub(super) request: Option<u64>,
    /// How many later ops failed only for this one.
    pub(super) lost: u32,
    /// The widgets it made stale.
    pub(super) stale: Vec<NodeId>,
    /// What the op is called.
    pub(super) name: String,
}

impl Refusal {
    /// `op`, at the place `at`, was refused.
    pub(super) fn of(op: &Op, at: usize, error: OpError) -> Self {
        let (node, request) = about(op);
        let name = match op {
            Op::Unreadable { op, .. } => op,
            op => op.name().trim_start_matches("Op::"),
        };
        Refusal {
            error,
            batch: None,
            op: at,
            node,
            request,
            lost: 0,
            stale: Vec::new(),
            name: name.into(),
        }
    }

    /// The batch `batch` was refused whole.
    pub(super) fn whole(batch: Option<BatchId>, error: OpError) -> Self {
        Refusal {
            error,
            batch,
            op: 0,
            node: None,
            request: None,
            lost: 0,
            stale: Vec::new(),
            name: "Batch".into(),
        }
    }

    pub(super) fn event(self) -> AppEvent {
        AppEvent::Rejected {
            error: self.error,
            batch: self.batch,
            op: u32::try_from(self.op).unwrap_or(u32::MAX),
            node: self.node,
            request: self.request,
            lost: self.lost,
            stale: self.stale,
            name: self.name,
        }
    }
}

/// The node and the request `op` is about.
fn about(op: &Op) -> (Option<NodeId>, Option<u64>) {
    match op {
        Op::ShowAlert { id, .. } | Op::ShowFileDialog { id, .. } | Op::ShowDialog { id, .. } => {
            (None, Some(*id))
        }
        Op::Unreadable { node, request, .. } => (*node, *request),
        Op::CreateNode { id, .. }
        | Op::SetProp { id, .. }
        | Op::SetStyle { id, .. }
        | Op::RemoveNode { id }
        | Op::RemoveChildren { id, .. }
        | Op::Listen { id, .. }
        | Op::SetText { id, .. }
        | Op::Focus { id }
        | Op::SetCompositeProp { id, .. }
        | Op::SetRecord { id, .. }
        | Op::SetContextMenu { id, .. }
        | Op::UpdateCells { id, .. } => (Some(*id), None),
        Op::InsertChild { child, .. } | Op::InsertSlotChild { child, .. } => (Some(*child), None),
        Op::AttachCell { content, .. } => (Some(*content), None),
        _ => (None, None),
    }
}

/// What the core knows of the client's batches.
#[derive(Default)]
pub(super) struct Batches {
    /// The last named one that the core has seen.
    last: Option<BatchId>,
    /// The nodes and windows that were refused, and by which refusal of the
    /// batch that runs; `None` where an earlier batch had it.
    nodes: HashMap<NodeId, Option<usize>>,
    windows: HashMap<WindowId, Option<usize>>,
}

impl Batches {
    /// The batch `id` comes in. An error leaves the state as it was: the batch
    /// is none of the client's that is here now.
    pub(super) fn begin(&mut self, id: BatchId) -> Result<(), OpError> {
        match self.last {
            Some(last) if id.generation < last.generation => {
                return Err(OpError::BadBatch(format!(
                    "generation {} has followed generation {}",
                    last.generation, id.generation
                )));
            }
            Some(last) if id.generation == last.generation && id.number <= last.number => {
                return Err(OpError::BadBatch(format!(
                    "number {} comes after {}",
                    id.number, last.number
                )));
            }
            _ => {}
        }
        self.last = Some(id);
        Ok(())
    }

    /// Whether anything was refused that later ops may be about.
    fn lacks_some(&self) -> bool {
        !self.nodes.is_empty() || !self.windows.is_empty()
    }

    /// `op` was carried out.
    fn done(&mut self, op: &Op) {
        if !self.lacks_some() {
            return;
        }
        match op {
            Op::CreateNode { id, .. } => drop(self.nodes.remove(id)),
            Op::OpenWindow { window, .. } => drop(self.windows.remove(window)),
            _ => {}
        }
    }

    /// The refusal that `error` comes of, if it is of a node or window that
    /// was refused itself.
    fn root(&self, error: &OpError) -> Option<Option<usize>> {
        match error {
            OpError::UnknownNode(id) => self.nodes.get(id).copied(),
            OpError::UnknownWindow(window) => self.windows.get(window).copied(),
            _ => None,
        }
    }

    /// `op` was refused with `error`, by the refusal `root`: what it was to
    /// make is not there.
    fn lacks(&mut self, op: &Op, error: &OpError, root: Option<usize>) {
        match op {
            Op::CreateNode { id, .. } if !matches!(error, OpError::DuplicateNode(_)) => {
                self.nodes.insert(*id, root);
            }
            Op::OpenWindow { window, .. } if !matches!(error, OpError::DuplicateWindow(_)) => {
                self.windows.insert(*window, root);
            }
            Op::Unreadable {
                op, node, window, ..
            } => match (op.as_str(), node, window) {
                ("CreateNode", Some(id), _) => drop(self.nodes.insert(*id, root)),
                ("OpenWindow", _, Some(window)) => drop(self.windows.insert(*window, root)),
                _ => {}
            },
            _ => {}
        }
    }
}

/// The refusals of a named batch that runs.
#[derive(Default)]
pub(super) struct Refusals {
    all: Vec<Refusal>,
    /// A window was not opened: none is closed for it.
    unopened: bool,
}

impl Refusals {
    /// The error for `op` where it must not be carried out, as an earlier one
    /// was refused.
    pub(super) fn bars(&self, op: &Op) -> Option<OpError> {
        match op {
            Op::CloseWindow { window } if self.unopened => Some(OpError::WindowKept(*window)),
            _ => None,
        }
    }

    pub(super) fn done(&self, rc: &Rc<RefCell<CoreInner>>, op: &Op) {
        rc.borrow_mut().batches.done(op);
    }

    /// `ops[at]` was refused with `error`.
    pub(super) fn refuse(
        &mut self,
        rc: &Rc<RefCell<CoreInner>>,
        ops: &[Op],
        at: usize,
        error: OpError,
    ) {
        let op = &ops[at];
        let opens = match op {
            Op::OpenWindow { .. } => true,
            Op::Unreadable { op, .. } => op == "OpenWindow",
            _ => false,
        };
        self.unopened |= opens;
        let of = match (&error, op) {
            // Closing the very one that did not open: it is not there.
            (OpError::WindowKept(window), _) => rc.borrow().batches.windows.get(window).copied(),
            _ => rc.borrow().batches.root(&error),
        };
        let refusal = Refusal::of(op, at, error);
        if let Some(root) = of.filter(|_| refusal.request.is_none()) {
            if let Some(root) = root.and_then(|root| self.all.get_mut(root)) {
                root.lost += 1;
            }
            rc.borrow_mut().batches.lacks(op, &refusal.error, root);
            return;
        }
        let place = Some(self.all.len());
        rc.borrow_mut().batches.lacks(op, &refusal.error, place);
        let stale = record::refused(rc, op, ops);
        self.all.push(Refusal { stale, ..refusal });
    }

    /// The batch `id` is through: tell the client.
    pub(super) fn tell(self, rc: &Rc<RefCell<CoreInner>>, id: BatchId) {
        if self.all.is_empty() {
            return;
        }
        let mut inner = rc.borrow_mut();
        let batches = &mut inner.batches;
        let marks = batches
            .nodes
            .values_mut()
            .chain(batches.windows.values_mut());
        marks.for_each(|root| *root = None);
        for mut refusal in self.all {
            refusal.batch = Some(id);
            // One may have had a whole record since, or be gone.
            refusal.stale.retain(|id| record::is_stale(&inner, *id));
            inner.app_events.push(refusal.event());
        }
    }
}

/// The id of a batch that has one.
pub(crate) fn name(ops: &[Op]) -> Option<BatchId> {
    match ops.first() {
        Some(Op::Batch { id }) => Some(*id),
        _ => None,
    }
}

/// What is left of `op`, of a batch that waited when a newer generation of the
/// client took over. The new one goes on with the tree and all it has been
/// given, so that part is carried out. What the op would show, say or start by
/// itself is for nobody now. Every op says here which of the two it is.
pub(super) fn outdated(inner: &CoreInner, op: &Op) -> Option<Op> {
    match op {
        Op::ShowAlert { .. }
        | Op::ShowFileDialog { .. }
        | Op::ShowToast { .. }
        | Op::Announce { .. }
        | Op::Focus { .. }
        | Op::FocusWindow { .. }
        // Its code is gone, and the new one ends every download it finds.
        | Op::AnswerDownload { .. }
        | Op::StartTimer { .. } => None,
        // Its content was made for it, if it is nowhere else.
        Op::ShowDialog { content, .. } => {
            let attached = inner.shell_ops.cells.holds(*content);
            let detached = !attached && inner.tree.attachable(*content).is_ok();
            detached.then_some(Op::RemoveNode { id: *content })
        }
        // To the page of a web view, which acts on it.
        Op::SetCompositeProp { name, .. } if name == "postMessage" || name == "reload" => None,
        Op::CreateNode { .. }
        | Op::SetProp { .. }
        | Op::SetStyle { .. }
        | Op::InsertChild { .. }
        | Op::RemoveNode { .. }
        | Op::RemoveChildren { .. }
        | Op::Listen { .. }
        | Op::OpenWindow { .. }
        | Op::CloseWindow { .. }
        | Op::StopTimer { .. }
        | Op::SetText { .. }
        | Op::SetCompositeProp { .. }
        | Op::InsertSlotChild { .. }
        | Op::SetTheme { .. }
        | Op::CloseDialog { .. }
        | Op::SetCommands { .. }
        | Op::SetCommandState { .. }
        | Op::SetToolbar { .. }
        | Op::SetContextMenu { .. }
        | Op::SetWindowTitle { .. }
        | Op::SetWindowAppearance { .. }
        | Op::UpdateCells { .. }
        | Op::AttachCell { .. }
        | Op::RegisterFont { .. }
        | Op::CancelDownload { .. }
        | Op::EndDownloads
        | Op::Batch { .. }
        | Op::SetRecord { .. }
        | Op::Unreadable { .. } => Some(op.clone()),
    }
}
