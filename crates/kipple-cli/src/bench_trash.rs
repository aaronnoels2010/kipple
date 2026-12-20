// SPDX-License-Identifier: GPL-3.0-or-later
//! Trashing many files (K-8.4): a plan of `count` Trash operations applied by the real Executor
//! into the OS's real Trash, then undone. Each Trash is committed to the journal on its own
//! (its record is the only way back, MVP_TASKS K-4.4), so this shows what that costs.
//!
//! **It uses the Trash of whoever runs it**: the files go into it and come back out with the
//! Undo. That is why it only runs when asked (`bench --trash N`); the nightly benchmark asks
//! on throwaway CI runners.

use std::path::Path;
use std::time::{Duration, Instant};

use kipple_core::location::Location;
use kipple_core::plan::{Plan, PlanId, PlanKind};
use kipple_core::time::Timestamp;
use kipple_engine::executor::{ApplyRequest, Executor, Select};
use kipple_engine::plans::trash_operations;
use kipple_index::{IndexDb, StateDb};
use kipple_platform::{NativeVolumes, ProtectedPaths};

use crate::CliError;
use crate::bench_more::{Machine, first_files};

#[derive(Debug, Clone, Copy, Default)]
pub struct TrashReport {
    pub ops: u64,
    pub done: u64,
    /// The whole batch: validation, the write-ahead commit and every Trash with its commit.
    pub took: Duration,
    /// Items the Undo put back, and how long that took.
    pub restored: u64,
    pub restore_took: Duration,
}

pub fn run(
    index: &IndexDb,
    location: &Location,
    volumes: &NativeVolumes,
    protected: &ProtectedPaths,
    scratch: &Path,
    count: usize,
) -> Result<TrashReport, CliError> {
    let items = first_files(index, count)?;
    let operations = trash_operations(&items);
    let machine = Machine::new()?;
    let facts = machine.facts(volumes, protected, location);
    let mut state = StateDb::open(&scratch.join("trash-state.db"))?;
    let now = Timestamp::from_system_time(std::time::SystemTime::now());
    let plan = Plan::new(
        PlanId("bench-trash".into()),
        PlanKind::Cleanup,
        now,
        Timestamp(now.0.saturating_add(3_600_000_000_000)),
        operations,
    );
    // A user who confirmed a big cleanup.
    let request = ApplyRequest {
        confirmed: true,
        ..ApplyRequest::manual()
    };
    let mut report = TrashReport {
        ops: plan.operations.len() as u64,
        ..TrashReport::default()
    };
    let started = Instant::now();
    let batch = Executor::new(&mut state, &facts, volumes, &machine.files, &machine.trash)
        .apply(&plan, &request)?;
    report.took = started.elapsed();
    report.done = batch.done as u64;

    let started = Instant::now();
    let undo = Executor::new(&mut state, &facts, volumes, &machine.files, &machine.trash).undo(
        batch.batch,
        Select::Batch,
        &request,
    )?;
    report.restore_took = started.elapsed();
    report.restored = undo.batch.done as u64;
    Ok(report)
}
