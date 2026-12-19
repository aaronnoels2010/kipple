// SPDX-License-Identifier: GPL-3.0-or-later
//! Fault injection (ARCHITECTURE §11): the Executor is "crashed" at every operation and every
//! sub-step, before and after the file system is touched, and made to fail at each of them. The
//! journal that is left must tell the truth, and no file may be lost or turned into a guess.
//! Recovery (K-4.7) reuses the same plan, points and invariants.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

mod common;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use common::{Rig, caps, contents_under};
use kipple_core::identity::FileId;
use kipple_core::journal::{BatchStatus, EntryStatus};
use kipple_core::location::TrashSupport;
use kipple_core::plan::{OpKind, Plan};
use kipple_engine::executor::{
    ApplyRequest, ExecutorError, Fault, FaultPoint, GroupCommit, NoFaults, Phase,
};
use kipple_index::EntryRow;
use kipple_platform::{FileOps, NativeFileOps};

/// Six operations, seven journal entries (the rename is a case-only one, so two steps), every
/// kind of operation, each file with its own content.
fn scenario() -> (Rig, Plan) {
    // Case-insensitive, so `Case.TXT` → `case.txt` takes two steps.
    let rig = Rig::with_caps(caps(TrashSupport::Yes, false));
    rig.file("a.txt", "A");
    rig.file("b.txt", "B");
    rig.file("c.txt", "C");
    rig.file("Case.TXT", "CASE");
    rig.dir("old");
    let plan = rig.plan(vec![
        rig.create_dir("new"),
        rig.mv("a.txt", "new/a.txt"),
        rig.rename("Case.TXT", "case.txt"),
        rig.trash_op("b.txt"),
        rig.mv("c.txt", "c2.txt"),
        rig.remove_dir("old"),
    ]);
    (rig, plan)
}

const CONTENTS: [&str; 4] = ["A", "B", "C", "CASE"];
const ENTRIES: usize = 7;

fn all_points() -> Vec<FaultPoint> {
    let (mut rig, plan) = scenario();
    let seen = RefCell::new(Vec::new());
    let record = |p: &FaultPoint| {
        seen.borrow_mut().push(*p);
        Fault::None
    };
    rig.try_apply(&plan, &ApplyRequest::manual(), &record)
        .unwrap();
    seen.into_inner()
}

/// No file is lost or duplicated: each piece of content is in exactly one place, under the
/// Location or in the Trash.
fn assert_nothing_lost(rig: &Rig, context: &str) {
    let items = rig.trash_dir.join("items");
    let found = contents_under(&[&rig.root, &items]);
    for content in CONTENTS {
        let places: Vec<_> = found.iter().filter(|(_, c)| c == content).collect();
        assert_eq!(places.len(), 1, "{context}: {content:?} is in {places:?}");
    }
}

/// Where the file with this ID is now: it must be in exactly one place, whatever the journal
/// says (this is how Recovery reconciles an entry).
fn locate(rig: &Rig, id: FileId) -> Vec<PathBuf> {
    let items = rig.trash_dir.join("items");
    let mut found = Vec::new();
    let mut stack = vec![rig.root.clone(), items];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if NativeFileOps
                .stat(&path)
                .is_ok_and(|s| s.file_id == Some(id))
            {
                found.push(path.clone());
            }
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    found
}

fn file_id_of(entry: &EntryRow) -> FileId {
    let identity: serde_json::Value =
        serde_json::from_str(entry.identity_json.as_deref().unwrap()).unwrap();
    FileId(identity["file"].as_str().unwrap().parse().unwrap())
}

fn crash_at(point: FaultPoint) -> impl Fn(&FaultPoint) -> Fault {
    move |p| {
        if *p == point {
            Fault::Crash
        } else {
            Fault::None
        }
    }
}

#[test]
fn the_scenario_has_the_points_it_should() {
    let points = all_points();
    // 6 operations: 7 steps x (before, after), plus the batch's own end.
    assert_eq!(points.len(), ENTRIES * 2 + 1, "{points:?}");
    assert!(
        points
            .iter()
            .any(|p| p.step == "to_temp" && p.phase == Phase::After)
    );
    assert!(
        points
            .iter()
            .any(|p| p.step == "to_final" && p.phase == Phase::Before)
    );
    assert_eq!(
        points.last().unwrap().seq,
        6,
        "the end of the batch comes last"
    );
}

