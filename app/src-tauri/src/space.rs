// SPDX-License-Identifier: GPL-3.0-or-later
//! "Why is my disk full?" (FUNCTIONAL_PLAN §9a, ADR-0009): the caches apps keep, what happens
//! when they go, and what grew since the last looks. The UI names a cache by its ID and gets
//! names and sizes back, never a path (ADR-0007). Removing one is a plan like any other.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_core::plan::{Operation, PlanKind, Source};
use kipple_index::StorageAt;
use kipple_platform::{
    EntryKind, KnownCache, cache_folders, disk_space, folder_sizes_without, known_caches,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::{Coded, Param};
use crate::items::Browse;
use crate::own_files::{Access, write_atomic};
use crate::plans::{PlanView, PlansState, blocking};

/// Unknown cache folders shown by name; the rest is one number.
const MAX_OTHER: usize = 8;
/// The things that grew or shrank most.
const MAX_CHANGES: usize = 6;
/// A smaller difference is noise.
const MIN_CHANGE: f64 = 50_000_000.0;
pub(crate) const HOUR_MS: f64 = 3_600_000.0;
/// Looks are kept at least this far apart, and compared only then.
pub(crate) const LOOK_EVERY_MS: f64 = 12.0 * HOUR_MS;
/// "Since last week": the newest look that is at least this old.
const WEEK_MS: f64 = 6.5 * 24.0 * HOUR_MS;
/// About three months.
const MAX_LOOKS: usize = 180;

/// A cache Kipple knows.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct CacheView {
    pub id: String,
    pub name: String,
    /// `rebuilt`, `downloaded` or `own_tool` (only its own app can clean it up).
    pub effect: String,
    /// `None`: it can't be read.
    pub bytes: Option<f64>,
    /// Its app runs now: close it first.
    pub in_use: bool,
}

/// A folder in the system's cache folder that Kipple doesn't know: shown, never offered.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct OtherCacheView {
    pub name: String,
    pub bytes: f64,
}

/// Something that takes more or less than at an earlier look.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SpaceChangeView {
    /// Set for a Location: the UI has its name.
    pub location_id: Option<u32>,
    pub name: String,
    /// Negative: it shrank.
    pub bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SpaceSinceView {
    /// Unix milliseconds of the look it is compared with.
    pub since: f64,
    /// How much less is free now on the disk with the home folder (negative: more); `None` if
    /// the system didn't say.
    pub used: Option<f64>,
    /// Biggest difference first.
    pub changes: Vec<SpaceChangeView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SpaceView {
    /// Biggest first.
    pub caches: Vec<CacheView>,
    pub other: Vec<OtherCacheView>,
    pub other_rest: f64,
    /// `None` until there is an earlier look to compare with.
    pub since: Option<SpaceSinceView>,
}

/// What everything took at one moment. Keys: `cache:<id>`, `other:<folder>`, `location:<id>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Look {
    pub(crate) at: f64,
    /// Free on the disk with the home folder.
    pub(crate) free: Option<f64>,
    /// `None`: it was there but couldn't be read.
    pub(crate) sizes: BTreeMap<String, Option<f64>>,
}

impl CacheView {
    pub(crate) fn of(cache: &KnownCache, bytes: Option<f64>, in_use: bool) -> Self {
        Self {
            id: cache.id.into(),
            name: cache.name.into(),
            effect: cache.effect.code().into(),
            bytes,
            in_use,
        }
    }
}

/// The earlier looks, in `space.json`: a convenience, so one that can't be read starts again.
pub struct Looks {
    file: PathBuf,
    /// One measurement at a time: it reads every cache.
    lock: Mutex<()>,
    /// The user waits for a look: one in the background stops.
    wanted: AtomicBool,
}

