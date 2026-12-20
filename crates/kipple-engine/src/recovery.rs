// SPDX-License-Identifier: GPL-3.0-or-later
//! Recovery (K-4.7, ADR-0002, ARCHITECTURE §7.2): what to do with a batch that was running
//! when the app died.
//!
//! At startup [`reconcile_interrupted`] finds every `running` batch, marks it `interrupted` and
//! settles each entry that is still `pending` **by file identity**, without changing a file:
//! the file is looked for at the places the entry knows (source, destination, temporary name).
//!
//! - at the destination: the step happened, so it is `done` (with the undo info it would have
//!   had);
//! - at the source: it didn't happen, the entry stays `pending`;
//! - at the temporary name: a case-only rename stopped between its two steps;
//! - nowhere: `unknown`. An outcome is never guessed. A Trash whose item left its place is
//!   `unknown` too: it is in the Trash, but where is not recorded.
//!
//! Then the user picks: [`Executor::resume`](crate::executor::Executor::resume) runs what was
//! not started, or [`Executor::rollback`](crate::executor::Executor::rollback) puts back what
//! was done. Neither is chosen for them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kipple_core::identity::Identity;
use kipple_core::item::ItemKind;
use kipple_core::journal::{BatchStatus, EntryStatus, ErrorCode};
use kipple_core::plan::OpKind;
use kipple_core::time::Timestamp;
use kipple_index::{EntryRow, EntryUpdate, StateDb, StateError};
use kipple_platform::{DirEntry, Directories, EntryKind, Volumes};

use crate::executor::{
    STEP_RESTORE, STEP_TO_FINAL, STEP_TO_TEMP, UndoInfo, identity_from, stamp_of,
};

/// What startup found out about one interrupted batch (operations, not entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reconciled {
    pub batch: kipple_index::BatchId,
    /// Happened, but the journal didn't know yet: now `done`.
    pub recovered: usize,
    /// Didn't happen: still `pending`, for Resume to run.
    pub not_started: usize,
    /// A case-only rename stopped between its two steps.
    pub between_steps: usize,
    /// Can't be told, or a Trash with no recorded place: `unknown`.
    pub unknown: usize,
}

/// Where the file of an entry was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Source,
    Temporary,
    Destination,
}

/// Marks every `running` batch `interrupted` and settles its pending entries (see the module
/// docs). Changes `state.db` only. Idempotent: a second call finds nothing `running`. `now` is
/// the real time: it is recorded as when the recovered steps were done, and Undo takes a file
/// born after that for another file.
pub fn reconcile_interrupted(
    state: &mut StateDb,
    volumes: &dyn Volumes,
    dirs: &dyn Directories,
    now: Timestamp,
) -> Result<Vec<Reconciled>, StateError> {
    let mut found = Vec::new();
    for batch in state.batches_with_status(&[BatchStatus::Running])? {
        let entries = state.entries(batch.id)?;
        let mut listings = Listings::new(dirs);
        let mut updates = Vec::new();
        let mut summary = Reconciled {
            batch: batch.id,
            recovered: 0,
            not_started: 0,
            between_steps: 0,
            unknown: 0,
        };
        let mut seqs: Vec<usize> = entries.iter().map(|e| e.seq).collect();
        seqs.dedup();
        for seq in seqs {
            let group: Vec<&EntryRow> = entries.iter().filter(|e| e.seq == seq).collect();
            if group.iter().all(|e| e.status != EntryStatus::Pending) {
                continue;
            }
            let verdict = Reconcile {
                volumes,
                listings: &mut listings,
            }
            .group(&group);
            match &verdict {
                Verdict::Recovered(_) => summary.recovered += 1,
                Verdict::NotStarted => summary.not_started += 1,
                Verdict::BetweenSteps(_) => summary.between_steps += 1,
                Verdict::Unknown(_) => summary.unknown += 1,
            }
            updates.extend(verdict.updates(&group, now));
        }
        // The entries first, then the batch: a crash in between leaves a `running` batch whose
        // entries are already settled, which reconciles to the same answer.
        state.update_entries(&updates)?;
        state.set_batch_status(batch.id, BatchStatus::Interrupted)?;
        found.push(summary);
    }
    Ok(found)
}

