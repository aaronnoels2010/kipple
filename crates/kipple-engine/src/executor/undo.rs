// SPDX-License-Identifier: GPL-3.0-or-later
//! What the journal keeps so a step can be undone (`journal_entry.undo_json`), and the inverse
//! plan built from it. Written by the Executor, read by Undo (K-4.8) and Recovery (K-4.7).
//!
//! **Undo never guesses.** An inverse step is only built for a step the journal says is `done`,
//! and only if the file is still *the same file* (identity, and born before the step) where the
//! step left it. A file that was replaced, moved by the user or deleted is skipped and reported.
//! A file that is the same but whose content changed is still put back (the user edited it where
//! it was moved to) and reported as a warning.

use std::path::PathBuf;

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_core::journal::EntryStatus;
use kipple_core::plan::{OpKind, Operation, Source};
use kipple_core::time::Timestamp;
use kipple_index::{BatchId, EntryRow, StateDb, StateError};
use kipple_platform::{DirEntry, EntryKind, FileOps, TrashLocation, Volumes};
use serde::{Deserialize, Serialize};

use super::{STEP_TO_TEMP, stamp_of};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "undo", rename_all = "snake_case")]
pub enum UndoInfo {
    /// A Move or Rename. To undo it, move the file back from where `after` says it now is: the
    /// same file (identity), and unchanged since (`stamp`, taken *after* the operation, because
    /// a rename changes the ctime: K-2.1). `None` where the Executor couldn't look afterwards.
    Moved {
        kind: ItemKind,
        after: Option<Identity>,
        stamp: Option<ContentStamp>,
    },
    /// A Trash. To undo it, restore from `location`. The file's identity and content before are
    /// in the entry's `identity_json` and `content_json`; `stamp` is the same, for convenience.
    Trashed {
        location: TrashLocation,
        kind: ItemKind,
        stamp: ContentStamp,
    },
    /// A folder the batch created. To undo it, remove it if it is still empty.
    Created { identity: Option<Identity> },
    /// A folder the batch removed (it was empty). To undo it, make it again at the entry's
    /// `src_path`.
    RemovedDir,
    /// Deleted for good, with the user's consent, because the volume has no Trash. Nothing to
    /// undo.
    PermanentlyDeleted,
    /// An item put back from the Trash by an Undo or a rollback. Nothing to undo.
    Restored { kind: ItemKind },
}

impl UndoInfo {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("undo info is plain data")
    }

    fn from_entry(entry: &EntryRow) -> Option<Self> {
        serde_json::from_str(entry.undo_json.as_deref()?).ok()
    }
}

/// An item to put back from the Trash: the one step of an inverse plan that is no
/// [`Operation`], because a plan never reaches into the Trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restore {
    pub location: TrashLocation,
    pub kind: ItemKind,
    /// Where it goes: where it was before it was trashed.
    pub to: PathBuf,
    /// The file as it was when it was trashed (what the journal's entry for it says).
    pub identity: Identity,
    pub content: ContentStamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoStep {
    Op(Operation),
    Restore(Restore),
}

/// Why a step of the batch is not part of the inverse plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndoSkipReason {
    /// Another file is at the place the step left the file (or it has no recorded identity).
    IdentityMismatch,
    /// Nothing is there any more: the user moved or deleted it.
    NotFound,
    /// Deleted for good: there is nothing to put back.
    PermanentlyDeleted,
    /// It was trashed, but where is not known (ARCHITECTURE §7.2): Finder's Put Back, or the
    /// Recycle Bin, is the way.
    LocationUnknown,
}

impl UndoSkipReason {
    /// The stable code the UI looks its text up by.
    pub const fn code(self) -> &'static str {
        match self {
            Self::IdentityMismatch => "identity_mismatch",
            Self::NotFound => "not_found",
            Self::PermanentlyDeleted => "permanently_deleted",
            Self::LocationUnknown => "trash_location_unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UndoSkip {
    /// The operation's index in the batch's plan.
    pub seq: usize,
    pub reason: UndoSkipReason,
}

/// Something to tell the user, though the step goes ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UndoWarning {
    pub seq: usize,
    /// It is the same file, but its content changed since the batch (the user edited it).
    pub content_changed: bool,
}

/// The inverse of (part of) a batch, in the order it must run: the last step first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoPlan {
    pub id: String,
    /// The batch it undoes.
    pub batch: BatchId,
    pub steps: Vec<UndoStep>,
    /// For each step, the operation of the batch it undoes.
    pub seqs: Vec<usize>,
    pub skipped: Vec<UndoSkip>,
    pub warnings: Vec<UndoWarning>,
}

