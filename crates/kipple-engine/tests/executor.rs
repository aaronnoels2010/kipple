// SPDX-License-Identifier: GPL-3.0-or-later
//! The Executor against real temp folders and a real state.db.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

mod common;

use std::cell::{Cell, RefCell};
use std::fs;

use common::{Options, Rig, caps};
use kipple_core::item::ItemKind;
use kipple_core::journal::{ApplyPolicy, BatchStatus, EntryStatus, ErrorCode, OnExceed};
use kipple_core::location::TrashSupport;
use kipple_core::plan::{Operation, Plan, PlanKind};
use kipple_core::time::Timestamp;
use kipple_engine::executor::{
    ApplyEvent, ApplyRequest, ExecutorError, Fault, FaultPoint, GroupCommit, NoFaults, Phase,
};
use kipple_index::EntryRow;

fn statuses(entries: &[EntryRow]) -> Vec<EntryStatus> {
    entries.iter().map(|e| e.status).collect()
}

fn error_of(entry: &EntryRow) -> ErrorCode {
    entry.error.expect("an error code")
}

fn params(entry: &EntryRow) -> serde_json::Value {
    serde_json::from_str(entry.error_params_json.as_deref().unwrap_or("null")).unwrap()
}

// ---- the operations ---------------------------------------------------------------------

#[test]
fn a_move_goes_through_and_is_journaled() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    assert_eq!((report.done, report.ops_total), (1, 1));
    assert_eq!(rig.text("sub/a.txt"), "one");
    assert!(!rig.path("a.txt").exists());

    let entries = rig.entries(report.batch);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, EntryStatus::Done);
    assert_eq!(entries[0].src_path, Some(rig.path("a.txt")));
    assert_eq!(entries[0].dst_path, Some(rig.path("sub/a.txt")));
    assert!(entries[0].identity_json.is_some() && entries[0].content_json.is_some());
    let undo: serde_json::Value =
        serde_json::from_str(entries[0].undo_json.as_deref().unwrap()).unwrap();
    assert_eq!(undo["undo"], "moved");
    // The identity after: the same file, now at the new path (what Undo checks).
    assert_eq!(
        undo["after"]["path"],
        rig.path("sub/a.txt").to_str().unwrap()
    );
    assert_eq!(
        undo["after"]["file"],
        entries[0]
            .identity_json
            .as_ref()
            .map(|j| { serde_json::from_str::<serde_json::Value>(j).unwrap()["file"].clone() })
            .unwrap()
    );
}

#[test]
fn the_batch_row_says_what_was_asked_and_what_came_of_it() {
    let mut rig = Rig::new();
    rig.file("a.txt", "12345");
    rig.file("b.txt", "123");
    rig.dir("sub");
    let plan = rig.plan(vec![
        rig.mv("a.txt", "sub/a.txt"),
        rig.mv("b.txt", "sub/b.txt"),
    ]);
    let request = ApplyRequest {
        source_ref: Some("rule:7".into()),
        ..ApplyRequest::manual()
    };
    let report = rig.try_apply(&plan, &request, &NoFaults).unwrap();
    let row = rig.db.batch(report.batch).unwrap().unwrap();
    assert_eq!(row.status, BatchStatus::Completed);
    assert_eq!(row.plan_id.as_deref(), Some("plan-1"));
    assert_eq!(row.source_kind, PlanKind::Manual);
    assert_eq!(row.source_ref.as_deref(), Some("rule:7"));
    assert_eq!((row.op_count, row.bytes), (2, 8));
    assert!(row.started_at.is_some() && row.finished_at.is_some());
    assert_eq!(row.summary_code.as_deref(), Some("batch_applied"));
    let summary: serde_json::Value =
        serde_json::from_str(row.summary_params_json.as_deref().unwrap()).unwrap();
    assert_eq!(
        (summary["done"].as_u64(), summary["bytes"].as_u64()),
        (Some(2), Some(8))
    );
    assert_eq!(report.bytes_done, 8);
}

#[test]
fn a_rename_goes_through() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.rename("a.txt", "b.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    assert_eq!(rig.text("b.txt"), "one");
    assert!(!rig.path("a.txt").exists());
    let entries = rig.entries(report.batch);
    assert_eq!(entries.len(), 1, "a plain rename is one step");
    assert_eq!(entries[0].step, "");
}

#[test]
fn a_trash_records_where_the_item_went_before_it_is_done() {
    let mut rig = Rig::new();
    rig.file("a.txt", "precious");
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    assert!(!rig.path("a.txt").exists());

    let entries = rig.entries(report.batch);
    assert_eq!(entries[0].status, EntryStatus::Done);
    let location = Rig::trash_location(&entries[0]);
    // The recorded location is enough to get it back.
    rig.restore(&location, &rig.path("a.txt"));
    assert_eq!(rig.text("a.txt"), "precious");
}

#[test]
fn a_trash_the_last_check_refuses_is_skipped_with_its_reason() {
    struct Refuse;
    impl kipple_engine::executor::TrashCheck for Refuse {
        fn before_trash(&self, target: &kipple_core::plan::Source) -> Result<(), &'static str> {
            if target.path().ends_with("dup.txt") {
                Err("duplicate_changed")
            } else {
                Ok(())
            }
        }
    }
    let mut rig = Rig::new();
    rig.file("dup.txt", "copy");
    rig.file("other.txt", "x");
    let plan = rig.plan(vec![rig.trash_op("dup.txt"), rig.trash_op("other.txt")]);
    let report = rig
        .run(
            &plan,
            &ApplyRequest::manual(),
            &NoFaults,
            &Options {
                trash_check: Some(&Refuse),
                ..Options::default()
            },
        )
        .unwrap();
    assert_eq!((report.done, report.failed), (1, 1));
    let entries = rig.entries(report.batch);
    assert_eq!(error_of(&entries[0]), ErrorCode::ContentChanged);
    assert_eq!(params(&entries[0])["reason"], "duplicate_changed");
    assert!(rig.path("dup.txt").exists() && !rig.path("other.txt").exists());
}

