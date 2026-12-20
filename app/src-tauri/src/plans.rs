// SPDX-License-Identifier: GPL-3.0-or-later
//! Plans (K-4.4): `plans_trash`, `plans_get`, `plans_discard` and `plans_apply`, and the
//! `BatchProgress` event. A plan never leaves Rust: the UI gets a summary (names, sizes, issue
//! codes) and an opaque plan token, and sends back that token, Item IDs, conflict resolutions
//! and the user's consent, never a path (ADR-0007). The plan store, the Validator and the
//! Executor are in `kipple-engine`; this is the wiring.
//!
//! **For later planners** (rename K-6.2, move K-7.1, tidy, rules): turn Item IDs into Items with
//! [`checked_item`], make the operations, and call [`PlansState::build`] with a [`PlanKind`]. The
//! summary, apply, resolutions, consent, progress events and expiry come with it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kipple_core::journal::ErrorCode;
use kipple_core::location::Location;
use kipple_core::plan::{ConflictResolution, Issue, IssueParam, Operation, Plan, PlanId, PlanKind};
use kipple_engine::executor::{ApplyEvent, BatchReport};
use kipple_engine::plans::{
    ApplyPorts, Consent, PlanError, PlanStore, Resolutions, retry_operations, skipped_report,
    trash_operations,
};
use kipple_engine::platform_facts::{PlatformFacts, Ports};
use kipple_index::{BatchId, StateDb};
use kipple_platform::{
    FileOps, NativeFileOps, NativePlaceholders, NativeSyncRoots, NativeTrash, NativeVolumes, Os,
    Placeholders, PortError, ProtectedPaths, SyncRoots, Trash, Volumes,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::ipc::{Coded, Param};
use crate::item_access::checked_items;
use crate::items::Browse;
use crate::locations::LocationsState;

/// The most Items one plan is made of. A plan is held in memory and shown in a list.
pub const MAX_ITEMS: usize = 100_000;

/// The most answers to conflicts one apply carries (a plan has no more operations than items).
const MAX_RESOLUTIONS: usize = MAX_ITEMS;

/// What the UI sees of an Operation: which one, on what, for how big. Names only, never a path.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct OperationView {
    pub index: u32,
    /// `move`, `rename`, `trash`, `create_dir` or `remove_empty_dir`.
    pub op: String,
    /// The file name of what the operation acts on (or creates).
    pub name: String,
    /// In bytes (`f64`: specta has no 64-bit integers). Zero for folders.
    pub size: f64,
    /// The name it ends up with, for a move or rename.
    pub new_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct IssueView {
    /// The operation's index; `None` for a notice about the whole plan.
    pub operation: Option<u32>,
    /// `issue.<code>` in `locales/`.
    pub code: String,
    /// `info`, `warning` or `blocking`.
    pub severity: String,
    pub params: BTreeMap<String, Param>,
}

/// An Item left out of a plan, and why (`item_offline`, `item_missing`…).
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SkippedItem {
    pub item_id: u32,
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct PlanView {
    /// An opaque token. Send it back to `plans_get`, `plans_apply` or `plans_discard`.
    pub id: String,
    /// `cleanup`, `rename`, `move`…
    pub kind: String,
    /// Milliseconds since the epoch: after this the plan can't be applied.
    pub expires_at: f64,
    pub operations: Vec<OperationView>,
    pub issues: Vec<IssueView>,
    pub skipped: Vec<SkippedItem>,
    /// What the operations act on, in bytes.
    pub bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ErrorCount {
    /// `apply.error.<code>` in `locales/`.
    pub code: String,
    pub count: f64,
}

/// How a batch ended, counted by operation.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct BatchReportView {
    pub batch_id: f64,
    /// `completed` or `partial`.
    pub status: String,
    pub ops_total: f64,
    pub done: f64,
    pub skipped: f64,
    pub failed: f64,
    /// Trashed, but where is unknown: Finder or Explorer's Put Back is the way.
    pub unknown: f64,
    pub bytes_done: f64,
    pub errors: Vec<ErrorCount>,
}

/// One answer to a conflict: for one operation, or for all of them (`operation: None`).
#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
pub struct ResolutionChoice {
    pub operation: Option<u32>,
    /// `keep_both`, `replace` or `skip`.
    pub resolution: String,
}

/// What the user agreed to. The numbers are what they typed, checked in Rust.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Type)]
pub struct ConsentChoice {
    /// Yes to a plan bigger than the apply policy allows.
    pub confirmed: bool,
    /// The N of "delete N permanently" for volumes without a Trash.
    pub delete_permanently: Option<u32>,
}

/// One operation a batch didn't do.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SkippedEntryView {
    /// The operation's index in the plan that ran.
    pub operation: u32,
    pub op: String,
    /// `skipped` or `failed`.
    pub status: String,
    /// The file name, never the path.
    pub name: String,
}

/// The operations of a batch that were skipped or failed for one reason.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SkippedGroupView {
    /// `apply.error.<code>` in `locales/`.
    pub code: String,
    /// Trying again can help (the file was in use, a conflict was settled, the disk was full).
    pub retryable: bool,
    pub entries: Vec<SkippedEntryView>,
}

