// SPDX-License-Identifier: GPL-3.0-or-later
//! "The whole disk" (FUNCTIONAL_PLAN §9a, ADR-0009): the biggest things on the disk with the home
//! folder, hidden folders too, and how much of it Kipple can't say anything about. It only shows:
//! the UI names a part by its key, never by a path (ADR-0007).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use kipple_index::StorageAt;
use kipple_platform::{DiskPart, PartKind, disk_parts, disk_space, folder_sizes};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::items::Browse;
use crate::own_files::{Access, write_atomic};
use crate::plans::{PlansState, blocking};
use crate::space::{HOUR_MS, now_ms, number};

/// Parts shown by name; the rest is one number.
const SHOWN: usize = 15;
/// A smaller part isn't why a disk is full.
const WORTH: u64 = 500_000_000;
/// It reads the whole home folder, so what was measured counts for a day.
const FRESH_MS: f64 = 24.0 * HOUR_MS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct DiskPartView {
    /// `space_disk_reveal` takes it.
    pub key: String,
    /// Empty for the installed apps and the shared system folders: the UI names those.
    pub name: String,
    /// What it is: a code of `PartKind`.
    pub kind: String,
    pub bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct DiskView {
    /// Unix milliseconds.
    pub measured_at: f64,
    pub used: f64,
    pub total: f64,
    /// Biggest first.
    pub parts: Vec<DiskPartView>,
    /// The parts that aren't shown, together.
    pub smaller: f64,
    /// Used, but not found: the system's own, and what Kipple may not or doesn't read.
    pub unseen: f64,
}

/// What was measured last, in `disk.json`: a convenience, so one that can't be read is measured
/// again.
pub struct DiskState {
    file: PathBuf,
    /// One measurement at a time.
    lock: Mutex<()>,
}

impl DiskState {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            file: data_dir.join("disk.json"),
            lock: Mutex::default(),
        }
    }

    fn fresh(&self, now: f64) -> Option<DiskView> {
        let view: DiskView = serde_json::from_slice(&std::fs::read(&self.file).ok()?).ok()?;
        (0.0..FRESH_MS)
            .contains(&(now - view.measured_at))
            .then_some(view)
    }

    /// Something big went: measure again at the next look.
    pub(crate) fn forget(&self) {
        #[expect(clippy::disallowed_methods, reason = "Kipple's own file")]
        let _ = std::fs::remove_file(&self.file);
    }

    fn keep(&self, view: &DiskView) {
        let saved = serde_json::to_vec(view)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(&self.file, &text, Access::Private));
        if let Err(e) = saved {
            tracing::warn!(error = %e, "couldn't keep what is on the disk");
        }
    }
}

fn key(part: &DiskPart) -> String {
    format!("{}:{}", part.kind.code(), part.name)
}

/// The parts of the disk with `home`, and the Locations in it that no part holds: the user gave
/// Kipple those, so they may be shown. One with parts in it is counted by its parts.
fn parts_with(home: &Path, locations: &HashMap<PathBuf, u64>) -> Vec<DiskPart> {
    let mut parts = disk_parts(kipple_platform::Os::current(), home);
    let mut others: Vec<_> = locations
        .keys()
        .filter(|path| path.starts_with(home) && *path != home)
        .collect();
    others.sort();
    for path in others {
        let overlaps = |f: &PathBuf| path.starts_with(f) || f.starts_with(path);
        if parts.iter().any(|p| p.folders.iter().any(overlaps)) {
            continue;
        }
        let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let Some(mut name) = named(path) else {
            continue;
        };
        // The key is made of the name: two called the same are told apart by their parent.
        if parts.iter().any(|p| p.name == name)
            && let Some(parent) = path.parent().and_then(named)
        {
            name = format!("{parent}/{name}");
        }
        parts.push(DiskPart {
            name,
            kind: PartKind::Folder,
            folders: vec![path.clone()],
        });
    }
    parts
}

/// The Locations that are there now, with what the index says they take.
fn indexed(app: &AppHandle) -> Result<HashMap<PathBuf, u64>, Coded> {
    app.state::<Browse>().with(|db| {
        let level = db.storage_level(StorageAt::All, usize::MAX)?;
        let sizes: HashMap<_, _> = level
            .into_iter()
            .flat_map(|l| l.entries)
            .map(|e| (e.location, e.bytes))
            .collect();
        let locations = db.locations()?;
        Ok(locations
            .into_iter()
            .filter_map(|l| Some((l.path, *sizes.get(&l.id)?)))
            .collect())
    })
}

/// Measures each part; a Location's size is in the index already.
fn sizes(parts: &[DiskPart], indexed: HashMap<PathBuf, u64>) -> Vec<u64> {
    let walked: Vec<PathBuf> = parts
        .iter()
        .flat_map(|p| &p.folders)
        .filter(|f| !indexed.contains_key(*f))
        .cloned()
        .collect();
    let measured = folder_sizes(&walked);
    let mut found = indexed;
    // One that can't be read is in `unseen`.
    found.extend(
        walked
            .into_iter()
            .zip(measured)
            .filter_map(|(f, s)| Some((f, s?))),
    );
    parts
        .iter()
        .map(|p| p.folders.iter().filter_map(|f| found.get(f)).sum())
        .collect()
}

