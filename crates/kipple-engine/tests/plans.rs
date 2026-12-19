// SPDX-License-Identifier: GPL-3.0-or-later
//! The plan store end to end, over a temp Location with a real `state.db`, real files and a Trash
//! that is a real folder (K-4.4): build, get, discard, expire, resolve, apply, and the
//! re-validation at apply time.

// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

mod common;

use std::cell::{Cell, RefCell};

use common::Rig;
use kipple_core::journal::{BatchStatus, EntryStatus, ErrorCode};
use kipple_core::plan::{ConflictResolution, Operation, Plan, PlanId, PlanKind, PlanStatus};
use kipple_core::time::Timestamp;
use kipple_engine::executor::{ApplyEvent, BatchReport};
use kipple_engine::plans::{
    ApplyPorts, Consent, PLAN_TTL, PlanError, PlanStore, ResolutionError, Resolutions,
};
use kipple_index::BatchId;
use kipple_platform::NativeFileOps;

/// Borrows the rig's fields, not the rig, so `rig.db` can be lent to the store beside it.
macro_rules! ports {
    ($rig:expr) => {
        ApplyPorts {
            facts: &$rig.facts,
            volumes: &*$rig.volumes,
            files: &NativeFileOps,
            trash: &$rig.trash,
            controlled_folder_access: false,
        }
    };
}

/// Builds a plan of `operations` at time `at` (the ID is `id`).
fn build(rig: &mut Rig, at: i64, id: &str, kind: PlanKind, operations: Vec<Operation>) -> Plan {
    rig.sync_facts();
    let id = id.to_string();
    PlanStore::new(&mut rig.db)
        .with_clock(move || Timestamp(at))
        .with_ids(move || PlanId(id.clone()))
        .build(kind, operations, &rig.facts)
        .expect("built")
}

fn apply_at(
    rig: &mut Rig,
    at: i64,
    id: &str,
    resolutions: &Resolutions,
    consent: Consent,
) -> Result<BatchReport, PlanError> {
    rig.sync_facts();
    let ports = ports!(rig);
    PlanStore::new(&mut rig.db)
        .with_clock(move || Timestamp(at))
        .apply(&PlanId(id.into()), resolutions, consent, ports, |_| {})
}

fn status(rig: &Rig, id: &str) -> PlanStatus {
    rig.db.plan(id).unwrap().expect("a stored plan").status
}

#[test]
fn a_trash_plan_is_built_stored_applied_and_journaled() {
    let mut rig = Rig::new();
    let a = rig.file("a.txt", "aaa");
    let b = rig.file("b.txt", "bbb");
    let keep = rig.file("keep.txt", "kkk");
    let ops = vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")];
    let plan = build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    assert!(plan.blocking_issues().next().is_none(), "{:?}", plan.issues);
    assert_eq!(status(&rig, "p1"), PlanStatus::Open);

    let events = RefCell::new(Vec::new());
    rig.sync_facts();
    let ports = ports!(rig);
    let report = PlanStore::new(&mut rig.db)
        .with_clock(|| Timestamp(1))
        .apply(
            &PlanId("p1".into()),
            &Resolutions::default(),
            Consent::default(),
            ports,
            |e| events.borrow_mut().push(e),
        )
        .expect("applied");

    assert_eq!((report.status, report.done), (BatchStatus::Completed, 2));
    assert!(!a.exists() && !b.exists(), "both are in the Trash");
    assert!(keep.exists());
    assert_eq!(status(&rig, "p1"), PlanStatus::Applied);
    let batch = rig.db.batch(report.batch).unwrap().unwrap();
    assert_eq!(batch.plan_id.as_deref(), Some("p1"));
    assert_eq!(batch.source_kind, PlanKind::Cleanup);
    let entries = rig.db.entries(report.batch).unwrap();
    assert!(entries.iter().all(|e| e.status == EntryStatus::Done));
    assert!(
        entries.iter().all(|e| e.undo_json.is_some()),
        "a trash is recorded with its way back"
    );
    assert!(matches!(
        events.borrow().last(),
        Some(ApplyEvent::Finished(_))
    ));
}

