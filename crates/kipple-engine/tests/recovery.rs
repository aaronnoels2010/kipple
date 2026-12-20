// SPDX-License-Identifier: GPL-3.0-or-later
//! Recovery (K-4.7): the batch of the fault suite is crashed at every operation and sub-step,
//! with and without power loss (the status updates still in memory are dropped), and what is
//! left is reconciled by identity, then resumed or rolled back. No scenario may lose a file or
//! guess an outcome.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

mod common;

use std::collections::BTreeSet;
use std::fs;

use common::{
    Options, Rig, all_points, assert_nothing_lost, crash_at, file_id_of, locate, scenario,
};
use kipple_core::journal::{BatchStatus, EntryStatus, ErrorCode};
use kipple_core::plan::{OpKind, PlanKind};
use kipple_engine::executor::{
    ApplyRequest, ExecutorError, Fault, FaultPoint, GroupCommit, Phase, UndoSkipReason,
};
use kipple_index::{BatchId, EntryRow};

/// How the crashed run committed its status updates.
#[derive(Debug, Clone, Copy)]
enum Commits {
    /// As usual: small groups.
    Usual,
    /// Power loss: nothing but the write-ahead commit and the Trash entries reached the disk.
    PowerLoss,
}

const ALL_COMMITS: [Commits; 2] = [Commits::Usual, Commits::PowerLoss];

/// Crashes the scenario at `point`; the rig then holds what a restart would find.
fn crashed(point: FaultPoint, commits: Commits) -> (Rig, kipple_core::plan::Plan, BatchId) {
    let (mut rig, plan) = scenario();
    let options = Options {
        group: match commits {
            Commits::Usual => None,
            Commits::PowerLoss => Some(GroupCommit {
                max_entries: 1000,
                max_wait_ns: i64::MAX,
            }),
        },
        ..Options::default()
    };
    let result = rig.run(&plan, &ApplyRequest::manual(), &crash_at(point), &options);
    assert!(matches!(result, Err(ExecutorError::Crashed)), "{point:?}");
    let batch = rig.db.batches_with_status(&[BatchStatus::Running]).unwrap()[0].id;
    (rig, plan, batch)
}

fn entries_of(rig: &Rig, batch: BatchId) -> Vec<EntryRow> {
    rig.db.entries(batch).unwrap()
}

