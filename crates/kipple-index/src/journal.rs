// SPDX-License-Identifier: GPL-3.0-or-later
//! The write-ahead journal in `state.db` (ADR-0002, ARCHITECTURE §6.2, §7.2): the batch and
//! **all its entries** are committed as `pending` in one transaction before the first file
//! operation; after that, status updates are written in groups. If a group is lost in a
//! crash, reconciliation by file identity recovers it (K-4.7), so only the write-ahead commit
//! must never be lost: `synchronous=FULL` (set by [`StateDb`]) makes it so.
//!
//! This module stores and reads rows; what goes into the JSON columns (identity, content
//! stamp, undo info, error parameters) belongs to the Executor, which owns their shapes.
//! Reading is for Recovery (K-4.7), Undo (K-4.8) and History (K-4.10).

use std::path::PathBuf;

use kipple_core::journal::{BatchStatus, EntryStatus, ErrorCode};
use kipple_core::plan::{OpKind, PlanKind};
use kipple_core::time::Timestamp;
use rusqlite::types::Type;
use rusqlite::{Row, TransactionBehavior, params};

use crate::path_bytes::{decode, encode};
use crate::state::{StateDb, StateError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BatchId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub i64);

/// A batch about to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBatch {
    pub plan_id: Option<String>,
    pub source_kind: PlanKind,
    /// What asked for it (a rule's ID, the batch an undo or retry is for…), as the caller sees it.
    pub source_ref: Option<String>,
    pub created_at: Timestamp,
    pub op_count: usize,
    pub bytes: u64,
}

/// One step of one operation, written ahead as `pending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEntry {
    /// The operation's index in the plan.
    pub seq: usize,
    pub op_kind: OpKind,
    /// A sub-step of a multi-step operation (a case-only rename); empty if it has none.
    pub step: String,
    pub src_path: Option<PathBuf>,
    pub dst_path: Option<PathBuf>,
    pub tmp_path: Option<PathBuf>,
    /// `volume_id + file_id (+ path)` of what the step acts on, as JSON.
    pub identity_json: Option<String>,
    /// size + mtime + ctime of it, as JSON.
    pub content_json: Option<String>,
}

/// A change of an entry's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryUpdate {
    pub entry: EntryId,
    pub status: EntryStatus,
    /// What Undo needs (e.g. the trash location), as JSON. Kept as it was when `None`.
    pub undo_json: Option<String>,
    pub error: Option<ErrorCode>,
    pub error_params_json: Option<String>,
    pub updated_at: Timestamp,
}

/// How a batch ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchEnd {
    pub status: BatchStatus,
    pub finished_at: Timestamp,
    pub summary_code: Option<String>,
    pub summary_params_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRow {
    pub id: BatchId,
    pub plan_id: Option<String>,
    pub source_kind: PlanKind,
    pub source_ref: Option<String>,
    pub status: BatchStatus,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub op_count: usize,
    pub bytes: u64,
    pub summary_code: Option<String>,
    pub summary_params_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRow {
    pub id: EntryId,
    pub batch: BatchId,
    pub seq: usize,
    pub op_kind: OpKind,
    pub step: String,
    pub src_path: Option<PathBuf>,
    pub dst_path: Option<PathBuf>,
    pub tmp_path: Option<PathBuf>,
    pub status: EntryStatus,
    pub identity_json: Option<String>,
    pub content_json: Option<String>,
    pub undo_json: Option<String>,
    pub error: Option<ErrorCode>,
    pub error_params_json: Option<String>,
    pub updated_at: Timestamp,
}

/// How many entries of a batch are in each state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryCounts {
    /// The batch's files: its operations, less the folders made or removed on the way
    /// (`OpKind::is_folder_step`).
    pub files: u64,
    pub pending: u64,
    pub done: u64,
    pub failed: u64,
    pub skipped: u64,
    pub unknown: u64,
}

/// A batch with what became of its entries: one History row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchSummary {
    pub batch: BatchRow,
    pub counts: EntryCounts,
}

/// A stored code this build doesn't know: refused, never guessed at.
fn unknown_code(column: usize, kind: &str, code: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        Type::Text,
        format!("unknown {kind} code {code:?}").into(),
    )
}

fn coded<T>(
    row: &Row<'_>,
    column: usize,
    kind: &str,
    from_code: fn(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let code: String = row.get(column)?;
    from_code(&code).ok_or_else(|| unknown_code(column, kind, &code))
}

fn count(row: &Row<'_>, column: usize) -> rusqlite::Result<u64> {
    let n: i64 = row.get(column)?;
    u64::try_from(n).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, n))
}

