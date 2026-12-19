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

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_core::journal::{ApplyPolicy, BatchStatus, EntryStatus, ErrorCode, OnExceed};
use kipple_core::names::is_case_only_change;
use kipple_core::plan::{Issue, IssueKind, Operation, PathRole, Plan, Severity, Source};
use kipple_core::time::Timestamp;
use kipple_index::{
    BatchEnd, BatchId, EntryId, EntryUpdate, NewBatch, NewEntry, StateDb, StateError,
};
use kipple_platform::{
    DirEntry, EntryKind, FileOps, PortResult, Trash, TrashError, VolumeInfo, Volumes,
};

pub use classify::ErrorInfo;
pub use faults::{Fault, FaultPoint, Faults, NoFaults, Phase};
pub use undo::UndoInfo;

use crate::validator::{Facts, normalises_names, validate};

/// Progress events are at least this far apart (10 per second), except the first.
const EVENT_INTERVAL_NS: i64 = 100_000_000;

/// The sub-steps of a case-only rename: through a temporary name, because on a case-insensitive
/// volume the new spelling "exists" (it is the file itself).
pub const STEP_TO_TEMP: &str = "to_temp";
pub const STEP_TO_FINAL: &str = "to_final";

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
    #[error(transparent)]
    State(#[from] StateError),
    /// A [`Fault`] stopped the Executor on the spot, like a killed process. Tests only.
    #[error("crashed (fault injection)")]
    Crashed,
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
}