#[test]
fn a_folder_is_created_and_used_by_a_later_operation() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.create_dir("new"), rig.mv("a.txt", "new/a.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    assert_eq!(rig.text("new/a.txt"), "one");
    let entries = rig.entries(report.batch);
    let undo: serde_json::Value =
        serde_json::from_str(entries[0].undo_json.as_deref().unwrap()).unwrap();
    assert_eq!(undo["undo"], "created");
}

#[test]
fn the_report_and_the_progress_count_files_not_the_folders_made_for_them() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    let plan = rig.plan(vec![
        rig.create_dir("new"),
        rig.mv("a.txt", "new/a.txt"),
        rig.mv("b.txt", "new/b.txt"),
    ]);
    let clock = Cell::new(0);
    let (report, events) = rig.apply_with_events(
        &plan,
        &ApplyRequest::manual(),
        &clock,
        GroupCommit::default(),
    );
    assert_eq!(report.status, BatchStatus::Completed);
    assert_eq!((report.ops_total, report.done), (2, 2));
    let totals: Vec<usize> = events
        .iter()
        .filter_map(|e| match e {
            ApplyEvent::Progress(p) => Some(p.ops_total),
            _ => None,
        })
        .collect();
    assert!(
        !totals.is_empty() && totals.iter().all(|&t| t == 2),
        "{totals:?}"
    );
}