/// Which operations of a batch to undo.
#[derive(Debug, Clone, Copy)]
pub enum Select<'s> {
    /// The whole batch.
    Batch,
    /// These operations of it (their `seq`), e.g. one entry the user picked in History.
    Operations(&'s [usize]),
}

/// Builds inverse plans from the journal, looking at the files as they are now.
pub struct Undoer<'a> {
    pub files: &'a dyn FileOps,
    pub volumes: &'a dyn Volumes,
}

impl std::fmt::Debug for Undoer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Undoer").finish_non_exhaustive()
    }
}

impl Undoer<'_> {
    pub fn build(
        &self,
        state: &StateDb,
        batch: BatchId,
        select: Select<'_>,
    ) -> Result<UndoPlan, StateError> {
        let entries = state.entries(batch)?;
        let mut plan = UndoPlan {
            id: format!("undo-{}", batch.0),
            batch,
            steps: Vec::new(),
            seqs: Vec::new(),
            skipped: Vec::new(),
            warnings: Vec::new(),
        };
        let mut seqs: Vec<usize> = entries.iter().map(|e| e.seq).collect();
        seqs.dedup();
        // The last operation is undone first.
        for seq in seqs.into_iter().rev() {
            if matches!(select, Select::Operations(only) if !only.contains(&seq)) {
                continue;
            }
            let group: Vec<&EntryRow> = entries.iter().filter(|e| e.seq == seq).collect();
            match self.inverse(&group) {
                Ok(Some((step, warning))) => {
                    plan.steps.push(step);
                    plan.seqs.push(seq);
                    plan.warnings.extend(warning.then_some(UndoWarning {
                        seq,
                        content_changed: true,
                    }));
                }
                Ok(None) => {}
                Err(reason) => plan.skipped.push(UndoSkip { seq, reason }),
            }
        }
        Ok(plan)
    }

    /// The inverse of one operation (its entries): `Ok(None)` if there is nothing to undo (it
    /// didn't happen), `Err` if it can't be undone now. The `bool` is "content changed".
    fn inverse(&self, group: &[&EntryRow]) -> Result<Option<(UndoStep, bool)>, UndoSkipReason> {
        let first = group[0];
        // The steps that happened, last first: a case-only rename that stopped between its two
        // steps is undone from where the file waits.
        let Some(done) = group.iter().rev().find(|e| e.status == EntryStatus::Done) else {
            // Nothing to undo, unless it did happen and nobody can say where it went.
            return if group.iter().any(|e| e.status == EntryStatus::Unknown) {
                Err(UndoSkipReason::LocationUnknown)
            } else {
                Ok(None)
            };
        };
        let Some(info) = UndoInfo::from_entry(done) else {
            return Err(UndoSkipReason::IdentityMismatch);
        };
        match info {
            UndoInfo::Moved { kind, after, stamp } => {
                let at = after.as_ref().map(|a| a.path.clone());
                let (source, changed) = self.source_at(at, after, stamp, kind, done.updated_at)?;
                let back = first.src_path.clone().ok_or(UndoSkipReason::NotFound)?;
                let rename_back = first.op_kind == OpKind::Rename && done.step != STEP_TO_TEMP;
                let op = match (rename_back, back.file_name()) {
                    (true, Some(name)) => Operation::Rename {
                        from: source,
                        new_name: name.to_string_lossy().into_owned(),
                    },
                    _ => Operation::Move {
                        from: source,
                        to: back,
                    },
                };
                Ok(Some((UndoStep::Op(op), changed)))
            }
            UndoInfo::Trashed {
                location,
                kind,
                stamp,
            } => {
                let identity = identity_json(first).ok_or(UndoSkipReason::IdentityMismatch)?;
                Ok(Some((
                    UndoStep::Restore(Restore {
                        location,
                        kind,
                        to: first.src_path.clone().ok_or(UndoSkipReason::NotFound)?,
                        identity,
                        content: stamp,
                    }),
                    false,
                )))
            }
            UndoInfo::Created { identity } => {
                let path = first.dst_path.clone().ok_or(UndoSkipReason::NotFound)?;
                let entry = self.files.stat(&path).map_err(not_found)?;
                if entry.kind != EntryKind::Dir {
                    return Err(UndoSkipReason::IdentityMismatch);
                }
                // A folder that was replaced by another one is not the one this batch made.
                if let (Some(expected), Some(actual)) =
                    (identity, super::identity_from(self.volumes, &path, &entry))
                    && !expected.same_file(&actual)
                {
                    return Err(UndoSkipReason::IdentityMismatch);
                }
                // Nor is a folder made after the step, whatever its ID. The step made it before
                // the journal said so, so no tie can be the step's folder.
                if born_after(&entry, done.updated_at, false) {
                    return Err(UndoSkipReason::IdentityMismatch);
                }
                Ok(Some((
                    UndoStep::Op(Operation::RemoveEmptyDir { path }),
                    false,
                )))
            }
            UndoInfo::RemovedDir => {
                let path = first.src_path.clone().ok_or(UndoSkipReason::NotFound)?;
                Ok(Some((UndoStep::Op(Operation::CreateDir { path }), false)))
            }
            UndoInfo::PermanentlyDeleted => Err(UndoSkipReason::PermanentlyDeleted),
            UndoInfo::Restored { .. } => Ok(None),
        }
    }

    /// The file that is at `path` now, as an inverse step's source: it must be the file the
    /// journal recorded after the step. The stamp is the current one, so that the Executor
    /// (which compares it again, moments later) accepts it; the `bool` says if it differs from
    /// what the step left. `recorded` is when the journal recorded the step done.
    fn source_at(
        &self,
        path: Option<PathBuf>,
        after: Option<Identity>,
        stamp: Option<ContentStamp>,
        kind: ItemKind,
        recorded: Timestamp,
    ) -> Result<(Source, bool), UndoSkipReason> {
        let (Some(path), Some(expected)) = (path, after) else {
            // Nothing recorded to compare with: never guess.
            return Err(UndoSkipReason::IdentityMismatch);
        };
        let entry: DirEntry = self.files.stat(&path).map_err(not_found)?;
        let actual = super::identity_from(self.volumes, &path, &entry)
            .ok_or(UndoSkipReason::IdentityMismatch)?;
        if !expected.same_file(&actual) {
            return Err(UndoSkipReason::IdentityMismatch);
        }
        let now = stamp_of(&entry);
        // When the step ran: the ctime it left (a rename sets it), from the same clock and at the
        // same granularity as birth times; else the journal's time, a little later.
        let step = stamp.as_ref().and_then(|s| s.changed).unwrap_or(recorded);
        let untouched = stamp.as_ref().is_some_and(|s| !s.may_differ(&now));
        if born_after(&entry, step, untouched) {
            return Err(UndoSkipReason::IdentityMismatch);
        }
        // A folder's stamps change with what is inside it: only files are compared.
        let changed = kind != ItemKind::Dir && stamp.is_some_and(|s| s.may_differ(&now));
        Ok((
            Source {
                identity: actual,
                kind,
                content: now,
            },
            changed,
        ))
    }
}

