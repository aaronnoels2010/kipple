// SPDX-License-Identifier: GPL-3.0-or-later
//! Turning the user's conflict resolutions into plan changes (CONTEXT.md, ARCHITECTURE §7.2).
//!
//! The Validator only *finds* a `Conflict`. Here the choice is applied to the operations, and the
//! caller re-validates the result:
//! - **Skip**: the operation is dropped.
//! - **Keep both**: the incoming name gets a number (`name (2).ext`), the first one free on disk
//!   and in the plan.
//! - **Replace** (a journaled `Trash(existing)` before the move) is K-4.9: refused for now, with
//!   its own code, so nothing is replaced by accident.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use kipple_core::paths::child;
use kipple_core::plan::{ConflictResolution, IssueKind, Operation, Plan};

use crate::validator::Facts;

/// What the user chose: one answer per conflicting operation, or one for all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolutions {
    /// "Apply to all": used for a conflict with no answer of its own.
    pub default: Option<ConflictResolution>,
    /// By operation index in the plan.
    pub by_operation: BTreeMap<usize, ConflictResolution>,
}

impl Resolutions {
    fn for_operation(&self, index: usize) -> Option<ConflictResolution> {
        self.by_operation.get(&index).copied().or(self.default)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ResolutionError {
    /// The choice exists but isn't built yet (Replace: K-4.9).
    #[error("this resolution is not supported yet")]
    Unsupported(ConflictResolution),
    /// No free name was found for a "keep both".
    #[error("no free name for operation {operation}")]
    NoFreeName { operation: usize },
}

/// How many numbers to try before giving up on a free name.
const MAX_TRIES: u32 = 1000;

/// The plan's operations with the resolutions applied. Conflicts with no answer stay: the
/// Executor skips them as `conflict`.
pub fn apply_resolutions(
    plan: &Plan,
    resolutions: &Resolutions,
    facts: &dyn Facts,
) -> Result<Vec<Operation>, ResolutionError> {
    let conflicting: HashSet<usize> = plan
        .issues
        .iter()
        .filter(|issue| matches!(issue.kind, IssueKind::Conflict { .. }))
        .filter_map(|issue| issue.operation)
        .collect();
    // Where the plan already puts things (lowercase: a free name must be free on any volume).
    let mut taken: HashSet<String> = plan
        .operations
        .iter()
        .filter_map(Operation::destination)
        .map(|path| key(&path))
        .collect();

    let mut result = Vec::with_capacity(plan.operations.len());
    for (index, operation) in plan.operations.iter().enumerate() {
        let choice = conflicting
            .contains(&index)
            .then(|| resolutions.for_operation(index))
            .flatten();
        match choice {
            None => result.push(operation.clone()),
            Some(ConflictResolution::Skip) => {}
            Some(ConflictResolution::Replace) => {
                return Err(ResolutionError::Unsupported(ConflictResolution::Replace));
            }
            Some(ConflictResolution::KeepBoth) => {
                result.push(keep_both(index, operation, facts, &mut taken)?);
            }
        }
    }
    Ok(result)
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn keep_both(
    index: usize,
    operation: &Operation,
    facts: &dyn Facts,
    taken: &mut HashSet<String>,
) -> Result<Operation, ResolutionError> {
    let (dir, name) = match operation {
        Operation::Move { to, .. } => (to.parent(), to.file_name()),
        Operation::Rename { from, new_name } => (from.path().parent(), Some(new_name.as_ref())),
        // Nothing to renumber (`CreateDir` of something that exists): left as the Executor sees it.
        _ => return Ok(operation.clone()),
    };
    let (Some(dir), Some(name)) = (dir, name) else {
        return Err(ResolutionError::NoFreeName { operation: index });
    };
    let free = (2..MAX_TRIES + 2)
        .map(|n| numbered(name, n))
        .find(|candidate| {
            let path = child(dir, candidate);
            !taken.contains(&key(&path)) && facts.entry(&path).is_none()
        })
        .ok_or(ResolutionError::NoFreeName { operation: index })?;
    let path: PathBuf = child(dir, &free);
    taken.insert(key(&path));
    Ok(match operation {
        Operation::Move { from, .. } => Operation::Move {
            from: from.clone(),
            to: path,
        },
        Operation::Rename { from, .. } => Operation::Rename {
            from: from.clone(),
            new_name: free.to_string_lossy().into_owned(),
        },
        _ => unreachable!("only moves and renames get here"),
    })
}

/// `report.pdf` → `report (2).pdf`; `notes` → `notes (2)`; `.env` → `.env (2)`.
fn numbered(name: &std::ffi::OsStr, n: u32) -> OsString {
    let path = Path::new(name);
    let mut out = OsString::from(path.file_stem().unwrap_or(name));
    out.push(format!(" ({n})"));
    if let Some(ext) = path.extension() {
        out.push(".");
        out.push(ext);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbering_goes_before_the_extension() {
        let n = |name: &str| numbered(name.as_ref(), 2).to_string_lossy().into_owned();
        assert_eq!(n("report.pdf"), "report (2).pdf");
        assert_eq!(n("archive.tar.gz"), "archive.tar (2).gz");
        assert_eq!(n("notes"), "notes (2)");
        assert_eq!(n(".env"), ".env (2)");
    }
}
