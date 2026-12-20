// SPDX-License-Identifier: GPL-3.0-or-later
//! Undo (K-4.8): inverse plans from the journal, for a whole batch or single operations. Each
//! step is undone only if the file is still the same file where the batch left it.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

mod common;

use std::collections::BTreeSet;
use std::fs;

use common::{Rig, assert_nothing_lost, caps, scenario};
use kipple_core::journal::{BatchStatus, ErrorCode};
use kipple_core::location::TrashSupport;
use kipple_core::plan::PlanKind;
use kipple_engine::executor::{ApplyRequest, ExecutorError, Select, UndoSkipReason};
use kipple_index::BatchId;

fn names(rig: &Rig) -> BTreeSet<String> {
    fs::read_dir(&rig.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn original_names() -> BTreeSet<String> {
    ["a.txt", "b.txt", "c.txt", "Case.TXT", "old"]
        .map(String::from)
        .into()
}

/// The scenario, applied completely.
fn applied() -> (Rig, BatchId) {
    let (mut rig, plan) = scenario();
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    (rig, report.batch)
}

#[test]
fn undoing_a_batch_puts_every_file_back_and_the_trashed_one_too() {
    let (mut rig, batch) = applied();
    let report = rig.undo(batch, Select::Batch).unwrap();
    assert_eq!(report.batch.status, BatchStatus::Completed);
    assert!(report.skipped.is_empty() && report.warnings.is_empty());
    assert_eq!(names(&rig), original_names());
    assert_eq!(rig.text("Case.TXT"), "CASE");
    assert_eq!(rig.text("b.txt"), "B");
    assert_nothing_lost(&rig, "undone");

    // The undo is a batch of its own, of kind `undo`, that says what it undid.
    let row = rig.db.batch(report.batch.batch).unwrap().unwrap();
    assert_eq!(row.source_kind, PlanKind::Undo);
    assert_eq!(
        row.source_ref.as_deref(),
        Some(batch.0.to_string().as_str())
    );
    // The batch itself is left as it was: a record of what happened.
    assert_eq!(
        rig.db.batch(batch).unwrap().unwrap().status,
        BatchStatus::Completed
    );
}

#[test]
fn a_single_operation_can_be_undone_alone() {
    let (mut rig, batch) = applied();
    // Operation 4 moved c.txt to c2.txt.
    let report = rig.undo(batch, Select::Operations(&[4])).unwrap();
    assert_eq!(report.batch.done, 1);
    assert_eq!(rig.text("c.txt"), "C");
    assert!(!rig.path("c2.txt").exists());
    // The rest is as the batch left it.
    assert!(rig.path("new/a.txt").exists() && !rig.path("b.txt").exists());
}

#[test]
fn a_file_the_user_edited_goes_back_with_a_warning_and_keeps_the_edit() {
    let (mut rig, batch) = applied();
    fs::write(rig.path("c2.txt"), "C, edited by the user").unwrap();
    let report = rig.undo(batch, Select::Operations(&[4])).unwrap();
    assert_eq!(report.batch.done, 1);
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].content_changed);
    assert_eq!(rig.text("c.txt"), "C, edited by the user");
}

#[test]
fn a_file_the_user_moved_is_not_chased() {
    let (mut rig, batch) = applied();
    rig.dir("elsewhere");
    fs::rename(rig.path("c2.txt"), rig.path("elsewhere/c2.txt")).unwrap();
    let report = rig.undo(batch, Select::Operations(&[4])).unwrap();
    assert_eq!(report.batch.ops_total, 0);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].reason, UndoSkipReason::NotFound);
    assert_eq!(
        rig.text("elsewhere/c2.txt"),
        "C",
        "left where the user put it"
    );
    assert!(!rig.path("c.txt").exists());
}

#[test]
fn a_file_the_user_deleted_is_skipped() {
    let (mut rig, batch) = applied();
    fs::remove_file(rig.path("c2.txt")).unwrap();
    let report = rig.undo(batch, Select::Operations(&[4])).unwrap();
    assert_eq!(report.skipped[0].reason, UndoSkipReason::NotFound);
    assert!(!rig.path("c.txt").exists());
}

#[test]
fn a_different_file_at_the_same_place_is_never_moved() {
    let (mut rig, batch) = applied();
    // The user deleted the moved file and made a new one with the same name.
    fs::remove_file(rig.path("c2.txt")).unwrap();
    rig.file("c2.txt", "a new file");
    let report = rig.undo(batch, Select::Operations(&[4])).unwrap();
    assert_eq!(report.skipped[0].reason, UndoSkipReason::IdentityMismatch);
    assert_eq!(rig.text("c2.txt"), "a new file");
    assert!(!rig.path("c.txt").exists());
}

#[test]
fn undoing_a_trash_restores_the_file_and_never_replaces_what_took_its_place() {
    let (mut rig, batch) = applied();
    // Operation 3 trashed b.txt. Something else took the name.
    rig.file("b.txt", "someone else's");
    let report = rig.undo(batch, Select::Operations(&[3])).unwrap();
    assert_eq!((report.batch.done, report.batch.failed), (0, 1));
    assert_eq!(rig.text("b.txt"), "someone else's");
    assert_eq!(
        rig.entries(report.batch.batch)[0].error,
        Some(ErrorCode::Conflict)
    );
    assert_nothing_lost(&rig, "a refused restore");

    // Once the name is free, the same undo works.
    fs::remove_file(rig.path("b.txt")).unwrap();
    let report = rig.undo(batch, Select::Operations(&[3])).unwrap();
    assert_eq!(report.batch.done, 1);
    assert_eq!(rig.text("b.txt"), "B");
}