/// What reconciliation decided about one operation: the undo info each of its steps would
/// have recorded, or that nothing is known.
enum Verdict {
    /// Every pending step happened.
    Recovered(Vec<Option<UndoInfo>>),
    NotStarted,
    /// The first step happened, the second didn't.
    BetweenSteps(Option<UndoInfo>),
    Unknown(ErrorCode),
}

impl Verdict {
    /// The entry updates: only for entries that are still `pending`.
    fn updates(&self, group: &[&EntryRow], now: Timestamp) -> Vec<EntryUpdate> {
        let update = |entry: &EntryRow, status, undo: Option<&UndoInfo>, error| EntryUpdate {
            entry: entry.id,
            status,
            undo_json: undo.map(UndoInfo::to_json),
            error,
            error_params_json: None,
            updated_at: now,
        };
        let pending = group.iter().filter(|e| e.status == EntryStatus::Pending);
        match self {
            Self::NotStarted => Vec::new(),
            Self::Recovered(undo) => group
                .iter()
                .zip(undo)
                .filter(|(e, _)| e.status == EntryStatus::Pending)
                .map(|(e, undo)| update(e, EntryStatus::Done, undo.as_ref(), None))
                .collect(),
            Self::BetweenSteps(undo) => group
                .iter()
                .take(1)
                .filter(|e| e.status == EntryStatus::Pending)
                .map(|e| update(e, EntryStatus::Done, undo.as_ref(), None))
                .collect(),
            Self::Unknown(code) => pending
                .map(|e| update(e, EntryStatus::Unknown, None, Some(*code)))
                .collect(),
        }
    }
}

/// Directory listings, each folder read once.
struct Listings<'a> {
    dirs: &'a dyn Directories,
    cache: HashMap<PathBuf, Option<Vec<DirEntry>>>,
}

impl<'a> Listings<'a> {
    fn new(dirs: &'a dyn Directories) -> Self {
        Self {
            dirs,
            cache: HashMap::new(),
        }
    }

    /// What is in `path`'s folder under its name. The listing gives the name as stored, so on
    /// a case-insensitive volume `Case.TXT` and `case.txt` are told apart. A folder that can't
    /// be listed holds nothing as far as this goes.
    fn entry(&mut self, path: &Path) -> Option<&DirEntry> {
        let (parent, name) = (path.parent()?, path.file_name()?);
        let listing = self
            .cache
            .entry(parent.to_owned())
            .or_insert_with(|| self.dirs.list(parent).ok());
        listing.as_ref()?.iter().find(|e| e.name == name)
    }
}

struct Reconcile<'r, 'a> {
    volumes: &'r dyn Volumes,
    listings: &'r mut Listings<'a>,
}

impl Reconcile<'_, '_> {
    fn group(&mut self, group: &[&EntryRow]) -> Verdict {
        let first = group[0];
        match first.op_kind {
            OpKind::CreateDir => self.create_dir(first),
            OpKind::RemoveEmptyDir => self.remove_dir(first),
            OpKind::Trash => self.trash(first),
            OpKind::Move | OpKind::Rename => self.moved(group),
        }
    }

