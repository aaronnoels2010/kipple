// SPDX-License-Identifier: GPL-3.0-or-later
//! History (K-4.10): the journal in `state.db` as the UI sees it, and the ways back.
//!
//! - `history_list` and `history_entries` read batches and their operations: codes and file
//!   names, never a path (ADR-0007).
//! - `history_undo` undoes a finished batch, or some of its operations (K-4.8).
//! - `recovery_list`, `recovery_resume` and `recovery_rollback` are the recovery banner's
//!   (K-4.7): batches a crash interrupted, settled at startup by [`PlansState::reconcile`].
//!
//! Undo, Resume and Roll back run like an apply: off the main thread, sending `BatchProgress`,
//! and the touched Locations are scanned again afterwards.

use std::path::PathBuf;

use kipple_core::journal::BatchStatus;
use kipple_core::location::Location;
use kipple_core::plan::{PlanId, PlanKind};
use kipple_core::time::Timestamp;
use kipple_engine::executor::{ApplyRequest, Executor, ExecutorError, Select, UndoReport};
use kipple_engine::plans::PlanStore;
use kipple_engine::platform_facts::PlatformFacts;
use kipple_engine::recovery::reconcile_interrupted;
use kipple_index::{BatchId, BatchSummary, EntryRow, StateDb};
use kipple_platform::Directories;
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::ipc::Coded;
use crate::locations::LocationsState;
use crate::plans::{
    BatchProgress, BatchReportView, PlansState, blocking, name_of, progress_event, report_view,
    rescan_paths,
};

/// The most batches one page holds.
const MAX_PAGE: u32 = 100;