#[test]
fn a_folder_that_could_not_be_made_still_makes_the_batch_partial() {
    let mut rig = Rig::new();
    rig.file("new", "a file where the folder should go");
    let plan = rig.plan(vec![rig.create_dir("new")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Partial);
    assert_eq!((report.ops_total, report.done), (0, 0));
}

#[test]
fn an_empty_folder_is_removed() {
    let mut rig = Rig::new();
    rig.dir("old");
    let plan = rig.plan(vec![rig.remove_dir("old")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    assert!(!rig.path("old").exists());
    let entries = rig.entries(report.batch);
    assert!(
        entries[0]
            .undo_json
            .as_deref()
            .unwrap()
            .contains("removed_dir")
    );
}

#[test]
fn a_folder_that_is_not_empty_is_not_removed() {
    let mut rig = Rig::new();
    rig.file("old/keep.txt", "x");
    let plan = rig.plan(vec![rig.remove_dir("old")]);
    let report = rig.apply(&plan);
    // A folder step isn't one of the user's files: not counted, but the batch is partial.
    assert_eq!(report.status, BatchStatus::Partial);
    assert_eq!((report.done, report.failed), (0, 0));
    assert!(rig.path("old/keep.txt").exists());
    assert_eq!(error_of(&rig.entries(report.batch)[0]), ErrorCode::NotEmpty);
}

#[test]
fn a_folder_cannot_go_into_itself() {
    let mut rig = Rig::new();
    rig.dir("a/b");
    let plan = rig.plan(vec![rig.mv("a", "a/b/a")]);
    let report = rig.apply(&plan);
    assert_eq!(report.failed, 1);
    let entry = &rig.entries(report.batch)[0];
    assert_eq!(error_of(entry), ErrorCode::Conflict);
    assert_eq!(params(entry)["reason"], "into_itself");
    assert!(rig.path("a/b").is_dir());
}

#[test]
fn a_missing_destination_folder_fails_the_entry_and_not_the_batch() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    rig.dir("sub");
    let plan = rig.plan(vec![
        rig.mv("a.txt", "nowhere/a.txt"),
        rig.mv("b.txt", "sub/b.txt"),
    ]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Partial);
    assert_eq!((report.done, report.failed), (1, 1));
    assert_eq!(rig.text("sub/b.txt"), "two");
    assert_eq!(
        rig.text("a.txt"),
        "one",
        "the failed one stays where it was"
    );
    let entries = rig.entries(report.batch);
    assert_eq!(statuses(&entries), [EntryStatus::Failed, EntryStatus::Done]);
    assert_eq!(error_of(&entries[0]), ErrorCode::NotFound);
    assert_eq!(params(&entries[0])["role"], "destination");
    assert_eq!(report.errors, [(ErrorCode::NotFound, 1)]);
}

// ---- case-only renames --------------------------------------------------------------------

#[test]
fn a_case_only_rename_runs_in_two_journaled_steps_through_a_temporary_name() {
    let mut rig = Rig::with_caps(caps(TrashSupport::Yes, false));
    rig.file("Report.TXT", "one");
    let plan = rig.plan(vec![rig.rename("Report.TXT", "report.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    assert_eq!(
        (report.done, report.ops_total),
        (1, 1),
        "counted as one operation"
    );

    let names: Vec<_> = fs::read_dir(&rig.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        names,
        ["report.txt"],
        "the new spelling, and no temporary name left"
    );

    let entries = rig.entries(report.batch);
    assert_eq!(
        entries.iter().map(|e| e.step.as_str()).collect::<Vec<_>>(),
        ["to_temp", "to_final"]
    );
    assert_eq!(statuses(&entries), [EntryStatus::Done, EntryStatus::Done]);
    let tmp = entries[0]
        .tmp_path
        .clone()
        .expect("the temporary name is journaled");
    assert_eq!(entries[1].tmp_path.as_ref(), Some(&tmp));
    assert_eq!(tmp.parent(), Some(rig.root.as_path()));
    assert!(
        tmp.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".kipple-case-")
    );
    assert_eq!(entries[0].src_path, Some(rig.path("Report.TXT")));
    assert_eq!(entries[0].dst_path, Some(tmp.clone()));
    assert_eq!(entries[1].src_path, Some(tmp));
    assert_eq!(entries[1].dst_path, Some(rig.path("report.txt")));
    // Undo info on the last step, where the file ends up.
    assert!(entries[1].undo_json.is_some());
}

#[test]
fn a_case_only_rename_on_a_case_sensitive_volume_is_one_plain_step() {
    let mut rig = Rig::new();
    rig.file("Report.txt", "one");
    let plan = rig.plan(vec![rig.rename("Report.txt", "report.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Completed);
    let entries = rig.entries(report.batch);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].tmp_path, None);
}

#[test]
fn a_case_only_rename_that_fails_in_the_second_step_puts_the_file_back() {
    let mut rig = Rig::with_caps(caps(TrashSupport::Yes, false));
    rig.file("Report.TXT", "one");
    let plan = rig.plan(vec![rig.rename("Report.TXT", "report.txt")]);
    let hook = |p: &FaultPoint| {
        if p.step == "to_final" && p.phase == Phase::Before {
            Fault::Fail(std::io::ErrorKind::PermissionDenied)
        } else {
            Fault::None
        }
    };
    let report = rig
        .try_apply(&plan, &ApplyRequest::manual(), &hook)
        .unwrap();
    assert_eq!((report.done, report.failed), (0, 1));
    let names: Vec<_> = fs::read_dir(&rig.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["Report.TXT"], "back under its own name");
    let entries = rig.entries(report.batch);
    assert_eq!(
        statuses(&entries),
        [EntryStatus::Failed, EntryStatus::Failed]
    );
    assert_eq!(error_of(&entries[1]), ErrorCode::PermissionDenied);
}

#[test]
fn a_case_only_rename_that_fails_in_the_first_step_skips_the_second() {
    let mut rig = Rig::with_caps(caps(TrashSupport::Yes, false));
    rig.file("Report.TXT", "one");
    let plan = rig.plan(vec![rig.rename("Report.TXT", "report.txt")]);
    let hook = |p: &FaultPoint| {
        if p.step == "to_temp" && p.phase == Phase::Before {
            Fault::Fail(std::io::ErrorKind::PermissionDenied)
        } else {
            Fault::None
        }
    };
    let report = rig
        .try_apply(&plan, &ApplyRequest::manual(), &hook)
        .unwrap();
    assert_eq!(report.failed, 1);
    let entries = rig.entries(report.batch);
    assert_eq!(
        statuses(&entries),
        [EntryStatus::Failed, EntryStatus::Skipped]
    );
    assert_eq!(error_of(&entries[1]), ErrorCode::PreviousStepFailed);
    assert_eq!(rig.text("Report.TXT"), "one");
}

// ---- what is re-checked at apply time ------------------------------------------------------

#[test]
fn a_conflict_found_at_apply_time_skips_the_operation_and_touches_nothing() {
    let mut rig = Rig::new();
    rig.file("a.txt", "new");
    rig.file("sub/a.txt", "old");
    let plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Partial);
    assert_eq!((report.done, report.skipped), (0, 1));
    assert_eq!(rig.text("sub/a.txt"), "old");
    assert_eq!(rig.text("a.txt"), "new");
    let entry = &rig.entries(report.batch)[0];
    assert_eq!(entry.status, EntryStatus::Skipped);
    assert_eq!(error_of(entry), ErrorCode::Conflict);
}

#[test]
fn something_that_appears_at_the_destination_after_validation_is_never_replaced() {
    // The no-overwrite primitive is the real guard: the Validator's picture can be a moment old.
    let mut rig = Rig::new();
    rig.file("a.txt", "new");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    let late = rig.path("sub/a.txt");
    let hook = move |p: &FaultPoint| {
        if p.phase == Phase::Before {
            fs::write(&late, "late arrival").unwrap();
        }
        Fault::None
    };
    let report = rig
        .try_apply(&plan, &ApplyRequest::manual(), &hook)
        .unwrap();
    assert_eq!((report.done, report.failed), (0, 1));
    assert_eq!(rig.text("sub/a.txt"), "late arrival");
    assert_eq!(rig.text("a.txt"), "new");
    assert_eq!(error_of(&rig.entries(report.batch)[0]), ErrorCode::Conflict);
}

#[test]
fn a_file_that_changed_since_the_plan_is_not_touched() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    fs::write(rig.path("a.txt"), "edited since the review").unwrap();
    let report = rig.apply(&plan);
    assert_eq!(report.failed, 1);
    assert_eq!(
        error_of(&rig.entries(report.batch)[0]),
        ErrorCode::ContentChanged
    );
    assert_eq!(rig.text("a.txt"), "edited since the review");
}

#[test]
fn a_different_file_at_the_same_path_is_not_touched() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    // Replace it with another file: made first, so it can't reuse the old file's ID.
    rig.file("other.txt", "one");
    fs::remove_file(rig.path("a.txt")).unwrap();
    fs::rename(rig.path("other.txt"), rig.path("a.txt")).unwrap();
    let report = rig.apply(&plan);
    assert_eq!(report.failed, 1);
    assert_eq!(
        error_of(&rig.entries(report.batch)[0]),
        ErrorCode::IdentityMismatch
    );
    assert_eq!(rig.text("a.txt"), "one", "still there, not trashed");
}

/// The real file operations, but the folder at `path` says it was born at `born`: a new folder
/// that got the old one's ID (Linux reuses inode numbers at once), made to order.
struct Reborn {
    path: PathBuf,
    born: Timestamp,
}

impl FileOps for Reborn {
    fn stat(&self, path: &Path) -> io::Result<DirEntry> {
        let mut entry = NativeFileOps.stat(path)?;
        if path == self.path {
            entry.created = Some(self.born);
        }
        Ok(entry)
    }
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        NativeFileOps.rename_no_replace(from, to)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        NativeFileOps.create_dir(path)
    }
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        NativeFileOps.remove_empty_dir(path)
    }
    fn remove_permanently(&self, path: &Path, keep: &dyn Fn(&Path) -> bool) -> io::Result<()> {
        NativeFileOps.remove_permanently(path, keep)
    }
}

/// Applies `plan` with the folder `photos` born at `born`; its entry's error, if any.
fn apply_with_photos_born(rig: &mut Rig, plan: &Plan, born: Timestamp) -> Option<ErrorCode> {
    let files = Reborn {
        path: rig.path("photos"),
        born,
    };
    let options = Options {
        files: Some(&files),
        ..Options::default()
    };
    let report = rig
        .run(plan, &ApplyRequest::manual(), &NoFaults, &options)
        .expect("applied");
    rig.entries(report.batch)[0].error
}

#[test]
fn a_folder_that_is_one_item_goes_to_the_trash_whatever_size_it_was_indexed_with() {
    let mut rig = Rig::new();
    rig.file("app/node_modules/x.js", "12345");
    let mut op = rig.trash_op("app/node_modules");
    let Operation::Trash { target } = &mut op else {
        panic!("a trash");
    };
    target.kind = ItemKind::Bundle;
    target.content.size = 999;
    let plan = rig.plan(vec![op]);
    rig.apply(&plan);
    assert!(!rig.path("app/node_modules").exists());
}

