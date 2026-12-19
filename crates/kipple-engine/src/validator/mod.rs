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
use std::path::{Component, Path, PathBuf};

use kipple_core::identity::VolumeId;
use kipple_core::names::{
    NameRules, is_case_only_change, looks_like_short_name, path_key, windows_canonical_name,
};
use kipple_core::plan::{
    ConflictWith, Issue, IssueKind, Operation, Outside, PathRole, Plan, Severity, Source,
};
use kipple_core::time::Timestamp;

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
        views: HashMap::new(),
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
    providers: Vec<&'static str>,
    /// Volume facts by folder: a plan of thousands of files in a few folders asks the OS a few
    /// times, not once per file.
    views: HashMap<PathBuf, VolumeView>,
}

impl Run<'_> {
    fn operation(&mut self, index: usize, operation: &Operation) {
        let first_issue = self.issues.len();
        let dst = operation.destination();
        let src = operation.vacates();
        let src_view = src.map(|path| self.view_of(path));
        // A rename stays in its folder, so on its volume: the joined path means nothing when the
        // new name has a separator in it (an absolute name even replaces the folder).
        let dst_view = match operation {
            Operation::Rename { .. } => src_view.clone(),
            _ => dst.as_deref().map(|path| self.view_of(path)),
        };
        let src_key = src
            .zip(src_view.as_ref())
            .map(|(path, view)| key_of(path, view));
        let dst_key = dst
            .as_deref()
            .zip(dst_view.as_ref())
            .map(|(path, view)| key_of(path, view));

        match (operation, src, &src_view) {
            (Operation::CreateDir { .. }, ..) | (_, None, _) | (_, _, None) => {}
            (operation, Some(path), Some(view)) => {
                self.check_source(index, path, view);
                if operation.source().is_some() {
                    self.check_placeholder_and_lock(index, path);
                }
                if matches!(operation, Operation::Trash { .. }) && !view.can_trash {
                    self.push(index, IssueKind::NoTrashOnVolume);
                }
            }
        }

        if let (Some(dst), Some(view), Some(key)) = (&dst, &dst_view, &dst_key) {
            self.check_destination(index, operation, dst, view, key);
            if let (Operation::Move { .. }, Some(src_view)) = (operation, &src_view) {
                // Unknown on either side can't be shown to be the same volume, so it is refused.
                if src_view.id.is_none() || src_view.id != view.id {
                    self.push(index, IssueKind::CrossVolumeNotSupported);
                }
            }
        }

        for path in src.into_iter().chain(dst.as_deref()) {
            self.sync_notice(path);
        }

        // An operation that can't run changes nothing for the ones after it.
        let blocked = self.issues[first_issue..]
            .iter()
            .any(|issue| issue.severity() == Severity::Blocking);
        if !blocked {
            if let Some(key) = src_key {
                self.namespace.claimed.remove(&key);
                self.namespace.vacated.insert(key);
            }
            if let Some(key) = dst_key {
                self.namespace.vacated.remove(&key);
                self.namespace.claimed.insert(key, index);
            }
        }
    }

    fn push(&mut self, index: usize, kind: IssueKind) {
        self.issues.push(Issue::new(Some(index), kind));
    }

    /// The volume facts for the folder holding `path`.
    fn view_of(&mut self, path: &Path) -> VolumeView {
        let folder = path.parent().unwrap_or(path);
        if let Some(view) = self.views.get(folder) {
            return view.clone();
        }
        let view = VolumeView::of(folder, self.facts);
        self.views.insert(folder.to_path_buf(), view.clone());
        view
    }

    /// The path as the file system really reaches it: the parent with links followed (Kipple
    /// then acts on this, not on a spelling that only looks like it is inside a Location), and
    /// `None` after an `Outside::Unresolvable` Issue where that can't be told. On Windows a short
    /// (8.3) name counts as unresolved: `PROGRA~1` is a folder the lexical checks can't name.
    fn resolve(
        &mut self,
        index: usize,
        path: &Path,
        role: PathRole,
        view: &VolumeView,
    ) -> Option<PathBuf> {
        let resolved = self.facts.resolve_parent(path).filter(|resolved| {
            view.rules != NameRules::Windows
                || !resolved
                    .components()
                    .any(|c| c.as_os_str().to_str().is_some_and(looks_like_short_name))
        });
        if resolved.is_none() {
            let why = Outside::Unresolvable;
            self.push(index, IssueKind::OutsideLocations { role, why });
        }
        resolved
    }

    /// Where an operation takes something from: a usable name, in an online Location, not
    /// protected.
    fn check_source(&mut self, index: usize, path: &Path, view: &VolumeView) {
        // The name is checked like a destination's: a name the volume would never hold (a trailing
        // dot, a stream suffix) is a spelling of another, protected one.
        if let Err(problem) = view.rules.check_name(path.file_name().unwrap_or_default()) {
            self.push(
                index,
                IssueKind::InvalidName {
                    role: PathRole::Source,
                    name: path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    problem,
                    rules: view.rules,
                },
            );
        }
        let Some(real) = self.resolve(index, path, PathRole::Source, view) else {
            return;
        };
        self.check_location(index, &real, PathRole::Source, view);
        if self.is_protected(&real, view) || self.is_location_root_or_above(&real) {
            self.push(
                index,
                IssueKind::Protected {
                    role: PathRole::Source,
                },
            );
        }
    }

    /// Protected, as written and as the volume reads it: `C:\Windows.` is `C:\Windows`.
    fn is_protected(&self, path: &Path, view: &VolumeView) -> bool {
        if self.facts.is_protected(path) {
            return true;
        }
        view.rules == NameRules::Windows && {
            let plain: PathBuf = path
                .components()
                .map(|c| match c {
                    Component::Normal(name) => name
                        .to_str()
                        .map_or_else(|| name.to_owned(), |n| windows_canonical_name(n).into()),
                    other => other.as_os_str().to_owned(),
                })
                .collect();
            self.facts.is_protected(&plain)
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
            kipple_core::paths::is_within(path, &location.path, location.caps.case_sensitive)
        })
    }

    /// `path` must lie in an enabled, online Location, or (for a destination) in a folder the
    /// user picked by token. A path on a volume nobody can name is compared with case: letting
    /// `/USERS/zoe` count as inside `/Users/zoe` there would be the permissive guess.
    fn check_location(&mut self, index: usize, path: &Path, role: PathRole, view: &VolumeView) {
        let facts = self.facts;
        let unknown = view.id.is_none();
        let in_location = |online_only: bool| {
            facts.locations().iter().any(|location| {
                (!online_only || (location.enabled && location.online))
                    && kipple_core::paths::is_within(
                        &location.path,
                        path,
                        unknown || location.caps.case_sensitive,
                    )
            })
        };
        if in_location(true) {
            return;
        }
        let in_token = role == PathRole::Destination
            && facts.destination_roots().iter().any(|root| {
                let case = unknown || VolumeView::of(root, facts).case_sensitive;
                kipple_core::paths::is_within(root, path, case)
            });
        if in_token {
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
        key: &Key,
    ) {
        // Only a usable name has a place to check.
        if !self.check_name(index, operation, dst, view) {
            return;
        }
        let Some(real) = self.resolve(index, dst, PathRole::Destination, view) else {
            return;
        };
        self.check_location(index, &real, PathRole::Destination, view);
        if self.is_protected(&real, view) {
            self.push(
                index,
                IssueKind::Protected {
                    role: PathRole::Destination,
                },
            );
        }
        self.check_conflict(index, operation, dst, &real, view, key);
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
        real: &Path,
        view: &VolumeView,
        key: &Key,
    ) {
        let with = if let Some(&earlier) = self.namespace.claimed.get(key) {
            Some(ConflictWith::Operation { index: earlier })
        } else if self.namespace.vacated.contains(key) {
            None
        } else {
            self.facts
                .entry(real)
                .filter(|existing| !is_the_source_itself(operation, dst, existing, view))
                .map(|_| ConflictWith::Existing)
        };
        if let Some(with) = with {
            self.push(index, IssueKind::Conflict { with });
        }
    }

    fn sync_notice(&mut self, path: &Path) {
        if let Some(provider) = self.facts.sync_provider_of(path) {
            let code = provider.code();
            if !self.providers.contains(&code) {
                self.providers.push(code);
            }
        }
    }

    fn finish(mut self) -> Vec<Issue> {
        for provider in self.providers {
            self.issues.push(Issue::new(
                None,
                IssueKind::SyncRootNotice {
                    provider: provider.to_string(),
                },
            ));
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

/// Two file IDs must match, but a missing one on either side (a volume without stable IDs) can't
/// disagree. That is safe here because this is only reached when the two *paths* already name the
/// same entry under the volume's own case and Unicode folding: the ID is a second opinion, and
/// where there is none the path stands.
fn file_ids_agree(source: &Source, existing: &Existing) -> bool {
    match (source.identity.file, existing.file) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

#[cfg(test)]
mod tests;