/// The most operations one Undo picks by hand (a batch has no more than a plan's items).
const MAX_PICKED: usize = crate::plans::MAX_ITEMS;

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct HistoryBatch {
    pub id: f64,
    /// `manual`, `cleanup`, `rename`, `move`, `tidy`, `rule`, `undo` or `retry`.
    pub source: String,
    /// `running`, `completed`, `partial`, `interrupted` or `rolled_back`.
    pub status: String,
    /// Milliseconds since the epoch.
    pub created_at: f64,
    /// Its files: the folders made or removed on the way aren't counted.
    pub op_count: f64,
    pub bytes: f64,
    /// Operations by outcome.
    pub done: f64,
    pub failed: f64,
    pub skipped: f64,
    pub unknown: f64,
    pub pending: f64,
    /// For an Undo or a rollback: the batch it put back.
    pub undoes: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct HistoryPage {
    pub batches: Vec<HistoryBatch>,
    /// Pass as `before` for the next page; `None` at the end.
    pub next: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct HistoryEntry {
    pub id: f64,
    /// The operation's index in its batch: what `history_undo` takes.
    pub operation: u32,
    pub op: String,
    /// The file or folder the step acted on: its name, not its folder.
    pub name: String,
    /// The new name, when the step renamed or moved it.
    pub new_name: Option<String>,
    /// `pending`, `done`, `failed`, `skipped` or `unknown`.
    pub status: String,
    /// `apply.error.<code>` in `locales/`.
    pub error_code: Option<String>,
}

/// An operation an Undo or rollback left alone, and why (`undo.skip.<code>` in `locales/`).
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct UndoSkipView {
    pub operation: u32,
    pub code: String,
    pub name: String,
}

/// How an Undo or a rollback went.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct UndoReportView {
    /// The batch the Undo ran as.
    pub report: BatchReportView,
    pub skipped: Vec<UndoSkipView>,
    /// Put back, though the file was edited since.
    pub changed: f64,
}

#[allow(clippy::cast_precision_loss)]
fn n(v: u64) -> f64 {
    v as f64
}

fn batch_view(summary: &BatchSummary) -> HistoryBatch {
    let (b, c) = (&summary.batch, &summary.counts);
    HistoryBatch {
        id: b.id.0 as f64,
        source: b.source_kind.code().to_owned(),
        status: b.status.code().to_owned(),
        created_at: (b.created_at.0 / 1_000_000) as f64,
        // The user's files, not the folders a tidy made for them (`OpKind::is_folder_step`).
        op_count: n(c.files),
        bytes: n(b.bytes),
        done: n(c.done),
        failed: n(c.failed),
        skipped: n(c.skipped),
        unknown: n(c.unknown),
        pending: n(c.pending),
        undoes: (b.source_kind == PlanKind::Undo)
            .then(|| b.source_ref.as_deref()?.parse::<i64>().ok())
            .flatten()
            .map(|id| id as f64),
    }
}

/// Entries the user sees: the temporary half of a case-only rename is one rename in the UI.
fn entry_view(e: &EntryRow) -> Option<HistoryEntry> {
    if e.step == "to_temp" {
        return None;
    }
    let name = e.src_path.as_deref().map(name_of).unwrap_or_default();
    let new_name = e
        .dst_path
        .as_deref()
        .map(name_of)
        .filter(|new| !new.is_empty() && *new != name);
    Some(HistoryEntry {
        id: e.id.0 as f64,
        operation: u32::try_from(e.seq).unwrap_or(u32::MAX),
        op: e.op_kind.code().to_owned(),
        name,
        new_name,
        status: e.status.code().to_owned(),
        error_code: e.error.map(|c| c.code().to_owned()),
    })
}

fn batch_id(id: u32) -> BatchId {
    BatchId(i64::from(id))
}

/// A page of batches, newest first. `sources` filters by where the batch came from.
pub fn list(
    state: &StateDb,
    before: Option<u32>,
    sources: &[String],
    limit: u32,
) -> Result<HistoryPage, Coded> {
    let kinds: Vec<PlanKind> = sources
        .iter()
        .map(|s| PlanKind::from_code(s).ok_or_else(|| Coded::new("history_bad_filter")))
        .collect::<Result<_, _>>()?;
    let limit = limit.clamp(1, MAX_PAGE) as usize;
    let before = before.map(batch_id);
    let mut rows = state
        .batches_page(before, &kinds, &[], limit + 1)
        .map_err(failed)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = more
        .then(|| rows.last().and_then(|s| u32::try_from(s.batch.id.0).ok()))
        .flatten();
    Ok(HistoryPage {
        batches: rows.iter().map(batch_view).collect(),
        next,
    })
}

pub fn entries(state: &StateDb, batch: u32) -> Result<Vec<HistoryEntry>, Coded> {
    let rows = state.entries(batch_id(batch)).map_err(failed)?;
    Ok(rows.iter().filter_map(entry_view).collect())
}

/// The batches a crash interrupted, newest first: the recovery banner's.
pub fn interrupted(state: &StateDb) -> Result<Vec<HistoryBatch>, Coded> {
    let rows = state
        .batches_page(None, &[], &[BatchStatus::Interrupted], MAX_PAGE as usize)
        .map_err(failed)?;
    Ok(rows.iter().map(batch_view).collect())
}

fn failed(e: kipple_index::StateError) -> Coded {
    tracing::error!(error = %e, "state.db failed");
    Coded::new("history_failed")
}

fn executor_coded(error: &ExecutorError) -> Coded {
    Coded::new(match error {
        ExecutorError::Expired => "plan_expired",
        ExecutorError::NotResumable => "batch_not_resumable",
        ExecutorError::NotUndoable => "batch_not_undoable",
        ExecutorError::NeedsConfirmation { .. } => "plan_needs_confirmation",
        ExecutorError::PolicyExceeded { .. } => "plan_policy_exceeded",
        ExecutorError::State(e) => {
            tracing::error!(error = %e, "state.db failed");
            "state_failed"
        }
        ExecutorError::Crashed => "state_failed",
    })
}

/// The paths a batch acted on: where its Locations need a new scan after it is put back.
fn batch_paths(state: &StateDb, batch: BatchId) -> Vec<PathBuf> {
    state
        .entries(batch)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|e| [e.src_path, e.dst_path])
        .flatten()
        .collect()
}

fn undo_view(state: &StateDb, of: BatchId, report: &UndoReport) -> UndoReportView {
    let entries = state.entries(of).unwrap_or_default();
    let name = |seq: usize| {
        entries
            .iter()
            .find(|e| e.seq == seq)
            .and_then(|e| e.src_path.as_deref())
            .map(name_of)
            .unwrap_or_default()
    };
    UndoReportView {
        report: report_view(&report.batch),
        skipped: report
            .skipped
            .iter()
            .map(|skip| UndoSkipView {
                operation: u32::try_from(skip.seq).unwrap_or(u32::MAX),
                code: skip.reason.code().to_owned(),
                name: name(skip.seq),
            })
            .collect(),
        changed: report.warnings.iter().filter(|w| w.content_changed).count() as f64,
    }
}