fn view(parts: &[DiskPart], sizes: &[u64], space: kipple_platform::DiskSpace, at: f64) -> DiskView {
    let used = space.total.saturating_sub(space.free);
    let mut sized: Vec<_> = parts.iter().zip(sizes.iter().copied()).collect();
    sized.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    let all: u64 = sizes.iter().sum();
    let shown: Vec<_> = sized
        .into_iter()
        .take(SHOWN)
        .take_while(|(_, bytes)| *bytes >= WORTH)
        .collect();
    let named: u64 = shown.iter().map(|(_, bytes)| bytes).sum();
    DiskView {
        measured_at: at,
        used: number(used),
        total: number(space.total),
        parts: shown
            .into_iter()
            .map(|(part, bytes)| DiskPartView {
                key: key(part),
                name: part.name.clone(),
                kind: part.kind.code().into(),
                bytes: number(bytes),
            })
            .collect(),
        smaller: number(all - named),
        unseen: number(used.saturating_sub(all)),
    }
}

/// What fills the disk with the home folder. What was measured less than a day ago is good
/// enough, unless the user asks `again`: measuring can take a minute.
#[tauri::command]
#[specta::specta]
pub async fn space_disk(app: AppHandle, again: bool) -> Result<DiskView, Coded> {
    blocking(move || {
        let state = app.state::<DiskState>();
        let _one = state.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if !again && let Some(view) = state.fresh(now_ms()) {
            return Ok(view);
        }
        let home = home(&app)?;
        let indexed = indexed(&app)?;
        let parts = parts_with(&home, &indexed);
        let space = disk_space(&home).map_err(|_| Coded::new("space_unavailable"))?;
        let sizes = sizes(&parts, indexed);
        let measured = view(&parts, &sizes, space, now_ms());
        state.keep(&measured);
        Ok(measured)
    })
    .await
}

/// Shows a part in the file manager. Its folder comes from the same rules, by key.
#[tauri::command]
#[specta::specta]
pub async fn space_disk_reveal(app: AppHandle, part: String) -> Result<(), Coded> {
    blocking(move || {
        let folder = parts_with(&home(&app)?, &indexed(&app)?)
            .into_iter()
            .find(|p| key(p) == part)
            .and_then(|p| p.folders.into_iter().next())
            .ok_or_else(|| Coded::new("open_failed"))?;
        // Without the error: its text can hold the path.
        tauri_plugin_opener::reveal_item_in_dir(folder).map_err(|_| {
            tracing::warn!("couldn't show a part of the disk");
            Coded::new("open_failed")
        })
    })
    .await
}

fn home(app: &AppHandle) -> Result<PathBuf, Coded> {
    kipple_platform::canonical(&app.state::<PlansState>().machine.home)
        .map_err(|_| Coded::new("space_unavailable"))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real folders
mod tests {
    use super::*;

    fn part(name: &str) -> DiskPart {
        DiskPart {
            name: name.into(),
            kind: PartKind::Hidden,
            folders: vec![],
        }
    }

    #[test]
    fn the_biggest_come_first_and_the_numbers_add_up() {
        let gb = 1_000_000_000;
        let parts = [part("small"), part(".colima"), part("other")];
        let space = kipple_platform::DiskSpace {
            total: 500 * gb,
            free: 100 * gb,
        };
        let view = view(&parts, &[1000, 130 * gb, 20 * gb], space, 1.0);
        let names: Vec<_> = view.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, [".colima", "other"]);
        assert_eq!(view.parts[0].key, "hidden:.colima");
        let shown: f64 = view.parts.iter().map(|p| p.bytes).sum();
        assert!((shown + view.smaller + view.unseen - view.used).abs() < 1.0);
    }

    #[test]
    fn a_location_counts_with_its_indexed_size_and_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = kipple_platform::canonical(dir.path()).unwrap();
        std::fs::create_dir_all(home.join("Code/deep")).unwrap();
        std::fs::write(home.join("Code/x"), "12345").unwrap();
        // Split into a part for each app on every OS.
        let split = match kipple_platform::Os::current() {
            kipple_platform::Os::Windows => "AppData/Local",
            _ => ".cache",
        };
        std::fs::create_dir_all(home.join(split).join("someapp")).unwrap();
        // The second is inside a part, the third in a folder that no part holds.
        let hidden = home.join("Gone/Work");
        let indexed = HashMap::from([
            (home.join("Code"), 7),
            (home.join("Code/deep"), 3),
            (hidden, 11),
            (home.join(split), 13),
            (home.join("Gone/Work/inside"), 5),
            (home.join("Else/Work"), 17),
        ]);
        let parts = parts_with(&home, &indexed);
        let sizes = sizes(&parts, indexed);
        let of = |name: &str| {
            let found = parts.iter().zip(&sizes).filter(|(p, _)| p.name == name);
            found.map(|(_, s)| *s).collect::<Vec<u64>>()
        };
        assert_eq!(of("Code"), [7]);
        assert!(of("deep").is_empty());
        // Sorted by path, so the one in Else comes first and keeps the short name.
        assert_eq!(of("Work"), [17]);
        assert_eq!(of("Gone/Work"), [11]);
        assert!(of("inside").is_empty());
        assert_eq!(of("someapp").len(), 1);
        let name = Path::new(split).file_name().unwrap().to_str().unwrap();
        assert!(of(name).is_empty(), "counted by its parts");
    }

    #[test]
    fn a_measurement_counts_for_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let state = DiskState::new(dir.path());
        assert_eq!(state.fresh(5.0), None);
        let space = kipple_platform::DiskSpace { total: 2, free: 1 };
        let view = view(&[], &[], space, 5.0);
        state.keep(&view);
        assert_eq!(state.fresh(6.0), Some(view));
        assert_eq!(state.fresh(5.0 + FRESH_MS), None);
        assert_eq!(state.fresh(4.0), None, "the clock was set back");
    }
}
