// SPDX-License-Identifier: GPL-3.0-or-later
//! A world for Executor tests: a real temp folder as the one Location, a real `state.db`, a
//! fake Trash that is a real folder, and the Validator's pretend facts kept in step with the
//! disk. Shared by `executor.rs` and `executor_faults.rs` (and by Recovery's tests, K-4.7).
// Test fixtures change files.
#![allow(clippy::disallowed_methods, dead_code)]

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kipple_core::identity::{ContentStamp, Identity, VolumeId};
use kipple_core::item::ItemKind;
use kipple_core::location::{
    Location, LocationId, LocationKind, StorageKind, TrashSupport, VolumeCaps,
};
use kipple_core::plan::{Operation, Plan, PlanId, PlanKind, Source};
use kipple_core::time::Timestamp;
use kipple_engine::executor::{
    ApplyEvent, ApplyRequest, BatchReport, Executor, ExecutorError, Faults, GroupCommit, NoFaults,
};
use kipple_engine::validator::Existing;
use kipple_engine::validator::fake::FakeFacts;
use kipple_index::{BatchId, EntryRow, StateDb};
use kipple_platform::fake::FakeVolumes;
use kipple_platform::{
    EntryKind, FakeTrash, FileOps, NativeFileOps, Os, ProtectedPaths, Trash, TrashLocation, Volumes,
};

pub const VOLUME: &str = "vol";

pub fn caps(trash: TrashSupport, case_sensitive: bool) -> VolumeCaps {
    VolumeCaps {
        trash,
        case_sensitive,
        stable_file_ids: true,
        storage: StorageKind::Ssd,
    }
}

/// What to configure on the Executor beyond the defaults.
#[derive(Default)]
pub struct Options<'a> {
    pub clock: Option<&'a Cell<i64>>,
    pub group: Option<GroupCommit>,
    pub events: Option<&'a RefCell<Vec<ApplyEvent>>>,
    /// Instead of the real file operations (to record or break them).
    pub files: Option<&'a dyn FileOps>,
    /// Instead of the rig's volumes (to count the questions).
    pub volumes: Option<&'a dyn Volumes>,
}

pub struct Rig {
    pub _dirs: Vec<tempfile::TempDir>,
    pub root: PathBuf,
    pub trash_dir: PathBuf,
    pub db_path: PathBuf,
    pub db: StateDb,
    pub volumes: Arc<FakeVolumes>,
    pub trash: FakeTrash,
    pub facts: FakeFacts,
}

impl Rig {
    pub fn new() -> Self {
        Self::with_caps(caps(TrashSupport::Yes, true))
    }

    /// A volume with the given capabilities (no Trash, case-insensitive…).
    pub fn with_caps(volume_caps: VolumeCaps) -> Self {
        let work = tempfile::tempdir().unwrap();
        let trash = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        // Kipple's canonical form: no `\\?\` prefix on Windows.
        let root = kipple_platform::canonical(work.path()).unwrap();
        let trash_dir = kipple_platform::canonical(trash.path()).unwrap();
        let db_path = state.path().join("state.db");

        let volumes = Arc::new(FakeVolumes::single(VOLUME, root.clone(), volume_caps));
        // Linux rules with the temp folder as home: they match no OS's temp folder (macOS's rules
        // protect /private, where its temp folder is). Names follow the host, like the volume.
        let protected = ProtectedPaths::for_os(Os::Linux, &root, Path::new("/"), &[]);
        let mut facts = FakeFacts::new(Os::current(), protected);
        facts.volumes = (*volumes).clone();
        facts.locations.push(Location {
            id: LocationId(1),
            path: root.clone(),
            kind: LocationKind::Custom,
            enabled: true,
            volume: VolumeId(VOLUME.into()),
            online: true,
            last_seen_online: None,
            caps: volume_caps,
            in_sync_root: false,
        });
        let fake_trash = FakeTrash::in_dir(trash_dir.join("items"), volumes.clone(), Os::current());
        Self {
            _dirs: vec![work, trash, state],
            root,
            trash_dir,
            db: StateDb::open(&db_path).unwrap(),
            db_path,
            volumes,
            trash: fake_trash,
            facts,
        }
    }