#[test]
fn a_plan_is_applied_once() {
    let mut rig = Rig::new();
    rig.file("a.txt", "aaa");
    let ops = vec![rig.trash_op("a.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    let again = apply_at(
        &mut rig,
        2,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    );
    assert!(matches!(again, Err(PlanError::NotOpen)), "{again:?}");
    assert_eq!(
        rig.db
            .batches_with_status(&[BatchStatus::Completed])
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_discarded_plan_can_not_be_applied_and_discarding_twice_is_fine() {
    let mut rig = Rig::new();
    let a = rig.file("a.txt", "aaa");
    let ops = vec![rig.trash_op("a.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    {
        let mut store = PlanStore::new(&mut rig.db).with_clock(|| Timestamp(1));
        store.discard(&PlanId("p1".into())).unwrap();
        store.discard(&PlanId("p1".into())).unwrap();
    }
    let applied = apply_at(
        &mut rig,
        2,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    );
    assert!(matches!(applied, Err(PlanError::NotOpen)), "{applied:?}");
    assert!(a.exists());
    assert_eq!(status(&rig, "p1"), PlanStatus::Discarded);
}

#[test]
fn an_unknown_plan_is_not_found() {
    let mut rig = Rig::new();
    let got = PlanStore::new(&mut rig.db).get(&PlanId("nope".into()));
    assert!(matches!(got, Err(PlanError::NotFound)));
    let applied = apply_at(
        &mut rig,
        0,
        "nope",
        &Resolutions::default(),
        Consent::default(),
    );
    assert!(matches!(applied, Err(PlanError::NotFound)));
}

#[test]
fn get_returns_the_plan_with_its_issues_until_it_expires() {
    let mut rig = Rig::new();
    rig.file("a.txt", "aaa");
    let ops = vec![rig.trash_op("a.txt")];
    let plan = build(&mut rig, 100, "p1", PlanKind::Cleanup, ops);
    assert_eq!(plan.expires_at, Timestamp(100 + PLAN_TTL));

    let mut store = PlanStore::new(&mut rig.db).with_clock(|| Timestamp(100 + PLAN_TTL - 1));
    let stored = store.get(&PlanId("p1".into())).unwrap();
    assert_eq!(stored.plan, plan);
    assert_eq!(stored.status, PlanStatus::Open);
}

#[test]
fn an_expired_plan_is_refused_marked_and_leaves_the_file_alone() {
    let mut rig = Rig::new();
    let a = rig.file("a.txt", "aaa");
    let ops = vec![rig.trash_op("a.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);

    let late = PLAN_TTL;
    let got = PlanStore::new(&mut rig.db)
        .with_clock(move || Timestamp(late))
        .get(&PlanId("p1".into()));
    assert!(matches!(got, Err(PlanError::Expired)), "{got:?}");
    assert_eq!(status(&rig, "p1"), PlanStatus::Expired);

    let applied = apply_at(
        &mut rig,
        late,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    );
    assert!(matches!(applied, Err(PlanError::Expired)), "{applied:?}");
    assert!(a.exists());
    assert!(
        rig.db.batch(BatchId(1)).unwrap().is_none(),
        "no batch was made"
    );
}

#[test]
fn building_a_plan_expires_old_ones_and_prunes_closed_ones() {
    let mut rig = Rig::new();
    rig.file("a.txt", "aaa");
    rig.file("b.txt", "bbb");
    let ops = vec![rig.trash_op("a.txt")];
    build(&mut rig, 0, "old", PlanKind::Cleanup, ops);
    let ops = vec![rig.trash_op("b.txt")];
    let week = kipple_engine::plans::CLOSED_PLAN_KEEP;
    build(
        &mut rig,
        PLAN_TTL + 1,
        "newer",
        PlanKind::Cleanup,
        ops.clone(),
    );
    assert_eq!(status(&rig, "old"), PlanStatus::Expired);
    build(
        &mut rig,
        week + PLAN_TTL + 2,
        "newest",
        PlanKind::Cleanup,
        ops,
    );
    assert!(
        rig.db.plan("old").unwrap().is_none(),
        "a closed plan is pruned after a week"
    );
}

#[test]
fn a_file_changed_after_planning_is_caught_at_apply_time() {
    let mut rig = Rig::new();
    let a = rig.file("a.txt", "as reviewed");
    let b = rig.file("b.txt", "untouched");
    let ops = vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);

    // The user edits it between the dry run and the click.
    std::fs::write(&a, "edited since the dry run, and longer").unwrap();

    let report = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    assert_eq!(report.status, BatchStatus::Partial);
    assert!(a.exists(), "the changed file is not trashed");
    assert!(!b.exists(), "the untouched one still is");
    assert_eq!(report.errors, vec![(ErrorCode::ContentChanged, 1)]);
}

#[test]
fn a_file_removed_after_planning_is_skipped_not_fatal() {
    let mut rig = Rig::new();
    let a = rig.file("a.txt", "aaa");
    rig.file("b.txt", "bbb");
    let ops = vec![rig.trash_op("a.txt"), rig.trash_op("b.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    std::fs::remove_file(&a).unwrap();
    let report = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    assert_eq!((report.done, report.failed + report.skipped), (1, 1));
}

#[test]
fn a_plan_with_no_operations_is_not_stored() {
    let mut rig = Rig::new();
    let built = PlanStore::new(&mut rig.db).build(PlanKind::Cleanup, Vec::new(), &rig.facts);
    assert!(matches!(built, Err(PlanError::Empty)));
}

#[test]
fn a_volume_without_a_trash_is_blocked_at_plan_time_and_skipped_at_apply() {
    let mut rig = Rig::with_caps(common::caps(kipple_core::location::TrashSupport::No, true));
    let a = rig.file("a.txt", "aaa");
    let ops = vec![rig.trash_op("a.txt")];
    let plan = build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    assert_eq!(
        plan.blocking_issues().map(|i| i.code()).collect::<Vec<_>>(),
        ["no_trash_on_volume"]
    );
    let report = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    assert_eq!(report.skipped, 1);
    assert!(a.exists());
}

fn conflicting_move(rig: &mut Rig) -> Plan {
    rig.file("in/report.txt", "incoming");
    rig.file("out/report.txt", "already there");
    let ops = vec![rig.mv("in/report.txt", "out/report.txt")];
    build(rig, 0, "p1", PlanKind::Move, ops)
}

#[test]
fn a_conflict_is_unresolved_until_the_user_picks() {
    let mut rig = Rig::new();
    let plan = conflicting_move(&mut rig);
    assert!(plan.issues.iter().any(|i| i.code() == "conflict"));
    let report = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    assert_eq!(report.errors, vec![(ErrorCode::Conflict, 1)]);
    assert_eq!(rig.text("in/report.txt"), "incoming");
    assert_eq!(rig.text("out/report.txt"), "already there");
}

#[test]
fn keep_both_gives_the_incoming_file_a_free_number() {
    let mut rig = Rig::new();
    conflicting_move(&mut rig);
    rig.file("out/report (2).txt", "a number already taken");
    let all = Resolutions {
        default: Some(ConflictResolution::KeepBoth),
        ..Resolutions::default()
    };
    let report = apply_at(&mut rig, 1, "p1", &all, Consent::default()).unwrap();
    assert_eq!(report.status, BatchStatus::Completed);
    assert_eq!(rig.text("out/report.txt"), "already there");
    assert_eq!(rig.text("out/report (3).txt"), "incoming");
    assert!(!rig.path("in/report.txt").exists());
}

#[test]
fn skip_drops_the_operation_and_a_choice_for_one_operation_beats_the_default() {
    let mut rig = Rig::new();
    rig.file("in/a.txt", "a-in");
    rig.file("in/b.txt", "b-in");
    rig.file("out/a.txt", "a-out");
    rig.file("out/b.txt", "b-out");
    let ops = vec![
        rig.mv("in/a.txt", "out/a.txt"),
        rig.mv("in/b.txt", "out/b.txt"),
    ];
    build(&mut rig, 0, "p1", PlanKind::Move, ops);
    let mut resolutions = Resolutions {
        default: Some(ConflictResolution::Skip),
        ..Resolutions::default()
    };
    resolutions
        .by_operation
        .insert(1, ConflictResolution::KeepBoth);
    let report = apply_at(&mut rig, 1, "p1", &resolutions, Consent::default()).unwrap();
    assert_eq!(
        report.ops_total, 1,
        "the skipped operation is not in the batch"
    );
    assert_eq!(rig.text("in/a.txt"), "a-in");
    assert_eq!(rig.text("out/b (2).txt"), "b-in");
}

#[test]
fn replace_trashes_what_was_there_first_and_never_overwrites() {
    let mut rig = Rig::new();
    conflicting_move(&mut rig);
    let replace = Resolutions {
        default: Some(ConflictResolution::Replace),
        ..Resolutions::default()
    };
    let report = apply_at(&mut rig, 1, "p1", &replace, Consent::default()).unwrap();
    assert_eq!(
        (report.status, report.done, report.ops_total),
        (BatchStatus::Completed, 2, 2)
    );
    assert_eq!(rig.text("out/report.txt"), "incoming");
    assert!(!rig.path("in/report.txt").exists());

    // Two journaled entries, in this order: the existing file to the Trash, then the move.
    let entries = rig.db.entries(report.batch).unwrap();
    let kinds: Vec<_> = entries.iter().map(|e| e.op_kind.code()).collect();
    assert_eq!(kinds, ["trash", "move"]);
    // What was replaced is in the Trash, with its way back, and comes back whole.
    let location = Rig::trash_location(&entries[0]);
    rig.restore(&location, &rig.path("restored.txt"));
    assert_eq!(rig.text("restored.txt"), "already there");
}

#[test]
fn replace_cannot_trash_what_another_operation_will_create() {
    let mut rig = Rig::new();
    rig.file("a/x.txt", "from a");
    rig.file("b/x.txt", "from b");
    rig.dir("out");
    let ops = vec![
        rig.mv("a/x.txt", "out/x.txt"),
        rig.mv("b/x.txt", "out/x.txt"),
    ];
    build(&mut rig, 0, "p1", PlanKind::Move, ops);
    let replace = Resolutions {
        default: Some(ConflictResolution::Replace),
        ..Resolutions::default()
    };
    let report = apply_at(&mut rig, 1, "p1", &replace, Consent::default()).unwrap();
    assert_eq!(rig.text("out/x.txt"), "from a");
    assert_eq!(
        rig.text("b/x.txt"),
        "from b",
        "the second is skipped, not replaced"
    );
    assert_eq!(report.errors, vec![(ErrorCode::Conflict, 1)]);
}

#[test]
fn a_rule_plan_over_the_limit_needs_confirmation_and_stays_open() {
    let mut rig = Rig::new();
    let ops: Vec<_> = (0..101)
        .map(|n| {
            rig.file(&format!("f{n}.txt"), &format!("content {n}"));
            rig.trash_op(&format!("f{n}.txt"))
        })
        .collect();
    build(&mut rig, 0, "p1", PlanKind::Rule, ops);

    let refused = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    );
    assert!(
        matches!(refused, Err(PlanError::NeedsConfirmation { ops: 101, .. })),
        "{refused:?}"
    );
    assert_eq!(
        status(&rig, "p1"),
        PlanStatus::Open,
        "the user can still decide"
    );
    assert!(rig.path("f0.txt").exists());

    let confirmed = Consent {
        confirmed: true,
        ..Consent::default()
    };
    let report = apply_at(&mut rig, 2, "p1", &Resolutions::default(), confirmed).unwrap();
    assert_eq!(report.done, 101);
}

#[test]
fn the_clock_is_read_for_the_journal_too() {
    let mut rig = Rig::new();
    rig.file("a.txt", "aaa");
    let ops = vec![rig.trash_op("a.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    let at = Cell::new(5_000);
    let report = apply_at(
        &mut rig,
        at.get(),
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    let batch = rig.db.batch(report.batch).unwrap().unwrap();
    assert_eq!(batch.created_at, Timestamp(5_000));
}

#[test]
fn a_manual_plan_over_the_documented_limits_needs_confirmation() {
    use kipple_engine::plans::MANUAL_MAX_OPS;
    let mut rig = Rig::new();
    let ops: Vec<_> = (0..=MANUAL_MAX_OPS)
        .map(|n| {
            rig.file(&format!("f{n}.txt"), &format!("c{n}"));
            rig.trash_op(&format!("f{n}.txt"))
        })
        .collect();
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    let refused = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    );
    assert!(
        matches!(refused, Err(PlanError::NeedsConfirmation { .. })),
        "{refused:?}"
    );
    assert_eq!(status(&rig, "p1"), PlanStatus::Open);
    assert!(rig.path("f0.txt").exists());
}

#[test]
fn only_a_bounded_number_of_plans_wait_for_the_user() {
    use kipple_engine::plans::MAX_OPEN_PLANS;
    let mut rig = Rig::new();
    rig.file("a.txt", "a");
    for n in 0..=MAX_OPEN_PLANS {
        let ops = vec![rig.trash_op("a.txt")];
        build(&mut rig, n as i64, &format!("p{n}"), PlanKind::Cleanup, ops);
    }
    assert_eq!(
        status(&rig, "p0"),
        PlanStatus::Discarded,
        "the oldest made room"
    );
    assert_eq!(status(&rig, "p1"), PlanStatus::Open);
    assert_eq!(
        status(&rig, &format!("p{MAX_OPEN_PLANS}")),
        PlanStatus::Open
    );
}

#[test]
fn more_resolutions_than_operations_are_refused() {
    let mut rig = Rig::new();
    conflicting_move(&mut rig);
    let mut many = Resolutions::default();
    for n in 0..5 {
        many.by_operation.insert(n, ConflictResolution::Skip);
    }
    let result = apply_at(&mut rig, 1, "p1", &many, Consent::default());
    assert!(
        matches!(result, Err(PlanError::Resolution(ResolutionError::TooMany))),
        "{result:?}"
    );
    assert_eq!(status(&rig, "p1"), PlanStatus::Open);
}

#[test]
fn many_incoming_files_of_one_name_each_get_their_own_number() {
    let mut rig = Rig::new();
    rig.file("out/report.txt", "already there");
    let ops: Vec<_> = (0..40)
        .map(|n| {
            rig.file(&format!("in{n}/report.txt"), &format!("incoming {n}"));
            // All into the same name.
            rig.mv(&format!("in{n}/report.txt"), "out/report.txt")
        })
        .collect();
    build(&mut rig, 0, "p1", PlanKind::Move, ops);
    let all = Resolutions {
        default: Some(ConflictResolution::KeepBoth),
        ..Resolutions::default()
    };
    let report = apply_at(&mut rig, 1, "p1", &all, Consent::default()).unwrap();
    // The first one that finds the name free takes it only if nothing is there: it is taken.
    assert_eq!(report.done, 40, "{report:?}");
    assert_eq!(rig.text("out/report.txt"), "already there");
    assert_eq!(rig.text("out/report (41).txt"), "incoming 39");
}

/// A batch where the second of three moves met a file in its way.
fn batch_with_one_skipped(rig: &mut Rig) -> BatchReport {
    rig.file("in/a.txt", "a");
    rig.file("in/b.txt", "b");
    rig.file("in/c.txt", "c");
    rig.file("out/b.txt", "in the way");
    let ops = vec![
        rig.mv("in/a.txt", "out/a.txt"),
        rig.mv("in/b.txt", "out/b.txt"),
        rig.mv("in/c.txt", "out/c.txt"),
    ];
    build(rig, 0, "p1", PlanKind::Move, ops);
    apply_at(rig, 1, "p1", &Resolutions::default(), Consent::default()).unwrap()
}

#[test]
fn the_skipped_report_groups_the_entries_by_reason() {
    use kipple_engine::plans::skipped_report;
    let mut rig = Rig::new();
    rig.file("in/b.txt", "b");
    rig.file("in/c.txt", "c");
    rig.file("out/b.txt", "in the way");
    rig.file("out/c.txt", "in the way too");
    rig.file("in/d.txt", "d");
    let ops = vec![
        rig.mv("in/b.txt", "out/b.txt"),
        rig.mv("in/c.txt", "out/c.txt"),
        rig.mv("in/d.txt", "out/d.txt"),
    ];
    build(&mut rig, 0, "p1", PlanKind::Move, ops);
    let report = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();

    let groups = skipped_report(&rig.db, report.batch).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].code, ErrorCode::Conflict);
    assert!(groups[0].retryable);
    let seqs: Vec<_> = groups[0].entries.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [0, 1]);
    assert_eq!(groups[0].entries[0].path, rig.path("in/b.txt"));
}

#[test]
fn a_retry_plan_holds_only_what_was_skipped_and_applies_once_the_way_is_clear() {
    use kipple_engine::plans::retry_operations;
    let mut rig = Rig::new();
    let report = batch_with_one_skipped(&mut rig);
    assert_eq!((report.done, report.skipped), (2, 1));

    // The user clears the way, then retries.
    std::fs::remove_file(rig.path("out/b.txt")).unwrap();
    let operations = retry_operations(&rig.db, report.batch, &NativeFileOps).unwrap();
    assert_eq!(operations.len(), 1);
    build(&mut rig, 10, "retry-1", PlanKind::Retry, operations);
    let again = apply_at(
        &mut rig,
        11,
        "retry-1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    assert_eq!((again.status, again.done), (BatchStatus::Completed, 1));
    assert_eq!(rig.text("out/b.txt"), "b");
    let batch = rig.db.batch(again.batch).unwrap().unwrap();
    assert_eq!(batch.source_kind, PlanKind::Retry);
}

#[test]
fn what_cannot_pass_is_not_offered_again() {
    use kipple_engine::plans::{is_retryable, retry_operations};
    let mut rig = Rig::new();
    let a = rig.file("a.txt", "as planned");
    let ops = vec![rig.trash_op("a.txt")];
    build(&mut rig, 0, "p1", PlanKind::Cleanup, ops);
    std::fs::write(&a, "edited since, and longer").unwrap();
    let report = apply_at(
        &mut rig,
        1,
        "p1",
        &Resolutions::default(),
        Consent::default(),
    )
    .unwrap();
    assert_eq!(report.errors, vec![(ErrorCode::ContentChanged, 1)]);
    assert!(
        retry_operations(&rig.db, report.batch, &NativeFileOps)
            .unwrap()
            .is_empty()
    );
    assert!(!is_retryable(ErrorCode::ContentChanged));
    assert!(!is_retryable(ErrorCode::NoTrashOnVolume));
    assert!(is_retryable(ErrorCode::LockedByProcess));
}
