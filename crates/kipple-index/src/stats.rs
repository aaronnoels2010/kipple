// SPDX-License-Identifier: GPL-3.0-or-later
//! `stat_daily` in `state.db` (K-5.9): what Kipple did per local day, for the "space saved"
//! and "files tidied" counters. The Executor adds a batch's counts when it finishes the batch,
//! in the same transaction, so a batch is counted once, also after a crash and a resume.

use rusqlite::{TransactionBehavior, params};

use crate::journal::{BatchEnd, BatchId};
use crate::state::{StateDb, StateError};

/// Counts to add to a day. Negative for what an Undo put back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatDelta {
    /// Bytes of files that went to the Trash or were deleted for good.
    pub bytes_reclaimed: i64,
    pub files_trashed: i64,
    pub files_moved: i64,
    pub files_renamed: i64,
}

impl StatDelta {
    pub fn is_zero(&self) -> bool {
        *self == Self::default()
    }

    fn add(&mut self, other: &Self) {
        self.bytes_reclaimed += other.bytes_reclaimed;
        self.files_trashed += other.files_trashed;
        self.files_moved += other.files_moved;
        self.files_renamed += other.files_renamed;
    }
}

/// One day's counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyStat {
    /// `YYYY-MM-DD`, the user's local day.
    pub day: String,
    pub stats: StatDelta,
}

/// Every day added up, and the first day anything was counted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatTotals {
    pub stats: StatDelta,
    pub first_day: Option<String>,
}

impl StateDb {
    /// Finishes a batch ([`StateDb::finish_batch`]) and adds `delta` to `day`, in one
    /// transaction. A zero delta writes no row.
    pub fn finish_batch_counted(
        &mut self,
        id: BatchId,
        end: &BatchEnd,
        day: &str,
        delta: &StatDelta,
    ) -> Result<(), StateError> {
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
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
        if !delta.is_zero() {
            tx.execute(
                "INSERT INTO stat_daily (day, bytes_reclaimed, files_trashed, files_moved, \
                 files_renamed) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (day) DO UPDATE SET \
                 bytes_reclaimed = bytes_reclaimed + excluded.bytes_reclaimed, \
                 files_trashed = files_trashed + excluded.files_trashed, \
                 files_moved = files_moved + excluded.files_moved, \
                 files_renamed = files_renamed + excluded.files_renamed",
                params![
                    day,
                    delta.bytes_reclaimed,
                    delta.files_trashed,
                    delta.files_moved,
                    delta.files_renamed
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The days from `from_day` on (inclusive), oldest first. Days without a row are absent.
    pub fn stats_days(&self, from_day: &str) -> Result<Vec<DailyStat>, StateError> {
        let mut statement = self.conn().prepare_cached(
            "SELECT day, bytes_reclaimed, files_trashed, files_moved, files_renamed \
             FROM stat_daily WHERE day >= ?1 ORDER BY day",
        )?;
        let rows = statement.query_map([from_day], |row| {
            Ok(DailyStat {
                day: row.get(0)?,
                stats: StatDelta {
                    bytes_reclaimed: row.get(1)?,
                    files_trashed: row.get(2)?,
                    files_moved: row.get(3)?,
                    files_renamed: row.get(4)?,
                },
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn stats_total(&self) -> Result<StatTotals, StateError> {
        let mut totals = StatTotals::default();
        for day in self.stats_days("")? {
            totals.stats.add(&day.stats);
            totals.first_day.get_or_insert(day.day);
        }
        Ok(totals)
    }
}

#[cfg(test)]
mod tests {
    use kipple_core::journal::BatchStatus;
    use kipple_core::time::Timestamp;

    use super::*;

    fn end() -> BatchEnd {
        BatchEnd {
            status: BatchStatus::Completed,
            finished_at: Timestamp(5),
            summary_code: None,
            summary_params_json: None,
        }
    }

    fn batch(db: &StateDb) -> BatchId {
        db.conn()
            .execute(
                "INSERT INTO batch (source_kind, status, created_at, op_count, bytes) \
                 VALUES ('cleanup', 'running', 1, 1, 0)",
                [],
            )
            .unwrap();
        BatchId(db.conn().last_insert_rowid())
    }

    #[test]
    fn finishing_a_batch_adds_its_counts_to_the_day() {
        let mut db = StateDb::open_in_memory().unwrap();
        let trashed = StatDelta {
            bytes_reclaimed: 1_000,
            files_trashed: 2,
            ..StatDelta::default()
        };
        let a = batch(&db);
        db.finish_batch_counted(a, &end(), "2026-12-19", &trashed)
            .unwrap();
        let b = batch(&db);
        db.finish_batch_counted(b, &end(), "2026-12-19", &trashed)
            .unwrap();
        let undone = StatDelta {
            bytes_reclaimed: -1_000,
            files_trashed: -2,
            files_renamed: 3,
            ..StatDelta::default()
        };
        let c = batch(&db);
        db.finish_batch_counted(c, &end(), "2026-12-20", &undone)
            .unwrap();
        let nothing = batch(&db);
        db.finish_batch_counted(nothing, &end(), "2026-12-21", &StatDelta::default())
            .unwrap();

        assert_eq!(db.batch(a).unwrap().unwrap().status, BatchStatus::Completed);
        let days = db.stats_days("2026-12-01").unwrap();
        assert_eq!(
            days.iter().map(|d| d.day.as_str()).collect::<Vec<_>>(),
            ["2026-12-19", "2026-12-20"],
            "a zero delta writes no row"
        );
        assert_eq!(days[0].stats.bytes_reclaimed, 2_000);
        assert_eq!(db.stats_days("2026-12-20").unwrap().len(), 1);
        let totals = db.stats_total().unwrap();
        assert_eq!(
            totals.stats,
            StatDelta {
                bytes_reclaimed: 1_000,
                files_trashed: 2,
                files_moved: 0,
                files_renamed: 3
            }
        );
        assert_eq!(totals.first_day.as_deref(), Some("2026-12-19"));
        assert_eq!(
            StateDb::open_in_memory().unwrap().stats_total().unwrap(),
            StatTotals::default()
        );
    }
}