/// How an Undo, Resume or rollback is run: the user already saw and accepted these files, so
/// no size limit asks again; nothing is ever deleted for good without a new consent.
fn request() -> ApplyRequest {
    ApplyRequest::manual()
}

impl PlansState {
    /// At startup, before the first apply: marks every batch a crash left `running` as
    /// `interrupted` and settles its operations by file identity (K-4.7). Changes `state.db`
    /// only. Returns how many batches it found.
    pub fn reconcile(&self, dirs: &dyn Directories) -> Result<usize, Coded> {
        let mut db = self.db()?;
        let now = Timestamp::from_system_time(std::time::SystemTime::now());
        reconcile_interrupted(&mut db, &*self.machine.volumes, dirs, now)
            .map(|found| found.len())
            .map_err(failed)
    }

    fn run<T>(
        &self,
        locations: &[Location],
        on_progress: impl FnMut(BatchProgress),
        work: impl FnOnce(&mut Executor<'_>) -> Result<T, ExecutorError>,
    ) -> Result<T, Coded> {
        self.run_with(self.facts(locations)?, on_progress, work)
    }

    fn run_with<T>(
        &self,
        facts: PlatformFacts<'_>,
        on_progress: impl FnMut(BatchProgress),
        work: impl FnOnce(&mut Executor<'_>) -> Result<T, ExecutorError>,
    ) -> Result<T, Coded> {
        let mut db = self.db()?;
        let m = &self.machine;
        let mut on_progress = on_progress;
        let mut executor = Executor::new(&mut db, &facts, &*m.volumes, &*m.files, &*m.trash)
            // No Permissions port yet (K-4.5 note).
            .with_controlled_folder_access(false)
            .on_event(move |e| on_progress(progress_event(&e)));
        work(&mut executor).map_err(|e| executor_coded(&e))
    }

    /// Undoes a finished batch: all of it (`operations: None`) or the operations picked.
    pub fn undo(
        &self,
        batch: u32,
        operations: Option<&[u32]>,
        locations: &[Location],
        on_progress: impl FnMut(BatchProgress),
    ) -> Result<(UndoReportView, Vec<PathBuf>), Coded> {
        let batch = batch_id(batch);
        let picked: Option<Vec<usize>> = match operations {
            Some(ops) if ops.is_empty() || ops.len() > MAX_PICKED => {
                return Err(Coded::new("undo_nothing_picked"));
            }
            Some(ops) => Some(ops.iter().map(|&op| op as usize).collect()),
            None => None,
        };
        let select = picked.as_deref().map_or(Select::Batch, Select::Operations);
        let report = self.run(locations, on_progress, |ex| {
            ex.undo(batch, select, &request())
        })?;
        let db = self.db()?;
        Ok((undo_view(&db, batch, &report), batch_paths(&db, batch)))
    }

    /// Runs what an interrupted batch didn't get to, from the plan it was made from.
    pub fn resume(
        &self,
        batch: u32,
        locations: &[Location],
        on_progress: impl FnMut(BatchProgress),
    ) -> Result<(BatchReportView, Vec<PathBuf>), Coded> {
        let batch = batch_id(batch);
        let plan = {
            let mut db = self.db()?;
            let row = db
                .batch(batch)
                .map_err(failed)?
                .ok_or_else(|| Coded::new("batch_not_found"))?;
            // A finished batch's plan is closed: say what is wrong with the batch, not the plan.
            let id = row
                .plan_id
                .filter(|_| row.status == BatchStatus::Interrupted)
                .ok_or_else(|| Coded::new("batch_not_resumable"))?;
            PlanStore::new(&mut db)
                .get(&PlanId(id))
                .map_err(|e| Coded::new(e.code()))?
                .plan
        };
        // The same rules as when it was applied: a cache whose app runs by now stays.
        let reach = self.reach(&plan.operations, locations)?;
        let facts = self.facts_with(&reach.locations, &reach.protected)?;
        let report = self.run_with(facts, on_progress, |ex| ex.resume(batch, &plan, &request()))?;
        let db = self.db()?;
        Ok((report_view(&report), batch_paths(&db, batch)))
    }

    /// Puts back what an interrupted batch did.
    pub fn rollback(
        &self,
        batch: u32,
        locations: &[Location],
        on_progress: impl FnMut(BatchProgress),
    ) -> Result<(UndoReportView, Vec<PathBuf>), Coded> {
        let batch = batch_id(batch);
        let report = self.run(locations, on_progress, |ex| ex.rollback(batch, &request()))?;
        let db = self.db()?;
        Ok((undo_view(&db, batch, &report), batch_paths(&db, batch)))
    }
}

/// Runs `work` off the main thread with the Locations and a progress sender, then queues a
/// scan of the Locations it touched.
async fn put_back<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(
        &PlansState,
        &[Location],
        &dyn Fn(BatchProgress),
    ) -> Result<(T, Vec<PathBuf>), Coded>
    + Send
    + 'static,
) -> Result<T, Coded> {
    blocking(move || {
        let locations = app.state::<LocationsState>().locations();
        let emitter = app.clone();
        let emit = move |progress: BatchProgress| {
            let _ = progress.emit(&emitter);
        };
        let (out, paths) = work(&app.state::<PlansState>(), &locations, &emit)?;
        rescan_paths(&app, &locations, paths);
        Ok(out)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn history_list(
    app: AppHandle,
    before: Option<u32>,
    sources: Vec<String>,
    limit: u32,
) -> Result<HistoryPage, Coded> {
    blocking(move || list(&app.state::<PlansState>().db()?, before, &sources, limit)).await
}

#[tauri::command]
#[specta::specta]
pub async fn history_entries(app: AppHandle, batch_id: u32) -> Result<Vec<HistoryEntry>, Coded> {
    blocking(move || entries(&app.state::<PlansState>().db()?, batch_id)).await
}

/// Undoes a batch, or the operations of it the user picked (`operations`).
#[tauri::command]
#[specta::specta]
pub async fn history_undo(
    app: AppHandle,
    batch_id: u32,
    operations: Option<Vec<u32>>,
) -> Result<UndoReportView, Coded> {
    put_back(app, move |plans, locations, emit| {
        plans.undo(batch_id, operations.as_deref(), locations, emit)
    })
    .await
}

/// The batches a crash interrupted (the recovery banner).
#[tauri::command]
#[specta::specta]
pub async fn recovery_list(app: AppHandle) -> Result<Vec<HistoryBatch>, Coded> {
    blocking(move || interrupted(&app.state::<PlansState>().db()?)).await
}

#[tauri::command]
#[specta::specta]
pub async fn recovery_resume(app: AppHandle, batch_id: u32) -> Result<BatchReportView, Coded> {
    put_back(app, move |plans, locations, emit| {
        plans.resume(batch_id, locations, emit)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn recovery_rollback(app: AppHandle, batch_id: u32) -> Result<UndoReportView, Coded> {
    put_back(app, move |plans, locations, emit| {
        plans.rollback(batch_id, locations, emit)
    })
    .await
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make and change real files
mod tests {
    use kipple_core::plan::{OpKind, Operation};
    use kipple_index::{NewBatch, NewEntry};

    use super::*;
    use crate::plans::ConsentChoice;
    use crate::plans::tests::fixture;

    fn seed(db: &mut StateDb, kind: PlanKind, at_ms: i64) {
        let batch = NewBatch {
            plan_id: None,
            source_kind: kind,
            source_ref: Some("7".into()),
            created_at: Timestamp(at_ms * 1_000_000),
            op_count: 2,
            bytes: 10,
        };
        let entry = |seq, step: &str, op| NewEntry {
            seq,
            op_kind: op,
            step: step.into(),
            src_path: Some(PathBuf::from(format!("/home/zoe/Downloads/f{seq}.txt"))),
            dst_path: Some(PathBuf::from(format!("/home/zoe/Archive/g{seq}.txt"))),
            tmp_path: None,
            identity_json: None,
            content_json: None,
        };
        db.begin_batch(
            &batch,
            &[
                entry(0, "", OpKind::Move),
                entry(1, "to_temp", OpKind::Rename),
                entry(1, "to_final", OpKind::Rename),
            ],
        )
        .unwrap();
    }

    #[test]
    fn a_page_carries_codes_milliseconds_and_a_next_cursor() {
        let mut db = StateDb::open_in_memory().unwrap();
        for ms in [1_000, 2_000, 3_000] {
            seed(&mut db, PlanKind::Cleanup, ms);
        }
        seed(&mut db, PlanKind::Undo, 4_000);
        let first = list(&db, None, &[], 2).unwrap();
        assert_eq!(first.batches.len(), 2);
        assert_eq!(first.batches[0].source, "undo");
        assert_eq!(first.batches[0].undoes, Some(7.0));
        assert_eq!(first.batches[1].undoes, None, "only an Undo undoes");
        assert_eq!(first.batches[0].created_at, 4_000.0);
        assert_eq!(first.batches[0].status, "running");
        assert_eq!(first.batches[0].pending, 2.0, "counted by operation");
        let second = list(&db, first.next, &[], 2).unwrap();
        assert_eq!(second.batches.len(), 2);
        assert_eq!(second.next, None);
        let only = list(&db, None, &["cleanup".into()], 10).unwrap();
        assert_eq!(only.batches.len(), 3);
        assert_eq!(
            list(&db, None, &["nonsense".into()], 10).unwrap_err().code,
            "history_bad_filter"
        );
    }

    #[test]
    fn a_tidy_counts_the_files_it_moved_not_the_folders_it_made() {
        let f = fixture(&["a.txt", "b.txt"]);
        let items: Vec<_> = crate::item_access::checked_items(&f.browse, &f.locations, &f.ids)
            .unwrap()
            .into_iter()
            .map(|(_, item)| item.unwrap())
            .collect();
        let folder = f.root.join("Documents");
        let mut ops = vec![Operation::CreateDir {
            path: folder.clone(),
        }];
        ops.extend(kipple_engine::plans::move_operations(&items, &folder));
        let view = f
            .plans
            .build(PlanKind::Tidy, ops, &f.locations, Vec::new())
            .unwrap();
        let (report, _) = f
            .plans
            .apply(
                &view.id,
                &[],
                &ConsentChoice::default(),
                &f.locations,
                |_| {},
            )
            .unwrap();
        assert_eq!((report.ops_total, report.done), (2.0, 2.0));
        let page = list(&f.plans.db().unwrap(), None, &[], 10).unwrap();
        let batch = &page.batches[0];
        assert_eq!((batch.op_count, batch.done, batch.pending), (2.0, 2.0, 0.0));
    }

    #[test]
    fn entries_show_names_never_folders_and_hide_the_temporary_step() {
        let mut db = StateDb::open_in_memory().unwrap();
        seed(&mut db, PlanKind::Cleanup, 1);
        let rows = entries(&db, 1).unwrap();
        assert_eq!(rows.len(), 2, "to_temp is not shown");
        assert_eq!(rows[0].name, "f0.txt");
        assert_eq!(rows[0].new_name.as_deref(), Some("g0.txt"));
        assert_eq!(rows[1].operation, 1);
        let text = format!("{rows:?}");
        assert!(!text.contains("zoe") && !text.contains("Downloads"));
    }

    fn trash_all(f: &crate::plans::tests::Fixture, ids: &[u32]) -> u32 {
        let view = f.plans.trash(&f.browse, &f.locations, ids).unwrap();
        let (report, _) = f
            .plans
            .apply(
                &view.id,
                &[],
                &ConsentChoice::default(),
                &f.locations,
                |_| {},
            )
            .unwrap();
        report.batch_id as u32
    }

    #[test]
    fn undo_puts_a_whole_batch_back_and_reports_progress() {
        let f = fixture(&["a.txt", "b.txt"]);
        let batch = trash_all(&f, &f.ids);
        assert!(!f.root.join("a.txt").exists());
        let mut events = Vec::new();
        let (view, paths) = f
            .plans
            .undo(batch, None, &f.locations, |e| events.push(e))
            .unwrap();
        assert_eq!(
            (view.report.done, view.report.status.as_str()),
            (2.0, "completed")
        );
        assert!(view.skipped.is_empty());
        assert!(f.root.join("a.txt").exists() && f.root.join("b.txt").exists());
        assert!(events.last().is_some_and(|e| e.finished));
        assert!(paths.iter().any(|p| p.ends_with("a.txt")));

        let db = f.plans.db().unwrap();
        let page = list(&db, None, &["undo".into()], 10).unwrap();
        assert_eq!(page.batches[0].undoes, Some(f64::from(batch)));
    }

    #[test]
    fn undo_of_one_entry_leaves_the_others_and_names_what_it_skipped() {
        let f = fixture(&["a.txt", "b.txt"]);
        let batch = trash_all(&f, &f.ids);
        let (one, _) = f
            .plans
            .undo(batch, Some(&[1]), &f.locations, |_| {})
            .unwrap();
        assert_eq!(one.report.done, 1.0);
        assert!(!f.root.join("a.txt").exists() && f.root.join("b.txt").exists());

        // b.txt is back already: a second Undo of the batch skips it, by name, and restores a.
        std::fs::write(f.root.join("b.txt"), "edited").unwrap();
        let (all, _) = f.plans.undo(batch, None, &f.locations, |_| {}).unwrap();
        assert!(f.root.join("a.txt").exists());
        assert!(all.skipped.iter().all(|s| s.name == "b.txt"), "{all:?}");

        let none = f.plans.undo(batch, Some(&[]), &f.locations, |_| {});
        assert_eq!(none.unwrap_err().code, "undo_nothing_picked");
        let unknown = f.plans.undo(999, None, &f.locations, |_| {});
        assert_eq!(unknown.unwrap_err().code, "batch_not_undoable");
    }

    #[test]
    fn only_interrupted_batches_are_listed_resumed_or_rolled_back() {
        let f = fixture(&["a.txt", "b.txt"]);
        let batch = trash_all(&f, &f.ids[..1]);
        let db = f.plans.db().unwrap();
        assert!(interrupted(&db).unwrap().is_empty());
        for result in [
            f.plans.resume(batch, &f.locations, |_| {}).map(|_| ()),
            f.plans.rollback(batch, &f.locations, |_| {}).map(|_| ()),
        ] {
            assert_eq!(result.unwrap_err().code, "batch_not_resumable");
        }
        assert_eq!(
            f.plans.resume(42, &f.locations, |_| {}).unwrap_err().code,
            "batch_not_found"
        );
    }

    /// A crash halfway: the batch is left `running` with an operation not started. Startup
    /// reconciles it to `interrupted`; then Resume runs the rest, or Roll back undoes the rest.
    fn crashed(f: &crate::plans::tests::Fixture) -> u32 {
        let view = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap();
        let mut db = f.plans.db().unwrap();
        let plan = PlanStore::new(&mut db)
            .get(&PlanId(view.id.clone()))
            .unwrap()
            .plan;
        // Claim it as an apply would, then crash after the first operation.
        let body = kipple_index::PlanBody::of(&db.plan(&view.id).unwrap().unwrap());
        assert!(db.claim_plan(&view.id, &body).unwrap());
        let facts = f.plans.facts(&f.locations).unwrap();
        let m = &f.plans.machine;
        use kipple_engine::executor::{Fault, FaultPoint, Phase};
        let faults = |p: &FaultPoint| {
            if p.seq == 1 && p.phase == Phase::Before {
                Fault::Crash
            } else {
                Fault::None
            }
        };
        let crash = Executor::new(&mut db, &facts, &*m.volumes, &*m.files, &*m.trash)
            .with_faults(&faults)
            .apply(&plan, &request());
        assert!(matches!(crash, Err(ExecutorError::Crashed)));
        assert_eq!(
            f.plans
                .reconcile(&kipple_platform::NativeDirectories)
                .unwrap(),
            1
        );
        let listed = interrupted(&f.plans.db().unwrap()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].done, listed[0].pending), (1.0, 1.0));
        listed[0].id as u32
    }

    #[test]
    fn an_interrupted_batch_is_resumed_from_its_plan() {
        let f = fixture(&["a.txt", "b.txt"]);
        let batch = crashed(&f);
        let (report, _) = f.plans.resume(batch, &f.locations, |_| {}).unwrap();
        assert_eq!(report.status, "completed");
        assert!(!f.root.join("a.txt").exists() && !f.root.join("b.txt").exists());
        assert!(interrupted(&f.plans.db().unwrap()).unwrap().is_empty());
    }

    #[test]
    fn an_interrupted_batch_is_rolled_back() {
        let f = fixture(&["a.txt", "b.txt"]);
        let batch = crashed(&f);
        let (view, _) = f.plans.rollback(batch, &f.locations, |_| {}).unwrap();
        assert_eq!(view.report.done, 1.0);
        assert!(f.root.join("a.txt").exists() && f.root.join("b.txt").exists());
        let db = f.plans.db().unwrap();
        assert!(interrupted(&db).unwrap().is_empty());
        let page = list(&db, None, &["cleanup".into()], 10).unwrap();
        assert_eq!(page.batches[0].status, "rolled_back");
    }
}