#[test]
fn a_folder_born_after_its_plan_is_never_moved_renamed_or_trashed() {
    let mut rig = Rig::new();
    rig.file("photos/a.jpg", "A");
    rig.dir("elsewhere");
    let ops = [
        rig.mv("photos", "elsewhere/photos"),
        rig.rename("photos", "pictures"),
        rig.trash_op("photos"),
    ];
    for op in ops {
        let Some(seen) = op.source().and_then(|s| s.content.changed) else {
            panic!("the plan saw the folder's ctime");
        };
        let plan = rig.plan(vec![op]);
        let error = apply_with_photos_born(&mut rig, &plan, Timestamp(seen.0 + 1));
        assert_eq!(error, Some(ErrorCode::IdentityMismatch), "{plan:?}");
        assert_eq!(rig.text("photos/a.jpg"), "A", "left where it is");
    }
}

#[test]
fn a_folder_born_when_its_plan_saw_it_last_change_is_that_folder() {
    // A folder nothing changed since it was made has its birth time as its ctime, and a file
    // put in it later changes its stamps: still the same folder.
    let mut rig = Rig::new();
    rig.dir("photos");
    let op = rig.rename("photos", "pictures");
    let seen = op.source().and_then(|s| s.content.changed).unwrap();
    rig.file("photos/a.jpg", "A");
    let plan = rig.plan(vec![op]);
    assert_eq!(apply_with_photos_born(&mut rig, &plan, seen), None);
    assert_eq!(rig.text("pictures/a.jpg"), "A");
}

#[test]
fn without_the_ctime_a_folder_born_after_the_plan_was_made_is_another_folder() {
    let mut rig = Rig::new();
    rig.dir("photos");
    let mut op = rig.rename("photos", "pictures");
    if let kipple_core::plan::Operation::Rename { from, .. } = &mut op {
        from.content.changed = None;
    }
    let mut plan = rig.plan(vec![op]);
    plan.created_at = Timestamp(5_000);
    let error = apply_with_photos_born(&mut rig, &plan, Timestamp(5_001));
    assert_eq!(error, Some(ErrorCode::IdentityMismatch));
    assert!(rig.path("photos").is_dir());
    assert_eq!(
        apply_with_photos_born(&mut rig, &plan, Timestamp(4_999)),
        None
    );
    assert!(rig.path("pictures").is_dir());
}

#[test]
fn a_file_that_is_gone_is_not_found() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    fs::remove_file(rig.path("a.txt")).unwrap();
    let report = rig.apply(&plan);
    let entry = &rig.entries(report.batch)[0];
    assert_eq!(error_of(entry), ErrorCode::NotFound);
    assert_eq!(params(entry)["role"], "source");
}

#[test]
fn a_file_another_program_holds_is_skipped_with_the_app() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    rig.facts
        .locks
        .insert(rig.path("a.txt"), Some("Word".into()));
    let report = rig.apply(&plan);
    let entry = &rig.entries(report.batch)[0];
    assert_eq!(entry.status, EntryStatus::Skipped);
    assert_eq!(error_of(entry), ErrorCode::LockedByProcess);
    assert_eq!(params(entry)["app"], "Word");
    assert_eq!(rig.text("a.txt"), "one");
}

#[test]
fn an_invalid_name_is_skipped() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.rename("a.txt", "x/../../y.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.skipped + report.failed, 1);
    assert_eq!(rig.text("a.txt"), "one");
    assert!(!rig.root.parent().unwrap().join("y.txt").exists());
}

#[test]
fn error_parameters_never_hold_a_path() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    let plan = rig.plan(vec![
        rig.mv("a.txt", "nowhere/a.txt"),
        rig.rename("b.txt", "x/../y"),
    ]);
    let report = rig.apply(&plan);
    let root = rig.root.to_string_lossy().into_owned();
    for entry in rig.entries(report.batch) {
        let json = entry.error_params_json.unwrap_or_default();
        assert!(!json.contains(&root) && !json.contains("a.txt"), "{json}");
    }
    let row = rig.db.batch(report.batch).unwrap().unwrap();
    assert!(!row.summary_params_json.unwrap().contains(&root));
}

// ---- Trash and permanent delete -----------------------------------------------------------

#[test]
fn a_trash_that_cannot_say_where_it_went_is_unknown_not_done() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.trash.backend().forget_next_location();
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Partial);
    assert_eq!((report.done, report.unknown), (0, 1));
    let entry = &rig.entries(report.batch)[0];
    assert_eq!(entry.status, EntryStatus::Unknown);
    assert_eq!(error_of(entry), ErrorCode::TrashLocationUnknown);
    assert!(!rig.path("a.txt").exists());
}

#[test]
fn a_volume_without_a_trash_blocks_a_trash_unless_the_user_consents() {
    let mut rig = Rig::with_caps(caps(TrashSupport::No, true));
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    let report = rig.apply(&plan);
    assert_eq!((report.done, report.skipped), (0, 1));
    assert_eq!(
        error_of(&rig.entries(report.batch)[0]),
        ErrorCode::NoTrashOnVolume
    );
    assert_eq!(rig.text("a.txt"), "one");
    assert!(rig.trash.backend().trashed().is_empty());
}

fn consent(n: usize) -> ApplyRequest {
    ApplyRequest {
        permanent_delete_consent: Some(n),
        ..ApplyRequest::manual()
    }
}