/// Whether `entry` came into being after `step`, so it can't be what the step moved or made,
/// even with the same file ID: Linux gives a deleted file's inode number to the next new file at
/// once. A rename or a move keeps the birth time (APFS and HFS+, statx on Linux, NTFS on one
/// volume), so the step's file was born before it. Unknown birth time: the IDs decide.
///
/// File clocks tick (1–4 ms on Linux, 15.6 ms on Windows), so a file born in the step's tick
/// shows the step's time exactly: the step's own file, or a new one made right after. Only
/// `untouched` (exactly as the step left it) counts as the step's; otherwise it is skipped. A
/// wrong "born after" only skips the undo, with a reason; a wrong "before" would move someone
/// else's file. No wider margin: against the ctime, birth times come from the same clock, so
/// "after" never shows as earlier, and a margin would skip every file moved that soon after it
/// was born (a rule on Downloads). Against the journal's time (no ctime, or a made folder) the
/// file clock may lag by a tick, so a file made within that tick is left to the IDs, as before.
/// The Executor's re-check of a plan's folders uses it too (`check_source_at`).
pub(super) fn born_after(entry: &DirEntry, step: Timestamp, untouched: bool) -> bool {
    entry
        .created
        .is_some_and(|born| born > step || (born == step && !untouched))
}

fn not_found(error: std::io::Error) -> UndoSkipReason {
    if error.kind() == std::io::ErrorKind::NotFound {
        UndoSkipReason::NotFound
    } else {
        UndoSkipReason::IdentityMismatch
    }
}

fn identity_json(entry: &EntryRow) -> Option<Identity> {
    serde_json::from_str(entry.identity_json.as_deref()?).ok()
}

#[cfg(test)]
mod tests;