    /// Where the file the entry is about is, among the places the group knows. `None`: not at
    /// one of them, or at two (it can't be told).
    fn find(&mut self, entry: &EntryRow, places: &[(Place, Option<&Path>)]) -> Option<Place> {
        let identity: Option<Identity> = entry
            .identity_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok());
        let mut found = places.iter().filter_map(|(place, path)| {
            let path = (*path)?;
            let at = self.listings.entry(path)?;
            // With stable file IDs the ID decides; without, only the name can say. A path that
            // holds *a* file but not provably this one doesn't count.
            let same = match (&identity, at.file_id) {
                (Some(Identity { file: Some(id), .. }), Some(here)) => id.0 == here.0,
                (Some(Identity { file: None, .. }), _) => true,
                _ => false,
            };
            same.then_some(*place)
        });
        let first = found.next();
        if found.next().is_some() { None } else { first }
    }

    fn moved(&mut self, group: &[&EntryRow]) -> Verdict {
        let first = group[0];
        let last = group[group.len() - 1];
        let restore = first.step == STEP_RESTORE;
        let kind = self.kind_of(first);
        // The file waits at the temporary name only between the two steps of a case-only rename.
        let case_only =
            group.len() == 2 && group[0].step == STEP_TO_TEMP && group[1].step == STEP_TO_FINAL;
        let tmp = first.tmp_path.as_deref();
        let places = [
            (Place::Source, first.src_path.as_deref()),
            (Place::Temporary, tmp.filter(|_| case_only)),
            (Place::Destination, last.dst_path.as_deref()),
        ];
        let moved = |me: &mut Self, path: Option<&PathBuf>| -> Option<UndoInfo> {
            if restore {
                return Some(UndoInfo::Restored { kind });
            }
            let path = path?;
            let entry = me.listings.entry(path)?.clone();
            Some(UndoInfo::Moved {
                kind,
                after: identity_from(me.volumes, path, &entry),
                stamp: Some(stamp_of(&entry)),
            })
        };
        match self.find(first, &places) {
            Some(Place::Destination) => {
                let after = moved(self, last.dst_path.as_ref());
                // A case-only rename's first step recorded where the file waited: not known now.
                Verdict::Recovered(
                    group
                        .iter()
                        .enumerate()
                        .map(|(i, _)| {
                            if i + 1 == group.len() {
                                after.clone()
                            } else {
                                None
                            }
                        })
                        .collect(),
                )
            }
            Some(Place::Temporary) => Verdict::BetweenSteps(moved(self, first.tmp_path.as_ref())),
            Some(Place::Source) => Verdict::NotStarted,
            None => Verdict::Unknown(ErrorCode::OutcomeUnknown),
        }
    }

    fn trash(&mut self, entry: &EntryRow) -> Verdict {
        // Still where it was: not trashed. Gone: it went to the Trash and the place wasn't
        // written down (the one window the journal can't close), or the user took it away. Both
        // are `unknown`: nothing here may put a file back on a guess.
        match self.find(entry, &[(Place::Source, entry.src_path.as_deref())]) {
            Some(_) => Verdict::NotStarted,
            None => Verdict::Unknown(ErrorCode::TrashLocationUnknown),
        }
    }

    fn create_dir(&mut self, entry: &EntryRow) -> Verdict {
        let Some(path) = entry.dst_path.as_deref() else {
            return Verdict::NotStarted;
        };
        match self.listings.entry(path).cloned() {
            Some(found) if found.kind == EntryKind::Dir => {
                Verdict::Recovered(vec![Some(UndoInfo::Created {
                    identity: identity_from(self.volumes, path, &found),
                })])
            }
            _ => Verdict::NotStarted,
        }
    }

    fn remove_dir(&mut self, entry: &EntryRow) -> Verdict {
        let Some(path) = entry.src_path.as_deref() else {
            return Verdict::NotStarted;
        };
        if self.listings.entry(path).is_some() {
            Verdict::NotStarted
        } else {
            Verdict::Recovered(vec![Some(UndoInfo::RemovedDir)])
        }
    }

    /// What kind of item the entry's file is, from the folder listing (a file if it isn't there).
    fn kind_of(&mut self, entry: &EntryRow) -> ItemKind {
        let path = entry.dst_path.as_deref().or(entry.src_path.as_deref());
        path.and_then(|p| self.listings.entry(p))
            .map_or(ItemKind::File, |e| match e.kind {
                EntryKind::Dir => ItemKind::Dir,
                EntryKind::Symlink => ItemKind::Symlink,
                _ => ItemKind::File,
            })
    }
}