#[test]
fn with_consent_a_file_is_deleted_for_good_and_journaled_as_such() {
    let mut rig = Rig::with_caps(caps(TrashSupport::No, true));
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    let plan = rig.plan(vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")]);
    let report = rig.try_apply(&plan, &consent(2), &NoFaults).unwrap();
    assert_eq!((report.status, report.done), (BatchStatus::Completed, 2));
    assert!(!rig.path("a.txt").exists() && !rig.path("b.txt").exists());
    assert!(
        rig.trash.backend().trashed().is_empty(),
        "the Trash was never called"
    );
    for entry in rig.entries(report.batch) {
        assert_eq!(entry.status, EntryStatus::Done);
        assert!(entry.undo_json.unwrap().contains("permanently_deleted"));
    }
}

#[test]
fn the_user_can_delete_for_good_instead_of_the_trash() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    let plan = rig.plan(vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")]);
    // Fewer than there are was never agreed to: the Trash, which can be undone.
    let all = |n| ApplyRequest {
        permanent_delete_all: true,
        ..consent(n)
    };
    let report = rig.try_apply(&plan, &all(1), &NoFaults).unwrap();
    assert_eq!((report.done, report.deleted), (2, 0));
    assert_eq!(rig.trash.backend().trashed().len(), 2);

    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    let plan = rig.plan(vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")]);
    let report = rig.try_apply(&plan, &all(2), &NoFaults).unwrap();
    assert_eq!((report.done, rig.path("a.txt").exists()), (2, false));
    assert!(rig.trash.backend().trashed().is_empty());
    assert_eq!(report.deleted, 2);

    // A rule can't, whatever it asks for.
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    let rule = ApplyRequest {
        policy: ApplyPolicy::rule(),
        ..all(1)
    };
    rig.try_apply(&plan, &rule, &NoFaults).unwrap();
    assert_eq!(rig.trash.backend().trashed().len(), 1);
}

#[test]
fn consent_covers_the_files_the_dry_run_offered_not_just_as_many() {
    let mut rig = Rig::new();
    for name in ["a.txt", "b.txt", "c.txt"] {
        rig.file(name, name);
    }
    let ops = ["a.txt", "b.txt", "c.txt"]
        .map(|n| rig.trash_op(n))
        .to_vec();
    let mut plan = rig.plan(ops);
    // At the review c.txt was in use, so "delete 2" was about a.txt and b.txt.
    rig.facts.locks.insert(rig.path("c.txt"), None);
    rig.sync_facts();
    plan.issues = kipple_engine::validator::validate(&plan.operations, &rig.facts);
    plan.validated_at = Some(Timestamp(1));
    assert_eq!(plan.issues.len(), 1);
    // Now a.txt is in use and c.txt is free: still two.
    rig.facts.locks.clear();
    rig.facts.locks.insert(rig.path("a.txt"), None);
    let request = ApplyRequest {
        permanent_delete_all: true,
        ..consent(2)
    };
    let report = rig.try_apply(&plan, &request, &NoFaults).unwrap();
    assert_eq!((report.deleted, report.done, report.skipped), (1, 2, 1));
    assert!(!rig.path("b.txt").exists());
    assert_eq!(
        rig.trash.backend().trashed().len(),
        1,
        "c.txt can come back"
    );
}

#[test]
fn a_folder_with_something_protected_in_it_is_never_deleted_for_good() {
    let mut rig = Rig::new();
    for (folder, inside) in [("held", ".Trashes"), ("project", ".git")] {
        std::fs::create_dir_all(rig.path(folder).join("deep").join(inside)).unwrap();
        std::fs::write(rig.path(folder).join("deep").join(inside).join("x"), "x").unwrap();
    }
    let plan = rig.plan(vec![rig.trash_op("held"), rig.trash_op("project")]);
    let request = ApplyRequest {
        permanent_delete_all: true,
        ..consent(2)
    };
    let report = rig.try_apply(&plan, &request, &NoFaults).unwrap();
    // The dry run never showed the protected folder, so it stays, and all around it. A repository
    // may go as a whole.
    assert_eq!((report.deleted, report.failed), (1, 1));
    assert_eq!(
        error_of(&rig.entries(report.batch)[0]),
        ErrorCode::Protected
    );
    assert!(rig.path("held/deep/.Trashes/x").exists());
    assert!(!rig.path("project").exists());
}

#[test]
fn consent_for_another_number_of_files_does_not_count() {
    // "delete 3" was typed for a plan that now has 2: nothing is deleted for good.
    let mut rig = Rig::with_caps(caps(TrashSupport::No, true));
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    let plan = rig.plan(vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")]);
    for wrong in [0, 1, 3] {
        let report = rig.try_apply(&plan, &consent(wrong), &NoFaults).unwrap();
        assert_eq!(report.skipped, 2, "consent for {wrong}");
    }
    assert_eq!(
        (rig.text("a.txt"), rig.text("b.txt")),
        ("one".into(), "two".into())
    );
}

#[test]
fn a_rule_can_never_delete_permanently_even_with_consent() {
    let mut rig = Rig::with_caps(caps(TrashSupport::No, true));
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    let request = ApplyRequest {
        policy: ApplyPolicy::rule(),
        permanent_delete_consent: Some(1),
        ..ApplyRequest::manual()
    };
    let report = rig.try_apply(&plan, &request, &NoFaults).unwrap();
    assert_eq!((report.done, report.skipped), (0, 1));
    assert_eq!(
        error_of(&rig.entries(report.batch)[0]),
        ErrorCode::NoTrashOnVolume
    );
    assert_eq!(rig.text("a.txt"), "one");
}

#[test]
fn consent_does_not_override_other_problems_of_the_operation() {
    let mut rig = Rig::with_caps(caps(TrashSupport::No, true));
    rig.file("a.txt", "one");
    let plan = rig.plan(vec![rig.trash_op("a.txt")]);
    rig.facts.locks.insert(rig.path("a.txt"), None);
    let report = rig.try_apply(&plan, &consent(1), &NoFaults).unwrap();
    assert_eq!(report.skipped, 1);
    assert_eq!(rig.text("a.txt"), "one");
}

// ---- the apply policy ---------------------------------------------------------------------

fn many_moves(rig: &Rig, n: usize) -> Plan {
    rig.dir("sub");
    let ops = (0..n)
        .map(|i| {
            rig.file(&format!("f{i}.txt"), "x");
            rig.mv(&format!("f{i}.txt"), &format!("sub/f{i}.txt"))
        })
        .collect();
    rig.plan(ops)
}

fn limited(max_ops: usize, on_exceed: OnExceed, confirmed: bool) -> ApplyRequest {
    ApplyRequest {
        policy: ApplyPolicy {
            max_ops: Some(max_ops),
            max_bytes: None,
            on_exceed,
            allow_permanent_delete: false,
        },
        confirmed,
        ..ApplyRequest::manual()
    }
}

#[test]
fn a_plan_over_the_limit_asks_first_and_writes_nothing() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 3);
    let error = rig
        .try_apply(&plan, &limited(2, OnExceed::Ask, false), &NoFaults)
        .unwrap_err();
    assert!(matches!(
        error,
        ExecutorError::NeedsConfirmation { ops: 3, .. }
    ));
    assert!(
        rig.db
            .batches_with_status(BatchStatus::ALL)
            .unwrap()
            .is_empty()
    );
    assert!(rig.path("f0.txt").exists(), "nothing was changed");

    let report = rig
        .try_apply(&plan, &limited(2, OnExceed::Ask, true), &NoFaults)
        .unwrap();
    assert_eq!(report.done, 3);
}

#[test]
fn a_plan_over_the_limit_is_refused_when_the_policy_says_abort() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 3);
    // Confirmation doesn't matter for Abort.
    let error = rig
        .try_apply(&plan, &limited(2, OnExceed::Abort, true), &NoFaults)
        .unwrap_err();
    assert!(matches!(
        error,
        ExecutorError::PolicyExceeded { ops: 3, .. }
    ));
    assert!(
        rig.db
            .batches_with_status(BatchStatus::ALL)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_plan_at_the_limit_goes_ahead() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 2);
    let report = rig
        .try_apply(&plan, &limited(2, OnExceed::Abort, false), &NoFaults)
        .unwrap();
    assert_eq!(report.done, 2);
}

