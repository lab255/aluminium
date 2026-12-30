//! The named batches of an ops client ([`Op::Batch`]): which it sent last, and
//! which one was refused and is not made good yet.

use super::tree::{BatchId, Op, OpError};

/// Why a batch was not applied, or not all of it.
pub(super) struct Refusal {
    pub(super) error: OpError,
    pub(super) batch: Option<BatchId>,
    /// The place of the refused op in the batch.
    pub(super) op: usize,
}

/// What to do with a batch that starts with an [`Op::Batch`].
pub(super) enum Turn {
    Apply,
    /// It was on its way when an earlier one was refused.
    Skip,
}

#[derive(Default)]
pub(super) struct Batches {
    /// The last batch the core has seen, applied or not.
    last: Option<BatchId>,
    /// The refused one that the client has not resumed after.
    refused: Option<u64>,
}

impl Batches {
    /// `id` comes in. An error leaves the state as it was: the batch is none
    /// of the client's that is here now.
    pub(super) fn begin(&mut self, id: BatchId, resumes: Option<u64>) -> Result<Turn, OpError> {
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
            Some(last) if id.generation == last.generation => {}
            _ => self.refused = None,
        }
        self.last = Some(id);
        if self.refused.is_some() && self.refused != resumes {
            return Ok(Turn::Skip);
        }
        self.refused = None;
        Ok(Turn::Apply)
    }

    /// Whether a refusal is not made good yet.
    pub(super) fn is_refused(&self) -> bool {
        self.refused.is_some()
    }

    /// An op of the batch `id`, which has begun, was refused.
    pub(super) fn refuse(&mut self, id: BatchId) {
        self.refused = Some(id.number);
    }
}

/// The header of `ops`: its id, the refusal it resumes after, and whether the
/// client wants to hear that the batch was applied.
pub(super) fn header(ops: &[Op]) -> Option<(BatchId, Option<u64>, bool)> {
    match ops.first() {
        Some(Op::Batch {
            id,
            resumes,
            confirm,
        }) => Some((*id, *resumes, *confirm)),
        _ => None,
    }
}