impl Looks {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            file: data_dir.join("space.json"),
            lock: Mutex::default(),
            wanted: AtomicBool::default(),
        }
    }

    pub(crate) fn load(&self) -> Vec<Look> {
        let Ok(text) = std::fs::read(&self.file) else {
            return Vec::new();
        };
        serde_json::from_slice(&text)
            .inspect_err(|e| tracing::warn!(error = %e, "space.json can't be read: starting again"))
            .unwrap_or_default()
    }

    /// What changed since an earlier look, and keeps this one: beside the last, or instead of it
    /// when that was itself made soon after the one before. So the newest is always there.
    fn add(&self, now: Look, name: impl Fn(&str) -> String) -> Option<SpaceSinceView> {
        let mut looks = self.load();
        // A clock that was set back must not keep looks from the future.
        looks.retain(|l| l.at <= now.at);
        let since = earlier(&looks, now.at).map(|then| compare(then, &now, name));
        if let [.., before, last] = looks.as_slice()
            && last.at - before.at < LOOK_EVERY_MS
        {
            looks.pop();
        }
        looks.push(now);
        let old = looks.len().saturating_sub(MAX_LOOKS);
        looks.drain(..old);
        let saved = serde_json::to_vec(&looks)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(&self.file, &text, Access::Private));
        if let Err(e) = saved {
            tracing::warn!(error = %e, "couldn't keep what the caches take");
        }
        since
    }
}

/// The look to compare with: about a week old, or else the oldest that isn't from just now.
fn earlier(looks: &[Look], now: f64) -> Option<&Look> {
    looks
        .iter()
        .rfind(|l| now - l.at >= WEEK_MS)
        .or_else(|| looks.first().filter(|l| now - l.at >= LOOK_EVERY_MS))
}

/// What changed between the newest look and about a week before it.
pub(crate) fn compare_newest(looks: &[Look], known: &[KnownCache]) -> Option<SpaceSinceView> {
    let (now, before) = looks.split_last()?;
    earlier(before, now.at).map(|then| compare(then, now, cache_name(known)))
}

fn cache_name(known: &[KnownCache]) -> impl Fn(&str) -> String {
    move |id| {
        let cache = known.iter().find(|c| c.id == id);
        cache.map_or_else(|| id.to_owned(), |c| c.name.to_owned())
    }
}

fn compare(then: &Look, now: &Look, name: impl Fn(&str) -> String) -> SpaceSinceView {
    let keys: HashSet<&String> = then.sizes.keys().chain(now.sizes.keys()).collect();
    let mut changes: Vec<_> = keys
        .into_iter()
        .filter_map(|key| {
            let (kind, id) = key.split_once(':')?;
            let is_location = kind == "location";
            // A Location that is missing was added, switched off or offline: its files didn't
            // come or go. A cache that is missing is gone. One that couldn't be read says nothing.
            let size = |look: &Look| match look.sizes.get(key) {
                Some(size) => *size,
                None => (!is_location).then_some(0.0),
            };
            let bytes = size(now)? - size(then)?;
            let location_id = is_location.then(|| id.parse().ok()).flatten();
            (bytes.abs() >= MIN_CHANGE).then(|| SpaceChangeView {
                name: match (kind, location_id) {
                    (_, Some(_)) => String::new(),
                    ("cache", _) => name(id),
                    _ => id.to_owned(),
                },
                location_id,
                bytes,
            })
        })
        .collect();
    changes.sort_by(|a, b| {
        (b.bytes.abs().total_cmp(&a.bytes.abs())).then_with(|| a.name.cmp(&b.name))
    });
    changes.truncate(MAX_CHANGES);
    SpaceSinceView {
        since: then.at,
        used: then.free.zip(now.free).map(|(then, now)| then - now),
        changes,
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "bytes stay far below 2^53; specta has no u64"
)]
pub(crate) fn number(n: u64) -> f64 {
    n as f64
}

/// A folder's name and what it takes.
type NamedSize = (String, Option<u64>);

/// What each known cache takes, and each of `folders` without the known caches in it; `None` for
/// what can't be read. Reads every one of them, once.
fn measure(
    known: &[KnownCache],
    folders: &[PathBuf],
    give_way: Option<&AtomicBool>,
) -> (Vec<Option<u64>>, Vec<NamedSize>) {
    let inside: Vec<PathBuf> = known.iter().flat_map(|c| c.folders.clone()).collect();
    let mut sizes = folder_sizes_without(&inside, &HashSet::new(), give_way).into_iter();
    let caches = known
        .iter()
        // A part that can't be read makes the whole unknown.
        .map(|c| {
            let parts: Vec<_> = sizes.by_ref().take(c.folders.len()).collect();
            parts.into_iter().sum()
        })
        .collect();
    let skip: HashSet<PathBuf> = inside.into_iter().collect();
    let folders: Vec<PathBuf> = folders
        .iter()
        .filter(|f| !skip.contains(*f))
        .cloned()
        .collect();
    let mut other: Vec<_> = folders
        .iter()
        .zip(folder_sizes_without(&folders, &skip, give_way))
        .filter_map(|(folder, size)| Some((folder.file_name()?.to_string_lossy().into(), size)))
        .collect();
    other.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    (caches, other)
}