#[test]
fn the_byte_limit_counts_the_sizes_of_the_files() {
    let mut rig = Rig::new();
    rig.file("big.txt", "0123456789");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.mv("big.txt", "sub/big.txt")]);
    let request = ApplyRequest {
        policy: ApplyPolicy {
            max_ops: None,
            max_bytes: Some(9),
            on_exceed: OnExceed::Abort,
            allow_permanent_delete: false,
        },
        ..ApplyRequest::manual()
    };
    let error = rig.try_apply(&plan, &request, &NoFaults).unwrap_err();
    assert!(matches!(
        error,
        ExecutorError::PolicyExceeded { bytes: 10, .. }
    ));
}

#[test]
fn rules_pause_at_a_hundred_operations() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 101);
    let request = ApplyRequest {
        policy: ApplyPolicy::rule(),
        ..ApplyRequest::manual()
    };
    assert!(matches!(
        rig.try_apply(&plan, &request, &NoFaults),
        Err(ExecutorError::NeedsConfirmation { ops: 101, .. })
    ));
}

#[test]
fn an_expired_plan_is_refused() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.dir("sub");
    let mut plan = rig.plan(vec![rig.mv("a.txt", "sub/a.txt")]);
    plan.expires_at = Timestamp(1);
    assert!(matches!(
        rig.try_apply(&plan, &ApplyRequest::manual(), &NoFaults),
        Err(ExecutorError::Expired)
    ));
    assert!(rig.path("a.txt").exists());
    assert!(
        rig.db
            .batches_with_status(BatchStatus::ALL)
            .unwrap()
            .is_empty()
    );
}

// ---- the journal while it runs -------------------------------------------------------------

#[test]
fn every_entry_is_pending_in_the_committed_journal_before_the_first_operation() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    rig.file("Case.TXT", "three");
    rig.dir("sub");
    let plan = rig.plan(vec![
        rig.mv("a.txt", "sub/a.txt"),
        rig.trash_op("b.txt"),
        rig.rename("Case.TXT", "case.txt"),
    ]);
    let db_path = rig.db_path.clone();
    let seen = RefCell::new(None);
    let hook = |p: &FaultPoint| {
        if (p.seq, p.phase) == (0, Phase::Before) {
            // Another connection sees only what is committed.
            let db = kipple_index::StateDb::open(&db_path).unwrap();
            let batches = db.batches_with_status(BatchStatus::ALL).unwrap();
            let entries = db.entries(batches[0].id).unwrap();
            *seen.borrow_mut() = Some((batches[0].status, statuses(&entries), entries.len()));
        }
        Fault::None
    };
    rig.try_apply(&plan, &ApplyRequest::manual(), &hook)
        .unwrap();
    let (status, entry_statuses, count) = seen.into_inner().expect("the hook ran");
    assert_eq!(status, BatchStatus::Running);
    assert_eq!(count, 3);
    assert!(entry_statuses.iter().all(|s| *s == EntryStatus::Pending));
}

#[test]
fn status_updates_are_group_committed_but_a_trash_is_committed_at_once() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    rig.file("c.txt", "three");
    rig.dir("sub");
    let plan = rig.plan(vec![
        rig.mv("a.txt", "sub/a.txt"),
        rig.mv("b.txt", "sub/b.txt"),
        rig.trash_op("c.txt"),
    ]);
    let db_path = rig.db_path.clone();
    let seen = RefCell::new(Vec::new());
    let hook = |p: &FaultPoint| {
        // Before each operation: what a second connection sees.
        if p.phase == Phase::Before {
            let db = kipple_index::StateDb::open(&db_path).unwrap();
            let batch = db.batches_with_status(BatchStatus::ALL).unwrap()[0].id;
            seen.borrow_mut()
                .push((p.seq, statuses(&db.entries(batch).unwrap())));
        }
        Fault::None
    };
    let clock = Cell::new(5);
    let options = common::Options {
        clock: Some(&clock),
        group: Some(GroupCommit {
            max_entries: 1000,
            max_wait_ns: i64::MAX,
        }),
        events: None,
        ..Options::default()
    };
    let report = rig
        .run(&plan, &ApplyRequest::manual(), &hook, &options)
        .unwrap();
    assert_eq!(report.done, 3);
    use EntryStatus::{Done, Pending};
    let seen = seen.into_inner();
    // The two moves are still only in memory when the Trash starts...
    assert_eq!(seen[2], (2, vec![Pending, Pending, Pending]));
    // ...and at the end (the fault point after the last operation) the Trash entry has pushed
    // the whole group to disk.
    assert_eq!(seen[3], (3, vec![Done, Done, Done]));
}

