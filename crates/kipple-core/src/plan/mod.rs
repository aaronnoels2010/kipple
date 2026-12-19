// SPDX-License-Identifier: GPL-3.0-or-later
//! Plans: an ordered list of Operations that *would* change files, plus the Issues the Validator
//! found (CONTEXT.md, ADR-0002).
//!
//! A [`Plan`] is **pure data**: it holds no handles, does no I/O and has no behaviour beyond
//! reading itself. The Planners that build it, the Validator that checks it and the Executor that
//! applies it live elsewhere. It is stored as JSON in `state.db` (ARCHITECTURE §6.2) and never
//! leaves the backend: the frontend gets a summary and refers to a plan by [`PlanId`]
//! (ADR-0007), so these types carry no specta derives (see the K-4.1 note in MVP_TASKS).

mod issue;
mod operation;

use serde::{Deserialize, Serialize};

pub use issue::{
    ConflictResolution, ConflictWith, Issue, IssueKind, IssueParam, Outside, PathRole, Severity,
};
pub use operation::{OpKind, Operation, Source};

use crate::time::Timestamp;

/// A plan's ID: made and checked by the plan store, opaque here.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PlanId(pub String);

/// What asked for the plan. The same codes as `batch.source_kind` (ARCHITECTURE §6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Manual,
    Cleanup,
    Rename,
    Move,
    Tidy,
    Rule,
    Undo,
    Retry,
}

impl PlanKind {
    pub const ALL: &'static [PlanKind] = &[
        Self::Manual,
        Self::Cleanup,
        Self::Rename,
        Self::Move,
        Self::Tidy,
        Self::Rule,
        Self::Undo,
        Self::Retry,
    ];

    /// The stable code stored in `state.db`. Never change an existing one.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Cleanup => "cleanup",
            Self::Rename => "rename",
            Self::Move => "move",
            Self::Tidy => "tidy",
            Self::Rule => "rule",
            Self::Undo => "undo",
            Self::Retry => "retry",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}

/// Where a stored plan is in its life (`plan.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// Waiting for the user: it can be applied, discarded or expire.
    Open,
    /// Handed to the Executor: a Batch exists now.
    Applied,
    Discarded,
    Expired,
}

impl PlanStatus {
    pub const ALL: &'static [PlanStatus] =
        &[Self::Open, Self::Applied, Self::Discarded, Self::Expired];

    /// The stable code stored in `state.db`. Never change an existing one.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Applied => "applied",
            Self::Discarded => "discarded",
            Self::Expired => "expired",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub id: PlanId,
    pub kind: PlanKind,
    pub created_at: Timestamp,
    /// After this the plan can't be applied: files may have changed since the user looked.
    pub expires_at: Timestamp,
    pub operations: Vec<Operation>,
    /// What the Validator found, the last time it ran (`validated_at`). Empty until then.
    pub issues: Vec<Issue>,
    pub validated_at: Option<Timestamp>,
}

impl Plan {
    /// A plan that hasn't been validated yet.
    pub fn new(
        id: PlanId,
        kind: PlanKind,
        created_at: Timestamp,
        expires_at: Timestamp,
        operations: Vec<Operation>,
    ) -> Self {
        Self {
            id,
            kind,
            created_at,
            expires_at,
            operations,
            issues: Vec::new(),
            validated_at: None,
        }
    }

    /// The plan with the Validator's findings from `now` (replacing any earlier ones).
    pub fn with_issues(mut self, issues: Vec<Issue>, now: Timestamp) -> Self {
        self.issues = issues;
        self.validated_at = Some(now);
        self
    }

    pub fn is_expired(&self, now: Timestamp) -> bool {
        now >= self.expires_at
    }

    /// The Issues that stop an operation from being applied as planned.
    pub fn blocking_issues(&self) -> impl Iterator<Item = &Issue> {
        self.issues
            .iter()
            .filter(|issue| issue.severity() == Severity::Blocking)
    }
}

#[cfg(test)]
mod tests;
