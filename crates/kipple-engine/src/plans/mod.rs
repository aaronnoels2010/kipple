// SPDX-License-Identifier: GPL-3.0-or-later
//! The plan store (ARCHITECTURE §7.2, §9, ADR-0002, ADR-0007): where a Plan lives between "the
//! user looks at the dry run" and "apply".
//!
//! - [`PlanStore::build`] is the one way a plan comes to exist: operations in, validated plan out,
//!   stored in `state.db`. The planners (cleanup here; rename K-6.2, move K-7.1, tidy, rules) only
//!   make operations and call it.
//! - A plan is named by an opaque random token ([`PlanId`]), never a counter: the frontend can
//!   hold one but can't guess another.
//! - **A plan expires** [`PLAN_TTL`] after it was made. Files change while a user thinks; an old
//!   plan is rebuilt, not applied. An expired plan answers [`PlanError::Expired`].
//! - [`PlanStore::apply`] takes the user's resolutions and consent, claims the plan (so it runs
//!   once, also across connections), and hands it to the Executor, which re-validates it against
//!   the file system as it is *then*. It never touches a file itself.

mod resolve;
mod retry;

use std::path::Path;
use std::time::SystemTime;

use kipple_core::item::Item;
use kipple_core::journal::ApplyPolicy;
use kipple_core::plan::{Issue, Operation, Plan, PlanId, PlanKind, PlanStatus, Source};
use kipple_core::time::Timestamp;
use kipple_index::{PlanBody, PlanRow, StateDb, StateError};
use kipple_platform::{FileOps, Trash, Volumes};

use crate::executor::{ApplyEvent, ApplyRequest, BatchReport, Executor, ExecutorError, TrashCheck};
use crate::validator::{Facts, revalidate};

pub use resolve::{ResolutionError, Resolutions, apply_resolutions};
pub use retry::{SkippedEntry, SkippedGroup, is_retryable, retry_operations, skipped_report};

const MINUTE_NS: i64 = 60 * 1_000_000_000;

/// How long a plan can be applied after it was made: 30 minutes. Long enough to review a dry run
/// and pick resolutions, short enough that what the user saw is still what is on disk (apply
/// re-validates either way).
pub const PLAN_TTL: i64 = 30 * MINUTE_NS;

/// How long a plan that is no longer open is kept, counted from when it closed (applied,
/// discarded or expired): a week. The history it produced stays.
pub const CLOSED_PLAN_KEEP: i64 = 7 * 24 * 60 * MINUTE_NS;

/// Plans waiting for the user at one time. Making one more discards the oldest.
pub const MAX_OPEN_PLANS: usize = 32;

/// The limits of a manual apply (ARCHITECTURE §7.2): more operations or bytes than this need the
/// user's confirmation first, though they have seen the dry run.
pub const MANUAL_MAX_OPS: usize = 1_000;
pub const MANUAL_MAX_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// The apply policy of a manual apply: [`ApplyPolicy::manual`] with the documented limits.
pub fn manual_policy() -> ApplyPolicy {
    ApplyPolicy {
        max_ops: Some(MANUAL_MAX_OPS),
        max_bytes: Some(MANUAL_MAX_BYTES),
        ..ApplyPolicy::manual()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("no such plan")]
    NotFound,
    /// Its time is up: it can't be applied any more.
    #[error("the plan has expired")]
    Expired,
    /// Already applied or discarded.
    #[error("the plan is not open")]
    NotOpen,
    /// Nothing to do: no operation survived.
    #[error("the plan has no operations")]
    Empty,
    /// The stored plan can't be read (a newer or damaged row).
    #[error("the stored plan can't be read")]
    Corrupt,
    #[error(transparent)]
    Resolution(#[from] ResolutionError),
    /// Bigger than the apply policy allows; apply again with `confirmed`. Nothing was changed.
    #[error("the plan needs the user's confirmation")]
    NeedsConfirmation { ops: usize, bytes: u64 },
    #[error("the plan is bigger than the apply policy allows")]
    PolicyExceeded { ops: usize, bytes: u64 },
    #[error(transparent)]
    State(#[from] StateError),
    #[error("crashed (fault injection)")]
    Crashed,
}

impl PlanError {
    /// The stable code the UI shows (`plan.error.<code>`).
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "plan_not_found",
            Self::Expired => "plan_expired",
            Self::NotOpen => "plan_not_open",
            Self::Empty => "plan_empty",
            Self::Corrupt => "plan_corrupt",
            Self::Resolution(ResolutionError::TooMany) => "resolution_invalid",
            Self::NeedsConfirmation { .. } => "plan_needs_confirmation",
            Self::PolicyExceeded { .. } => "plan_policy_exceeded",
            Self::State(_) | Self::Crashed => "state_failed",
        }
    }
}