#[test]
fn a_crash_at_every_point_loses_no_file_and_guesses_no_outcome() {
    for point in all_points() {
        let context = format!("crash at {point:?}");
        let (mut rig, plan) = scenario();
        let result = rig.try_apply(&plan, &ApplyRequest::manual(), &crash_at(point));
        assert!(matches!(result, Err(ExecutorError::Crashed)), "{context}");

        // Reopened, as after a restart: only what was committed.
        let db = rig.committed();
        let batches = db.batches_with_status(BatchStatus::ALL).unwrap();
        assert_eq!(batches.len(), 1, "{context}");
        assert_eq!(
            batches[0].status,
            BatchStatus::Running,
            "{context}: left for startup to find"
        );
        assert_eq!(batches[0].finished_at, None, "{context}");
        let entries = db.entries(batches[0].id).unwrap();
        assert_eq!(
            entries.len(),
            ENTRIES,
            "{context}: every entry was written ahead"
        );
        assert!(entries.iter().all(|e| e.identity_json.is_some()
            || matches!(e.op_kind, OpKind::CreateDir | OpKind::RemoveEmptyDir)));

        assert_nothing_lost(&rig, &context);

        for entry in &entries {
            match (entry.op_kind, entry.status) {
                // "Done" is a claim: it must be true, and a Trash must say where the item is.
                (OpKind::Trash, EntryStatus::Done) => {
                    let location = Rig::trash_location(entry);
                    let kipple_platform::TrashLocation::Path { path } = location else {
                        panic!("{context}: {location:?}")
                    };
                    assert!(
                        path.exists(),
                        "{context}: the recorded location holds the item"
                    );
                }
                (OpKind::Move | OpKind::Rename, EntryStatus::Done) if entry.step != "to_temp" => {
                    assert!(
                        entry.dst_path.as_ref().unwrap().exists(),
                        "{context}: {entry:?}"
                    );
                }
                // Nothing is claimed that didn't happen, and nothing failed or was skipped here.
                (_, EntryStatus::Pending | EntryStatus::Done) => {}
                (_, other) => panic!("{context}: {other:?} in {entry:?}"),
            }
            // A pending entry's file is findable by identity in exactly one place: that is what
            // Recovery uses to tell "done" from "not done" without guessing.
            if entry.status == EntryStatus::Pending
                && entry.identity_json.is_some()
                && entry.op_kind != OpKind::Trash
            {
                let places = locate(&rig, file_id_of(entry));
                assert_eq!(places.len(), 1, "{context}: {places:?} for {entry:?}");
                let at = &places[0];
                // Every path any step of the operation knows (a rename's second step knows the
                // temporary name, its first step the original).
                let known: Vec<_> = entries
                    .iter()
                    .filter(|e| e.seq == entry.seq)
                    .flat_map(|e| [&e.src_path, &e.dst_path, &e.tmp_path])
                    .flatten()
                    .collect();
                assert!(
                    known.contains(&at),
                    "{context}: found at {at:?}, journal knows {known:?}"
                );
            }
        }
    }
}

#[test]
fn a_crash_between_the_trash_call_and_its_commit_leaves_the_entry_pending_and_the_item_in_the_trash()
 {
    // The one window the journal can't close: the OS trashed it, and the process died before the
    // location was written. Reported as unknown by Recovery (ARCHITECTURE §7.2), never guessed.
    let (mut rig, plan) = scenario();
    let point = FaultPoint {
        seq: 3,
        step: "",
        phase: Phase::After,
    };
    assert!(
        rig.try_apply(&plan, &ApplyRequest::manual(), &crash_at(point))
            .is_err()
    );
    let db = rig.committed();
    let batch = db.batches_with_status(BatchStatus::ALL).unwrap()[0].id;
    let entry = &db.entries(batch).unwrap()[4];
    assert_eq!(
        (entry.op_kind, entry.status),
        (OpKind::Trash, EntryStatus::Pending)
    );
    assert_eq!(entry.undo_json, None);
    assert!(!rig.path("b.txt").exists());
    assert_nothing_lost(&rig, "trashed, not recorded");
}