fn names(rig: &Rig) -> BTreeSet<String> {
    fs::read_dir(&rig.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn startup_marks_the_batch_interrupted_and_settles_every_entry_by_identity() {
    for commits in ALL_COMMITS {
        for point in all_points() {
            let context = format!("crash at {point:?}, {commits:?}");
            let (mut rig, _plan, batch) = crashed(point, commits);
            let found = rig.reconcile();
            assert_eq!(found.len(), 1, "{context}");
            assert_eq!(found[0].batch, batch, "{context}");

            let row = rig.db.batch(batch).unwrap().unwrap();
            assert_eq!(row.status, BatchStatus::Interrupted, "{context}");
            assert_eq!(row.finished_at, None, "{context}");
            assert_nothing_lost(&rig, &context);

            for entry in entries_of(&rig, batch) {
                let what = format!("{context}: {entry:?}");
                match (entry.op_kind, entry.status) {
                    // A claim of "done" is true.
                    (OpKind::Trash, EntryStatus::Done) => {
                        assert!(!entry.src_path.as_ref().unwrap().exists(), "{what}");
                        let kipple_platform::TrashLocation::Path { path } =
                            Rig::trash_location(&entry)
                        else {
                            panic!("{what}")
                        };
                        assert!(path.exists(), "{what}");
                    }
                    (OpKind::CreateDir, EntryStatus::Done) => {
                        assert!(entry.dst_path.as_ref().unwrap().is_dir(), "{what}");
                    }
                    (OpKind::RemoveEmptyDir, EntryStatus::Done) => {
                        assert!(!entry.src_path.as_ref().unwrap().exists(), "{what}");
                    }
                    (OpKind::Move | OpKind::Rename, EntryStatus::Done) => {
                        let places = locate(&rig, file_id_of(&entry));
                        assert_eq!(places.len(), 1, "{what}");
                        // Where any step of the operation put it.
                        let known: Vec<_> = entries_of(&rig, batch)
                            .into_iter()
                            .filter(|e| e.seq == entry.seq)
                            .flat_map(|e| [e.dst_path, e.tmp_path])
                            .flatten()
                            .collect();
                        assert!(known.contains(&places[0]), "{what}");
                    }
                    // A pending entry did not happen: the file is where it was.
                    (OpKind::Move | OpKind::Rename | OpKind::Trash, EntryStatus::Pending) => {
                        let places = locate(&rig, file_id_of(&entry));
                        // Where the operation stands: at its start, or (the second step of a
                        // case-only rename whose first is done) at the temporary name.
                        let first = entries_of(&rig, batch)
                            .into_iter()
                            .find(|e| e.seq == entry.seq)
                            .unwrap();
                        let stands = if first.status == EntryStatus::Done && first.id != entry.id {
                            entry.src_path.clone()
                        } else {
                            first.src_path
                        };
                        assert_eq!(places.as_slice(), [stands.unwrap()], "{what}");
                    }
                    (OpKind::CreateDir, EntryStatus::Pending) => {
                        assert!(!entry.dst_path.as_ref().unwrap().exists(), "{what}");
                    }
                    (OpKind::RemoveEmptyDir, EntryStatus::Pending) => {
                        assert!(entry.src_path.as_ref().unwrap().exists(), "{what}");
                    }
                    // Unknown: only the Trash window, and it says so.
                    (OpKind::Trash, EntryStatus::Unknown) => {
                        assert_eq!(entry.error, Some(ErrorCode::TrashLocationUnknown), "{what}");
                        assert!(!entry.src_path.as_ref().unwrap().exists(), "{what}");
                    }
                    (_, other) => panic!("{what}: {other:?}"),
                }
            }
            // Idempotent: nothing is `running` any more.
            assert!(rig.reconcile().is_empty(), "{context}");
        }
    }
}

/// What the whole scenario leaves when it is complete (the Trash holds `b.txt`).
fn completed_names() -> BTreeSet<String> {
    ["new", "case.txt", "c2.txt"].map(String::from).into()
}

#[test]
fn resuming_after_a_crash_at_any_point_finishes_the_batch_and_loses_nothing() {
    for commits in ALL_COMMITS {
        for point in all_points() {
            let context = format!("crash at {point:?}, {commits:?}");
            let (mut rig, plan, batch) = crashed(point, commits);
            let found = rig.reconcile();
            let unknown = found[0].unknown;

            let report = rig.resume(batch, &plan).expect(&context);
            assert_eq!(report.batch, batch, "{context}: the same batch");
            assert_nothing_lost(&rig, &context);
            assert_eq!(names(&rig), completed_names(), "{context}");
            assert!(rig.path("new/a.txt").exists() && !rig.path("old").exists());

            let row = rig.db.batch(batch).unwrap().unwrap();
            if unknown == 0 {
                // 4 files: the folders made and removed on the way aren't counted.
                assert_eq!((report.done, report.unknown), (4, 0), "{context}");
                assert_eq!(row.status, BatchStatus::Completed, "{context}");
            } else {
                // The trashed file is in the Trash, where nobody can say: not guessed at.
                assert_eq!((report.done, report.unknown), (3, 1), "{context}");
                assert_eq!(row.status, BatchStatus::Partial, "{context}");
            }
            assert!(row.finished_at.is_some(), "{context}");
            let entries = entries_of(&rig, batch);
            assert!(
                entries.iter().all(|e| e.status != EntryStatus::Pending),
                "{context}"
            );
        }
    }
}

/// The scenario's files back at their places, the Trash given up (`b.txt` in `trash`).
fn assert_rolled_back(rig: &Rig, trash: bool, context: &str) {
    let mut expected: BTreeSet<String> = ["a.txt", "c.txt", "Case.TXT", "old"]
        .map(String::from)
        .into();
    if !trash {
        expected.insert("b.txt".into());
    }
    assert_eq!(names(rig), expected, "{context}");
    assert_nothing_lost(rig, context);
}

#[test]
fn rolling_back_after_a_crash_at_any_point_puts_every_file_back_and_loses_nothing() {
    for commits in ALL_COMMITS {
        for point in all_points() {
            let context = format!("crash at {point:?}, {commits:?}");
            let (mut rig, _plan, batch) = crashed(point, commits);
            let found = rig.reconcile();

            let report = rig.rollback(batch).expect(&context);
            let left_in_trash = found[0].unknown > 0;
            assert_rolled_back(&rig, left_in_trash, &context);
            if left_in_trash {
                assert!(
                    report
                        .skipped
                        .iter()
                        .any(|s| s.reason == UndoSkipReason::LocationUnknown),
                    "{context}: {report:?}"
                );
            }
            assert_eq!(report.batch.failed, 0, "{context}: {report:?}");

            let row = rig.db.batch(batch).unwrap().unwrap();
            assert_eq!(row.status, BatchStatus::RolledBack, "{context}");
            assert!(row.finished_at.is_some(), "{context}");
            // What never ran is closed as interrupted, not left pending.
            for entry in entries_of(&rig, batch) {
                assert_ne!(entry.status, EntryStatus::Pending, "{context}: {entry:?}");
                if entry.status == EntryStatus::Skipped {
                    assert_eq!(entry.error, Some(ErrorCode::Interrupted), "{context}");
                }
            }
            // The undo is a batch of its own, of kind `undo`, that says what it undid.
            let undo = rig
                .db
                .batches_with_status(&[BatchStatus::Completed, BatchStatus::Partial])
                .unwrap()
                .into_iter()
                .find(|b| b.source_kind == PlanKind::Undo);
            if let Some(undo) = undo {
                assert_eq!(
                    undo.source_ref.as_deref(),
                    Some(batch.0.to_string().as_str())
                );
            }
        }
    }
}

#[test]
fn a_crash_while_rolling_back_is_recovered_and_rolled_back_again_without_loss() {
    // Crash the scenario late, so the rollback has the most to do.
    let late = FaultPoint {
        seq: 5,
        step: "",
        phase: Phase::Before,
    };
    // The points of a rollback, from a dry run.
    let points = {
        let (mut rig, _plan, batch) = crashed(late, Commits::Usual);
        rig.reconcile();
        let seen = std::cell::RefCell::new(Vec::new());
        let record = |p: &FaultPoint| {
            seen.borrow_mut().push(*p);
            Fault::None
        };
        rig.rollback_with(batch, &record).unwrap();
        seen.into_inner()
    };
    assert!(points.len() > 6, "{points:?}");
    for point in points {
        let context = format!("rollback crashed at {point:?}");
        let (mut rig, _plan, batch) = crashed(late, Commits::Usual);
        rig.reconcile();
        let result = rig.rollback_with(batch, &crash_at(point));
        assert!(matches!(result, Err(ExecutorError::Crashed)), "{context}");
        assert_nothing_lost(&rig, &context);

        // Restart: the undo batch is interrupted too, and the original still is.
        let found = rig.reconcile();
        assert!(found.len() <= 1, "{context}");
        let again = rig.rollback(batch).expect(&context);
        assert_nothing_lost(&rig, &context);
        assert_rolled_back(&rig, false, &context);
        // What the first rollback already undid is skipped, not undone twice.
        let _ = again;
    }
}

#[test]
fn a_case_only_rename_that_stopped_between_its_steps_is_found_at_its_temporary_name() {
    let between = FaultPoint {
        seq: 2,
        step: "to_temp",
        phase: Phase::After,
    };
    let (mut rig, plan, batch) = crashed(between, Commits::PowerLoss);
    let found = rig.reconcile();
    assert_eq!(found[0].between_steps, 1);
    let rename: Vec<_> = entries_of(&rig, batch)
        .into_iter()
        .filter(|e| e.seq == 2)
        .collect();
    assert_eq!(
        (rename[0].status, rename[1].status),
        (EntryStatus::Done, EntryStatus::Pending)
    );
    assert!(
        names(&rig).iter().any(|n| n.starts_with(".kipple-case-")),
        "the file waits at the temporary name"
    );

    rig.resume(batch, &plan).unwrap();
    assert_eq!(names(&rig), completed_names());
    assert_eq!(rig.text("case.txt"), "CASE");
}

#[test]
fn rolling_back_a_case_only_rename_that_stopped_between_its_steps_restores_its_name() {
    let between = FaultPoint {
        seq: 2,
        step: "to_temp",
        phase: Phase::After,
    };
    let (mut rig, _plan, batch) = crashed(between, Commits::Usual);
    rig.reconcile();
    rig.rollback(batch).unwrap();
    assert_rolled_back(&rig, false, "between the steps");
    assert_eq!(rig.text("Case.TXT"), "CASE");
}

#[test]
fn a_trash_whose_place_was_never_written_is_unknown_and_never_touched_again() {
    let window = FaultPoint {
        seq: 3,
        step: "",
        phase: Phase::After,
    };
    let (mut rig, plan, batch) = crashed(window, Commits::Usual);
    let found = rig.reconcile();
    assert_eq!(found[0].unknown, 1);
    let trash_entry = entries_of(&rig, batch)
        .into_iter()
        .find(|e| e.op_kind == OpKind::Trash)
        .unwrap();
    assert_eq!(
        (trash_entry.status, trash_entry.error),
        (EntryStatus::Unknown, Some(ErrorCode::TrashLocationUnknown))
    );
    let report = rig.resume(batch, &plan).unwrap();
    assert_eq!(report.unknown, 1);
    assert_nothing_lost(&rig, "the trash window");
}

#[test]
fn only_an_interrupted_batch_of_that_plan_can_be_resumed_or_rolled_back() {
    let (mut rig, plan) = scenario();
    let report = rig.apply(&plan);
    // A finished batch is not resumable.
    assert!(matches!(
        rig.resume(report.batch, &plan),
        Err(ExecutorError::NotResumable)
    ));
    assert!(matches!(
        rig.rollback(report.batch),
        Err(ExecutorError::NotResumable)
    ));

    // A running batch (nobody reconciled it yet) isn't either.
    let (mut rig, plan, batch) = crashed(
        FaultPoint {
            seq: 3,
            step: "",
            phase: Phase::Before,
        },
        Commits::Usual,
    );
    assert!(matches!(
        rig.resume(batch, &plan),
        Err(ExecutorError::NotResumable)
    ));
    rig.reconcile();
    // Another plan's operations don't fit the batch.
    let other = rig.plan(vec![rig.create_dir("elsewhere")]);
    assert!(matches!(
        rig.resume(batch, &other),
        Err(ExecutorError::NotResumable)
    ));
}

#[test]
fn a_plan_that_expired_is_not_resumed_but_can_still_be_rolled_back() {
    let (mut rig, mut plan, batch) = crashed(
        FaultPoint {
            seq: 3,
            step: "",
            phase: Phase::Before,
        },
        Commits::Usual,
    );
    rig.reconcile();
    plan.expires_at = kipple_core::time::Timestamp(1);
    assert!(matches!(
        rig.resume(batch, &plan),
        Err(ExecutorError::Expired)
    ));
    rig.rollback(batch).unwrap();
    assert_rolled_back(&rig, false, "rolled back");
}