pub(crate) fn now_ms() -> f64 {
    number(u64::try_from(crate::locations::now().0 / 1_000_000).unwrap_or(0))
}

/// What the caches take, and what changed. Measured now: it can take a while.
#[tauri::command]
#[specta::specta]
pub async fn space_overview(app: AppHandle) -> Result<SpaceView, Coded> {
    blocking(move || {
        let looks = app.state::<Looks>();
        looks.wanted.store(true, Ordering::Relaxed);
        let _one = looks
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        looks.wanted.store(false, Ordering::Relaxed);
        look(&app, &looks, None)?.ok_or_else(|| Coded::new("space_unavailable"))
    })
    .await
}

/// A look nobody waits for, if one is `due`. It stops when the user wants one.
pub(crate) fn background_look(
    app: &AppHandle,
    due: impl Fn(&[Look], f64) -> bool,
) -> Result<(), Coded> {
    let looks = app.state::<Looks>();
    let Ok(_one) = looks.lock.try_lock() else {
        return Ok(());
    };
    if due(&looks.load(), now_ms()) {
        look(app, &looks, Some(&looks.wanted))?;
    }
    Ok(())
}

/// Measures everything and keeps the look; `None` if it gave way. The caller holds the lock.
fn look(
    app: &AppHandle,
    looks: &Looks,
    give_way: Option<&AtomicBool>,
) -> Result<Option<SpaceView>, Coded> {
    let plans = app.state::<PlansState>();
    let (os, home) = (plans.machine.os, &plans.machine.home);
    let known = known_caches(os, home);
    // Kipple's own folder isn't something to wonder about.
    let own = &app.config().identifier;
    let folders: Vec<_> = cache_folders(os, home)
        .into_iter()
        .filter(|f| f.file_name().is_some_and(|n| n != own.as_str()))
        .collect();
    // Can't look: the plan says so, not a wrong "close it first" here.
    let programs = (plans.machine.programs)().unwrap_or_default();
    let (cache_sizes, other) = measure(&known, &folders, give_way);
    if give_way.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
        return Ok(None);
    }

    let bytes = |size: Option<u64>| size.map(number);
    let mut sizes: BTreeMap<String, Option<f64>> = BTreeMap::new();
    for (cache, size) in known.iter().zip(&cache_sizes) {
        sizes.insert(format!("cache:{}", cache.id), bytes(*size));
    }
    for (name, size) in &other {
        sizes.insert(format!("other:{name}"), bytes(*size));
    }
    let level = app
        .state::<Browse>()
        .with(|db| db.storage_level(StorageAt::All, usize::MAX))?;
    for entry in level.into_iter().flat_map(|l| l.entries) {
        let key = format!("location:{}", entry.location.0);
        sizes.insert(key, Some(number(entry.bytes)));
    }
    let look = Look {
        at: now_ms(),
        free: disk_space(home).ok().map(|space| number(space.free)),
        sizes,
    };
    let since = looks.add(look, cache_name(&known));

    let mut caches: Vec<_> = known
        .iter()
        .zip(cache_sizes)
        .filter(|(_, size)| *size != Some(0))
        .map(|(cache, size)| CacheView::of(cache, bytes(size), cache.in_use(&programs)))
        .collect();
    caches.sort_by(|a, b| {
        b.bytes
            .partial_cmp(&a.bytes)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut other = other
        .into_iter()
        .filter_map(|(name, size)| Some((name, size.filter(|b| *b > 0)?)));
    Ok(Some(SpaceView {
        caches,
        other: other
            .by_ref()
            .take(MAX_OTHER)
            .map(|(name, size)| OtherCacheView {
                name,
                bytes: number(size),
            })
            .collect(),
        other_rest: number(other.map(|(_, size)| size).sum()),
        since,
    }))
}

/// `cache_in_use`, with the name of the app to close.
pub(crate) fn in_use(cache: &KnownCache) -> Coded {
    let mut error = Coded::new("cache_in_use");
    error
        .params
        .insert("app".into(), Param::Text(cache.name.into()));
    error
}

impl PlansState {
    /// A cleanup plan of the known caches `ids`: their exact folders to the Trash. An ID that is
    /// unknown, gone or not removable is refused.
    pub fn caches(&self, ids: &[String]) -> Result<PlanView, Coded> {
        let known = known_caches(self.machine.os, &self.machine.home);
        let mut operations = Vec::new();
        let mut names = Vec::new();
        for id in ids.iter().collect::<BTreeSet<_>>() {
            let cache = known
                .iter()
                .find(|c| c.id == *id && c.removable())
                .ok_or_else(|| Coded::new("cache_not_found"))?;
            for folder in &cache.folders {
                operations.push(Operation::Trash {
                    target: self.folder_source(folder)?,
                });
                names.push(label(cache.name, folder));
            }
        }
        if operations.is_empty() {
            return Err(Coded::new("plan_empty"));
        }
        let mut view = self.build(PlanKind::Cleanup, operations, &[], Vec::new())?;
        // "Cache" forty times says nothing.
        for (operation, name) in view.operations.iter_mut().zip(names) {
            operation.name = name;
        }
        Ok(view)
    }

    fn folder_source(&self, folder: &Path) -> Result<Source, Coded> {
        let gone = |_| Coded::new("cache_not_found");
        let stat = self.machine.files.stat(folder).map_err(gone)?;
        if stat.kind != EntryKind::Dir {
            return Err(Coded::new("cache_not_found"));
        }
        let volume = self
            .machine
            .volumes
            .volume_of(folder)
            .map_err(|_| Coded::new("cache_not_found"))?;
        Ok(Source {
            identity: Identity {
                volume: volume.id,
                file: stat.file_id.filter(|_| volume.caps.stable_file_ids),
                path: folder.to_path_buf(),
            },
            kind: ItemKind::Dir,
            content: ContentStamp {
                size: 0,
                modified: stat.modified,
                changed: stat.changed,
                hash: None,
            },
        })
    }
}

/// The app and the last two folder names: enough to tell versions and profiles apart.
fn label(app: &str, folder: &Path) -> String {
    let name = |p: &Path| {
        p.file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    };
    let parent = folder.parent().map(name).unwrap_or_default();
    format!("{app}: {parent}/{}", name(folder))
}

/// Makes a cleanup plan of known caches, by ID. `cache_in_use` while one of their apps runs.
#[tauri::command]
#[specta::specta]
pub async fn plans_caches(app: AppHandle, ids: Vec<String>) -> Result<PlanView, Coded> {
    blocking(move || app.state::<PlansState>().caches(&ids)).await
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real folders
mod tests {
    use super::*;
    use crate::plans::ConsentChoice;
    use crate::plans::tests::{Fixture, fixture};

    /// pip's cache, where this OS has it, with a file; and something of the user beside it.
    fn with_pip() -> (Fixture, PathBuf) {
        let mut f = fixture(&["a.txt"]);
        let pip = f.base.join(match kipple_platform::Os::current() {
            kipple_platform::Os::MacOs => "Library/Caches/pip",
            kipple_platform::Os::Windows => "AppData/Local/pip/Cache",
            kipple_platform::Os::Linux => ".cache/pip",
        });
        std::fs::create_dir_all(pip.join("http")).unwrap();
        std::fs::write(pip.join("http/a"), "12345").unwrap();
        std::fs::write(pip.with_file_name("mine.txt"), "x").unwrap();
        // As in ~/Library and AppData: nothing here may change, but for the exception.
        let root = f
            .base
            .join(pip.strip_prefix(&f.base).unwrap().iter().next().unwrap());
        f.plans.machine.protected = kipple_platform::ProtectedPaths::for_os(
            kipple_platform::Os::Linux,
            &f.base,
            Path::new("/"),
            &[root],
        );
        (f, pip)
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|&s| s.into()).collect()
    }

    #[test]
    fn a_cache_goes_to_the_trash_and_comes_back() {
        let (f, pip) = with_pip();
        let plan = f.plans.caches(&ids(&["pip"])).unwrap();
        assert_eq!(plan.issues, []);
        assert_eq!(plan.operations.len(), 1);
        assert!(plan.operations[0].name.starts_with("pip: "));
        let json = serde_json::to_string(&plan).unwrap();
        assert!(!json.contains(f.base.to_str().unwrap()), "no path: {json}");

        let consent = ConsentChoice::default();
        let (report, _) = f
            .plans
            .apply(&plan.id, &[], &consent, &f.locations, |_| {})
            .unwrap();
        assert_eq!((report.done, report.failed), (1.0, 0.0));
        assert!(!pip.exists() && pip.with_file_name("mine.txt").exists());

        let batch = report.batch_id as u32;
        f.plans.undo(batch, None, &f.locations, |_| {}).unwrap();
        assert_eq!(std::fs::read(pip.join("http/a")).unwrap(), b"12345");
    }

    #[test]
    fn a_cache_can_be_deleted_for_good() {
        let (f, pip) = with_pip();
        let plan = f.plans.caches(&ids(&["pip"])).unwrap();
        let consent = ConsentChoice {
            confirmed: false,
            delete_permanently: Some(1),
            instead_of_trash: true,
        };
        let (report, _) = f
            .plans
            .apply(&plan.id, &[], &consent, &f.locations, |_| {})
            .unwrap();
        assert_eq!(report.deleted, 1.0);
        assert!(!pip.exists() && pip.with_file_name("mine.txt").exists());
    }

    #[test]
    fn only_a_known_cache_can_be_asked_for() {
        let (f, _) = with_pip();
        std::fs::create_dir_all(f.base.join(".cache/huggingface")).unwrap();
        for id in ["nothing", "../pip", "yarn", "huggingface"] {
            let error = f.plans.caches(&ids(&["pip", id])).unwrap_err();
            assert_eq!(error.code, "cache_not_found", "{id}");
        }
        assert_eq!(f.plans.caches(&[]).unwrap_err().code, "plan_empty");
    }

    /// Cargo runs: refused when the plan is made, and again when it is applied.
    #[test]
    fn a_cache_in_use_stays() {
        let (mut f, _) = with_pip();
        let cargo = f.base.join(".cargo/registry/cache");
        std::fs::create_dir_all(&cargo).unwrap();
        let plan = f.plans.caches(&ids(&["cargo"])).unwrap();
        f.plans.machine.programs = || Some(vec!["/usr/bin/cargo".into()]);
        let consent = ConsentChoice::default();
        let error = f
            .plans
            .apply(&plan.id, &[], &consent, &f.locations, |_| {})
            .unwrap_err();
        assert_eq!(error.code, "cache_in_use");
        assert_eq!(error.params["app"], Param::Text("Cargo".into()));
        assert!(cargo.exists());
        assert_eq!(
            f.plans.caches(&ids(&["cargo"])).unwrap_err().code,
            "cache_in_use"
        );
        assert!(f.plans.caches(&ids(&["pip"])).is_ok(), "another app's");
        f.plans.machine.programs = || None;
        assert_eq!(
            f.plans.caches(&ids(&["pip"])).unwrap_err().code,
            "cache_programs_unknown"
        );
    }

    #[test]
    fn a_cache_that_became_a_link_is_refused() {
        let (f, pip) = with_pip();
        let plan = f.plans.caches(&ids(&["pip"])).unwrap();
        let precious = f.base.join("precious");
        std::fs::create_dir(&precious).unwrap();
        std::fs::remove_dir_all(&pip).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&precious, &pip).unwrap();
        #[cfg(windows)]
        std::fs::create_dir(&pip).unwrap();
        let done = f
            .plans
            .apply(
                &plan.id,
                &[],
                &ConsentChoice::default(),
                &f.locations,
                |_| {},
            )
            .map_or(0.0, |(report, _)| report.done);
        assert_eq!(done, 0.0);
        assert!(precious.exists());
        assert!(std::fs::symlink_metadata(&pip).is_ok());
    }

    /// The exception is for a plan of exact cache folders: one other folder, or a folder in or
    /// above a cache, and the usual rules hold for all of it.
    #[test]
    fn another_folder_in_the_plan_ends_the_exception() {
        let (f, pip) = with_pip();
        let trash = |folder: &Path| Operation::Trash {
            target: f.plans.folder_source(folder).unwrap(),
        };
        let sibling = pip.with_file_name("other-app");
        std::fs::create_dir(&sibling).unwrap();
        for folders in [
            vec![pip.as_path(), &sibling],
            vec![&sibling],
            vec![pip.parent().unwrap()],
            vec![&pip.join("http")],
        ] {
            let operations = folders.iter().map(|f| trash(f)).collect::<Vec<_>>();
            let count = operations.len();
            let plan = f
                .plans
                .build(PlanKind::Cleanup, operations, &f.locations, Vec::new())
                .unwrap();
            let protected = plan.issues.iter().filter(|i| i.code == "protected");
            assert_eq!(protected.count(), count, "{folders:?}");
        }
    }

    #[test]
    fn a_nested_cache_goes_without_what_is_beside_it() {
        let (f, _) = with_pip();
        let ide = f.base.join(match kipple_platform::Os::current() {
            kipple_platform::Os::MacOs => "Library/Caches/JetBrains/Rider1",
            kipple_platform::Os::Windows => "AppData/Local/JetBrains/Rider1",
            kipple_platform::Os::Linux => ".cache/JetBrains/Rider1",
        });
        for part in ["caches", "index", "LocalHistory"] {
            std::fs::create_dir_all(ide.join(part)).unwrap();
        }
        let plan = f.plans.caches(&ids(&["jetbrains"])).unwrap();
        let consent = ConsentChoice::default();
        let (report, _) = f
            .plans
            .apply(&plan.id, &[], &consent, &f.locations, |_| {})
            .unwrap();
        assert_eq!(report.done, 2.0);
        assert!(!ide.join("caches").exists() && !ide.join("index").exists());
        assert!(ide.join("LocalHistory").exists());
    }

    #[test]
    fn known_and_unknown_caches_are_measured_apart() {
        let (f, pip) = with_pip();
        let known = known_caches(f.plans.machine.os, &f.base);
        std::fs::write(pip.join("big"), vec![1u8; 9000]).unwrap();
        let parent = pip.parent().unwrap().to_path_buf();
        let (caches, other) = measure(&known, &[pip, parent.clone()], None);
        assert!(caches.len() == 1 && caches[0].unwrap() >= 9000);
        // Only the user's own file beside it.
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].0, parent.file_name().unwrap().to_string_lossy());
        assert!(other[0].1.unwrap() < 9000);
    }

    fn look(days: f64, free: f64, sizes: &[(&str, f64)]) -> Look {
        Look {
            at: days * 24.0 * HOUR_MS,
            free: Some(free),
            sizes: sizes
                .iter()
                .map(|&(k, v)| (k.into(), (v >= 0.0).then_some(v)))
                .collect(),
        }
    }

    #[test]
    fn what_changed_is_told_against_about_a_week_ago() {
        const GB: f64 = 1e9;
        let dir = tempfile::tempdir().unwrap();
        let looks = Looks::new(dir.path());
        let name = |id: &str| id.to_uppercase();
        let first = [
            ("cache:npm", GB),
            ("location:1", GB),
            ("other:x", GB),
            ("location:2", GB),
            ("cache:pip", -1.0), // couldn't be read
        ];
        assert_eq!(looks.add(look(100.0, 50.0 * GB, &first), name), None);
        assert_eq!(looks.add(look(100.1, 51.0 * GB, &first), name), None);
        assert_eq!(looks.add(look(100.2, 52.0 * GB, &first), name), None);
        let kept: Vec<_> = looks.load().iter().map(|l| l.free).collect();
        assert_eq!(
            kept,
            [Some(50.0 * GB), Some(52.0 * GB)],
            "the newest instead of the one before"
        );
        let later = [
            ("cache:npm", 4.0 * GB),
            ("location:1", 3.0 * GB),
            ("location:3", 9.0 * GB),
            ("cache:pip", 8.0 * GB),
        ];
        let since = looks.add(look(101.0, 45.0 * GB, &later), name).unwrap();
        assert_eq!(
            (since.since, since.used),
            (100.0 * 24.0 * HOUR_MS, Some(5.0 * GB))
        );
        let changes: Vec<_> = since
            .changes
            .iter()
            .map(|c| (c.location_id, c.name.as_str(), c.bytes / GB))
            .collect();
        assert_eq!(
            changes,
            [(None, "NPM", 3.0), (Some(1), "", 2.0), (None, "x", -1.0)]
        );
        // Then the newest that is a week old, not the first.
        let since = looks.add(look(108.0, 45.0 * GB, &later), name).unwrap();
        assert_eq!(since.since, 101.0 * 24.0 * HOUR_MS);
        assert_eq!(since.changes, []);
        std::fs::write(&looks.file, "not json").unwrap();
        assert_eq!(looks.add(look(120.0, 1.0, &[]), name), None);
        assert_eq!(looks.load().len(), 1);
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn a_look_in_the_background_stops_when_the_user_wants_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "text").unwrap();
        let folders = [dir.path().to_path_buf()];
        let size = |wanted| measure(&[], &folders, Some(&AtomicBool::new(wanted))).1[0].1;
        assert!(size(false).is_some());
        assert_eq!(size(true), None);
    }
}