    pub fn file(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    pub fn dir(&self, rel: &str) -> PathBuf {
        let path = self.root.join(rel);
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn text(&self, rel: &str) -> String {
        fs::read_to_string(self.root.join(rel)).unwrap()
    }

    /// The Source of what is at `rel` now, as a planner would have recorded it.
    pub fn source(&self, rel: &str) -> Source {
        source_of(&self.root.join(rel))
    }

    pub fn mv(&self, from: &str, to: &str) -> Operation {
        Operation::Move {
            from: self.source(from),
            to: self.root.join(to),
        }
    }

    pub fn rename(&self, from: &str, new_name: &str) -> Operation {
        Operation::Rename {
            from: self.source(from),
            new_name: new_name.into(),
        }
    }

    pub fn trash_op(&self, rel: &str) -> Operation {
        Operation::Trash {
            target: self.source(rel),
        }
    }

    pub fn create_dir(&self, rel: &str) -> Operation {
        Operation::CreateDir {
            path: self.root.join(rel),
        }
    }

    pub fn remove_dir(&self, rel: &str) -> Operation {
        Operation::RemoveEmptyDir {
            path: self.root.join(rel),
        }
    }

    pub fn plan(&self, operations: Vec<Operation>) -> Plan {
        Plan::new(
            PlanId("plan-1".into()),
            PlanKind::Manual,
            Timestamp(0),
            Timestamp(i64::MAX),
            operations,
        )
    }

    /// The pretend facts follow the disk, so the Validator sees what the Executor will.
    pub fn sync_facts(&mut self) {
        self.facts.entries.clear();
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                let stat = NativeFileOps.stat(&path).unwrap();
                self.facts
                    .entries
                    .insert(path.clone(), Existing { file: stat.file_id });
                if stat.kind == EntryKind::Dir {
                    stack.push(path);
                }
            }
        }
    }

    pub fn apply(&mut self, plan: &Plan) -> BatchReport {
        self.try_apply(plan, &ApplyRequest::manual(), &NoFaults)
            .expect("applied")
    }

    pub fn try_apply(
        &mut self,
        plan: &Plan,
        request: &ApplyRequest,
        faults: &dyn Faults,
    ) -> Result<BatchReport, ExecutorError> {
        self.run(plan, request, faults, &Options::default())
    }

    pub fn run(
        &mut self,
        plan: &Plan,
        request: &ApplyRequest,
        faults: &dyn Faults,
        options: &Options<'_>,
    ) -> Result<BatchReport, ExecutorError> {
        self.sync_facts();
        let mut executor = Executor::new(
            &mut self.db,
            &self.facts,
            options.volumes.unwrap_or(&*self.volumes),
            options.files.unwrap_or(&NativeFileOps),
            &self.trash,
        )
        .with_faults(faults);
        if let Some(clock) = options.clock {
            executor = executor.with_clock(|| Timestamp(clock.get()));
        }
        if let Some(group) = options.group {
            executor = executor.with_group_commit(group);
        }
        if let Some(events) = options.events {
            executor = executor.on_event(|event| events.borrow_mut().push(event));
        }
        executor.apply(plan, request)
    }

    /// Applies with a controlled clock and group commit, collecting the events.
    pub fn apply_with_events(
        &mut self,
        plan: &Plan,
        request: &ApplyRequest,
        clock: &Cell<i64>,
        group: GroupCommit,
    ) -> (BatchReport, Vec<ApplyEvent>) {
        let events = RefCell::new(Vec::new());
        let options = Options {
            clock: Some(clock),
            group: Some(group),
            events: Some(&events),
            ..Options::default()
        };
        let report = self
            .run(plan, request, &NoFaults, &options)
            .expect("applied");
        (report, events.into_inner())
    }

    /// What `state.db` holds now, read through a fresh connection: only what is committed.
    pub fn committed(&self) -> StateDb {
        StateDb::open(&self.db_path).unwrap()
    }

    pub fn entries(&self, batch: BatchId) -> Vec<EntryRow> {
        self.db.entries(batch).unwrap()
    }

    /// Where a trashed item is now, from its entry's undo info.
    pub fn trash_location(entry: &EntryRow) -> TrashLocation {
        let undo: serde_json::Value =
            serde_json::from_str(entry.undo_json.as_deref().expect("undo info")).unwrap();
        serde_json::from_value(undo["location"].clone()).expect("a trash location")
    }

    pub fn restore(&self, location: &TrashLocation, to: &Path) {
        self.trash.restore(location, to).expect("restored");
    }
}

pub fn source_of(path: &Path) -> Source {
    let stat = NativeFileOps.stat(path).unwrap();
    Source {
        identity: Identity {
            volume: VolumeId(VOLUME.into()),
            file: stat.file_id,
            path: path.to_path_buf(),
        },
        kind: match stat.kind {
            EntryKind::Dir => ItemKind::Dir,
            EntryKind::Symlink => ItemKind::Symlink,
            _ => ItemKind::File,
        },
        content: ContentStamp {
            size: stat.size,
            modified: stat.modified,
            changed: stat.changed,
            hash: None,
        },
    }
}

/// Every file under `dirs`, by content (tests give each file a unique one).
pub fn contents_under(dirs: &[&Path]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(text) = fs::read_to_string(&path) {
                found.push((path, text));
            }
        }
    }
    found
}