#[test]
fn a_trash_entry_is_on_disk_with_its_location_the_moment_it_is_done() {
    let mut rig = Rig::new();
    rig.file("a.txt", "one");
    rig.file("b.txt", "two");
    rig.dir("sub");
    let plan = rig.plan(vec![rig.trash_op("a.txt"), rig.mv("b.txt", "sub/b.txt")]);
    let db_path = rig.db_path.clone();
    let seen = RefCell::new(None);
    let hook = |p: &FaultPoint| {
        if (p.seq, p.phase) == (1, Phase::Before) {
            let db = kipple_index::StateDb::open(&db_path).unwrap();
            let batch = db.batches_with_status(BatchStatus::ALL).unwrap()[0].id;
            *seen.borrow_mut() = Some(db.entries(batch).unwrap().remove(0));
        }
        Fault::None
    };
    let options = common::Options {
        group: Some(GroupCommit {
            max_entries: 1000,
            max_wait_ns: i64::MAX,
        }),
        ..Default::default()
    };
    rig.run(&plan, &ApplyRequest::manual(), &hook, &options)
        .unwrap();
    let entry = seen.into_inner().unwrap();
    assert_eq!(entry.status, EntryStatus::Done);
    let _ = Rig::trash_location(&entry);
}

#[test]
fn the_group_is_written_when_it_is_full_or_old() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 4);
    let db_path = rig.db_path.clone();
    let seen = RefCell::new(Vec::new());
    let hook = |p: &FaultPoint| {
        if p.phase == Phase::Before && p.seq > 0 {
            let db = kipple_index::StateDb::open(&db_path).unwrap();
            let batch = db.batches_with_status(BatchStatus::ALL).unwrap()[0].id;
            let done = statuses(&db.entries(batch).unwrap())
                .iter()
                .filter(|s| **s == EntryStatus::Done)
                .count();
            seen.borrow_mut().push(done);
        }
        Fault::None
    };
    let options = common::Options {
        group: Some(GroupCommit {
            max_entries: 2,
            max_wait_ns: i64::MAX,
        }),
        ..Default::default()
    };
    rig.run(&plan, &ApplyRequest::manual(), &hook, &options)
        .unwrap();
    // Seen before ops 1, 2, 3 and the end: the group of two is flushed after every second one.
    assert_eq!(seen.into_inner(), [0, 2, 2, 4]);
}

// ---- progress ------------------------------------------------------------------------------

#[test]
fn progress_events_are_throttled_and_the_last_event_is_the_result() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 5);
    // The clock stands still: one progress event, then the result.
    let clock = Cell::new(1_000);
    let (report, events) = rig.apply_with_events(
        &plan,
        &ApplyRequest::manual(),
        &clock,
        GroupCommit::default(),
    );
    assert_eq!(report.done, 5);
    let progress = events
        .iter()
        .filter(|e| matches!(e, ApplyEvent::Progress(_)))
        .count();
    assert_eq!(progress, 1, "{events:?}");
    let Some(ApplyEvent::Progress(first)) = events.first() else {
        panic!("{events:?}")
    };
    assert_eq!((first.ops_done, first.ops_total), (0, 5));
    assert_eq!(events.last(), Some(&ApplyEvent::Finished(report)));
}

#[test]
fn progress_comes_every_hundred_milliseconds_as_time_passes() {
    let mut rig = Rig::new();
    let plan = many_moves(&rig, 3);
    let clock = Cell::new(0);
    let tick = |_: &FaultPoint| {
        clock.set(clock.get() + 150_000_000);
        Fault::None
    };
    let events = RefCell::new(Vec::new());
    let options = common::Options {
        clock: Some(&clock),
        events: Some(&events),
        ..Default::default()
    };
    rig.run(&plan, &ApplyRequest::manual(), &tick, &options)
        .unwrap();
    let done: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            ApplyEvent::Progress(p) => Some((p.ops_done, p.bytes_done)),
            ApplyEvent::Finished(_) => None,
        })
        .collect();
    assert_eq!(done, [(0, 0), (1, 1), (2, 2)]);
}

#[test]
fn the_report_groups_what_did_not_get_done_by_code() {
    let mut rig = Rig::new();
    rig.file("a.txt", "1");
    rig.file("b.txt", "2");
    rig.file("c.txt", "3");
    rig.file("sub/c.txt", "taken");
    let plan = rig.plan(vec![
        rig.mv("a.txt", "nowhere/a.txt"),
        rig.mv("b.txt", "nowhere/b.txt"),
        rig.mv("c.txt", "sub/c.txt"),
    ]);
    let report = rig.apply(&plan);
    assert_eq!(report.status, BatchStatus::Partial);
    let mut errors = report.errors.clone();
    errors.sort_by_key(|(code, _)| code.code());
    assert_eq!(errors, [(ErrorCode::Conflict, 1), (ErrorCode::NotFound, 2)]);
}

#[test]
fn an_empty_plan_completes_with_nothing_done() {
    let mut rig = Rig::new();
    let plan = rig.plan(vec![]);
    let report = rig.apply(&plan);
    assert_eq!(
        (report.status, report.ops_total),
        (BatchStatus::Completed, 0)
    );
    assert!(rig.entries(report.batch).is_empty());
}

#[test]
fn a_symlink_is_moved_as_itself() {
    #[cfg(unix)]
    {
        let mut rig = Rig::new();
        rig.file("target.txt", "t");
        std::os::unix::fs::symlink(rig.path("target.txt"), rig.path("link")).unwrap();
        rig.dir("sub");
        let plan = rig.plan(vec![rig.mv("link", "sub/link")]);
        let report = rig.apply(&plan);
        assert_eq!(report.done, 1);
        assert!(
            fs::symlink_metadata(rig.path("sub/link"))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(rig.text("target.txt"), "t");
    }
}

// ---- durability, act-time checks, cost (review fixes) -----------------------------------------

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use kipple_platform::{DirEntry, FileOps, NativeFileOps, PortResult, VolumeInfo, Volumes};

/// The real file operations, writing down what changed and what was flushed, in order.
#[derive(Default)]
struct Recording {
    log: Mutex<Vec<String>>,
}

impl Recording {
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn note(&self, what: &str, path: &Path) {
        self.log.lock().unwrap().push(format!(
            "{what} {}",
            path.file_name().unwrap().to_string_lossy()
        ));
    }
}

impl FileOps for Recording {
    fn stat(&self, path: &Path) -> io::Result<DirEntry> {
        NativeFileOps.stat(path)
    }
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.note("rename", to);
        NativeFileOps.rename_no_replace(from, to)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.note("create", path);
        NativeFileOps.create_dir(path)
    }
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        self.note("remove", path);
        NativeFileOps.remove_empty_dir(path)
    }
    fn remove_permanently(&self, path: &Path, keep: &dyn Fn(&Path) -> bool) -> io::Result<()> {
        NativeFileOps.remove_permanently(path, keep)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.note("sync", dir);
        NativeFileOps.sync_dir(dir)
    }
}

