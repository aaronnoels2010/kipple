// SPDX-License-Identifier: GPL-3.0-or-later
//! Turning the user's conflict resolutions into plan changes (CONTEXT.md, ARCHITECTURE §7.2).
//!
//! The Validator only *finds* a `Conflict`. Here the choice is applied to the operations, and the
//! caller re-validates the result:
//! - **Skip**: the operation is dropped.
//! - **Keep both**: the incoming name gets a number (`name (2).ext`), the first one free on disk
//!   and in the plan.
//! - **Replace**: a journaled `Trash(existing)` goes before the operation, so the file that was
//!   there is in the Trash (and can be undone), never overwritten in place: every Move and Rename
//!   still refuses to replace. A conflict between two operations of the plan has nothing on disk
//!   to trash, so Replace leaves it unresolved (skipped as `conflict`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_core::names::path_key;
use kipple_core::paths::child;
use kipple_core::plan::{ConflictResolution, ConflictWith, IssueKind, Operation, Plan, Source};
use kipple_platform::{EntryKind, FileOps};

use crate::validator::{Facts, VolumeView};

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

    /// No answer at all.
    pub fn is_empty(&self) -> bool {
        self.default.is_none() && self.by_operation.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ResolutionError {
    /// More answers than the plan has operations.
    #[error("more resolutions than operations")]
    TooMany,
}

/// A name already put aside in a folder: names that differ in case or Unicode form only count as
/// the same on a volume that ignores that (the Validator's own rule).
type Taken = HashSet<Vec<OsString>>;

/// The numbers already handed out for a folder and a name, so the next collision of the same name
/// starts where the last one ended instead of counting from 2 again.
type Counters = HashMap<Vec<OsString>, u32>;

/// The plan's operations with the resolutions applied. Conflicts with no answer stay: the
/// Executor skips them as `conflict`. A "keep both" that finds no free name stays unresolved
/// too, and is skipped the same way, instead of failing the whole plan.
pub fn apply_resolutions(
    plan: &Plan,
    resolutions: &Resolutions,
    facts: &dyn Facts,
    files: &dyn FileOps,
) -> Result<Vec<Operation>, ResolutionError> {
    let conflicting: HashMap<usize, ConflictWith> = plan
        .issues
        .iter()
        .filter_map(|issue| match (&issue.kind, issue.operation) {
            (IssueKind::Conflict { with }, Some(index)) => Some((index, *with)),
            _ => None,
        })
        .collect();
    let mut names = Names {
        facts,
        views: HashMap::new(),
        taken: HashSet::new(),
        counters: HashMap::new(),
    };
    // Where the plan already puts things.
    for destination in plan.operations.iter().filter_map(Operation::destination) {
        let key = names.key(&destination);
        names.taken.insert(key);
    }

    let mut result = Vec::with_capacity(plan.operations.len());
    for (index, operation) in plan.operations.iter().enumerate() {
        let conflict = conflicting.get(&index);
        let choice = conflict.and(resolutions.for_operation(index));
        match choice {
            None => result.push(operation.clone()),
            Some(ConflictResolution::Skip) => {}
            Some(ConflictResolution::Replace) => {
                // With nothing on disk to trash, the operation is left to be skipped as a conflict.
                if let Some(target) = conflict
                    .filter(|with| matches!(with, ConflictWith::Existing))
                    .and_then(|_| existing_at(operation, facts, files))
                {
                    result.push(Operation::Trash { target });
                }
                result.push(operation.clone());
            }
            Some(ConflictResolution::KeepBoth) => {
                result.push(
                    names
                        .keep_both(operation)
                        .unwrap_or_else(|| operation.clone()),
                );
            }
        }
    }
    Ok(result)
}

/// What is on disk where `operation` puts something: the Source of a `Trash` that makes room.
fn existing_at(operation: &Operation, facts: &dyn Facts, files: &dyn FileOps) -> Option<Source> {
    let path = operation.destination()?;
    let stat = files.stat(&path).ok()?;
    let kind = match stat.kind {
        EntryKind::Dir => ItemKind::Dir,
        EntryKind::Symlink => ItemKind::Symlink,
        EntryKind::File => ItemKind::File,
        EntryKind::Other => return None,
    };
    Some(Source {
        identity: Identity {
            volume: facts.volume_of(&path)?.id,
            file: stat.file_id,
            path,
        },
        kind,
        content: ContentStamp {
            size: stat.size,
            modified: stat.modified,
            changed: stat.changed,
            hash: None,
        },
    })
}

struct Names<'a> {
    facts: &'a dyn Facts,
    /// The volume's rules by folder: one lookup per folder, not per file.
    views: HashMap<PathBuf, VolumeView>,
    taken: Taken,
    counters: Counters,
}

/// How many numbers to try for one name before leaving it unresolved.
const MAX_TRIES: u32 = 10_000;

impl Names<'_> {
    fn key(&mut self, path: &Path) -> Vec<OsString> {
        let Some(dir) = path.parent() else {
            return path_key(path, true, false);
        };
        let facts = self.facts;
        let view = self
            .views
            .entry(dir.to_path_buf())
            .or_insert_with(|| VolumeView::of(dir, facts));
        path_key(path, view.case_sensitive, view.normalises)
    }

    fn keep_both(&mut self, operation: &Operation) -> Option<Operation> {
        let (dir, name) = match operation {
            Operation::Move { to, .. } => (to.parent()?, to.file_name()?),
            Operation::Rename { from, new_name } => (from.path().parent()?, new_name.as_ref()),
            // Nothing to renumber (`CreateDir` of something that exists).
            _ => return None,
        };
        let base = self.key(&child(dir, name));
        let mut n = self.counters.get(&base).copied().unwrap_or(2);
        let free = loop {
            if n >= MAX_TRIES {
                return None;
            }
            let candidate = child(dir, &numbered(name, n));
            n += 1;
            let key = self.key(&candidate);
            if !self.taken.contains(&key) && self.facts.entry(&candidate).is_none() {
                self.taken.insert(key);
                break candidate;
            }
        };
        self.counters.insert(base, n);
        Some(match operation {
            Operation::Move { from, .. } => Operation::Move {
                from: from.clone(),
                to: free,
            },
            Operation::Rename { from, .. } => Operation::Rename {
                from: from.clone(),
                new_name: free.file_name()?.to_string_lossy().into_owned(),
            },
            _ => return None,
        })
    }
}

/// `report.pdf` becomes `report (2).pdf`; `notes` becomes `notes (2)`; `.env` becomes `.env (2)`.
fn numbered(name: &OsStr, n: u32) -> OsString {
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
