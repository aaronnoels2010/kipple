// SPDX-License-Identifier: GPL-3.0-or-later
//! Statistics (K-5.9): the Executor adds what a batch did to `stat_daily` when it finishes it,
//! once per batch, and an Undo takes back what it put back.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{Options, all_points, crash_at, scenario};
use kipple_core::journal::BatchStatus;
use kipple_core::time::{Timestamp, days_from_civil};
use kipple_engine::executor::{ApplyRequest, ExecutorError, NoFaults, Select};
use kipple_index::StatDelta;

/// The scenario's done work: two moves, a rename, one Trash of the one-byte `b.txt`; creating
/// and removing a folder count for nothing.
const SCENARIO: StatDelta = StatDelta {
    bytes_reclaimed: 1,
    files_trashed: 1,
    files_moved: 2,
    files_renamed: 1,
};

#[test]
fn a_finished_batch_is_counted_on_the_local_day() {
    let (mut rig, plan) = scenario();
    // 2026-12-19T23:30Z is already the 20th in Brussels (UTC+1).
    let late = days_from_civil(2026, 12, 19) * 86_400 + 23 * 3_600 + 1_800;
    let clock = std::cell::Cell::new(Timestamp::from_secs(late).0);
    let options = Options {
        clock: Some(&clock),
        utc_offset_secs: Some(3_600),
        ..Options::default()
    };
    let report = rig
        .run(&plan, &ApplyRequest::manual(), &NoFaults, &options)
        .unwrap();
    assert_eq!(report.status, BatchStatus::Completed);
    let days = rig.committed().stats_days("").unwrap();
    assert_eq!(days.len(), 1);
    assert_eq!(days[0].day, "2026-12-20");
    assert_eq!(days[0].stats, SCENARIO);
}

#[test]
fn an_undo_takes_back_what_it_put_back() {
    let (mut rig, plan) = scenario();
    let batch = rig.apply(&plan).batch;
    assert_eq!(rig.committed().stats_total().unwrap().stats, SCENARIO);
    let undone = rig.undo(batch, Select::Batch).unwrap();
    assert_eq!(undone.batch.status, BatchStatus::Completed);
    assert_eq!(
        rig.committed().stats_total().unwrap().stats,
        StatDelta::default()
    );
    // Undoing the undo moves and renames again; a restore isn't undone (nothing goes back to
    // the Trash), so the Trash stays uncounted.
    rig.undo(undone.batch.batch, Select::Batch).unwrap();
    assert_eq!(
        rig.committed().stats_total().unwrap().stats,
        StatDelta {
            bytes_reclaimed: 0,
            files_trashed: 0,
            ..SCENARIO
        }
    );
}

#[test]
fn an_interrupted_batch_counts_once_when_resumed_and_never_when_rolled_back() {
    for point in all_points() {
        let context = format!("crash at {point:?}");
        for resume in [true, false] {
            let (mut rig, plan) = scenario();
            let crashed = rig.run(
                &plan,
                &ApplyRequest::manual(),
                &crash_at(point),
                &Options::default(),
            );
            assert!(matches!(crashed, Err(ExecutorError::Crashed)), "{context}");
            assert_eq!(
                rig.committed().stats_total().unwrap().stats,
                StatDelta::default(),
                "{context}: nothing counted before the batch finishes"
            );
            rig.reconcile();
            let batch = rig
                .db
                .batches_with_status(&[BatchStatus::Interrupted])
                .unwrap()[0]
                .id;
            let expected = if resume {
                let report = rig.resume(batch, &plan).unwrap();
                // A Trash that went but whose place wasn't recorded is `unknown`, not done.
                if report.unknown == 0 {
                    SCENARIO
                } else {
                    StatDelta {
                        bytes_reclaimed: 0,
                        files_trashed: 0,
                        ..SCENARIO
                    }
                }
            } else {
                rig.rollback(batch).unwrap();
                StatDelta::default()
            };
            assert_eq!(
                rig.committed().stats_total().unwrap().stats,
                expected,
                "{context}, resumed: {resume}"
            );
        }
    }
}
