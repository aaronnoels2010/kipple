// SPDX-License-Identifier: GPL-3.0-or-later
//! Fault injection: a hook the Executor asks before and after every sub-step, so tests can
//! "crash" at operation N or make a step fail (ADR-0002, ARCHITECTURE §11). Recovery (K-4.7)
//! reuses it: run a batch, crash at every point in turn, and reconcile what is left.
//!
//! A crash stops the Executor on the spot, like a killed process: the updates it hadn't yet
//! committed are dropped, and nothing else is written.

use std::io;

/// Where in a sub-step the hook is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Before the file system is touched.
    Before,
    /// After the file system was changed, before the journal says so: the window in which a
    /// crash leaves an entry `pending` although it happened.
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FaultPoint {
    /// The operation's index in the plan. After the last operation: the batch's own end.
    pub seq: usize,
    /// The sub-step (`""` if the operation has one, `"to_temp"` / `"to_final"` for a case-only
    /// rename), the same strings as `journal_entry.step`.
    pub step: &'static str,
    pub phase: Phase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Carry on.
    None,
    /// Stop here, as if the process died.
    Crash,
    /// At [`Phase::Before`]: the file system call fails with this error instead of running.
    /// Ignored at [`Phase::After`].
    Fail(io::ErrorKind),
}

pub trait Faults {
    fn at(&self, point: &FaultPoint) -> Fault;
}

/// Production: no faults.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoFaults;

impl Faults for NoFaults {
    fn at(&self, _: &FaultPoint) -> Fault {
        Fault::None
    }
}

impl<F: Fn(&FaultPoint) -> Fault> Faults for F {
    fn at(&self, point: &FaultPoint) -> Fault {
        self(point)
    }
}