/// What the user agreed to when applying.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Consent {
    /// Yes to a plan bigger than the policy allows (after `NeedsConfirmation`).
    pub confirmed: bool,
    /// The number the user typed in "delete N": their per-batch consent to delete permanently
    /// from volumes without a Trash. It counts only if it equals the number of such operations.
    pub delete_permanently: Option<usize>,
    /// The number covers everything in the plan, also what could go to the Trash: the user chose
    /// to delete it for good. Only for a cleanup; a "replace" always goes to the Trash.
    pub instead_of_trash: bool,
}

/// A plan as stored, with where it is in its life.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlan {
    pub plan: Plan,
    pub status: PlanStatus,
}

/// What apply needs beyond the store: the machine, as ports.
#[derive(Clone, Copy)]
pub struct ApplyPorts<'a> {
    pub facts: &'a dyn Facts,
    pub volumes: &'a dyn Volumes,
    pub files: &'a dyn FileOps,
    pub trash: &'a dyn Trash,
    /// Windows' Controlled Folder Access is on (the Permissions port).
    pub controlled_folder_access: bool,
}

impl std::fmt::Debug for ApplyPorts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplyPorts")
            .field("controlled_folder_access", &self.controlled_folder_access)
            .finish_non_exhaustive()
    }
}

/// The Source of an indexed Item: how an operation refers to a file (`identity` to find it again,
/// `content` to see it changed).
pub fn source_of(item: &Item) -> Source {
    Source {
        identity: item.identity.clone(),
        kind: item.kind,
        content: item.content.clone(),
    }
}

/// The Sources of `items` once each, leaving out what lies inside another selected folder (the
/// folder takes it along, and a second operation on it would fail), in path order.
fn independent_sources(items: &[Item]) -> Vec<Source> {
    let mut sources: Vec<Source> = items.iter().map(source_of).collect();
    sources.sort_by(|a, b| a.path().cmp(b.path()));
    sources.dedup_by(|b, a| a.path() == b.path());
    let mut kept: Vec<Source> = Vec::with_capacity(sources.len());
    for source in sources {
        // Sorted by path, so a folder comes before what is inside it.
        let inside = kept.last().is_some_and(|folder| {
            folder.kind == kipple_core::item::ItemKind::Dir
                && source.path().starts_with(folder.path())
        });
        if !inside {
            kept.push(source);
        }
    }
    kept
}

/// The operations of a cleanup: every item to the Trash.
pub fn trash_operations(items: &[Item]) -> Vec<Operation> {
    independent_sources(items)
        .into_iter()
        .map(|target| Operation::Trash { target })
        .collect()
}

/// The operations of a move: every item into the folder `dest`, keeping its name. The caller has
/// checked that `dest` is on the items' volume; the Validator checks it again.
pub fn move_operations(items: &[Item], dest: &Path) -> Vec<Operation> {
    independent_sources(items)
        .into_iter()
        .filter_map(|from| {
            let to = kipple_core::paths::child(dest, from.path().file_name()?);
            Some(Operation::Move { from, to })
        })
        .collect()
}

pub struct PlanStore<'a> {
    db: &'a mut StateDb,
    clock: Box<dyn Fn() -> Timestamp + 'a>,
    ids: Box<dyn Fn() -> PlanId + 'a>,
    trash_check: Option<&'a dyn TrashCheck>,
}

impl std::fmt::Debug for PlanStore<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanStore").finish_non_exhaustive()
    }
}

