// SPDX-License-Identifier: GPL-3.0-or-later
//! The Validator (ARCHITECTURE §7.2, ADR-0002): checks a Plan and returns its Issues.
//!
//! Pure functions over the plan and the [`Facts`] passed in: it makes no file system or OS call
//! of its own. It runs when a plan is made and again at apply time, so it must give the same
//! answer for the same plan and facts, and it reads the plan the way the Executor will run it:
//! in order, each operation seeing what the earlier ones did.
//!
//! It finds problems; it doesn't fix them. A `Conflict` is settled by the user's resolution,
//! `NoTrashOnVolume` by an explicit consent, and everything else by dropping the operation.

mod facts;
pub mod fake;

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use kipple_core::identity::VolumeId;
use kipple_core::names::{is_case_only_change, path_key};
use kipple_core::plan::{
    ConflictWith, Issue, IssueKind, Operation, Outside, PathRole, Plan, Severity, Source,
};
use kipple_core::time::Timestamp;
use kipple_platform::SyncProvider;

pub use facts::{Existing, Facts, LockHolder, VolumeView, normalises_names, rules_for};

/// The plan with its Issues recomputed from `facts`, validated at `now`.
pub fn revalidate(plan: Plan, facts: &dyn Facts, now: Timestamp) -> Plan {
    let issues = validate(&plan.operations, facts);
    plan.with_issues(issues, now)
}

/// Every Issue of `operations`, in operation order. Plan-wide notices (`operation: None`) come
/// last.
pub fn validate(operations: &[Operation], facts: &dyn Facts) -> Vec<Issue> {
    let mut run = Run {
        facts,
        namespace: Namespace::default(),
        issues: Vec::new(),
        providers: Vec::new(),
    };
    for (index, operation) in operations.iter().enumerate() {
        run.operation(index, operation);
    }
    run.finish()
}

/// Places in the file system's namespace: a volume plus the path as that volume compares names.
type Key = (Option<VolumeId>, Vec<OsString>);

/// What the plan has done so far to the namespace, so a later operation sees the file system the
/// Executor will see.
#[derive(Default)]
struct Namespace {
    /// Places an earlier operation put something at, and which operation.
    claimed: HashMap<Key, usize>,
    /// Places an earlier operation took something away from.
    vacated: HashSet<Key>,
}

struct Run<'a> {
    facts: &'a dyn Facts,
    namespace: Namespace,
    issues: Vec<Issue>,
    /// The sync providers already announced, in order (one notice each, for the whole plan).
    providers: Vec<String>,
}

