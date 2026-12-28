// SPDX-License-Identifier: GPL-3.0-or-later
//! The storage map: what takes the space, a level at a time, and how full the disks are. The UI
//! sends a Location or Item ID, never a path (ADR-0007), and gets names and sizes back.

use kipple_core::item::ItemId;
use kipple_core::location::LocationId;
use kipple_index::{StorageAt, StorageDisk, StorageEntry, StorageLevel};
use kipple_platform::{DiskSpace, PortResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::items::Browse;
use crate::plans::blocking;

/// Blocks on the map; smaller ones are too small to see or click, so they are summed.
const MAX_ENTRIES: usize = 40;
/// Files in the "biggest files" list.
const MAX_BIGGEST: usize = 50;

/// Which level to show: every Location, one Location, or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StorageAtInput {
    All,
    Location { id: u32 },
    Item { id: u32 },
}

impl From<StorageAtInput> for StorageAt {
    fn from(at: StorageAtInput) -> Self {
        match at {
            StorageAtInput::All => Self::All,
            StorageAtInput::Location { id } => Self::Location(LocationId(i64::from(id))),
            StorageAtInput::Item { id } => Self::Dir(ItemId(i64::from(id))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StorageEntryView {
    pub location_id: u32,
    /// `None` for a Location, or a folder the index has no row for right now.
    pub item_id: Option<u32>,
    /// Empty for a Location: the UI has its name.
    pub name: String,
    /// `file`, `dir` or `bundle`.
    pub kind: String,
    pub category: String,
    pub bytes: f64,
    pub files: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StorageShareView {
    pub category: String,
    pub bytes: f64,
    pub files: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StorageLevelView {
    pub bytes: f64,
    pub files: f64,
    /// Biggest first.
    pub entries: Vec<StorageEntryView>,
    /// How many smaller or empty entries were left out, and their bytes.
    pub rest: f64,
    pub rest_bytes: f64,
    pub categories: Vec<StorageShareView>,
}

/// One of the biggest files, with the name of its folder (never the path).
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct BigFileView {
    pub folder: String,
    pub entry: StorageEntryView,
}

/// A disk with Locations on it.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StorageDiskView {
    pub location_ids: Vec<u32>,
    pub total: f64,
    pub free: f64,
}

#[expect(
    clippy::cast_precision_loss,
    reason = "bytes and counts stay far below 2^53; specta has no u64"
)]
fn number(n: u64) -> f64 {
    n as f64
}

fn id_u32(id: i64) -> u32 {
    u32::try_from(id).unwrap_or(u32::MAX)
}

impl From<StorageEntry> for StorageEntryView {
    fn from(e: StorageEntry) -> Self {
        Self {
            location_id: id_u32(e.location.0),
            item_id: e.item.map(|id| id_u32(id.0)),
            name: e.name,
            kind: e.kind.code().into(),
            category: e.category.code().into(),
            bytes: number(e.bytes),
            files: number(e.files),
        }
    }
}

impl From<StorageLevel> for StorageLevelView {
    fn from(level: StorageLevel) -> Self {
        Self {
            bytes: number(level.bytes),
            files: number(level.files),
            entries: level.entries.into_iter().map(Into::into).collect(),
            rest: number(level.rest),
            rest_bytes: number(level.rest_bytes),
            categories: level
                .categories
                .into_iter()
                .map(|c| StorageShareView {
                    category: c.category.code().into(),
                    bytes: number(c.bytes),
                    files: number(c.files),
                })
                .collect(),
        }
    }
}

/// The disks whose space the OS tells; one it doesn't is left out, not an error.
fn disk_views(
    disks: Vec<StorageDisk>,
    space: impl Fn(&std::path::Path) -> PortResult<DiskSpace>,
) -> Vec<StorageDiskView> {
    disks
        .into_iter()
        .filter_map(|disk| {
            let DiskSpace { total, free } = space(&disk.path)
                .inspect_err(|e| tracing::warn!(error = %e, "can't read the disk space"))
                .ok()?;
            Some(StorageDiskView {
                location_ids: disk.locations.iter().map(|l| id_u32(l.0)).collect(),
                total: number(total),
                free: number(free),
            })
        })
        .collect()
}

/// One level of the storage map. `storage_not_found` when the Location or folder is gone,
/// switched off or offline.
#[tauri::command]
#[specta::specta]
pub async fn storage_level(app: AppHandle, at: StorageAtInput) -> Result<StorageLevelView, Coded> {
    blocking(move || {
        app.state::<Browse>()
            .with(|db| db.storage_level(at.into(), MAX_ENTRIES))?
            .map(StorageLevelView::from)
            .ok_or_else(|| Coded::new("storage_not_found"))
    })
    .await
}

/// The biggest files in a level, at any depth. `storage_not_found` as for `storage_level`.
#[tauri::command]
#[specta::specta]
pub async fn storage_biggest(
    app: AppHandle,
    at: StorageAtInput,
) -> Result<Vec<BigFileView>, Coded> {
    blocking(move || {
        let files = app
            .state::<Browse>()
            .with(|db| db.storage_biggest(at.into(), MAX_BIGGEST))?
            .ok_or_else(|| Coded::new("storage_not_found"))?;
        Ok(files
            .into_iter()
            .map(|f| BigFileView {
                folder: f.folder,
                entry: f.entry.into(),
            })
            .collect())
    })
    .await
}

/// How full the disks with Locations on them are.
#[tauri::command]
#[specta::specta]
pub async fn storage_disks(app: AppHandle) -> Result<Vec<StorageDiskView>, Coded> {
    blocking(move || {
        let disks = app
            .state::<Browse>()
            .with(kipple_index::IndexDb::storage_disks)?;
        Ok(disk_views(disks, kipple_platform::disk_space))
    })
    .await
}

#[cfg(test)]
mod tests {
    use kipple_core::identity::VolumeId;

    use super::*;

    #[test]
    fn a_disk_the_os_says_nothing_about_is_left_out() {
        let disk = |volume: &str, path: &str, ids: &[i64]| StorageDisk {
            volume: VolumeId(volume.into()),
            path: path.into(),
            locations: ids.iter().copied().map(LocationId).collect(),
        };
        let views = disk_views(
            vec![disk("a", "/a", &[1, 3]), disk("b", "/b", &[2])],
            |path| {
                if path == std::path::Path::new("/a") {
                    Ok(DiskSpace {
                        total: 100,
                        free: 40,
                    })
                } else {
                    Err(std::io::Error::from(std::io::ErrorKind::NotFound).into())
                }
            },
        );
        assert_eq!(
            views,
            [StorageDiskView {
                location_ids: vec![1, 3],
                total: 100.0,
                free: 40.0
            }]
        );
    }

    #[test]
    fn the_ui_names_a_level_by_id() {
        let at =
            |json: &str| StorageAt::from(serde_json::from_str::<StorageAtInput>(json).unwrap());
        assert_eq!(at(r#"{"kind":"all"}"#), StorageAt::All);
        assert_eq!(
            at(r#"{"kind":"location","id":2}"#),
            StorageAt::Location(LocationId(2))
        );
        assert_eq!(at(r#"{"kind":"item","id":7}"#), StorageAt::Dir(ItemId(7)));
    }
}