fn path(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<PathBuf>> {
    Ok(row.get::<_, Option<Vec<u8>>>(column)?.map(|b| decode(&b)))
}

const BATCH_COLUMNS: &str = "id, plan_id, source_kind, source_ref, status, created_at, started_at, \
    finished_at, op_count, bytes, summary_code, summary_params_json";

fn batch_row(row: &Row<'_>) -> rusqlite::Result<BatchRow> {
    Ok(BatchRow {
        id: BatchId(row.get(0)?),
        plan_id: row.get(1)?,
        source_kind: coded(row, 2, "plan kind", PlanKind::from_code)?,
        source_ref: row.get(3)?,
        status: coded(row, 4, "batch status", BatchStatus::from_code)?,
        created_at: Timestamp(row.get(5)?),
        started_at: row.get::<_, Option<i64>>(6)?.map(Timestamp),
        finished_at: row.get::<_, Option<i64>>(7)?.map(Timestamp),
        op_count: usize::try_from(count(row, 8)?).unwrap_or(usize::MAX),
        bytes: count(row, 9)?,
        summary_code: row.get(10)?,
        summary_params_json: row.get(11)?,
    })
}

const ENTRY_COLUMNS: &str = "id, batch_id, seq, op_kind, step, src_path, dst_path, tmp_path, \
    status, identity_json, content_json, undo_json, error_code, error_params_json, updated_at";

fn entry_row(row: &Row<'_>) -> rusqlite::Result<EntryRow> {
    let error: Option<String> = row.get(12)?;
    Ok(EntryRow {
        id: EntryId(row.get(0)?),
        batch: BatchId(row.get(1)?),
        seq: usize::try_from(count(row, 2)?).unwrap_or(usize::MAX),
        op_kind: coded(row, 3, "operation kind", OpKind::from_code)?,
        step: row.get(4)?,
        src_path: path(row, 5)?,
        dst_path: path(row, 6)?,
        tmp_path: path(row, 7)?,
        status: coded(row, 8, "entry status", EntryStatus::from_code)?,
        identity_json: row.get(9)?,
        content_json: row.get(10)?,
        undo_json: row.get(11)?,
        error: error
            .map(|code| ErrorCode::from_code(&code).ok_or_else(|| unknown_code(12, "error", &code)))
            .transpose()?,
        error_params_json: row.get(13)?,
        updated_at: Timestamp(row.get(14)?),
    })
}

impl StateDb {
    /// Commits the batch (`running`) and every entry (`pending`) in one transaction, before the
    /// first file operation. Returns the IDs of the entries, in the order given.
    pub fn begin_batch(
        &mut self,
        batch: &NewBatch,
        entries: &[NewEntry],
    ) -> Result<(BatchId, Vec<EntryId>), StateError> {
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO batch (plan_id, source_kind, source_ref, status, created_at, started_at, \
             op_count, bytes) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7)",
            params![
                batch.plan_id,
                batch.source_kind.code(),
                batch.source_ref,
                BatchStatus::Running.code(),
                batch.created_at.0,
                i64::try_from(batch.op_count).unwrap_or(i64::MAX),
                i64::try_from(batch.bytes).unwrap_or(i64::MAX),
            ],
        )?;
        let id = BatchId(tx.last_insert_rowid());
        let mut ids = Vec::with_capacity(entries.len());
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO journal_entry (batch_id, seq, op_kind, step, src_path, dst_path, \
                 tmp_path, status, identity_json, content_json, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for entry in entries {
                insert.execute(params![
                    id.0,
                    i64::try_from(entry.seq).unwrap_or(i64::MAX),
                    entry.op_kind.code(),
                    entry.step,
                    entry.src_path.as_deref().map(encode),
                    entry.dst_path.as_deref().map(encode),
                    entry.tmp_path.as_deref().map(encode),
                    EntryStatus::Pending.code(),
                    entry.identity_json,
                    entry.content_json,
                    batch.created_at.0,
                ])?;
                ids.push(EntryId(tx.last_insert_rowid()));
            }
        }
        tx.commit()?;
        Ok((id, ids))
    }

    /// Writes a group of status changes in one transaction (group commit).
    pub fn update_entries(&mut self, updates: &[EntryUpdate]) -> Result<(), StateError> {
        if updates.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut update = tx.prepare_cached(
                "UPDATE journal_entry SET status = ?2, undo_json = COALESCE(?3, undo_json), \
                 error_code = ?4, error_params_json = ?5, updated_at = ?6 WHERE id = ?1",
            )?;
            for u in updates {
                update.execute(params![
                    u.entry.0,
                    u.status.code(),
                    u.undo_json,
                    u.error.map(ErrorCode::code),
                    u.error_params_json,
                    u.updated_at.0,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn finish_batch(&mut self, id: BatchId, end: &BatchEnd) -> Result<(), StateError> {
        self.conn().execute(
            "UPDATE batch SET status = ?2, finished_at = ?3, summary_code = ?4, \
             summary_params_json = ?5 WHERE id = ?1",
            params![
                id.0,
                end.status.code(),
                end.finished_at.0,
                end.summary_code,
                end.summary_params_json
            ],
        )?;
        Ok(())
    }

    /// Changes a batch's status alone: startup marks a `running` batch `interrupted`, and
    /// resuming makes it `running` again. `finished_at` is cleared for the two that aren't final.
    pub fn set_batch_status(&mut self, id: BatchId, status: BatchStatus) -> Result<(), StateError> {
        let open = matches!(status, BatchStatus::Running | BatchStatus::Interrupted);
        self.conn().execute(
            "UPDATE batch SET status = ?2, finished_at = CASE WHEN ?3 THEN NULL ELSE finished_at END \
             WHERE id = ?1",
            params![id.0, status.code(), open],
        )?;
        Ok(())
    }

    pub fn batch(&self, id: BatchId) -> Result<Option<BatchRow>, StateError> {
        let sql = format!("SELECT {BATCH_COLUMNS} FROM batch WHERE id = ?1");
        match self.conn().query_row(&sql, [id.0], batch_row) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The batches in any of `statuses`, oldest first: startup looks for `running` ones.
    pub fn batches_with_status(
        &self,
        statuses: &[BatchStatus],
    ) -> Result<Vec<BatchRow>, StateError> {
        let marks = vec!["?"; statuses.len()].join(", ");
        let sql =
            format!("SELECT {BATCH_COLUMNS} FROM batch WHERE status IN ({marks}) ORDER BY id");
        let mut stmt = self.conn().prepare(&sql)?;
        let rows = stmt.query_map(
            rusqlite::params_from_iter(statuses.iter().map(|s| s.code())),
            batch_row,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// History: batches newest first, those with an ID below `before` (`None` = the newest), of
    /// the given kinds and statuses (empty = all), at most `limit`. Each comes with its counts by
    /// operation.
    pub fn batches_page(
        &self,
        before: Option<BatchId>,
        kinds: &[PlanKind],
        statuses: &[BatchStatus],
        limit: usize,
    ) -> Result<Vec<BatchSummary>, StateError> {
        let one_of = |column: &str, n: usize| {
            if n == 0 {
                String::new()
            } else {
                format!(" AND {column} IN ({})", vec!["?"; n].join(", "))
            }
        };
        let filter = one_of("source_kind", kinds.len()) + &one_of("status", statuses.len());
        // Counted by file: the first step of a case-only rename isn't one of its own, and a
        // folder made or removed for the others isn't one of the user's files.
        let folder_steps = OpKind::ALL
            .iter()
            .filter(|k| k.is_folder_step())
            .map(|k| format!("'{}'", k.code()))
            .collect::<Vec<_>>()
            .join(", ");
        let counted = |status: Option<&str>| {
            let status = status.map_or(String::new(), |s| format!(" AND e.status = '{s}'"));
            format!(
                "(SELECT COUNT(*) FROM journal_entry e WHERE e.batch_id = batch.id \
                 AND e.step <> 'to_temp' AND e.op_kind NOT IN ({folder_steps}){status})"
            )
        };
        let counts = [
            None,
            Some("pending"),
            Some("done"),
            Some("failed"),
            Some("skipped"),
            Some("unknown"),
        ]
        .map(counted)
        .join(", ");
        let sql = format!(
            "SELECT {BATCH_COLUMNS}, {counts} \
             FROM batch WHERE id < ?{filter} ORDER BY id DESC LIMIT ?"
        );
        let mut args: Vec<rusqlite::types::Value> = vec![before.map_or(i64::MAX, |b| b.0).into()];
        args.extend(kinds.iter().map(|k| k.code().to_owned().into()));
        args.extend(statuses.iter().map(|s| s.code().to_owned().into()));
        args.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
        let mut stmt = self.conn().prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |row| {
            Ok(BatchSummary {
                batch: batch_row(row)?,
                counts: EntryCounts {
                    files: count(row, 12)?,
                    pending: count(row, 13)?,
                    done: count(row, 14)?,
                    failed: count(row, 15)?,
                    skipped: count(row, 16)?,
                    unknown: count(row, 17)?,
                },
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The undo info of everything that went to the Trash and was not deleted for good, as stored.
    pub fn trashed_undo_infos(&self) -> Result<Vec<String>, StateError> {
        let mut stmt = self.conn().prepare(
            "SELECT undo_json FROM journal_entry \
             WHERE op_kind = 'trash' AND status = 'done' AND undo_json IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The entries of a batch in the order they run: by operation, then step.
    pub fn entries(&self, batch: BatchId) -> Result<Vec<EntryRow>, StateError> {
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM journal_entry WHERE batch_id = ?1 ORDER BY seq, id"
        );
        let mut stmt = self.conn().prepare(&sql)?;
        let rows = stmt.query_map([batch.0], entry_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests;