impl Run<'_> {
    fn operation(&mut self, index: usize, operation: &Operation) {
        let first_issue = self.issues.len();
        let dst = operation.destination();
        let src_view = operation
            .vacates()
            .map(|path| VolumeView::of(path, self.facts));
        // A rename stays in its folder, so on its volume: the joined path means nothing when the
        // new name has a separator in it (an absolute name even replaces the folder).
        let dst_view = match operation {
            Operation::Rename { .. } => src_view.clone(),
            _ => dst.as_deref().map(|path| VolumeView::of(path, self.facts)),
        };

        match operation {
            Operation::Move { from, .. } | Operation::Rename { from, .. } => {
                self.check_source(index, from.path());
                self.check_placeholder_and_lock(index, from.path());
            }
            Operation::Trash { target } => {
                self.check_source(index, target.path());
                self.check_placeholder_and_lock(index, target.path());
                if src_view.as_ref().is_some_and(|view| !view.can_trash) {
                    self.push(index, IssueKind::NoTrashOnVolume);
                }
            }
            Operation::RemoveEmptyDir { path } => self.check_source(index, path),
            Operation::CreateDir { .. } => {}
        }

        if let (Some(dst), Some(view)) = (&dst, &dst_view) {
            self.check_destination(index, operation, dst, view);
            if let (Operation::Move { .. }, Some(src_view)) = (operation, &src_view) {
                // Unknown on either side can't be shown to be the same volume, so it is refused.
                if src_view.id.is_none() || src_view.id != view.id {
                    self.push(index, IssueKind::CrossVolumeNotSupported);
                }
            }
        }

        for path in operation.vacates().into_iter().chain(dst.as_deref()) {
            self.sync_notice(path);
        }

        // An operation that can't run changes nothing for the ones after it.
        let blocked = self.issues[first_issue..]
            .iter()
            .any(|issue| issue.severity() == Severity::Blocking);
        if !blocked {
            self.apply_to_namespace(index, operation, src_view.as_ref(), dst, dst_view.as_ref());
        }
    }

    fn push(&mut self, index: usize, kind: IssueKind) {
        self.issues.push(Issue::new(Some(index), kind));
    }

    /// Where an operation takes something from: in an online Location, not protected.
    fn check_source(&mut self, index: usize, path: &Path) {
        self.check_location(index, path, PathRole::Source);
        if self.facts.is_protected(path) || self.is_location_root_or_above(path) {
            self.push(
                index,
                IssueKind::Protected {
                    role: PathRole::Source,
                },
            );
        }
    }

    fn check_placeholder_and_lock(&mut self, index: usize, path: &Path) {
        if self.facts.is_placeholder(path) {
            self.push(index, IssueKind::Placeholder);
        }
        if let Some(holder) = self.facts.lock_holder(path) {
            self.push(index, IssueKind::Locked { app: holder.app });
        }
    }

    /// A Location's root, or a folder that holds one: removing or moving that would take the
    /// Location with it.
    fn is_location_root_or_above(&self, path: &Path) -> bool {
        self.facts.locations().iter().any(|location| {
            let case = location.caps.case_sensitive;
            kipple_core::paths::is_within(path, &location.path, case)
        })
    }

    /// `path` must lie in an enabled, online Location, or (for a destination) in a folder the
    /// user picked by token.
    fn check_location(&mut self, index: usize, path: &Path, role: PathRole) {
        let facts = self.facts;
        let in_location = |online_only: bool| {
            facts.locations().iter().any(|location| {
                (!online_only || (location.enabled && location.online)) && location.contains(path)
            })
        };
        let in_token = role == PathRole::Destination
            && facts.destination_roots().iter().any(|root| {
                let case = VolumeView::of(root, facts).case_sensitive;
                kipple_core::paths::is_within(root, path, case)
            });
        if in_token || in_location(true) {
            return;
        }
        let why = if in_location(false) {
            Outside::Offline
        } else {
            Outside::Unmanaged
        };
        self.push(index, IssueKind::OutsideLocations { role, why });
    }

    fn check_destination(
        &mut self,
        index: usize,
        operation: &Operation,
        dst: &Path,
        view: &VolumeView,
    ) {
        // Only a usable name has a place to check.
        if !self.check_name(index, operation, dst, view) {
            return;
        }
        self.check_location(index, dst, PathRole::Destination);
        if self.facts.is_protected(dst) {
            self.push(
                index,
                IssueKind::Protected {
                    role: PathRole::Destination,
                },
            );
        }
        self.check_conflict(index, operation, dst, view);
    }

    /// Whether the destination's name (and the length of its path) is acceptable.
    fn check_name(
        &mut self,
        index: usize,
        operation: &Operation,
        dst: &Path,
        view: &VolumeView,
    ) -> bool {
        let (name, problem) = match operation {
            Operation::Rename { new_name, .. } => (
                OsString::from(new_name),
                view.rules.check_new_name(new_name.as_ref()),
            ),
            _ => {
                let name = dst.file_name().unwrap_or_default().to_os_string();
                let problem = view.rules.check_name(&name);
                (name, problem)
            }
        };
        let problem = problem.and_then(|()| view.rules.check_path(dst));
        let Err(problem) = problem else {
            return true;
        };
        self.push(
            index,
            IssueKind::InvalidName {
                role: PathRole::Destination,
                name: name.to_string_lossy().into_owned(),
                problem,
                rules: view.rules,
            },
        );
        false
    }

    fn check_conflict(
        &mut self,
        index: usize,
        operation: &Operation,
        dst: &Path,
        view: &VolumeView,
    ) {
        let key = key_of(dst, view);
        let with = if let Some(&earlier) = self.namespace.claimed.get(&key) {
            Some(ConflictWith::Operation { index: earlier })
        } else if self.namespace.vacated.contains(&key) {
            None
        } else {
            self.facts
                .entry(dst)
                .filter(|existing| !is_the_source_itself(operation, dst, existing, view))
                .map(|_| ConflictWith::Existing)
        };
        if let Some(with) = with {
            self.push(index, IssueKind::Conflict { with });
        }
    }

    fn apply_to_namespace(
        &mut self,
        index: usize,
        operation: &Operation,
        src_view: Option<&VolumeView>,
        dst: Option<PathBuf>,
        dst_view: Option<&VolumeView>,
    ) {
        if let (Some(path), Some(view)) = (operation.vacates(), src_view) {
            let key = key_of(path, view);
            self.namespace.claimed.remove(&key);
            self.namespace.vacated.insert(key);
        }
        if let (Some(path), Some(view)) = (dst, dst_view) {
            let key = key_of(&path, view);
            self.namespace.vacated.remove(&key);
            self.namespace.claimed.insert(key, index);
        }
    }

    fn sync_notice(&mut self, path: &Path) {
        if let Some(provider) = self.facts.sync_provider_of(path) {
            let code = provider_code(&provider);
            if !self.providers.iter().any(|seen| seen == code) {
                self.providers.push(code.to_string());
            }
        }
    }

    fn finish(mut self) -> Vec<Issue> {
        for provider in self.providers {
            self.issues
                .push(Issue::new(None, IssueKind::SyncRootNotice { provider }));
        }
        self.issues
    }
}

fn key_of(path: &Path, view: &VolumeView) -> Key {
    (
        view.id.clone(),
        path_key(path, view.case_sensitive, view.normalises),
    )
}

/// Whether what the file system finds at `dst` is the very file `operation` moves, seen under a
/// new letter case or Unicode form: a case-only rename, which isn't a collision. The rename
/// itself is then two steps through a temporary name (the Executor's job).
fn is_the_source_itself(
    operation: &Operation,
    dst: &Path,
    existing: &Existing,
    view: &VolumeView,
) -> bool {
    let Some(source) = operation.source() else {
        return false;
    };
    let same_entry = is_case_only_change(source.path(), dst, view.case_sensitive, view.normalises);
    same_entry && file_ids_agree(source, existing)
}

fn file_ids_agree(source: &Source, existing: &Existing) -> bool {
    match (source.identity.file, existing.file) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

fn provider_code(provider: &SyncProvider) -> &'static str {
    match provider {
        SyncProvider::ICloudDrive => "icloud_drive",
        SyncProvider::OneDrive => "onedrive",
        SyncProvider::Dropbox => "dropbox",
        SyncProvider::GoogleDrive => "google_drive",
        SyncProvider::Other(_) => "other",
    }
}

#[cfg(test)]
mod tests;