fn apply_recorded(
    rig: &mut Rig,
    plan: &Plan,
    files: &Recording,
) -> kipple_engine::executor::BatchReport {
    let options = Options {
        files: Some(files),
        ..Options::default()
    };
    rig.run(plan, &ApplyRequest::manual(), &NoFaults, &options)
        .expect("applied")
}

#[test]
fn a_move_flushes_both_folders_before_it_counts_as_done() {
    let mut rig = Rig::new();
    rig.file("a/x.txt", "one");
    rig.dir("b");
    let plan = rig.plan(vec![rig.mv("a/x.txt", "b/x.txt")]);
    let files = Recording::default();
    apply_recorded(&mut rig, &plan, &files);
    // The folder the file left and the one it entered: a rename is two directory changes.
    assert_eq!(files.log(), ["rename x.txt", "sync a", "sync b"]);
}

#[test]
fn a_new_folder_and_a_removed_folder_flush_the_folder_they_changed() {
    let mut rig = Rig::new();
    rig.dir("old");
    let plan = rig.plan(vec![rig.create_dir("new"), rig.remove_dir("old")]);
    let files = Recording::default();
    apply_recorded(&mut rig, &plan, &files);
    let root = rig.root.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        files.log(),
        [
            "create new",
            &format!("sync {root}"),
            "remove old",
            &format!("sync {root}")
        ]
    );
}

#[test]
fn a_failed_move_flushes_nothing() {
    let mut rig = Rig::new();
    rig.file("x.txt", "one");
    let plan = rig.plan(vec![rig.mv("x.txt", "missing/x.txt")]);
    let files = Recording::default();
    apply_recorded(&mut rig, &plan, &files);
    assert!(!files.log().iter().any(|l| l.starts_with("sync")));
}

#[cfg(unix)]
#[test]
fn a_destination_folder_that_became_a_link_is_not_moved_into() {
    let mut rig = Rig::new();
    rig.file("x.txt", "one");
    let target = rig.dir("elsewhere");
    let dest = rig.dir("dest");
    let plan = rig.plan(vec![rig.mv("x.txt", "dest/x.txt")]);
    // After review: the folder is replaced by a link to somewhere else.
    fs::remove_dir(&dest).unwrap();
    std::os::unix::fs::symlink(&target, &dest).unwrap();
    let report = rig.apply(&plan);
    assert_eq!((report.done, report.failed), (0, 1));
    assert_eq!(rig.text("x.txt"), "one", "nothing moved");
    assert!(!target.join("x.txt").exists());
    assert_eq!(error_of(&rig.entries(report.batch)[0]), ErrorCode::Conflict);
}

#[test]
fn a_destination_folder_that_is_gone_is_not_found_for_the_destination() {
    let mut rig = Rig::new();
    rig.file("x.txt", "one");
    rig.dir("dest");
    let plan = rig.plan(vec![rig.mv("x.txt", "dest/x.txt")]);
    fs::remove_dir(rig.path("dest")).unwrap();
    let report = rig.apply(&plan);
    let entry = &rig.entries(report.batch)[0];
    assert_eq!(error_of(entry), ErrorCode::NotFound);
    assert_eq!(params(entry)["role"], "destination");
}

/// Counts how often the volume of a path is asked for.
struct CountingVolumes<'a> {
    inner: &'a dyn Volumes,
    asked: Mutex<usize>,
}

impl Volumes for CountingVolumes<'_> {
    fn volume_of(&self, path: &Path) -> PortResult<VolumeInfo> {
        *self.asked.lock().unwrap() += 1;
        self.inner.volume_of(path)
    }
}

#[test]
fn the_volume_of_a_folder_is_asked_once_per_batch_not_per_operation() {
    let mut rig = Rig::new();
    rig.dir("dest");
    let names: Vec<PathBuf> = (0..30)
        .map(|n| rig.file(&format!("src/f{n}.txt"), &n.to_string()))
        .collect();
    let plan = rig.plan(
        (0..names.len())
            .map(|n| rig.mv(&format!("src/f{n}.txt"), &format!("dest/f{n}.txt")))
            .collect(),
    );
    let volumes = rig.volumes.clone();
    let counting = CountingVolumes {
        inner: &*volumes,
        asked: Mutex::new(0),
    };
    let options = Options {
        volumes: Some(&counting),
        ..Options::default()
    };
    let report = rig
        .run(&plan, &ApplyRequest::manual(), &NoFaults, &options)
        .unwrap();
    assert_eq!(report.done, 30);
    let asked = *counting.asked.lock().unwrap();
    assert!(asked < 10, "30 moves in one folder asked {asked} times");
}

/// Not a test of correctness: how long 1,000 Trash entries take with a commit each
/// (`synchronous=FULL`). `cargo test -p kipple-engine --test executor -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn a_thousand_trashes_with_a_commit_each() {
    let mut rig = Rig::new();
    for n in 0..1000 {
        rig.file(&format!("t/f{n}.txt"), &n.to_string());
    }
    let ops = (0..1000)
        .map(|n| rig.trash_op(&format!("t/f{n}.txt")))
        .collect();
    let plan = rig.plan(ops);
    let started = std::time::Instant::now();
    let report = rig
        .try_apply(
            &plan,
            &ApplyRequest {
                policy: ApplyPolicy {
                    max_ops: None,
                    ..ApplyPolicy::manual()
                },
                ..ApplyRequest::manual()
            },
            &NoFaults,
        )
        .unwrap();
    println!("1000 trashes: {:?}", started.elapsed());
    assert_eq!(report.done, 1000);
}
