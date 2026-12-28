// SPDX-License-Identifier: GPL-3.0-or-later
//! The Executor (ADR-0002, ARCHITECTURE §7.2): **the only component that changes the user's
//! files.** It applies a Plan as a Batch:
//!
//! 1. refuses a plan that expired, or that is bigger than the apply policy allows;
//! 2. re-validates the plan against the file system as it is now ([`validate`]);
//! 3. commits the batch and **all entries as `pending`** in one transaction, with
//!    `synchronous=FULL`, before the first file operation (write-ahead);
//! 4. runs the operations in order, each step through a no-overwrite primitive, recording each
//!    entry `done`, `failed`, `skipped` or `unknown` with what Undo needs. Updates are
//!    group-committed; if a group is lost in a crash, reconciliation by identity recovers it
//!    (K-4.7). A **Trash** entry is the exception: it is committed at once, and only as `done`
//!    after its trash location is in `undo_json`;
//! 5. emits throttled progress events and ends the batch `completed` or `partial`.
//!
//! One entry failing never stops the batch: it is recorded with a code (ARCHITECTURE §7.2) and
//! the rest goes on. Nothing here writes a path or an OS message to a log; the journal holds
//! codes, and paths only in its path columns.
//!
//! This module and the adapters it calls (`kipple_platform::FileOps`, `Trash`) are the only code
//! allowed to change files (the clippy allowlist, ARCHITECTURE §8). It makes no such call
//! itself: every change goes through those traits.

mod classify;
mod faults;
mod undo;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_core::journal::{ApplyPolicy, BatchStatus, EntryStatus, ErrorCode, OnExceed};
use kipple_core::names::is_case_only_change;
use kipple_core::plan::{
    Issue, IssueKind, OpKind, Operation, PathRole, Plan, PlanKind, Severity, Source,
};
use kipple_core::time::{Timestamp, local_day};
use kipple_index::{
    BatchEnd, BatchId, EntryId, EntryRow, EntryUpdate, NewBatch, NewEntry, StatDelta, StateDb,
    StateError,
};
use kipple_platform::{
    DirEntry, EntryKind, FileOps, PortResult, Trash, TrashError, VolumeInfo, Volumes,
};

pub use classify::ErrorInfo;
pub use faults::{Fault, FaultPoint, Faults, NoFaults, Phase};
pub use undo::{
    Restore, Select, UndoInfo, UndoPlan, UndoSkip, UndoSkipReason, UndoStep, UndoWarning, Undoer,
};

use crate::validator::{Facts, normalises_names, validate};

/// Progress events are at least this far apart (10 per second), except the first.
const EVENT_INTERVAL_NS: i64 = 100_000_000;

/// The sub-steps of a case-only rename: through a temporary name, because on a case-insensitive
/// volume the new spelling "exists" (it is the file itself).
pub const STEP_TO_TEMP: &str = "to_temp";
pub const STEP_TO_FINAL: &str = "to_final";
/// The step of an Undo or rollback that puts an item back from the Trash.
pub const STEP_RESTORE: &str = "restore";

#[derive(Debug, thiserror::Error)]
pub enum ExecutorError {
    /// The plan's time is up: files may have changed since the user looked.
    #[error("the plan has expired")]
    Expired,
    /// More than the apply policy allows, and the policy says abort.
    #[error("the plan is bigger than the apply policy allows")]
    PolicyExceeded { ops: usize, bytes: u64 },
    /// More than the apply policy allows, and the policy says ask: apply again with
    /// `confirmed` once the user said yes. Nothing was written.
    #[error("the plan is bigger than the apply policy allows, and needs confirmation")]
    NeedsConfirmation { ops: usize, bytes: u64 },
    /// Not an interrupted batch of this plan (resume), so nothing was done.
    #[error("the batch can't be resumed")]
    NotResumable,
    /// Not a finished batch, so there is nothing to undo (a running or interrupted one is
    /// recovered, not undone).
    #[error("the batch can't be undone")]
    NotUndoable,
    #[error(transparent)]
    State(#[from] StateError),
    /// A [`Fault`] stopped the Executor on the spot, like a killed process. Tests only.
    #[error("crashed (fault injection)")]
    Crashed,
}

/// How an Undo or a rollback went: the batch it ran as, and what it left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoReport {
    pub batch: BatchReport,
    /// Steps of the original batch that can't be undone (the file isn't the same any more, it
    /// is gone, it was deleted for good…).
    pub skipped: Vec<UndoSkip>,
    /// Steps that were undone, with a note for the user.
    pub warnings: Vec<UndoWarning>,
}

/// A last check right before a file goes to the Trash, beyond "the same file with the same
/// content" (which every operation gets): a duplicate is re-hashed, and so is the copy kept
/// (K-5.2). `Err(reason)` leaves the file where it is; the step is skipped as `content_changed`
/// with that reason.
pub trait TrashCheck {
    fn before_trash(&self, target: &Source) -> Result<(), &'static str>;
}

/// What the caller decided about one apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyRequest {
    pub policy: ApplyPolicy,
    /// What asked for the batch (a rule's ID, the batch an undo is for): `batch.source_ref`.
    pub source_ref: Option<String>,
    /// The user confirmed a plan that exceeds the policy (`OnExceed::Ask`).
    pub confirmed: bool,
    /// The user's explicit, per-batch consent to **delete permanently** the files on volumes
    /// without a Trash: the number they confirmed ("delete 12"). It counts only if it equals the
    /// number of operations that would be deleted for good, and only if the policy allows it
    /// (never for rules). Otherwise those operations are skipped as `no_trash_on_volume`.
    pub permanent_delete_consent: Option<usize>,
    /// The user chose "delete permanently" for the whole batch, also where there is a Trash.
    /// The consent above then covers every Trash operation that can run, up to its number:
    /// fewer can be left by now, and they are all ones the user saw.
    pub permanent_delete_all: bool,
}

impl ApplyRequest {
    pub fn manual() -> Self {
        Self {
            policy: ApplyPolicy::manual(),
            source_ref: None,
            confirmed: false,
            permanent_delete_consent: None,
            permanent_delete_all: false,
        }
    }
}

/// How the journal's status updates are grouped into transactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupCommit {
    pub max_entries: usize,
    pub max_wait_ns: i64,
}