#[test]
fn a_file_the_user_emptied_from_the_trash_fails_to_restore_and_says_so() {
    let (mut rig, batch) = applied();
    let items = rig.trash_dir.join("items");
    for entry in fs::read_dir(&items).unwrap().flatten() {
        fs::remove_file(entry.path()).unwrap();
    }
    let report = rig.undo(batch, Select::Operations(&[3])).unwrap();
    assert_eq!(report.batch.failed, 1);
    assert_eq!(
        rig.entries(report.batch.batch)[0].error,
        Some(ErrorCode::NotFound)
    );
}

#[test]
fn a_folder_the_batch_made_goes_only_if_it_is_still_empty() {
    let (mut rig, batch) = applied();
    // The user put a file in `new` next to a.txt, and took a.txt out.
    fs::rename(rig.path("new/a.txt"), rig.path("a.txt")).unwrap();
    rig.file("new/theirs.txt", "theirs");
    // Removing a folder isn't one of the user's files: not counted, but the Undo is partial.
    let report = rig.undo(batch, Select::Operations(&[0])).unwrap();
    assert_eq!(report.batch.status, BatchStatus::Partial);
    assert_eq!(rig.text("new/theirs.txt"), "theirs");
    // Empty, it goes.
    fs::remove_file(rig.path("new/theirs.txt")).unwrap();
    let report = rig.undo(batch, Select::Operations(&[0])).unwrap();
    assert_eq!(report.batch.status, BatchStatus::Completed);
    assert!(!rig.path("new").exists());
}

#[test]
fn a_folder_the_batch_removed_is_made_again() {
    let (mut rig, batch) = applied();
    assert!(!rig.path("old").exists());
    rig.undo(batch, Select::Operations(&[5])).unwrap();
    assert!(rig.path("old").is_dir());
}

#[test]
fn what_was_deleted_for_good_and_what_has_no_place_in_the_trash_cannot_be_undone() {
    // A volume without a Trash, and the user's consent to delete.
    let mut rig = Rig::with_caps(caps(TrashSupport::No, true));
    rig.file("gone.txt", "G");
    let plan = rig.plan(vec![rig.trash_op("gone.txt")]);
    let request = ApplyRequest {
        policy: kipple_core::journal::ApplyPolicy {
            allow_permanent_delete: true,
            ..kipple_core::journal::ApplyPolicy::manual()
        },
        permanent_delete_consent: Some(1),
        ..ApplyRequest::manual()
    };
    let report = rig
        .try_apply(&plan, &request, &kipple_engine::executor::NoFaults)
        .unwrap();
    assert_eq!(report.done, 1);
    let undone = rig.undo(report.batch, Select::Batch).unwrap();
    assert_eq!(undone.skipped[0].reason, UndoSkipReason::PermanentlyDeleted);
    assert!(!rig.path("gone.txt").exists());
}

#[test]
fn a_trash_that_could_not_say_where_it_went_is_reported_not_guessed() {
    let (mut rig, plan) = scenario();
    rig.trash.backend().forget_next_location();
    let report = rig.apply(&plan);
    assert_eq!(report.unknown, 1);
    let undone = rig.undo(report.batch, Select::Batch).unwrap();
    assert_eq!(undone.skipped.len(), 1);
    assert_eq!(undone.skipped[0].reason, UndoSkipReason::LocationUnknown);
    // The rest went back.
    let mut expected = original_names();
    expected.remove("b.txt");
    assert_eq!(names(&rig), expected);
    assert_nothing_lost(&rig, "unknown trash");
}

#[test]
fn undoing_twice_does_nothing_the_second_time() {
    let (mut rig, batch) = applied();
    rig.undo(batch, Select::Batch).unwrap();
    // Nothing moves again: what is already back is skipped by identity, the restore finds the
    // name taken, and a case-only rename back onto itself changes nothing.
    let again = rig.undo(batch, Select::Batch).unwrap();
    assert!(again.skipped.len() >= 2, "{again:?}");
    assert_eq!(names(&rig), original_names());
    assert_eq!(rig.text("b.txt"), "B");
    assert_nothing_lost(&rig, "undone twice");
}

#[test]
fn only_a_finished_batch_can_be_undone() {
    let (mut rig, _plan) = scenario();
    assert!(matches!(
        rig.undo(BatchId(99), Select::Batch),
        Err(ExecutorError::NotUndoable)
    ));
    let (mut rig2, plan) = scenario();
    let crashed = rig2.try_apply(
        &plan,
        &ApplyRequest::manual(),
        &common::crash_at(kipple_engine::executor::FaultPoint {
            seq: 3,
            step: "",
            phase: kipple_engine::executor::Phase::Before,
        }),
    );
    assert!(crashed.is_err());
    let batch = rig2
        .db
        .batches_with_status(&[BatchStatus::Running])
        .unwrap()[0]
        .id;
    assert!(matches!(
        rig2.undo(batch, Select::Batch),
        Err(ExecutorError::NotUndoable)
    ));
    let _ = &mut rig;
}