impl ApplyRequest {
    pub fn manual() -> Self {
        Self {
            policy: ApplyPolicy::manual(),
            source_ref: None,
            confirmed: false,
            permanent_delete_consent: None,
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
    pub skipped: usize,
    pub failed: usize,
    /// Trashed, but where is unknown (not restorable by Kipple).
    pub unknown: usize,
    pub bytes_done: u64,
    /// Why operations didn't get done, by code, for the "12 files skipped" report.
    pub errors: Vec<(ErrorCode, usize)>,
}

/// An operation's outcome.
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

/// One operation, ready to run: its journal entries and what was decided about it up front.
struct Prepared<'p> {
    index: usize,
    op: &'p Operation,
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
    // Run state.
    /// The volume of a folder, asked once per apply: each question reads the OS's mount table.
    volume_cache: RefCell<HashMap<PathBuf, VolumeInfo>>,
    queue: Vec<EntryUpdate>,
    last_flush: Timestamp,
    last_event: Option<Timestamp>,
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
            volume_cache: RefCell::default(),
            queue: Vec::new(),
            last_flush: Timestamp(0),
            last_event: None,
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
        let now = self.now();
        if plan.is_expired(now) {
            return Err(ExecutorError::Expired);
        }
        let bytes_total: u64 = plan
            .operations
            .iter()
            .filter_map(Operation::source)
            .filter(|s| s.kind != ItemKind::Dir)
            .map(|s| s.content.size)
            .sum();
        self.check_policy(plan.operations.len(), bytes_total, request)?;

        // Against the file system as it is now: what the user reviewed may be hours old.
        let issues = validate(&plan.operations, self.facts);
        let mut blocking_by_op: HashMap<usize, Vec<&Issue>> = HashMap::new();
        for issue in issues.iter().filter(|i| i.severity() == Severity::Blocking) {
            if let Some(index) = issue.operation {
                blocking_by_op.entry(index).or_default().push(issue);
            }
        }
        let permanent = permanent_deletes(plan, &blocking_by_op, request);

        let mut prepared = Vec::with_capacity(plan.operations.len());
        let mut entries = Vec::new();
        for (index, op) in plan.operations.iter().enumerate() {
            let skip = if permanent.contains(&index) {
                None
            } else {
                blocking_by_op
                    .get(&index)
                    .and_then(|blocking| classify::skip_reason(blocking))
            };
            let (steps, tmp, new_entries) = self.entries_for(plan, index, op);
            prepared.push(Prepared {
                index,
                op,
                steps: steps.into_iter().map(|name| (name, EntryId(0))).collect(),
                tmp,
                skip,
                permanent: permanent.contains(&index),
                bytes: op
                    .source()
                    .filter(|s| s.kind != ItemKind::Dir)
                    .map_or(0, |s| s.content.size),
            });
            entries.extend(new_entries);
        }

        // Write-ahead: the batch and every entry, on disk, before the first file operation.
        let (batch, ids) = self.state.begin_batch(
            &NewBatch {
                plan_id: Some(plan.id.0.clone()),
                source_kind: plan.kind,
                source_ref: request.source_ref.clone(),
                created_at: now,
                op_count: plan.operations.len(),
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

        self.queue.clear();
        self.volume_cache.borrow_mut().clear();
        self.last_flush = now;
        self.last_event = None;
        let mut tally = Tally::default();
        for p in &prepared {
            self.emit_progress(batch, prepared.len(), &tally, bytes_total, false);
            let result = match &p.skip {
                Some(info) => self.skip(p, info.clone())?,
                None => self.run(p)?,
            };
            tally.add(&result, p.bytes);
        }

        // A crash here leaves a batch whose entries are all final but possibly not yet written.
        self.fault(prepared.len(), "", Phase::Before)?;
        self.flush()?;
        let report = tally.report(batch, prepared.len());
        let end = BatchEnd {
            status: report.status,
            finished_at: self.now(),
            summary_code: Some("batch_applied".into()),
            summary_params_json: Some(report.summary_json()),
        };
        self.state.finish_batch(batch, &end)?;
        self.emit(ApplyEvent::Finished(report.clone()));
        Ok(report)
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
        plan: &Plan,
        index: usize,
        op: &Operation,
    ) -> (Vec<&'static str>, Option<PathBuf>, Vec<NewEntry>) {
        let (identity_json, content_json) = op.source().map_or((None, None), |s| {
            (
                serde_json::to_string(&s.identity).ok(),
                serde_json::to_string(&s.content).ok(),
            )
        });
        let entry =
            |step: &str, src: Option<&Path>, dst: Option<&Path>, tmp: Option<&Path>| NewEntry {
                seq: index,
                op_kind: op.kind(),
                step: step.into(),
                src_path: src.map(Path::to_path_buf),
                dst_path: dst.map(Path::to_path_buf),
                tmp_path: tmp.map(Path::to_path_buf),
                identity_json: identity_json.clone(),
                content_json: content_json.clone(),
            };
        let src = op.vacates();
        let dst = op.destination();
        if let (Operation::Rename { from, .. }, Some(dst)) = (op, &dst)
            && self.is_case_only(from, dst)
        {
            let tmp = temp_name(from.path(), &plan.id.0, index);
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
        match p.op {
            Operation::Move { from, to } => self.do_move(p, from, to),
            Operation::Rename { from, new_name } => self.do_rename(p, from, new_name),
            Operation::Trash { target } => self.do_trash(p, target),
            Operation::CreateDir { path } => self.do_create_dir(p, path),
            Operation::RemoveEmptyDir { path } => self.do_remove_dir(p, path),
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
    /// so only its identity counts.
    fn check_source(&self, source: &Source) -> Result<DirEntry, ErrorInfo> {
        let path = source.path();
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
        if source.kind != ItemKind::Dir && source.content.may_differ(&stamp_of(&entry)) {
            return Err(ErrorInfo::new(ErrorCode::ContentChanged));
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
        let Some(dst) = p.op.destination().filter(|_| single) else {
            return self.fail(
                p,
                ErrorInfo::new(ErrorCode::NameInvalid).at(PathRole::Destination),
            );
        };
        if let Err(info) = self.check_source(from) {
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
        self.record(first, EntryStatus::Done, None, None, false)?;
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

    fn do_trash(&mut self, p: &Prepared<'_>, target: &Source) -> Result<OpResult, ExecutorError> {
        let entry = p.steps[0].1;
        let before = match self.check_source(target) {
            Ok(entry) => entry,
            Err(info) => return self.fail(p, info),
        };
        let path = target.path().to_owned();
        if p.permanent {
            // The user consented to this, per batch, for a volume with no Trash. Irreversible,
            // so it is journaled at once.
            let parent: Vec<&Path> = path.parent().into_iter().collect();
            let outcome = self.step_io(p.index, "", PathRole::Source, &parent, |f| {
                f.remove_permanently(&path)
            })?;
            return match outcome {
                Ok(()) => {
                    self.record(
                        entry,
                        EntryStatus::Done,
                        Some(&UndoInfo::PermanentlyDeleted),
                        None,
                        true,
                    )?;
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

/// The operations that will be deleted for good: a Trash whose only blocking Issue is
/// `NoTrashOnVolume`, when the policy allows it and the user consented to exactly this many.
fn permanent_deletes(
    plan: &Plan,
    blocking_by_op: &HashMap<usize, Vec<&Issue>>,
    request: &ApplyRequest,
) -> HashSet<usize> {
    let candidates: HashSet<usize> = plan
        .operations
        .iter()
        .enumerate()
        .filter(|(index, op)| {
            matches!(op, Operation::Trash { .. })
                && blocking_by_op.get(index).is_some_and(|blocking| {
                    blocking
                        .iter()
                        .all(|i| matches!(i.kind, IssueKind::NoTrashOnVolume))
                })
        })
        .map(|(index, _)| index)
        .collect();
    let consented = request.policy.allow_permanent_delete
        && request.permanent_delete_consent == Some(candidates.len());
    if consented {
        candidates
    } else {
        HashSet::new()
    }
}

/// The folders a rename of `src` to `dst` changes: one, or two.
fn parents<'a>(src: &'a Path, dst: &'a Path) -> Vec<&'a Path> {
    let mut folders: Vec<&Path> = src.parent().into_iter().chain(dst.parent()).collect();
    folders.dedup();
    folders
}

/// size + mtime + ctime of what a listing or `stat` reported.
fn stamp_of(entry: &DirEntry) -> ContentStamp {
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

/// Counts by operation while a batch runs.
#[derive(Default)]
struct Tally {
    /// Operations finished (in any way).
    ops: usize,
    done: usize,
    skipped: usize,
    failed: usize,
    unknown: usize,
    bytes_done: u64,
    errors: BTreeMap<&'static str, (ErrorCode, usize)>,
}

impl Tally {
    fn add(&mut self, result: &OpResult, bytes: u64) {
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

    fn report(self, batch: BatchId, ops_total: usize) -> BatchReport {
        BatchReport {
            batch,
            status: if self.done == ops_total {
                BatchStatus::Completed
            } else {
                BatchStatus::Partial
            },
            ops_total,
            done: self.done,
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