/// Sent while a plan is applied, at most 10 times a second, and once more when it ends.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct BatchProgress {
    pub batch_id: f64,
    pub ops_done: f64,
    pub ops_total: f64,
    pub bytes_done: f64,
    pub bytes_total: f64,
    /// The last event of the batch.
    pub finished: bool,
}

fn f(n: usize) -> f64 {
    n as f64
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn operation_view(index: usize, operation: &Operation) -> OperationView {
    let (name, new_name) = match operation {
        Operation::Move { from, to } => (name_of(from.path()), Some(name_of(to))),
        Operation::Rename { from, new_name } => (name_of(from.path()), Some(new_name.clone())),
        Operation::Trash { target } => (name_of(target.path()), None),
        Operation::CreateDir { path } | Operation::RemoveEmptyDir { path } => (name_of(path), None),
    };
    OperationView {
        index: u32::try_from(index).unwrap_or(u32::MAX),
        op: operation.kind().code().to_string(),
        name,
        size: operation
            .source()
            .filter(|s| s.kind != kipple_core::item::ItemKind::Dir)
            .map_or(0.0, |s| s.content.size as f64),
        new_name,
    }
}

fn issue_view(issue: &Issue) -> IssueView {
    IssueView {
        operation: issue
            .operation
            .map(|i| u32::try_from(i).unwrap_or(u32::MAX)),
        code: issue.code().to_string(),
        severity: issue.severity().code().to_string(),
        params: issue
            .params()
            .into_iter()
            .map(|(key, value)| {
                let value = match value {
                    IssueParam::Text(t) => Param::Text(t),
                    IssueParam::Number(n) => Param::Number(n as f64),
                    IssueParam::Bool(b) => Param::Bool(b),
                };
                (key.to_string(), value)
            })
            .collect(),
    }
}

fn plan_view(plan: &Plan, skipped: Vec<SkippedItem>) -> PlanView {
    PlanView {
        id: plan.id.0.clone(),
        kind: plan.kind.code().to_string(),
        expires_at: plan.expires_at.0 as f64 / 1_000_000.0,
        operations: plan
            .operations
            .iter()
            .enumerate()
            .map(|(i, op)| operation_view(i, op))
            .collect(),
        issues: plan.issues.iter().map(issue_view).collect(),
        skipped,
        bytes: plan
            .operations
            .iter()
            .filter_map(Operation::source)
            .filter(|s| s.kind != kipple_core::item::ItemKind::Dir)
            .map(|s| s.content.size as f64)
            .sum(),
    }
}

fn report_view(report: &BatchReport) -> BatchReportView {
    BatchReportView {
        batch_id: report.batch.0 as f64,
        status: report.status.code().to_string(),
        ops_total: f(report.ops_total),
        done: f(report.done),
        skipped: f(report.skipped),
        failed: f(report.failed),
        unknown: f(report.unknown),
        bytes_done: report.bytes_done as f64,
        errors: report
            .errors
            .iter()
            .map(|(code, count): &(ErrorCode, usize)| ErrorCount {
                code: code.code().to_string(),
                count: f(*count),
            })
            .collect(),
    }
}

fn progress_event(event: &ApplyEvent) -> BatchProgress {
    match event {
        ApplyEvent::Progress(p) => BatchProgress {
            batch_id: p.batch.0 as f64,
            ops_done: f(p.ops_done),
            ops_total: f(p.ops_total),
            bytes_done: p.bytes_done as f64,
            bytes_total: p.bytes_total as f64,
            finished: false,
        },
        ApplyEvent::Finished(r) => BatchProgress {
            batch_id: r.batch.0 as f64,
            ops_done: f(r.done + r.skipped + r.failed + r.unknown),
            ops_total: f(r.ops_total),
            bytes_done: r.bytes_done as f64,
            bytes_total: r.bytes_done as f64,
            finished: true,
        },
    }
}

/// Plan errors as the UI sees them: a code, and the numbers a confirmation dialog needs.
fn coded(error: &PlanError) -> Coded {
    if let PlanError::State(e) = error {
        tracing::error!(error = %e, "state.db failed");
    }
    let mut out = Coded::new(error.code());
    if let PlanError::NeedsConfirmation { ops, bytes } | PlanError::PolicyExceeded { ops, bytes } =
        error
    {
        out.params.insert("ops".into(), Param::Number(f(*ops)));
        out.params
            .insert("bytes".into(), Param::Number(*bytes as f64));
    }
    out
}

fn parse_resolutions(choices: &[ResolutionChoice]) -> Result<Resolutions, Coded> {
    if choices.len() > MAX_RESOLUTIONS {
        return Err(Coded::new("resolution_invalid"));
    }
    let mut resolutions = Resolutions::default();
    for choice in choices {
        let resolution = ConflictResolution::from_code(&choice.resolution)
            .ok_or_else(|| Coded::new("resolution_invalid"))?;
        match choice.operation {
            Some(index) => {
                resolutions.by_operation.insert(index as usize, resolution);
            }
            None => resolutions.default = Some(resolution),
        }
    }
    Ok(resolutions)
}

/// The ports plans read and act through: the real ones in the app, fakes in tests.
pub struct Machine {
    pub os: Os,
    pub protected: ProtectedPaths,
    pub volumes: Box<dyn Volumes>,
    pub files: Box<dyn FileOps>,
    pub placeholders: Box<dyn Placeholders>,
    pub sync_roots: Box<dyn SyncRoots>,
    pub trash: Box<dyn Trash>,
}

pub struct PlansState {
    /// `state.db`. Each call opens its own connection: an apply must not hold up `plans_get`.
    state: PathBuf,
    machine: Machine,
}

impl std::fmt::Debug for PlansState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlansState").finish_non_exhaustive()
    }
}