impl Default for GroupCommit {
    fn default() -> Self {
        Self {
            max_entries: 64,
            max_wait_ns: 250_000_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchProgress {
    pub batch: BatchId,
    pub ops_done: usize,
    pub ops_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyEvent {
    /// Throttled; the first one comes right after the write-ahead commit.
    Progress(BatchProgress),
    Finished(BatchReport),
}

/// How a batch ended, counted by operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchReport {
    pub batch: BatchId,
    pub status: BatchStatus,
    pub ops_total: usize,
    pub done: usize,
    /// Of `done`: deleted for good, so there is no undo.
    pub deleted: usize,
    pub skipped: usize,
    pub failed: usize,
    /// Trashed, but where is unknown (not restorable by Kipple).
    pub unknown: usize,
    pub bytes_done: u64,
    /// Why operations didn't get done, by code, for the "12 files skipped" report.
    pub errors: Vec<(ErrorCode, usize)>,
}

/// Adds a step that was done to the day's counts (nothing when `direction` is 0).
fn count_step(stats: &mut StatDelta, step: &Step<'_>, bytes: u64, direction: i64) {
    if direction == 0 {
        return;
    }
    let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
    match step {
        Step::Op(Operation::Trash { .. }) => {
            stats.files_trashed += 1;
            stats.bytes_reclaimed += bytes;
        }
        Step::Restore(_) => {
            stats.files_trashed -= 1;
            stats.bytes_reclaimed -= bytes;
        }
        Step::Op(Operation::Move { .. }) => stats.files_moved += direction,
        Step::Op(Operation::Rename { .. }) => stats.files_renamed += direction,
        Step::Op(Operation::CreateDir { .. } | Operation::RemoveEmptyDir { .. }) => {}
    }
}

/// An operation's outcome.
#[derive(Debug, Clone)]
struct OpResult {
    status: EntryStatus,
    error: Option<ErrorInfo>,
}

impl OpResult {
    const fn done() -> Self {
        Self {
            status: EntryStatus::Done,
            error: None,
        }
    }

    const fn with(status: EntryStatus, error: ErrorInfo) -> Self {
        Self {
            status,
            error: Some(error),
        }
    }

    fn failed(error: ErrorInfo) -> Self {
        Self::with(EntryStatus::Failed, error)
    }
}

/// One thing a batch does: an Operation of a plan, or (Undo, rollback) putting an item back
/// from the Trash, which is no Operation of a plan because a plan never reaches into the Trash.
#[derive(Debug, Clone, Copy)]
enum Step<'p> {
    Op(&'p Operation),
    Restore(&'p Restore),
}

impl Step<'_> {
    fn op(&self) -> Option<&Operation> {
        match self {
            Self::Op(op) => Some(op),
            Self::Restore(_) => None,
        }
    }

    /// One of the user's files, as reports count them: not a folder made or removed on the way
    /// ([`OpKind::is_folder_step`]).
    fn is_file(&self) -> bool {
        self.op().is_none_or(|op| !op.kind().is_folder_step())
    }

    /// The bytes it moves (a folder counts none).
    fn bytes(&self) -> u64 {
        match self {
            Self::Op(op) => op
                .source()
                .filter(|s| s.kind != ItemKind::Dir)
                .map_or(0, |s| s.content.size),
            Self::Restore(r) if r.kind != ItemKind::Dir => r.content.size,
            Self::Restore(_) => 0,
        }
    }
}

/// What a resumed batch already knows about one of its steps.
#[derive(Debug, Clone)]
enum Carry {
    /// Not run again: it has this outcome already.
    Settled(OpResult),
    /// A case-only rename whose first step is done: the file waits at its temporary name.
    BetweenSteps,
}

/// An interrupted batch that is being resumed: its entries, as reconciliation left them.
struct Resume {
    batch: BatchId,
    entries: Vec<EntryRow>,
}

/// One operation, ready to run: its journal entries and what was decided about it up front.
struct Prepared<'p> {
    index: usize,
    step: Step<'p>,
    carry: Option<Carry>,
    /// (step name, entry), in order.
    steps: Vec<(&'static str, EntryId)>,
    /// The temporary name of a case-only rename.
    tmp: Option<PathBuf>,
    /// The Validator found something blocking: skipped, with this reason.
    skip: Option<ErrorInfo>,
    /// Delete for good (the user consented, the volume has no Trash).
    permanent: bool,
    bytes: u64,
}

pub struct Executor<'a> {
    state: &'a mut StateDb,
    facts: &'a dyn Facts,
    volumes: &'a dyn Volumes,
    files: &'a dyn FileOps,
    trash: &'a dyn Trash,
    faults: &'a dyn Faults,
    clock: Box<dyn Fn() -> Timestamp + 'a>,
    events: Option<Box<dyn FnMut(ApplyEvent) + 'a>>,
    group: GroupCommit,
    controlled_folder_access: bool,
    trash_check: Option<&'a dyn TrashCheck>,
    /// The local time zone (seconds east of UTC): `stat_daily` counts per local day.
    utc_offset_secs: i32,
    // Run state.
    /// The volume of a folder, asked once per apply: each question reads the OS's mount table.
    volume_cache: RefCell<HashMap<PathBuf, VolumeInfo>>,
    queue: Vec<EntryUpdate>,
    last_flush: Timestamp,
    last_event: Option<Timestamp>,
    /// When the plan being run was made: what its sources were seen by, where their stamps
    /// don't say. `None` for an inverse plan.
    plan_made: Option<Timestamp>,
    /// Files and folders this apply deleted for good.
    deleted: usize,
}

impl std::fmt::Debug for Executor<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Executor")
            .field("group", &self.group)
            .field("queued", &self.queue.len())
            .finish_non_exhaustive()
    }
}

impl<'a> Executor<'a> {
    pub fn new(
        state: &'a mut StateDb,
        facts: &'a dyn Facts,
        volumes: &'a dyn Volumes,
        files: &'a dyn FileOps,
        trash: &'a dyn Trash,
    ) -> Self {
        Self {
            state,
            facts,
            volumes,
            files,
            trash,
            faults: &NoFaults,
            clock: Box::new(|| Timestamp::from_system_time(std::time::SystemTime::now())),
            events: None,
            group: GroupCommit::default(),
            controlled_folder_access: false,
            trash_check: None,
            utc_offset_secs: kipple_platform::local_utc_offset_secs(),
            volume_cache: RefCell::default(),
            queue: Vec::new(),
            last_flush: Timestamp(0),
            last_event: None,
            plan_made: None,
            deleted: 0,
        }
    }

    pub fn with_faults(mut self, faults: &'a dyn Faults) -> Self {
        self.faults = faults;
        self
    }