#[test]
fn a_crash_after_a_trash_was_committed_keeps_the_way_back() {
    let (mut rig, plan) = scenario();
    let point = FaultPoint {
        seq: 4,
        step: "",
        phase: Phase::Before,
    };
    assert!(
        rig.try_apply(&plan, &ApplyRequest::manual(), &crash_at(point))
            .is_err()
    );
    let db = rig.committed();
    let batch = db.batches_with_status(BatchStatus::ALL).unwrap()[0].id;
    let trash_entry = db
        .entries(batch)
        .unwrap()
        .into_iter()
        .find(|e| e.op_kind == OpKind::Trash)
        .unwrap();
    assert_eq!(trash_entry.status, EntryStatus::Done);
    rig.restore(&Rig::trash_location(&trash_entry), &rig.path("b.txt"));
    assert_eq!(rig.text("b.txt"), "B");
}

#[test]
fn a_crash_loses_the_uncommitted_group_and_the_files_still_tell_what_happened() {
    // Power loss: the status updates of the moves were only in memory. The journal says pending,
    // the files are at their destinations, and the identity in the journal finds them.
    let (mut rig, plan) = scenario();
    let point = FaultPoint {
        seq: 3,
        step: "",
        phase: Phase::Before,
    };
    let options = common::Options {
        group: Some(GroupCommit {
            max_entries: 1000,
            max_wait_ns: i64::MAX,
        }),
        ..Default::default()
    };
    assert!(
        rig.run(&plan, &ApplyRequest::manual(), &crash_at(point), &options)
            .is_err()
    );

    let db = rig.committed();
    let batch = db.batches_with_status(BatchStatus::ALL).unwrap()[0].id;
    let entries = db.entries(batch).unwrap();
    // Operations 0 to 2 (four entries) happened, and none of it was committed.
    assert!(
        entries[..4]
            .iter()
            .all(|e| e.status == EntryStatus::Pending)
    );
    assert!(rig.path("new/a.txt").exists());
    let moved = entries.iter().find(|e| e.op_kind == OpKind::Move).unwrap();
    assert_eq!(locate(&rig, file_id_of(moved)), [rig.path("new/a.txt")]);
    assert_nothing_lost(&rig, "power loss");
}

#[test]
fn a_failure_at_every_point_is_recorded_and_the_batch_still_ends() {
    for point in all_points() {
        let context = format!("failure at {point:?}");
        let (mut rig, plan) = scenario();
        let hook = |p: &FaultPoint| {
            if *p == point {
                Fault::Fail(ErrorKind::PermissionDenied)
            } else {
                Fault::None
            }
        };
        let report = rig
            .try_apply(&plan, &ApplyRequest::manual(), &hook)
            .expect(&context);
        let batch = rig.db.batch(report.batch).unwrap().unwrap();
        assert_ne!(batch.status, BatchStatus::Running, "{context}");
        assert!(batch.finished_at.is_some(), "{context}");
        let entries = rig.entries(report.batch);
        assert!(
            entries.iter().all(|e| e.status != EntryStatus::Pending),
            "{context}: {entries:?}"
        );
        assert_nothing_lost(&rig, &context);
        if point.phase == Phase::Before && point.seq < 6 {
            // Failing the folder's creation also fails the move into it; nothing else cascades.
            let failed = if point.seq == 0 { 2 } else { 1 };
            assert_eq!(report.failed, failed, "{context}");
            assert_eq!(
                report.done,
                6 - failed,
                "{context}: the rest of the batch goes on"
            );
            assert!(
                entries.iter().any(|e| e.status == EntryStatus::Failed),
                "{context}"
            );
        } else {
            // After the file system was touched, or at the end: nothing to fail any more.
            assert_eq!(report.done, 6, "{context}");
        }
    }
}

#[test]
fn without_faults_the_whole_scenario_completes() {
    let (mut rig, plan) = scenario();
    let report = rig
        .try_apply(&plan, &ApplyRequest::manual(), &NoFaults)
        .unwrap();
    assert_eq!((report.status, report.done), (BatchStatus::Completed, 6));
    assert_nothing_lost(&rig, "complete");
    assert!(
        rig.path("new/a.txt").exists() && rig.path("c2.txt").exists() && !rig.path("old").exists()
    );
    let names: BTreeSet<_> = fs::read_dir(&rig.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        names,
        BTreeSet::from(["new".into(), "case.txt".into(), "c2.txt".into()])
    );
}