impl PlansState {
    pub fn from_app(
        app: &AppHandle,
        locations: &LocationsState,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let home = app.path().home_dir()?;
        let state = locations.index_path().with_file_name("state.db");
        // Open (and migrate) it now, so a problem shows at start and not at the first apply.
        StateDb::open(&state)?;
        Ok(Self::new(
            state,
            Machine {
                os: Os::current(),
                protected: locations.protected().clone(),
                volumes: Box::new(NativeVolumes::new(home.clone())),
                files: Box::new(NativeFileOps),
                placeholders: Box::new(NativePlaceholders),
                sync_roots: Box::new(NativeSyncRoots::new(home.clone())),
                trash: Box::new(NativeTrash::new(home)),
            },
        ))
    }

    pub fn new(state: PathBuf, machine: Machine) -> Self {
        Self { state, machine }
    }

    fn db(&self) -> Result<StateDb, Coded> {
        StateDb::open(&self.state).map_err(|e| {
            tracing::error!(error = %e, "can't open state.db");
            Coded::new("state_unavailable")
        })
    }

    /// The machine as the Validator sees it. A sync-root list that can't be read refuses the
    /// plan: "no sync roots" would silently hide that changes reach the user's other devices.
    fn facts<'a>(&'a self, locations: &[Location]) -> Result<PlatformFacts<'a>, Coded> {
        let m = &self.machine;
        let sync_roots = match m.sync_roots.sync_roots() {
            Ok(roots) => roots,
            // This OS has no cloud clients to ask about (Linux).
            Err(PortError::Unsupported) => Vec::new(),
            Err(PortError::Io(e)) => {
                tracing::warn!(error = %e, "couldn't read the cloud sync folders");
                return Err(Coded::new("sync_roots_unavailable"));
            }
        };
        Ok(PlatformFacts::new(
            m.os,
            Ports {
                volumes: &*m.volumes,
                files: &*m.files,
                placeholders: &*m.placeholders,
                trash: &*m.trash,
                protected: &m.protected,
            },
            locations.to_vec(),
            sync_roots,
        ))
    }

    /// What the volume under `path` demands of names (tidy builds folder names with it).
    pub fn volume_view(&self, path: &Path) -> kipple_engine::validator::VolumeView {
        self.machine.volumes.volume_of(path).map_or_else(
            |_| kipple_engine::validator::VolumeView::unknown(),
            |v| kipple_engine::validator::VolumeView::from_volume(&v, self.machine.os),
        )
    }

    /// Whether Kipple never changes `path` (system folders, app internals).
    pub fn is_protected(&self, path: &Path) -> bool {
        self.machine.protected.is_protected(path)
    }

    /// Makes, validates and stores a plan of `operations`: what every planner calls.
    pub fn build(
        &self,
        kind: PlanKind,
        operations: Vec<Operation>,
        locations: &[Location],
        skipped: Vec<SkippedItem>,
    ) -> Result<PlanView, Coded> {
        let mut db = self.db()?;
        let facts = self.facts(locations)?;
        let plan = PlanStore::new(&mut db)
            .build(kind, operations, &facts)
            .map_err(|e| coded(&e))?;
        Ok(plan_view(&plan, skipped))
    }

    /// A cleanup plan: the Items to the Trash. An Item that can't be acted on (offline, gone) is
    /// left out and reported in `skipped`.
    pub fn trash(
        &self,
        browse: &Browse,
        locations: &[Location],
        item_ids: &[u32],
    ) -> Result<PlanView, Coded> {
        if item_ids.len() > MAX_ITEMS {
            return Err(Coded::new("too_many_items"));
        }
        let mut items = Vec::new();
        let mut skipped = Vec::new();
        for (id, checked) in checked_items(browse, locations, item_ids)? {
            match checked {
                Ok(item) => items.push(item),
                Err(e) => skipped.push(SkippedItem {
                    item_id: id,
                    code: e.code,
                }),
            }
        }
        if items.is_empty() {
            return Err(Coded::new("plan_empty"));
        }
        self.build(
            PlanKind::Cleanup,
            trash_operations(&items),
            locations,
            skipped,
        )
    }

    pub fn get(&self, id: &str) -> Result<PlanView, Coded> {
        let mut db = self.db()?;
        let stored = PlanStore::new(&mut db)
            .get(&PlanId(id.to_string()))
            .map_err(|e| coded(&e))?;
        Ok(plan_view(&stored.plan, Vec::new()))
    }

    pub fn discard(&self, id: &str) -> Result<(), Coded> {
        let mut db = self.db()?;
        PlanStore::new(&mut db)
            .discard(&PlanId(id.to_string()))
            .map_err(|e| coded(&e))
    }

    /// What a batch skipped or failed, grouped by reason (the "12 files skipped" report).
    pub fn skipped(&self, batch_id: u32) -> Result<Vec<SkippedGroupView>, Coded> {
        let db = self.db()?;
        let groups =
            skipped_report(&db, BatchId(i64::from(batch_id))).map_err(|e| coded(&e.into()))?;
        Ok(groups
            .into_iter()
            .map(|group| SkippedGroupView {
                code: group.code.code().to_string(),
                retryable: group.retryable,
                entries: group
                    .entries
                    .into_iter()
                    .map(|e| SkippedEntryView {
                        operation: u32::try_from(e.seq).unwrap_or(u32::MAX),
                        op: e.op.code().to_string(),
                        status: e.status.code().to_string(),
                        name: name_of(&e.path),
                    })
                    .collect(),
            })
            .collect())
    }

    /// A plan of what a batch skipped or failed for a reason that can pass. `plan_empty` when
    /// there is nothing to try again.
    pub fn retry(&self, batch_id: u32, locations: &[Location]) -> Result<PlanView, Coded> {
        let operations = {
            let db = self.db()?;
            retry_operations(&db, BatchId(i64::from(batch_id)), &*self.machine.files)
                .map_err(|e| coded(&e.into()))?
        };
        self.build(PlanKind::Retry, operations, locations, Vec::new())
    }

    /// Applies a plan. Runs the Executor on the calling thread: call it off the main thread.
    pub fn apply(
        &self,
        id: &str,
        choices: &[ResolutionChoice],
        consent: &ConsentChoice,
        locations: &[Location],
        mut on_progress: impl FnMut(BatchProgress),
    ) -> Result<(BatchReportView, Plan), Coded> {
        let resolutions = parse_resolutions(choices)?;
        let consent = Consent {
            confirmed: consent.confirmed,
            delete_permanently: consent.delete_permanently.map(|n| n as usize),
        };
        let mut db = self.db()?;
        let facts = self.facts(locations)?;
        let m = &self.machine;
        let ports = ApplyPorts {
            facts: &facts,
            volumes: &*m.volumes,
            files: &*m.files,
            trash: &*m.trash,
            // No Permissions port yet (K-4.5 note): a refused write is reported as `io`.
            controlled_folder_access: false,
        };
        let mut store = PlanStore::new(&mut db);
        let report = store
            .apply(&PlanId(id.to_string()), &resolutions, consent, ports, |e| {
                on_progress(progress_event(&e));
            })
            .map_err(|e| coded(&e))?;
        // What ran is the stored plan (resolutions applied).
        let plan = store
            .get(&PlanId(id.to_string()))
            .map(|stored| stored.plan)
            .map_err(|e| coded(&e))?;
        Ok((report_view(&report), plan))
    }
}