fn random_id() -> PlanId {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the OS random source is available");
    PlanId(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn to_row(plan: &Plan, status: PlanStatus) -> PlanRow {
    PlanRow {
        id: plan.id.0.clone(),
        kind: plan.kind,
        created_at: plan.created_at,
        expires_at: plan.expires_at,
        ops_json: serde_json::to_string(&plan.operations).expect("operations serialize"),
        issues_json: serde_json::to_string(&plan.issues).expect("issues serialize"),
        validated_at: plan.validated_at,
        status,
    }
}

fn body_of(plan: &Plan) -> PlanBody {
    PlanBody::of(&to_row(plan, PlanStatus::Open))
}

fn from_row(row: PlanRow) -> Result<StoredPlan, PlanError> {
    let operations: Vec<Operation> =
        serde_json::from_str(&row.ops_json).map_err(|_| PlanError::Corrupt)?;
    let issues: Vec<Issue> =
        serde_json::from_str(&row.issues_json).map_err(|_| PlanError::Corrupt)?;
    Ok(StoredPlan {
        status: row.status,
        plan: Plan {
            id: PlanId(row.id),
            kind: row.kind,
            created_at: row.created_at,
            expires_at: row.expires_at,
            operations,
            issues,
            validated_at: row.validated_at,
        },
    })
}

impl<'a> PlanStore<'a> {
    pub fn new(db: &'a mut StateDb) -> Self {
        Self {
            db,
            clock: Box::new(|| Timestamp::from_system_time(SystemTime::now())),
            ids: Box::new(random_id),
            trash_check: None,
        }
    }

    /// What apply asks right before each file goes to the Trash (the duplicate re-hash).
    pub fn with_trash_check(mut self, check: &'a dyn TrashCheck) -> Self {
        self.trash_check = Some(check);
        self
    }

    pub fn with_clock(mut self, clock: impl Fn() -> Timestamp + 'a) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// Where plan IDs come from (tests make them predictable).
    pub fn with_ids(mut self, ids: impl Fn() -> PlanId + 'a) -> Self {
        self.ids = Box::new(ids);
        self
    }

    fn now(&self) -> Timestamp {
        (self.clock)()
    }

    /// Makes a plan of `operations`, validates it against `facts` and stores it. Housekeeping
    /// happens here too: open plans past their time become `expired`, old closed ones are pruned.
    /// The planners call this and nothing else.
    pub fn build(
        &mut self,
        kind: PlanKind,
        operations: Vec<Operation>,
        facts: &dyn Facts,
    ) -> Result<Plan, PlanError> {
        if operations.is_empty() {
            return Err(PlanError::Empty);
        }
        let now = self.now();
        self.db.expire_plans(now)?;
        self.db.prune_plans(Timestamp(now.0 - CLOSED_PLAN_KEEP))?;
        self.db.discard_oldest_open_plans(MAX_OPEN_PLANS - 1, now)?;
        let plan = Plan::new(
            (self.ids)(),
            kind,
            now,
            Timestamp(now.0.saturating_add(PLAN_TTL)),
            operations,
        );
        let plan = revalidate(plan, facts, now);
        self.db.put_plan(&to_row(&plan, PlanStatus::Open))?;
        Ok(plan)
    }

    /// The plan as stored. A plan that is open but past its time is marked `expired` and refused.
    pub fn get(&mut self, id: &PlanId) -> Result<StoredPlan, PlanError> {
        self.load(id).map(|(stored, _)| stored)
    }

    /// The plan and the JSON it was stored with (so a caller that gives it back needn't
    /// serialise it again).
    fn load(&mut self, id: &PlanId) -> Result<(StoredPlan, PlanBody), PlanError> {
        let row = self.db.plan(&id.0)?.ok_or(PlanError::NotFound)?;
        let body = PlanBody::of(&row);
        let stored = from_row(row)?;
        if stored.status == PlanStatus::Open && stored.plan.is_expired(self.now()) {
            self.db
                .set_open_plan_status(&id.0, PlanStatus::Expired, self.now())?;
            return Err(PlanError::Expired);
        }
        if stored.status == PlanStatus::Expired {
            return Err(PlanError::Expired);
        }
        Ok((stored, body))
    }

    /// Drops an open plan. Discarding one that is already discarded is fine (a double click).
    pub fn discard(&mut self, id: &PlanId) -> Result<(), PlanError> {
        let row = self.db.plan(&id.0)?.ok_or(PlanError::NotFound)?;
        match row.status {
            PlanStatus::Discarded => Ok(()),
            PlanStatus::Applied => Err(PlanError::NotOpen),
            PlanStatus::Expired => Err(PlanError::Expired),
            PlanStatus::Open => {
                self.db
                    .set_open_plan_status(&id.0, PlanStatus::Discarded, self.now())?;
                Ok(())
            }
        }
    }

    /// Applies a stored plan: resolutions into the plan, re-validation against the file system
    /// as it is now, then the Executor. `events` gets the Executor's throttled progress.
    ///
    /// The plan is claimed first (`open` to `applied`, atomically): a second apply of the same
    /// plan, on this or another connection, is [`PlanError::NotOpen`]. If the Executor refuses it
    /// before changing anything (it needs confirmation, or the policy forbids it), the plan is
    /// open again as the user left it.
    pub fn apply(
        &mut self,
        id: &PlanId,
        resolutions: &Resolutions,
        consent: Consent,
        ports: ApplyPorts<'_>,
        events: impl FnMut(ApplyEvent),
    ) -> Result<BatchReport, PlanError> {
        let (stored, original) = self.load(id)?;
        if stored.status != PlanStatus::Open {
            return Err(PlanError::NotOpen);
        }
        let now = self.now();
        let plan = if resolutions.is_empty() {
            // Nothing changes the plan: the Executor re-validates it against the file system.
            stored.plan
        } else {
            if resolutions.by_operation.len() > stored.plan.operations.len() {
                return Err(PlanError::Resolution(ResolutionError::TooMany));
            }
            // Against the file system now, so the conflicts are the ones that are there now.
            let fresh = revalidate(stored.plan, ports.facts, now);
            let operations = apply_resolutions(&fresh, resolutions, ports.facts, ports.files)?;
            if operations.is_empty() {
                return Err(PlanError::Empty);
            }
            if operations == fresh.operations {
                fresh
            } else {
                revalidate(
                    Plan {
                        operations,
                        ..fresh
                    },
                    ports.facts,
                    now,
                )
            }
        };

        let body = if resolutions.is_empty() {
            original.clone()
        } else {
            body_of(&plan)
        };
        if !self.db.claim_plan(&id.0, &body)? {
            return Err(PlanError::NotOpen);
        }
        let request = ApplyRequest {
            policy: if plan.kind == PlanKind::Rule {
                ApplyPolicy::rule()
            } else {
                manual_policy()
            },
            source_ref: None,
            confirmed: consent.confirmed,
            permanent_delete_consent: consent.delete_permanently,
            permanent_delete_all: consent.instead_of_trash && plan.kind == PlanKind::Cleanup,
        };
        let result = Executor::new(
            self.db,
            ports.facts,
            ports.volumes,
            ports.files,
            ports.trash,
        )
        .with_clock(&self.clock)
        .with_controlled_folder_access(ports.controlled_folder_access)
        .with_trash_check(self.trash_check)
        .on_event(events)
        .apply(&plan, &request);

        match result {
            Ok(report) => {
                self.db.close_plan(&id.0, self.now())?;
                Ok(report)
            }
            Err(
                refused @ (ExecutorError::NeedsConfirmation { .. }
                | ExecutorError::PolicyExceeded { .. }
                | ExecutorError::Expired),
            ) => {
                // Nothing was written: the user can still decide.
                self.db.release_plan(&id.0, &original)?;
                Err(match refused {
                    ExecutorError::NeedsConfirmation { ops, bytes } => {
                        PlanError::NeedsConfirmation { ops, bytes }
                    }
                    ExecutorError::PolicyExceeded { ops, bytes } => {
                        PlanError::PolicyExceeded { ops, bytes }
                    }
                    _ => PlanError::Expired,
                })
            }
            Err(ExecutorError::State(e)) => {
                // Before the write-ahead commit nothing ran: the plan is the user's again.
                if !self.db.has_batch_for_plan(&id.0).unwrap_or(true) {
                    self.db.release_plan(&id.0, &original)?;
                }
                Err(PlanError::State(e))
            }
            // `apply` never says these: they belong to resume, rollback and undo (K-4.7, K-4.8).
            Err(
                ExecutorError::Crashed | ExecutorError::NotResumable | ExecutorError::NotUndoable,
            ) => Err(PlanError::Crashed),
        }
    }
}

#[cfg(test)]
mod tests;