    pub fn with_clock(mut self, clock: impl Fn() -> Timestamp + 'a) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// The time zone the statistics' days are in (default: the machine's, now).
    pub fn with_utc_offset(mut self, secs: i32) -> Self {
        self.utc_offset_secs = secs;
        self
    }

    /// Where progress events go (`batch.progress`).
    pub fn on_event(mut self, sink: impl FnMut(ApplyEvent) + 'a) -> Self {
        self.events = Some(Box::new(sink));
        self
    }

    pub fn with_group_commit(mut self, group: GroupCommit) -> Self {
        self.group = group;
        self
    }

    /// Windows' Controlled Folder Access is on: a refused write is reported as such.
    pub fn with_controlled_folder_access(mut self, on: bool) -> Self {
        self.controlled_folder_access = on;
        self
    }

    /// Asked right before each file goes to the Trash (or is deleted for good).
    pub fn with_trash_check(mut self, check: Option<&'a dyn TrashCheck>) -> Self {
        self.trash_check = check;
        self
    }

    fn now(&self) -> Timestamp {
        (self.clock)()
    }

    /// Applies `plan` as one batch. A plan with problems is not an error: its entries are
    /// recorded as skipped or failed and the report says so. An `Err` means nothing was applied
    /// (before the write-ahead commit) or the journal itself failed.
    pub fn apply(
        &mut self,
        plan: &Plan,
        request: &ApplyRequest,
    ) -> Result<BatchReport, ExecutorError> {
        if plan.is_expired(self.now()) {
            return Err(ExecutorError::Expired);
        }
        let steps: Vec<_> = plan.operations.iter().map(Step::Op).collect();
        let bytes: u64 = steps.iter().map(Step::bytes).sum();
        self.check_policy(steps.len(), bytes, request)?;
        self.plan_made = Some(plan.created_at);
        let reviewed = plan.validated_at.map(|_| plan.issues.as_slice());
        self.run_batch(&plan.id.0, plan.kind, &steps, request, None, reviewed)
    }

    /// Runs what is left of an **interrupted** batch (K-4.7), in the same batch: the steps that
    /// are done stay done, those that were not started run now, and what recovery could not
    /// tell (`unknown`) is not touched. `plan` is the plan the batch was made from. It is
    /// validated again against the files as they are now, like any apply; a plan that expired
    /// can't be resumed, only rolled back.
    pub fn resume(
        &mut self,
        batch: BatchId,
        plan: &Plan,
        request: &ApplyRequest,
    ) -> Result<BatchReport, ExecutorError> {
        if plan.is_expired(self.now()) {
            return Err(ExecutorError::Expired);
        }
        let row = self
            .state
            .batch(batch)?
            .filter(|row| row.status == BatchStatus::Interrupted)
            .ok_or(ExecutorError::NotResumable)?;
        let entries = self.state.entries(batch)?;
        let matches_plan = row.plan_id.as_deref() == Some(plan.id.0.as_str())
            && row.op_count == plan.operations.len()
            && entries.iter().all(|e| {
                plan.operations
                    .get(e.seq)
                    .is_some_and(|op| op.kind() == e.op_kind)
            });
        if !matches_plan {
            return Err(ExecutorError::NotResumable);
        }
        let steps: Vec<_> = plan.operations.iter().map(Step::Op).collect();
        self.plan_made = Some(plan.created_at);
        self.run_batch(
            &plan.id.0,
            plan.kind,
            &steps,
            request,
            Some(Resume { batch, entries }),
            None,
        )
    }

    /// Applies the inverse steps of Undo or rollback (K-4.7, K-4.8) as one batch of kind
    /// `undo`. The steps come from [`undo::UndoPlan`], built from a batch's journal.
    pub fn apply_undo(
        &mut self,
        plan: &undo::UndoPlan,
        request: &ApplyRequest,
    ) -> Result<BatchReport, ExecutorError> {
        let steps: Vec<_> = plan
            .steps
            .iter()
            .map(|step| match step {
                undo::UndoStep::Op(op) => Step::Op(op),
                undo::UndoStep::Restore(restore) => Step::Restore(restore),
            })
            .collect();
        let request = ApplyRequest {
            source_ref: Some(plan.batch.0.to_string()),
            ..request.clone()
        };
        self.plan_made = None;
        self.run_batch(&plan.id, PlanKind::Undo, &steps, &request, None, None)
    }

    /// Puts back what an interrupted batch did (K-4.7): the inverse of its `done` steps, built
    /// from the journal and applied as a batch of kind `undo` (so a file that was changed or
    /// moved since is skipped and reported, never forced). Then the batch is `rolled_back`, and
    /// the steps that never ran are `skipped` as `interrupted`.
    pub fn rollback(
        &mut self,
        batch: BatchId,
        request: &ApplyRequest,
    ) -> Result<UndoReport, ExecutorError> {
        self.state
            .batch(batch)?
            .filter(|row| row.status == BatchStatus::Interrupted)
            .ok_or(ExecutorError::NotResumable)?;
        let report = self.undo_batch(batch, Select::Batch, request)?;
        let now = self.now();
        let never_ran: Vec<EntryUpdate> = self
            .state
            .entries(batch)?
            .into_iter()
            .filter(|e| e.status == EntryStatus::Pending)
            .map(|e| EntryUpdate {
                entry: e.id,
                status: EntryStatus::Skipped,
                undo_json: None,
                error: Some(ErrorCode::Interrupted),
                error_params_json: None,
                updated_at: now,
            })
            .collect();
        self.state.update_entries(&never_ran)?;
        self.state.finish_batch(
            batch,
            &BatchEnd {
                status: BatchStatus::RolledBack,
                finished_at: now,
                summary_code: Some("batch_rolled_back".into()),
                summary_params_json: Some(report.batch.summary_json()),
            },
        )?;
        Ok(report)
    }

    /// Undoes (part of) a batch that finished (K-4.8): `Select::Batch` for all of it, or the
    /// operations the user picked. The inverse is built from the journal and applied as a batch
    /// of kind `undo`. **A step is undone only if the file is still the same file** where the
    /// batch left it (identity): a file the user moved, deleted or replaced is skipped and
    /// listed in [`UndoReport::skipped`]; a file that is the same but edited is put back, with a
    /// warning. A Trash is undone by restoring the item, which never replaces what is at the
    /// target now (`conflict`). Something deleted for good can't be undone.
    pub fn undo(
        &mut self,
        batch: BatchId,
        select: Select<'_>,
        request: &ApplyRequest,
    ) -> Result<UndoReport, ExecutorError> {
        self.state
            .batch(batch)?
            .filter(|row| matches!(row.status, BatchStatus::Completed | BatchStatus::Partial))
            .ok_or(ExecutorError::NotUndoable)?;
        self.undo_batch(batch, select, request)
    }

    /// A rollback or undo of `batch` that was interrupted may have left a file under the
    /// temporary name of a case-only rename (between its two steps). Finishes those renames, so
    /// no file stays under a hidden name: the file is moved on only if it is the file the
    /// journal says it is, and never onto something that is there. Identity only, no birth time:
    /// a new file can't get the old one's ID at a hidden `.kipple-case-*` name nobody else makes.
    fn settle_stranded(&mut self, batch: BatchId) -> Result<(), ExecutorError> {
        let source_ref = batch.0.to_string();
        let interrupted = self
            .state
            .batches_with_status(&[BatchStatus::Interrupted])?
            .into_iter()
            .filter(|b| b.source_kind == PlanKind::Undo)
            .filter(|b| b.source_ref.as_deref() == Some(source_ref.as_str()));
        for undo in interrupted {
            let entries = self.state.entries(undo.id)?;
            let mut settled = Vec::new();
            for pair in entries.windows(2) {
                let [first, second] = pair else { continue };
                let stranded = first.seq == second.seq
                    && first.step == STEP_TO_TEMP
                    && second.step == STEP_TO_FINAL
                    && (first.status, second.status) == (EntryStatus::Done, EntryStatus::Pending);
                let (Some(tmp), Some(dst), true) = (&second.src_path, &second.dst_path, stranded)
                else {
                    continue;
                };
                let identity: Option<Identity> = second
                    .identity_json
                    .as_deref()
                    .and_then(|json| serde_json::from_str(json).ok());
                let here = self
                    .files
                    .stat(tmp)
                    .ok()
                    .and_then(|entry| identity_from(self.volumes, tmp, &entry));
                if identity.zip(here).is_some_and(|(a, b)| a.same_file(&b))
                    && self.files.rename_no_replace(tmp, dst).is_ok()
                {
                    let _ = self.files.sync_dir(dst.parent().unwrap_or(dst));
                    settled.push(EntryUpdate {
                        entry: second.id,
                        status: EntryStatus::Done,
                        undo_json: None,
                        error: None,
                        error_params_json: None,
                        updated_at: self.now(),
                    });
                }
            }
            self.state.update_entries(&settled)?;
        }
        Ok(())
    }

    /// Builds the inverse of (part of) `batch` and applies it.
    fn undo_batch(
        &mut self,
        batch: BatchId,
        select: Select<'_>,
        request: &ApplyRequest,
    ) -> Result<UndoReport, ExecutorError> {
        self.settle_stranded(batch)?;
        let plan = Undoer {
            files: self.files,
            volumes: self.volumes,
        }
        .build(self.state, batch, select)?;
        let applied = self.apply_undo(&plan, request)?;
        Ok(UndoReport {
            batch: applied,
            skipped: plan.skipped,
            warnings: plan.warnings,
        })
    }

    fn run_batch(
        &mut self,
        plan_id: &str,
        kind: PlanKind,
        steps: &[Step<'_>],
        request: &ApplyRequest,
        resume: Option<Resume>,
        reviewed: Option<&[Issue]>,
    ) -> Result<BatchReport, ExecutorError> {
        let now = self.now();
        let bytes_total: u64 = steps.iter().map(Step::bytes).sum();
        let carries: Vec<Option<Carry>> = (0..steps.len())
            .map(|index| resume.as_ref().and_then(|r| carry_of(&r.entries, index)))
            .collect();

        // Against the file system as it is now: what the user reviewed may be hours old. Only
        // the operations that will run are validated: the others have happened already.
        let to_run: Vec<usize> = (0..steps.len())
            .filter(|&i| carries[i].is_none() && steps[i].op().is_some())
            .collect();
        let operations: Vec<Operation> = to_run
            .iter()
            .filter_map(|&i| steps[i].op().cloned())
            .collect();
        let issues = validate(&operations, self.facts);
        let mut blocking_by_step: HashMap<usize, Vec<&Issue>> = HashMap::new();
        for issue in issues.iter().filter(|i| i.severity() == Severity::Blocking) {
            if let Some(position) = issue.operation {
                blocking_by_step
                    .entry(to_run[position])
                    .or_default()
                    .push(issue);
            }
        }
        let permanent = permanent_deletes(steps, &blocking_by_step, request, reviewed);

        let mut prepared = Vec::with_capacity(steps.len());
        let mut entries = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let skip = if permanent.contains(&index) {
                None
            } else {
                blocking_by_step
                    .get(&index)
                    .and_then(|blocking| classify::skip_reason(blocking))
            };
            let (names, tmp, new_entries) = self.entries_for(plan_id, index, step);
            prepared.push(Prepared {
                index,
                step: *step,
                carry: carries[index].clone(),
                steps: names.into_iter().map(|name| (name, EntryId(0))).collect(),
                tmp,
                skip,
                permanent: permanent.contains(&index),
                bytes: step.bytes(),
            });
            entries.extend(new_entries);
        }

        let batch = match &resume {
            // Write-ahead: the batch and every entry, on disk, before the first file operation.
            None => {
                let (batch, ids) = self.state.begin_batch(
                    &NewBatch {
                        plan_id: Some(plan_id.to_owned()),
                        source_kind: kind,
                        source_ref: request.source_ref.clone(),
                        created_at: now,
                        op_count: steps.len(),
                        bytes: bytes_total,
                    },
                    &entries,
                )?;
                let mut ids = ids.into_iter();
                for p in &mut prepared {
                    for (_, entry) in &mut p.steps {
                        *entry = ids.next().expect("one ID per entry");
                    }
                }
                batch
            }
            // The entries were written ahead by the batch that was interrupted.
            Some(resume) => {
                for p in &mut prepared {
                    for (name, entry) in &mut p.steps {
                        *entry = resume
                            .entries
                            .iter()
                            .find(|e| e.seq == p.index && e.step == *name)
                            .map(|e| e.id)
                            .ok_or(ExecutorError::NotResumable)?;
                    }
                }
                self.state
                    .set_batch_status(resume.batch, BatchStatus::Running)?;
                resume.batch
            }
        };

        self.queue.clear();
        self.volume_cache.borrow_mut().clear();
        self.last_flush = now;
        self.last_event = None;
        self.deleted = 0;
        let mut tally = Tally::default();
        let direction = self.stat_direction(kind, request)?;
        let mut stats = StatDelta::default();
        let files = prepared.iter().filter(|p| p.step.is_file()).count();
        for p in &prepared {
            self.emit_progress(batch, files, &tally, bytes_total, false);
            let result = match (&p.carry, &p.skip) {
                (Some(Carry::Settled(result)), _) => result.clone(),
                (_, Some(info)) => self.skip(p, info.clone())?,
                _ => self.run(p)?,
            };
            tally.add(&result, p.bytes, p.step.is_file());
            if result.status == EntryStatus::Done {
                count_step(&mut stats, &p.step, p.bytes, direction);
            }
        }

        // A crash here leaves a batch whose entries are all final but possibly not yet written.
        self.fault(prepared.len(), "", Phase::Before)?;
        self.flush()?;
        let report = tally.report(batch, files, self.deleted);
        let end = BatchEnd {
            status: report.status,
            finished_at: self.now(),
            summary_code: Some("batch_applied".into()),
            summary_params_json: Some(report.summary_json()),
        };
        // The whole batch is counted when it finishes, with it (so a resumed one counts once).
        let day = local_day(end.finished_at, self.utc_offset_secs);
        self.state.finish_batch_counted(batch, &end, &day, &stats)?;
        self.emit(ApplyEvent::Finished(report.clone()));
        Ok(report)
    }

    /// How a batch's moves and renames count: +1 for a batch that does work, -1 for an Undo of
    /// one (+1 for an Undo of an Undo…). Trash and restore count by what they are, whatever the
    /// batch. 0 (nothing counts) for the rollback of an interrupted batch, never counted itself.
    fn stat_direction(&self, kind: PlanKind, request: &ApplyRequest) -> Result<i64, ExecutorError> {
        let mut direction = 1;
        let (mut kind, mut source) = (kind, request.source_ref.clone());
        // Bounded: a chain of undos is short, and a broken link stops it.
        for _ in 0..64 {
            if kind != PlanKind::Undo {
                return Ok(direction);
            }
            let Some(undone) = source
                .as_deref()
                .and_then(|s| s.parse().ok())
                .map(BatchId)
                .and_then(|id| self.state.batch(id).transpose())
                .transpose()?
            else {
                return Ok(-direction);
            };
            if undone.status == BatchStatus::Interrupted {
                return Ok(0);
            }
            direction = -direction;
            (kind, source) = (undone.source_kind, undone.source_ref);
        }
        Ok(direction)
    }

    fn check_policy(
        &self,
        ops: usize,
        bytes: u64,
        request: &ApplyRequest,
    ) -> Result<(), ExecutorError> {
        let policy = &request.policy;
        let exceeds = policy.max_ops.is_some_and(|max| ops > max)
            || policy.max_bytes.is_some_and(|max| bytes > max);
        match (exceeds, policy.on_exceed, request.confirmed) {
            (false, ..) | (true, OnExceed::Ask, true) => Ok(()),
            (true, OnExceed::Ask, false) => Err(ExecutorError::NeedsConfirmation { ops, bytes }),
            (true, OnExceed::Abort, _) => Err(ExecutorError::PolicyExceeded { ops, bytes }),
        }
    }

    /// The sub-steps of an operation, its temporary path if it has one, and its journal entries.
    fn entries_for(
        &self,
        plan_id: &str,
        index: usize,
        step: &Step<'_>,
    ) -> (Vec<&'static str>, Option<PathBuf>, Vec<NewEntry>) {
        let (identity_json, content_json) = match step {
            Step::Op(op) => op.source().map_or((None, None), |s| {
                (
                    serde_json::to_string(&s.identity).ok(),
                    serde_json::to_string(&s.content).ok(),
                )
            }),
            Step::Restore(r) => (
                serde_json::to_string(&r.identity).ok(),
                serde_json::to_string(&r.content).ok(),
            ),
        };
        let op_kind = step.op().map_or(OpKind::Move, Operation::kind);
        let entry =
            |step: &str, src: Option<&Path>, dst: Option<&Path>, tmp: Option<&Path>| NewEntry {
                seq: index,
                op_kind,
                step: step.into(),
                src_path: src.map(Path::to_path_buf),
                dst_path: dst.map(Path::to_path_buf),
                tmp_path: tmp.map(Path::to_path_buf),
                identity_json: identity_json.clone(),
                content_json: content_json.clone(),
            };
        let Step::Op(op) = step else {
            let Step::Restore(restore) = step else {
                unreachable!("a step is an operation or a restore")
            };
            let from = restore.location.path();
            return (
                vec![STEP_RESTORE],
                None,
                vec![entry(STEP_RESTORE, from, Some(&restore.to), None)],
            );
        };
        let src = op.vacates();
        let dst = op.destination();
        if let (Operation::Rename { from, .. }, Some(dst)) = (op, &dst)
            && self.is_case_only(from, dst)
        {
            let tmp = temp_name(from.path(), plan_id, index);
            let entries = vec![
                entry(STEP_TO_TEMP, src, Some(&tmp), Some(&tmp)),
                entry(STEP_TO_FINAL, Some(&tmp), Some(dst), Some(&tmp)),
            ];
            return (vec![STEP_TO_TEMP, STEP_TO_FINAL], Some(tmp), entries);
        }
        (vec![""], None, vec![entry("", src, dst.as_deref(), None)])
    }

    /// The volume of `path`. A file or link is on the volume of its folder, which is asked once;
    /// a folder is asked for itself, as it can be a mount point.
    fn volume_of(&self, path: &Path, is_dir: bool) -> PortResult<VolumeInfo> {
        let Some(parent) = path.parent().filter(|_| !is_dir) else {
            return self.volumes.volume_of(path);
        };
        if let Some(volume) = self.volume_cache.borrow().get(parent) {
            return Ok(volume.clone());
        }
        let volume = self.volumes.volume_of(path)?;
        self.volume_cache
            .borrow_mut()
            .insert(parent.to_owned(), volume.clone());
        Ok(volume)
    }

    /// Whether a rename only changes the case (or Unicode form) of the name on a volume that
    /// doesn't tell them apart.
    fn is_case_only(&self, from: &Source, dst: &Path) -> bool {
        let Ok(volume) = self.volume_of(from.path(), from.kind == ItemKind::Dir) else {
            return false;
        };
        let normalises = normalises_names(&volume.fs_type, self.facts.os());
        let case_sensitive = volume.caps.case_sensitive;
        (!case_sensitive || normalises)
            && is_case_only_change(from.path(), dst, case_sensitive, normalises)
    }

    // ---- recording -------------------------------------------------------------------------

    fn fault(
        &self,
        seq: usize,
        step: &'static str,
        phase: Phase,
    ) -> Result<Option<io::ErrorKind>, ExecutorError> {
        match self.faults.at(&FaultPoint { seq, step, phase }) {
            Fault::None => Ok(None),
            Fault::Crash => Err(ExecutorError::Crashed),
            Fault::Fail(kind) => Ok((phase == Phase::Before).then_some(kind)),
        }
    }

    /// Queues an entry's new state. `at_once`: commit now (Trash entries, which hold the only
    /// record of where the item went).
    fn record(
        &mut self,
        entry: EntryId,
        status: EntryStatus,
        undo: Option<&UndoInfo>,
        error: Option<&ErrorInfo>,
        at_once: bool,
    ) -> Result<(), ExecutorError> {
        let updated_at = self.now();
        self.queue.push(EntryUpdate {
            entry,
            status,
            undo_json: undo.map(UndoInfo::to_json),
            error: error.map(|e| e.code),
            error_params_json: error.and_then(ErrorInfo::params_json),
            updated_at,
        });
        let due = self.queue.len() >= self.group.max_entries
            || updated_at.0.saturating_sub(self.last_flush.0) >= self.group.max_wait_ns;
        if at_once || due {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), ExecutorError> {
        self.state.update_entries(&self.queue)?;
        self.queue.clear();
        self.last_flush = self.now();
        Ok(())
    }

    fn emit(&mut self, event: ApplyEvent) {
        if let Some(sink) = &mut self.events {
            sink(event);
        }
    }

    fn emit_progress(
        &mut self,
        batch: BatchId,
        total: usize,
        tally: &Tally,
        bytes_total: u64,
        force: bool,
    ) {
        let now = self.now();
        let due = self
            .last_event
            .is_none_or(|last| now.0.saturating_sub(last.0) >= EVENT_INTERVAL_NS);
        if force || due {
            self.last_event = Some(now);
            self.emit(ApplyEvent::Progress(BatchProgress {
                batch,
                ops_done: tally.ops,
                ops_total: total,
                bytes_done: tally.bytes_done,
                bytes_total,
            }));
        }
    }

    // ---- operations ------------------------------------------------------------------------

    /// Skipped: the Validator's blocking Issue. Every step of the operation is recorded.
    fn skip(&mut self, p: &Prepared<'_>, info: ErrorInfo) -> Result<OpResult, ExecutorError> {
        for (_, entry) in &p.steps {
            self.record(*entry, EntryStatus::Skipped, None, Some(&info), false)?;
        }
        Ok(OpResult::with(EntryStatus::Skipped, info))
    }

    fn run(&mut self, p: &Prepared<'_>) -> Result<OpResult, ExecutorError> {
        match p.step {
            Step::Restore(restore) => self.do_restore(p, restore),
            Step::Op(Operation::Move { from, to }) => self.do_move(p, from, to),
            Step::Op(Operation::Rename { from, new_name }) => self.do_rename(p, from, new_name),
            Step::Op(Operation::Trash { target }) => self.do_trash(p, target),
            Step::Op(Operation::CreateDir { path }) => self.do_create_dir(p, path),
            Step::Op(Operation::RemoveEmptyDir { path }) => self.do_remove_dir(p, path),
        }
    }

    /// One step that changes something: asks the fault hook, runs `call`, asks again. `Err` of
    /// the inner result is the step's own failure (or the injected one, made by `injected`).
    fn faulted<E>(
        &self,
        seq: usize,
        step: &'static str,
        injected: impl FnOnce(io::ErrorKind) -> E,
        call: impl FnOnce() -> Result<(), E>,
    ) -> Result<Result<(), E>, ExecutorError> {
        let outcome = match self.fault(seq, step, Phase::Before)? {
            Some(kind) => Err(injected(kind)),
            None => call(),
        };
        self.fault(seq, step, Phase::After)?;
        Ok(outcome)
    }

    /// One file system step. If it worked, the folders it changed (`changed`) are flushed
    /// before it can be recorded as done. The error, if any, is classified.
    fn step_io(
        &mut self,
        seq: usize,
        step: &'static str,
        role: PathRole,
        changed: &[&Path],
        call: impl FnOnce(&dyn FileOps) -> io::Result<()>,
    ) -> Result<Result<(), ErrorInfo>, ExecutorError> {
        let files = self.files;
        let outcome = self.faulted(seq, step, io::Error::from, || {
            call(files)?;
            // A rename is two folder changes, and a file system may hold them in memory. Best
            // effort: the step happened, and a failed flush can't undo it.
            for dir in changed {
                let _ = files.sync_dir(dir);
            }
            Ok(())
        })?;
        Ok(outcome.map_err(|e| self.classify_io(&e, role)))
    }

    /// The destination's folder must still be a real folder (not a link, not gone) right before
    /// the move: the plan was reviewed some time ago, and a folder replaced by a link would
    /// send the file somewhere the user never saw.
    fn check_destination_folder(&self, dst: &Path) -> Result<(), ErrorInfo> {
        let Some(parent) = dst.parent() else {
            return Err(ErrorInfo::new(ErrorCode::NameInvalid).at(PathRole::Destination));
        };
        let entry = self
            .files
            .stat(parent)
            .map_err(|e| self.classify_io(&e, PathRole::Destination))?;
        if entry.kind == EntryKind::Dir {
            Ok(())
        } else {
            Err(ErrorInfo::new(ErrorCode::Conflict)
                .at(PathRole::Destination)
                .because("destination_not_folder"))
        }
    }

    fn classify_io(&self, error: &io::Error, role: PathRole) -> ErrorInfo {
        classify::from_io(error, role, self.facts.os(), self.controlled_folder_access)
    }

    /// The file a source stands for, if it is still the one the plan was made for: there, the
    /// same file (identity: a file at that path that is a different file is `identity_mismatch`),
    /// and, for a file, with the same content (K-2.1: `same_file && !may_differ`). A folder's
    /// stamps change with what is inside it, including what earlier operations of this plan did,
    /// so only its identity counts, and that it was not born after the plan saw it.
    fn check_source(&self, source: &Source) -> Result<DirEntry, ErrorInfo> {
        self.check_source_at(source, source.path(), true)
    }

    /// [`Self::check_source`] for the file as found at `path` (where an earlier step left it);
    /// `content` false compares only which file it is.
    fn check_source_at(
        &self,
        source: &Source,
        path: &Path,
        content: bool,
    ) -> Result<DirEntry, ErrorInfo> {
        let entry = self
            .files
            .stat(path)
            .map_err(|e| self.classify_io(&e, PathRole::Source))?;
        let Some(actual) = self.identity_of(path, &entry) else {
            return Err(ErrorInfo::new(ErrorCode::IdentityMismatch));
        };
        if !source.identity.same_file(&actual) {
            return Err(ErrorInfo::new(ErrorCode::IdentityMismatch));
        }
        let folder = entry.kind == EntryKind::Dir;
        let now = ContentStamp {
            // A folder that counts as one Item is indexed with the size of what is in it.
            size: if folder && source.kind == ItemKind::Bundle {
                source.content.size
            } else {
                entry.size
            },
            ..stamp_of(&entry)
        };
        if content && source.kind != ItemKind::Dir && source.content.may_differ(&now) {
            return Err(ErrorInfo::new(ErrorCode::ContentChanged));
        }
        // A folder's stamps can't tell a new folder that got the old one's ID (Linux reuses
        // inode numbers at once), but its birth time can: born after the plan saw the folder
        // (its ctime then, else when the plan was made), it is another folder. A tie is that
        // folder: one unchanged since it was made has its birth time as its ctime.
        let seen = source.content.changed.or(self.plan_made);
        if content && folder && seen.is_some_and(|seen| undo::born_after(&entry, seen, true)) {
            return Err(ErrorInfo::new(ErrorCode::IdentityMismatch));
        }
        Ok(entry)
    }

    /// `volume_id + file_id` of what is at `path`; the file ID only where the volume's IDs are
    /// stable.
    fn identity_of(&self, path: &Path, entry: &DirEntry) -> Option<Identity> {
        let volume = self.volume_of(path, entry.kind == EntryKind::Dir).ok()?;
        Some(Identity {
            volume: volume.id,
            file: if volume.caps.stable_file_ids {
                entry.file_id
            } else {
                None
            },
            path: path.to_path_buf(),
        })
    }

    /// The Moved undo info for the file now at `to`.
    fn moved_undo(&self, source: &Source, to: &Path) -> UndoInfo {
        let after = self.files.stat(to).ok();
        UndoInfo::Moved {
            kind: source.kind,
            after: after.as_ref().and_then(|e| self.identity_of(to, e)),
            stamp: after.as_ref().map(stamp_of),
        }
    }

    fn finish_step(
        &mut self,
        entry: EntryId,
        outcome: Result<(), ErrorInfo>,
        undo: impl FnOnce(&Self) -> UndoInfo,
    ) -> Result<OpResult, ExecutorError> {
        match outcome {
            Ok(()) => {
                let undo = undo(self);
                self.record(entry, EntryStatus::Done, Some(&undo), None, false)?;
                Ok(OpResult::done())
            }
            Err(info) => {
                self.record(entry, EntryStatus::Failed, None, Some(&info), false)?;
                Ok(OpResult::failed(info))
            }
        }
    }

    fn fail(&mut self, p: &Prepared<'_>, info: ErrorInfo) -> Result<OpResult, ExecutorError> {
        for (_, entry) in &p.steps {
            self.record(*entry, EntryStatus::Failed, None, Some(&info), false)?;
        }
        Ok(OpResult::failed(info))
    }

    fn do_move(
        &mut self,
        p: &Prepared<'_>,
        from: &Source,
        to: &Path,
    ) -> Result<OpResult, ExecutorError> {
        if let Err(info) = self.check_source(from) {
            return self.fail(p, info);
        }
        if to.starts_with(from.path()) {
            // A folder can't go into itself, and nothing goes onto itself.
            return self.fail(
                p,
                ErrorInfo::new(ErrorCode::Conflict).because("into_itself"),
            );
        }
        if let Err(info) = self.check_destination_folder(to) {
            return self.fail(p, info);
        }
        let (src, dst) = (from.path().to_owned(), to.to_owned());
        let changed = parents(&src, &dst);
        let outcome = self.step_io(p.index, "", PathRole::Destination, &changed, |f| {
            f.rename_no_replace(&src, &dst)
        })?;
        self.finish_step(p.steps[0].1, outcome, |me| me.moved_undo(from, to))
    }

    fn do_rename(
        &mut self,
        p: &Prepared<'_>,
        from: &Source,
        new_name: &str,
    ) -> Result<OpResult, ExecutorError> {
        // A name is one component: a separator or `..` would turn a rename into a move.
        let mut parts = Path::new(new_name).components();
        let single = matches!(
            (parts.next(), parts.next()),
            (Some(std::path::Component::Normal(_)), None)
        );
        let Some(dst) = p
            .step
            .op()
            .and_then(Operation::destination)
            .filter(|_| single)
        else {
            return self.fail(
                p,
                ErrorInfo::new(ErrorCode::NameInvalid).at(PathRole::Destination),
            );
        };
        // Resuming between the two steps of a case-only rename: the file waits at the temporary
        // name, where only its identity counts (the first step changed its ctime). No birth-time
        // check there: nobody else makes a file at a hidden `.kipple-case-*` name.
        let between = matches!(p.carry, Some(Carry::BetweenSteps));
        let checked = match &p.tmp {
            Some(tmp) if between => self.check_source_at(from, tmp, false),
            _ => self.check_source_at(from, from.path(), true),
        };
        if let Err(info) = checked {
            return self.fail(p, info);
        }
        if let Err(info) = self.check_destination_folder(&dst) {
            return self.fail(p, info);
        }
        let src = from.path().to_owned();
        let changed = parents(&src, &dst);
        let Some(tmp) = &p.tmp else {
            let outcome = self.step_io(p.index, "", PathRole::Destination, &changed, |f| {
                f.rename_no_replace(&src, &dst)
            })?;
            return self.finish_step(p.steps[0].1, outcome, |me| me.moved_undo(from, &dst));
        };

        // Case-only: through a temporary name, each step journaled.
        let (first, second) = (p.steps[0].1, p.steps[1].1);
        if !between {
            let outcome = self.step_io(
                p.index,
                STEP_TO_TEMP,
                PathRole::Destination,
                &changed,
                |f| f.rename_no_replace(&src, tmp),
            )?;
            if let Err(info) = outcome {
                self.record(first, EntryStatus::Failed, None, Some(&info), false)?;
                let skipped = ErrorInfo::new(ErrorCode::PreviousStepFailed);
                self.record(second, EntryStatus::Skipped, None, Some(&skipped), false)?;
                return Ok(OpResult::failed(info));
            }
            // Where the file waits is what a rollback needs if the app stops before the second.
            let undo = self.moved_undo(from, tmp);
            self.record(first, EntryStatus::Done, Some(&undo), None, false)?;
        }
        let outcome = self.step_io(
            p.index,
            STEP_TO_FINAL,
            PathRole::Destination,
            &changed,
            |f| f.rename_no_replace(tmp, &dst),
        )?;
        match outcome {
            Ok(()) => {
                let undo = self.moved_undo(from, &dst);
                self.record(second, EntryStatus::Done, Some(&undo), None, false)?;
                Ok(OpResult::done())
            }
            Err(info) => {
                self.record(second, EntryStatus::Failed, None, Some(&info), false)?;
                // Put it back where it was: the net effect of a failed rename is none. If that
                // fails too, the file stays at the temporary path, which the journal records.
                if self.files.rename_no_replace(tmp, &src).is_ok() {
                    self.record(first, EntryStatus::Failed, None, Some(&info), false)?;
                }
                Ok(OpResult::failed(info))
            }
        }
    }

    /// Puts an item back from the Trash (Undo, rollback). Never replaces: `conflict` if
    /// something is at the target now.
    fn do_restore(
        &mut self,
        p: &Prepared<'_>,
        restore: &Restore,
    ) -> Result<OpResult, ExecutorError> {
        if let Err(info) = self.check_destination_folder(&restore.to) {
            return self.fail(p, info);
        }
        let location = restore.location.clone();
        let to = restore.to.clone();
        let injected = |kind| TrashError::Io(io::Error::from(kind));
        let outcome = self.faulted(p.index, STEP_RESTORE, injected, || {
            self.trash.restore(&location, &to)
        })?;
        match outcome {
            Ok(()) => {
                if let Some(parent) = restore.to.parent() {
                    let _ = self.files.sync_dir(parent);
                }
                self.record(
                    p.steps[0].1,
                    EntryStatus::Done,
                    Some(&UndoInfo::Restored { kind: restore.kind }),
                    None,
                    true,
                )?;
                Ok(OpResult::done())
            }
            Err(error) => {
                let info =
                    classify::from_trash(&error, self.facts.os(), self.controlled_folder_access);
                self.fail(p, info)
            }
        }
    }

    fn do_trash(&mut self, p: &Prepared<'_>, target: &Source) -> Result<OpResult, ExecutorError> {
        let entry = p.steps[0].1;
        let before = match self.check_source(target) {
            Ok(entry) => entry,
            Err(info) => return self.fail(p, info),
        };
        if let Some(Err(reason)) = self.trash_check.map(|check| check.before_trash(target)) {
            return self.fail(p, ErrorInfo::new(ErrorCode::ContentChanged).because(reason));
        }
        let path = target.path().to_owned();
        if p.permanent {
            // The user consented to this, per batch (no Trash, or they chose it). Irreversible,
            // so it is journaled at once.
            let parent: Vec<&Path> = path.parent().into_iter().collect();
            // The scan leaves protected files out, so the dry run never showed them: a folder
            // that holds one stays.
            let facts = self.facts;
            let held = Cell::new(false);
            let keep = |path: &Path| {
                held.set(facts.is_off_limits(path));
                held.get()
            };
            // Without links in it, so that what is inside is judged by its real path.
            let Some(real) = facts.resolve_parent(&path) else {
                return self.fail(p, ErrorInfo::new(ErrorCode::Protected));
            };
            let outcome = self.step_io(p.index, "", PathRole::Source, &parent, |f| {
                f.remove_permanently(&real, &keep)
            })?;
            if held.get() {
                return self.fail(p, ErrorInfo::new(ErrorCode::Protected));
            }
            return match outcome {
                Ok(()) => {
                    self.record(
                        entry,
                        EntryStatus::Done,
                        Some(&UndoInfo::PermanentlyDeleted),
                        None,
                        true,
                    )?;
                    self.deleted += 1;
                    Ok(OpResult::done())
                }
                Err(info) => self.fail(p, info),
            };
        }

        let mut trashed = None;
        let injected = |kind| TrashError::Io(io::Error::from(kind));
        let outcome = self.faulted(p.index, "", injected, || {
            trashed = Some(self.trash.trash(&path)?);
            Ok(())
        })?;
        let trashed = match outcome {
            Ok(()) => Ok(trashed.flatten()),
            Err(error) => Err(error),
        };
        match trashed {
            Ok(Some(location)) => {
                // Done only now that the location is recorded, and committed at once: it is the
                // only way back to the file (ARCHITECTURE §7.2).
                let undo = UndoInfo::Trashed {
                    location,
                    kind: target.kind,
                    stamp: stamp_of(&before),
                };
                self.record(entry, EntryStatus::Done, Some(&undo), None, true)?;
                Ok(OpResult::done())
            }
            Ok(None) => {
                // It is in the Trash, but nobody can say where: not done, not failed.
                let info = ErrorInfo::new(ErrorCode::TrashLocationUnknown);
                self.record(entry, EntryStatus::Unknown, None, Some(&info), true)?;
                Ok(OpResult::with(EntryStatus::Unknown, info))
            }
            Err(error) => {
                let info =
                    classify::from_trash(&error, self.facts.os(), self.controlled_folder_access);
                self.fail(p, info)
            }
        }
    }

    fn do_create_dir(&mut self, p: &Prepared<'_>, path: &Path) -> Result<OpResult, ExecutorError> {
        let dir = path.to_owned();
        let parent: Vec<&Path> = path.parent().into_iter().collect();
        let outcome = self.step_io(p.index, "", PathRole::Destination, &parent, |f| {
            f.create_dir(&dir)
        })?;
        self.finish_step(p.steps[0].1, outcome, |me| UndoInfo::Created {
            identity: me
                .files
                .stat(path)
                .ok()
                .and_then(|entry| me.identity_of(path, &entry)),
        })
    }

    /// By path, not identity: the step only removes a folder that is empty, so another folder
    /// there loses nothing (and a non-empty one is refused).
    fn do_remove_dir(&mut self, p: &Prepared<'_>, path: &Path) -> Result<OpResult, ExecutorError> {
        match self.files.stat(path) {
            Ok(entry) if entry.kind != EntryKind::Dir => {
                return self.fail(p, ErrorInfo::new(ErrorCode::IdentityMismatch));
            }
            Ok(_) => {}
            Err(e) => {
                let info = self.classify_io(&e, PathRole::Source);
                return self.fail(p, info);
            }
        }
        let dir = path.to_owned();
        let parent: Vec<&Path> = path.parent().into_iter().collect();
        let outcome = self.step_io(p.index, "", PathRole::Source, &parent, |f| {
            f.remove_empty_dir(&dir)
        })?;
        self.finish_step(p.steps[0].1, outcome, |_| UndoInfo::RemovedDir)
    }
}

/// The steps that will be deleted for good: a Trash whose only blocking Issue is
/// `NoTrashOnVolume`, when the policy allows it and the user consented to exactly this many. With
/// `permanent_delete_all`, every Trash that nothing else blocks. The count alone could match other
/// files than the user saw, so a step that the dry run (`reviewed`) didn't offer for this is left
/// out, whatever changed since.
fn permanent_deletes(
    steps: &[Step<'_>],
    blocking_by_step: &HashMap<usize, Vec<&Issue>>,
    request: &ApplyRequest,
    reviewed: Option<&[Issue]>,
) -> HashSet<usize> {
    let no_trash = |issue: &Issue| matches!(issue.kind, IssueKind::NoTrashOnVolume);
    let offered = |index: usize| {
        let Some(issues) = reviewed else { return true };
        let mut blocking = issues
            .iter()
            .filter(|i| i.operation == Some(index) && i.severity() == Severity::Blocking)
            .peekable();
        (request.permanent_delete_all || blocking.peek().is_some()) && blocking.all(no_trash)
    };
    let candidates: HashSet<usize> = steps
        .iter()
        .enumerate()
        .filter(|(index, step)| {
            matches!(step, Step::Op(Operation::Trash { .. }))
                && match blocking_by_step.get(index) {
                    Some(blocking) => blocking.iter().all(|i| no_trash(i)),
                    None => request.permanent_delete_all,
                }
                && offered(*index)
        })
        .map(|(index, _)| index)
        .collect();
    let consented = request.policy.allow_permanent_delete
        && request.permanent_delete_consent.is_some_and(|n| {
            n == candidates.len() || (request.permanent_delete_all && n > candidates.len())
        });
    if consented {
        candidates
    } else {
        HashSet::new()
    }
}

/// What a resumed batch already knows about step `index`, from the entries reconciliation left:
/// `None` if none of it was done (run it), or its outcome if it was settled. A case-only rename
/// with its first step done and its second not is [`Carry::BetweenSteps`]. Whatever doesn't fit
/// is carried as unknown: never run on a guess.
fn carry_of(entries: &[EntryRow], index: usize) -> Option<Carry> {
    let mine: Vec<&EntryRow> = entries.iter().filter(|e| e.seq == index).collect();
    let status = |e: &&EntryRow| e.status;
    let settled = |status: EntryStatus, error: Option<ErrorCode>| {
        Some(Carry::Settled(OpResult {
            status,
            error: error.map(ErrorInfo::new),
        }))
    };
    if mine.iter().all(|e| e.status == EntryStatus::Pending) {
        return None;
    }
    if mine.iter().all(|e| e.status == EntryStatus::Done) {
        return settled(EntryStatus::Done, None);
    }
    if let [first, second] = mine.as_slice()
        && (first.status, second.status) == (EntryStatus::Done, EntryStatus::Pending)
    {
        return Some(Carry::BetweenSteps);
    }
    // Failed or skipped by the batch before it was interrupted (all the steps of the operation).
    let first = mine.first()?;
    if mine
        .iter()
        .all(|e| matches!(status(e), EntryStatus::Failed | EntryStatus::Skipped))
    {
        return settled(first.status, first.error);
    }
    settled(EntryStatus::Unknown, first.error)
}

/// `volume_id + file_id` of what is at `path`, for code that has no [`Executor`] (Recovery,
/// Undo): the file ID only where the volume's IDs are stable.
pub(crate) fn identity_from(
    volumes: &dyn Volumes,
    path: &Path,
    entry: &DirEntry,
) -> Option<Identity> {
    let volume = volumes.volume_of(path).ok()?;
    Some(Identity {
        volume: volume.id,
        file: if volume.caps.stable_file_ids {
            entry.file_id
        } else {
            None
        },
        path: path.to_path_buf(),
    })
}

/// The folders a rename of `src` to `dst` changes: one, or two.
fn parents<'a>(src: &'a Path, dst: &'a Path) -> Vec<&'a Path> {
    let mut folders: Vec<&Path> = src.parent().into_iter().chain(dst.parent()).collect();
    folders.dedup();
    folders
}

/// size + mtime + ctime of what a listing or `stat` reported.
pub(crate) fn stamp_of(entry: &DirEntry) -> ContentStamp {
    ContentStamp {
        size: entry.size,
        modified: entry.modified,
        changed: entry.changed,
        hash: None,
    }
}

/// `<dir>/.kipple-case-<plan>-<seq>`: where a case-only rename waits. Deterministic, so Recovery
/// can find it from the journal, and a dot name so it never shows up as the user's file.
fn temp_name(from: &Path, plan_id: &str, seq: usize) -> PathBuf {
    let tag: String = plan_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(12)
        .collect();
    let dir = from.parent().unwrap_or(from);
    kipple_core::paths::child(dir, format!(".kipple-case-{tag}-{seq}").as_ref())
}

/// Counts while a batch runs: of the user's files, not of the folders made or removed on the way
/// (those only make the batch partial when they don't get done).
#[derive(Default)]
struct Tally {
    /// Files finished (in any way).
    ops: usize,
    /// A folder step didn't get done.
    folder_left: bool,
    done: usize,
    skipped: usize,
    failed: usize,
    unknown: usize,
    bytes_done: u64,
    errors: BTreeMap<&'static str, (ErrorCode, usize)>,
}

impl Tally {
    fn add(&mut self, result: &OpResult, bytes: u64, file: bool) {
        if !file {
            self.folder_left |= result.status != EntryStatus::Done;
            return;
        }
        self.ops += 1;
        match result.status {
            EntryStatus::Done => {
                self.done += 1;
                self.bytes_done += bytes;
            }
            EntryStatus::Skipped => self.skipped += 1,
            EntryStatus::Unknown => self.unknown += 1,
            EntryStatus::Failed | EntryStatus::Pending => self.failed += 1,
        }
        if let Some(info) = &result.error {
            self.errors
                .entry(info.code.code())
                .or_insert((info.code, 0))
                .1 += 1;
        }
    }

    fn report(self, batch: BatchId, ops_total: usize, deleted: usize) -> BatchReport {
        BatchReport {
            batch,
            status: if self.done == ops_total && !self.folder_left {
                BatchStatus::Completed
            } else {
                BatchStatus::Partial
            },
            ops_total,
            done: self.done,
            deleted,
            skipped: self.skipped,
            failed: self.failed,
            unknown: self.unknown,
            bytes_done: self.bytes_done,
            errors: self.errors.into_values().collect(),
        }
    }
}

impl BatchReport {
    /// `summary_params_json`: counts only.
    fn summary_json(&self) -> String {
        let errors: serde_json::Map<String, serde_json::Value> = self
            .errors
            .iter()
            .map(|(code, n)| (code.code().to_owned(), (*n).into()))
            .collect();
        serde_json::json!({
            "done": self.done,
            "skipped": self.skipped,
            "failed": self.failed,
            "unknown": self.unknown,
            "bytes": self.bytes_done,
            "errors": errors,
        })
        .to_string()
    }
}
