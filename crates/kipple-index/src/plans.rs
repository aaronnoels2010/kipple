// SPDX-License-Identifier: GPL-3.0-or-later
//! Stored plans in `state.db` (ARCHITECTURE §6.2): short-lived rows that hold a plan between "the
//! user looks at the dry run" and "apply". This module stores and reads rows; the JSON in
//! `ops_json` and `issues_json` is the plan store's (`kipple-engine`), which owns its shape.
//!
//! A plan is applied once. [`StateDb::claim_plan`] is the atomic step that makes it so, across
//! connections: the first caller moves it from `open` to `applied`, any other loses.

use kipple_core::plan::{PlanKind, PlanStatus};
use kipple_core::time::Timestamp;
use rusqlite::types::Type;
use rusqlite::{Row, params};

use crate::state::{StateDb, StateError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    pub id: String,
    pub kind: PlanKind,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
    pub ops_json: String,
    pub issues_json: String,
    pub validated_at: Option<Timestamp>,
    pub status: PlanStatus,
}

/// The parts of a plan that change after it is stored: what the user's resolutions did to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanBody {
    pub ops_json: String,
    pub issues_json: String,
    pub validated_at: Option<Timestamp>,
}

impl PlanBody {
    pub fn of(row: &PlanRow) -> Self {
        Self {
            ops_json: row.ops_json.clone(),
            issues_json: row.issues_json.clone(),
            validated_at: row.validated_at,
        }
    }
}

const COLUMNS: &str =
    "id, kind, created_at, expires_at, ops_json, issues_json, validated_at, status";

fn bad_code(column: usize, what: &str, code: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        Type::Text,
        format!("unknown {what} code {code:?}").into(),
    )
}

fn plan_row(row: &Row<'_>) -> rusqlite::Result<PlanRow> {
    let kind: String = row.get(1)?;
    let status: String = row.get(7)?;
    Ok(PlanRow {
        id: row.get(0)?,
        kind: PlanKind::from_code(&kind).ok_or_else(|| bad_code(1, "plan kind", &kind))?,
        created_at: Timestamp(row.get(2)?),
        expires_at: Timestamp(row.get(3)?),
        ops_json: row.get(4)?,
        issues_json: row.get(5)?,
        validated_at: row.get::<_, Option<i64>>(6)?.map(Timestamp),
        status: PlanStatus::from_code(&status)
            .ok_or_else(|| bad_code(7, "plan status", &status))?,
    })
}

impl StateDb {
    /// Stores a plan (a new ID; an existing one is replaced).
    pub fn put_plan(&mut self, plan: &PlanRow) -> Result<(), StateError> {
        self.conn().execute(
            &format!(
                "INSERT OR REPLACE INTO plan ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
            ),
            params![
                plan.id,
                plan.kind.code(),
                plan.created_at.0,
                plan.expires_at.0,
                plan.ops_json,
                plan.issues_json,
                plan.validated_at.map(|t| t.0),
                plan.status.code(),
            ],
        )?;
        Ok(())
    }

    pub fn plan(&self, id: &str) -> Result<Option<PlanRow>, StateError> {
        let sql = format!("SELECT {COLUMNS} FROM plan WHERE id = ?1");
        match self.conn().query_row(&sql, [id], plan_row) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Moves an `open` plan to `applied` and stores `body` (the plan as it will run), in one
    /// statement. `false` if the plan is not open: somebody else got it first.
    pub fn claim_plan(&mut self, id: &str, body: &PlanBody) -> Result<bool, StateError> {
        let changed = self.conn().execute(
            "UPDATE plan SET status = 'applied', ops_json = ?2, issues_json = ?3, \
             validated_at = ?4 WHERE id = ?1 AND status = 'open'",
            params![
                id,
                body.ops_json,
                body.issues_json,
                body.validated_at.map(|t| t.0)
            ],
        )?;
        Ok(changed == 1)
    }

    /// Gives a claimed plan back, as it was, when the Executor refused it before it changed
    /// anything (a plan that needs the user's confirmation).
    pub fn release_plan(&mut self, id: &str, original: &PlanBody) -> Result<(), StateError> {
        self.conn().execute(
            "UPDATE plan SET status = 'open', ops_json = ?2, issues_json = ?3, validated_at = ?4 \
             WHERE id = ?1 AND status = 'applied'",
            params![
                id,
                original.ops_json,
                original.issues_json,
                original.validated_at.map(|t| t.0)
            ],
        )?;
        Ok(())
    }

    /// Moves an `open` plan to `status` (`discarded` or `expired`). `false` if it isn't open.
    /// A plan that is no longer open keeps the time it was closed in `expires_at` (it can't be
    /// applied any more, so that column says when it ended): pruning counts from there.
    pub fn set_open_plan_status(
        &mut self,
        id: &str,
        status: PlanStatus,
        now: Timestamp,
    ) -> Result<bool, StateError> {
        let changed = self.conn().execute(
            "UPDATE plan SET status = ?2, expires_at = MIN(expires_at, ?3) \
             WHERE id = ?1 AND status = 'open'",
            params![id, status.code(), now.0],
        )?;
        Ok(changed == 1)
    }

    /// Notes when a claimed plan finished (see [`StateDb::set_open_plan_status`]).
    pub fn close_plan(&mut self, id: &str, now: Timestamp) -> Result<(), StateError> {
        self.conn().execute(
            "UPDATE plan SET expires_at = MIN(expires_at, ?2) WHERE id = ?1 AND status != 'open'",
            params![id, now.0],
        )?;
        Ok(())
    }

    /// Marks every open plan whose time is up as `expired`. Returns how many.
    pub fn expire_plans(&mut self, now: Timestamp) -> Result<usize, StateError> {
        Ok(self.conn().execute(
            "UPDATE plan SET status = 'expired' WHERE status = 'open' AND expires_at <= ?1",
            [now.0],
        )?)
    }

    /// Discards the oldest open plans beyond the newest `keep`: the store holds a bounded number
    /// of plans waiting for the user. Returns how many.
    pub fn discard_oldest_open_plans(
        &mut self,
        keep: usize,
        now: Timestamp,
    ) -> Result<usize, StateError> {
        Ok(self.conn().execute(
            "UPDATE plan SET status = 'discarded', expires_at = MIN(expires_at, ?2) \
             WHERE status = 'open' AND id IN (SELECT id FROM plan WHERE status = 'open' \
             ORDER BY created_at DESC, rowid DESC LIMIT -1 OFFSET ?1)",
            params![i64::try_from(keep).unwrap_or(i64::MAX), now.0],
        )?)
    }

    /// Whether a batch was started for this plan (so something may have run).
    pub fn has_batch_for_plan(&self, id: &str) -> Result<bool, StateError> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM batch WHERE plan_id = ?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    /// Deletes plans that are no longer open and were closed before `before` (the history they
    /// produced stays: `batch.plan_id` is no foreign key). Returns how many.
    pub fn prune_plans(&mut self, before: Timestamp) -> Result<usize, StateError> {
        Ok(self.conn().execute(
            "DELETE FROM plan WHERE status != 'open' AND expires_at < ?1",
            [before.0],
        )?)
    }
}

#[cfg(test)]
mod tests;