/// Makes a cleanup plan that moves the Items to the Trash.
#[tauri::command]
#[specta::specta]
pub async fn plans_trash(app: AppHandle, item_ids: Vec<u32>) -> Result<PlanView, Coded> {
    blocking(move || {
        let locations = app.state::<LocationsState>().locations();
        app.state::<PlansState>()
            .trash(&app.state::<Browse>(), &locations, &item_ids)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn plans_get(app: AppHandle, plan_id: String) -> Result<PlanView, Coded> {
    blocking(move || app.state::<PlansState>().get(&plan_id)).await
}

#[tauri::command]
#[specta::specta]
pub async fn plans_discard(app: AppHandle, plan_id: String) -> Result<(), Coded> {
    blocking(move || app.state::<PlansState>().discard(&plan_id)).await
}

/// A plan to try again what a batch skipped or failed.
#[tauri::command]
#[specta::specta]
pub async fn plans_retry(app: AppHandle, batch_id: u32) -> Result<PlanView, Coded> {
    blocking(move || {
        let locations = app.state::<LocationsState>().locations();
        app.state::<PlansState>().retry(batch_id, &locations)
    })
    .await
}

/// What a batch skipped or failed, grouped by reason.
#[tauri::command]
#[specta::specta]
pub async fn batches_skipped(
    app: AppHandle,
    batch_id: u32,
) -> Result<Vec<SkippedGroupView>, Coded> {
    blocking(move || app.state::<PlansState>().skipped(batch_id)).await
}

/// Applies a plan off the main thread, sending `BatchProgress` as it goes. Afterwards the
/// Locations it touched are rescanned, so Browse shows what happened.
#[tauri::command]
#[specta::specta]
pub async fn plans_apply(
    app: AppHandle,
    plan_id: String,
    resolutions: Vec<ResolutionChoice>,
    consent: Option<ConsentChoice>,
) -> Result<BatchReportView, Coded> {
    blocking(move || {
        let locations = app.state::<LocationsState>().locations();
        let emitter = app.clone();
        let (report, plan) = app.state::<PlansState>().apply(
            &plan_id,
            &resolutions,
            &consent.unwrap_or_default(),
            &locations,
            move |progress| {
                let _ = progress.emit(&emitter);
            },
        )?;
        rescan_touched(&app, &locations, &plan);
        Ok(report)
    })
    .await
}

/// Queues a scan of every Location a plan acted in. The index is a cache of the disk.
fn rescan_touched(app: &AppHandle, locations: &[Location], plan: &Plan) {
    let mut touched = vec![false; locations.len()];
    let paths = plan
        .operations
        .iter()
        .flat_map(|op| [op.vacates().map(Path::to_path_buf), op.destination()])
        .flatten();
    for path in paths {
        for (flag, location) in touched.iter_mut().zip(locations) {
            *flag |= location.contains(&path);
        }
    }
    let touched: Vec<Location> = locations
        .iter()
        .zip(touched)
        .filter(|&(_, hit)| hit)
        .map(|(location, _)| location.clone())
        .collect();
    app.state::<crate::scans::Scans>().start(&touched);
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Coded> + Send + 'static,
) -> Result<T, Coded> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "a plan task panicked");
            Coded::new("plan_task_failed")
        })?
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real files
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use kipple_core::category::TypeCategory;
    use kipple_core::identity::{ContentStamp, Identity, VolumeId};
    use kipple_core::item::{Item, ItemKind};
    use kipple_core::location::{
        LocationId, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
    };
    use kipple_core::time::Timestamp;
    use kipple_index::IndexDb;
    use kipple_platform::fake::{FakePlaceholders, FakeSyncRoots, FakeVolumes};
    use kipple_platform::{EntryKind, FakeTrash};

    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        browse: Browse,
        locations: Vec<Location>,
        plans: PlansState,
        ids: Vec<u32>,
    }

    fn caps() -> VolumeCaps {
        VolumeCaps {
            trash: TrashSupport::Yes,
            case_sensitive: true,
            stable_file_ids: true,
            storage: StorageKind::Ssd,
        }
    }

    fn location(root: &Path, online: bool) -> Location {
        Location {
            id: LocationId(1),
            path: root.into(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
            enabled: true,
            volume: VolumeId("v".into()),
            online,
            last_seen_online: None,
            caps: caps(),
            in_sync_root: false,
        }
    }

    /// Files `names` really exist in a Location and the index knows them; `ids` are their Item IDs.
    fn fixture(names: &[&str]) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let base = kipple_platform::canonical(dir.path()).unwrap();
        let root = base.join("loc");
        std::fs::create_dir(&root).unwrap();
        let index = base.join("index.db");
        let loc = location(&root, true);
        let mut db = IndexDb::open(&index).unwrap();
        db.put_location(&loc).unwrap();
        let items: Vec<_> = names
            .iter()
            .map(|name| {
                let path = root.join(name);
                std::fs::write(&path, format!("content of {name}")).unwrap();
                let stat = NativeFileOps.stat(&path).unwrap();
                assert_eq!(stat.kind, EntryKind::File);
                Item {
                    id: None,
                    location: LocationId(1),
                    kind: ItemKind::File,
                    category: TypeCategory::of(ItemKind::File, name, false),
                    identity: Identity {
                        volume: VolumeId("v".into()),
                        file: stat.file_id,
                        path,
                    },
                    content: ContentStamp {
                        size: stat.size,
                        modified: stat.modified,
                        changed: stat.changed,
                        hash: None,
                    },
                    created: None,
                    is_hidden: false,
                    is_placeholder: false,
                    is_screenshot: false,
                    is_os_metadata: false,
                }
            })
            .collect();
        let stored = db.upsert_items(&items, Timestamp(1)).unwrap();
        let volumes = Arc::new(FakeVolumes::single("v", root.clone(), caps()));
        let machine = Machine {
            os: Os::current(),
            protected: ProtectedPaths::for_os(Os::Linux, &base, Path::new("/"), &[]),
            volumes: Box::new((*volumes).clone()),
            files: Box::new(NativeFileOps),
            placeholders: Box::new(FakePlaceholders::default()),
            sync_roots: Box::new(FakeSyncRoots::default()),
            trash: Box::new(FakeTrash::in_dir(
                base.join("trash"),
                volumes,
                Os::current(),
            )),
        };
        Fixture {
            browse: Browse::new(index),
            locations: vec![loc],
            plans: PlansState::new(base.join("state.db"), machine),
            ids: stored
                .iter()
                .map(|id| u32::try_from(id.0).unwrap())
                .collect(),
            root,
            _dir: dir,
        }
    }

    #[test]
    fn a_trash_plan_is_made_from_item_ids_and_shows_names_not_paths() {
        let f = fixture(&["a.txt", "b.txt"]);
        let view = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap();
        assert_eq!(view.kind, "cleanup");
        let names: Vec<_> = view.operations.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.txt"]);
        assert!(
            view.operations
                .iter()
                .all(|o| o.op == "trash" && o.size > 0.0)
        );
        assert_eq!(view.id.len(), 32, "an opaque token, not a counter");

        let json = serde_json::to_string(&view).unwrap();
        assert!(
            !json.contains(f.root.to_str().unwrap()),
            "no path reaches the UI: {json}"
        );
    }

    #[test]
    fn items_that_cannot_be_acted_on_are_left_out_with_a_code() {
        let mut f = fixture(&["a.txt", "b.txt"]);
        std::fs::remove_file(f.root.join("b.txt")).unwrap();
        let view = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap();
        assert_eq!(view.operations.len(), 1);
        assert_eq!(
            view.skipped,
            vec![SkippedItem {
                item_id: f.ids[1],
                code: "item_missing".into()
            }]
        );

        // An unknown ID is refused too; with nothing left there is no plan.
        let none = f.plans.trash(&f.browse, &f.locations, &[9999]).unwrap_err();
        assert_eq!(none.code, "plan_empty");
        f.locations[0] = location(&f.root, false);
        let offline = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap_err();
        assert_eq!(offline.code, "plan_empty");
    }

    #[test]
    fn apply_trashes_the_files_reports_and_sends_progress() {
        let f = fixture(&["a.txt", "b.txt", "keep.txt"]);
        let view = f.plans.trash(&f.browse, &f.locations, &f.ids[..2]).unwrap();
        let events = Mutex::new(Vec::new());
        let (report, plan) = f
            .plans
            .apply(
                &view.id,
                &[],
                &ConsentChoice::default(),
                &f.locations,
                |e| events.lock().unwrap().push(e),
            )
            .unwrap();
        assert_eq!((report.status.as_str(), report.done), ("completed", 2.0));
        assert!(!f.root.join("a.txt").exists() && !f.root.join("b.txt").exists());
        assert!(f.root.join("keep.txt").exists());
        assert_eq!(plan.operations.len(), 2);
        let events = events.into_inner().unwrap();
        assert!(events.last().is_some_and(|e| e.finished));
        assert!(events.iter().all(|e| e.ops_total == 2.0));

        // The plan token works once.
        let again = f
            .plans
            .apply(
                &view.id,
                &[],
                &ConsentChoice::default(),
                &f.locations,
                |_| {},
            )
            .unwrap_err();
        assert_eq!(again.code, "plan_not_open");
    }

    #[test]
    fn get_and_discard_work_by_token_and_unknown_tokens_are_refused() {
        let f = fixture(&["a.txt"]);
        let made = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap();
        assert_eq!(f.plans.get(&made.id).unwrap().operations, made.operations);
        f.plans.discard(&made.id).unwrap();
        let applied = f
            .plans
            .apply(
                &made.id,
                &[],
                &ConsentChoice::default(),
                &f.locations,
                |_| {},
            )
            .unwrap_err();
        assert_eq!(applied.code, "plan_not_open");
        assert!(f.root.join("a.txt").exists());
        assert_eq!(f.plans.get("1").unwrap_err().code, "plan_not_found");
        assert_eq!(f.plans.discard("2").unwrap_err().code, "plan_not_found");
    }

    #[test]
    fn a_file_changed_after_the_dry_run_is_not_trashed() {
        let f = fixture(&["a.txt"]);
        let view = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap();
        std::fs::write(f.root.join("a.txt"), "edited, and a different length").unwrap();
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
        assert_eq!(report.status, "partial");
        assert_eq!(report.errors[0].code, "content_changed");
        assert!(f.root.join("a.txt").exists());
    }

    #[test]
    fn resolutions_are_parsed_from_codes() {
        let one = |operation, resolution: &str| ResolutionChoice {
            operation,
            resolution: resolution.into(),
        };
        let parsed = parse_resolutions(&[one(None, "skip"), one(Some(3), "keep_both")]).unwrap();
        assert_eq!(parsed.default, Some(ConflictResolution::Skip));
        assert_eq!(parsed.by_operation[&3], ConflictResolution::KeepBoth);
        assert_eq!(
            parse_resolutions(&[one(None, "obliterate")])
                .unwrap_err()
                .code,
            "resolution_invalid"
        );
    }

    #[test]
    fn confirmation_errors_carry_the_numbers_the_dialog_needs() {
        let coded = coded(&PlanError::NeedsConfirmation { ops: 101, bytes: 7 });
        assert_eq!(coded.code, "plan_needs_confirmation");
        assert_eq!(coded.params["ops"], Param::Number(101.0));
        assert_eq!(coded.params["bytes"], Param::Number(7.0));
    }

    struct BrokenSyncRoots;

    impl SyncRoots for BrokenSyncRoots {
        fn sync_roots(&self) -> kipple_platform::PortResult<Vec<kipple_platform::SyncRoot>> {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into())
        }
    }

    #[test]
    fn a_sync_folder_list_that_cannot_be_read_refuses_the_plan() {
        let mut f = fixture(&["a.txt"]);
        f.plans.machine.sync_roots = Box::new(BrokenSyncRoots);
        let refused = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap_err();
        assert_eq!(refused.code, "sync_roots_unavailable");
    }

    #[test]
    fn too_many_items_or_answers_are_refused_before_any_work() {
        let f = fixture(&["a.txt"]);
        let ids = vec![f.ids[0]; MAX_ITEMS + 1];
        let refused = f.plans.trash(&f.browse, &f.locations, &ids).unwrap_err();
        assert_eq!(refused.code, "too_many_items");
        let choice = ResolutionChoice {
            operation: Some(0),
            resolution: "skip".into(),
        };
        let many = vec![choice; MAX_RESOLUTIONS + 1];
        assert_eq!(
            parse_resolutions(&many).unwrap_err().code,
            "resolution_invalid"
        );
    }

    #[test]
    fn a_batch_of_ids_each_get_their_own_answer_in_order() {
        let f = fixture(&["a.txt", "b.txt"]);
        let answers = checked_items(&f.browse, &f.locations, &[f.ids[1], 9999, f.ids[0]]).unwrap();
        let shape: Vec<_> = answers
            .iter()
            .map(|(id, r)| (*id, r.as_ref().map_err(|e| e.code.as_str()).map(|i| i.id)))
            .collect();
        assert_eq!(shape[0].0, f.ids[1]);
        assert!(shape[0].1.is_ok());
        assert_eq!(shape[1], (9999, Err("item_not_found")));
        assert_eq!(shape[2].0, f.ids[0]);
    }

    #[test]
    fn what_a_batch_skipped_is_grouped_by_reason_and_names_only() {
        let f = fixture(&["a.txt", "b.txt"]);
        let view = f.plans.trash(&f.browse, &f.locations, &f.ids).unwrap();
        // One file changes after the dry run: it is skipped, with its reason.
        std::fs::write(f.root.join("b.txt"), "edited, and a different length").unwrap();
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
        let groups = f.plans.skipped(report_batch(&report)).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].code, "content_changed");
        assert!(!groups[0].retryable, "the user has to look at it again");
        assert_eq!(groups[0].entries[0].name, "b.txt");
        // Nothing retryable, so no retry plan.
        let retry = f
            .plans
            .retry(report_batch(&report), &f.locations)
            .unwrap_err();
        assert_eq!(retry.code, "plan_empty");
    }

    fn report_batch(report: &BatchReportView) -> u32 {
        report.batch_id as u32
    }
}
