// SPDX-License-Identifier: GPL-3.0-or-later
//! What a batch did not do (K-4.9): the report of skipped and failed entries grouped by reason,
//! and the operations to try again.
//!
//! A retry is a new plan (`PlanKind::Retry`) of the operations whose entries were skipped or failed
//! for a reason that can pass: the user closed the program that held the file, settled a
//! conflict, freed disk space. It goes through the same Validator and Executor as any plan, and
//! its sources are re-checked against the identity and content stamp recorded by the original
//! batch, so a file that changed since is not touched.

use std::collections::BTreeMap;
use std::path::PathBuf;

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_core::journal::{EntryStatus, ErrorCode};
use kipple_core::plan::{OpKind, Operation, Source};
use kipple_index::{BatchId, EntryRow, StateDb, StateError};
use kipple_platform::{EntryKind, FileOps};

/// Whether trying again can help. Not for what is wrong with the file or the plan itself
/// (it changed, it is protected, the name is invalid, the volume has no Trash…): those need a new
/// plan from the user.
pub const fn is_retryable(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::LockedByProcess
            | ErrorCode::PermissionDenied
            | ErrorCode::ControlledFolderAccess
            | ErrorCode::DiskFull
            | ErrorCode::Conflict
            | ErrorCode::PreviousStepFailed
            | ErrorCode::Io
    )
}

/// One operation that was skipped or failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedEntry {
    /// The operation's index in the plan that ran.
    pub seq: usize,
    pub op: OpKind,
    pub status: EntryStatus,
    /// The file the operation was about (a folder, for `create_dir`).
    pub path: PathBuf,
}

/// The skipped and failed operations of a batch that share one reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedGroup {
    pub code: ErrorCode,
    pub retryable: bool,
    pub entries: Vec<SkippedEntry>,
}

/// One operation of a batch, as its entries say it ended: the step that went wrong decides.
fn failing(entries: &[&EntryRow]) -> Option<(ErrorCode, EntryStatus)> {
    entries
        .iter()
        .find(|e| matches!(e.status, EntryStatus::Skipped | EntryStatus::Failed))
        .and_then(|e| Some((e.error?, e.status)))
}

fn by_operation(rows: &[EntryRow]) -> BTreeMap<usize, Vec<&EntryRow>> {
    let mut grouped: BTreeMap<usize, Vec<&EntryRow>> = BTreeMap::new();
    for row in rows {
        grouped.entry(row.seq).or_default().push(row);
    }
    grouped
}

/// The operations of `batch` that were skipped or failed, grouped by reason code (most first).
pub fn skipped_report(db: &StateDb, batch: BatchId) -> Result<Vec<SkippedGroup>, StateError> {
    let rows = db.entries(batch)?;
    let mut groups: BTreeMap<&'static str, SkippedGroup> = BTreeMap::new();
    for (seq, entries) in by_operation(&rows) {
        let Some((code, status)) = failing(&entries) else {
            continue;
        };
        let first = entries[0];
        let path = first
            .src_path
            .clone()
            .or_else(|| first.dst_path.clone())
            .unwrap_or_default();
        groups
            .entry(code.code())
            .or_insert_with(|| SkippedGroup {
                code,
                retryable: is_retryable(code),
                entries: Vec::new(),
            })
            .entries
            .push(SkippedEntry {
                seq,
                op: first.op_kind,
                status,
                path,
            });
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by_key(|group| std::cmp::Reverse(group.entries.len()));
    Ok(groups)
}

/// The Source an entry recorded, with its kind looked up now. `None` if the file is gone or the
/// record can't be read.
fn recorded_source(entry: &EntryRow, files: &dyn FileOps) -> Option<Source> {
    let identity: Identity = serde_json::from_str(entry.identity_json.as_deref()?).ok()?;
    let content: ContentStamp = serde_json::from_str(entry.content_json.as_deref()?).ok()?;
    let kind = match files.stat(&identity.path).ok()?.kind {
        EntryKind::Dir => ItemKind::Dir,
        EntryKind::Symlink => ItemKind::Symlink,
        EntryKind::File => ItemKind::File,
        EntryKind::Other => return None,
    };
    Some(Source {
        identity,
        kind,
        content,
    })
}

fn operation_of(first: &EntryRow, last: &EntryRow, files: &dyn FileOps) -> Option<Operation> {
    let to = || last.dst_path.clone();
    Some(match first.op_kind {
        OpKind::Move => Operation::Move {
            from: recorded_source(first, files)?,
            to: to()?,
        },
        OpKind::Rename => Operation::Rename {
            from: recorded_source(first, files)?,
            new_name: last
                .dst_path
                .as_deref()?
                .file_name()?
                .to_string_lossy()
                .into_owned(),
        },
        OpKind::Trash => Operation::Trash {
            target: recorded_source(first, files)?,
        },
        OpKind::CreateDir => Operation::CreateDir { path: to()? },
        OpKind::RemoveEmptyDir => Operation::RemoveEmptyDir {
            path: first.src_path.clone()?,
        },
    })
}

/// The operations to try again: those of `batch` that were skipped or failed for a retryable
/// reason, in their original order, and whose files are still there. An operation that is half done
/// (a case-only rename that got through its first step) is not offered. A permanent delete
/// (a skipped `no_trash_on_volume`) never comes back this way: it needs the user's consent again.
pub fn retry_operations(
    db: &StateDb,
    batch: BatchId,
    files: &dyn FileOps,
) -> Result<Vec<Operation>, StateError> {
    let rows = db.entries(batch)?;
    let mut operations = Vec::new();
    for (_, entries) in by_operation(&rows) {
        let nothing_done = entries
            .iter()
            .all(|e| matches!(e.status, EntryStatus::Skipped | EntryStatus::Failed));
        let retryable = failing(&entries).is_some_and(|(code, _)| is_retryable(code));
        if !nothing_done || !retryable {
            continue;
        }
        if let (Some(first), Some(last)) = (entries.first(), entries.last())
            && let Some(operation) = operation_of(first, last, files)
        {
            operations.push(operation);
        }
    }
    Ok(operations)
}
