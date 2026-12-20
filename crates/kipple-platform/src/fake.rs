// SPDX-License-Identifier: GPL-3.0-or-later
//! In-memory fakes of the ports, for engine and app tests on any machine (ADR-0005).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kipple_core::detect::InstalledApp;
use kipple_core::enrichment::LastUsedSignal;

use crate::{
    DownloadOrigins, InstalledApps, LastUsed, PermissionStatus, Permissions, Placeholders,
    PortError, PortResult, Screenshots, SyncRoot, SyncRoots, Thumbnails, VolumeInfo, Volumes,
};

/// Volumes by mount point: a path belongs to the longest mount point it lies within.
#[derive(Debug, Default, Clone)]
pub struct FakeVolumes {
    pub volumes: Vec<VolumeInfo>,
}

impl FakeVolumes {
    /// One local, writable volume `id` mounted at `mount_point`.
    pub fn single(id: &str, mount_point: PathBuf, caps: kipple_core::location::VolumeCaps) -> Self {
        Self {
            volumes: vec![VolumeInfo {
                id: kipple_core::identity::VolumeId(id.into()),
                mount_point,
                fs_type: "fakefs".into(),
                read_only: false,
                caps,
            }],
        }
    }
}

impl Volumes for FakeVolumes {
    fn volume_of(&self, path: &Path) -> PortResult<VolumeInfo> {
        self.volumes
            .iter()
            .filter(|v| kipple_core::paths::is_within(&v.mount_point, path, v.caps.case_sensitive))
            .max_by_key(|v| v.mount_point.components().count())
            .cloned()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound).into())
    }
}

/// Placeholders by path; `None` makes the port `Unsupported` (like Linux).
#[derive(Debug, Default, Clone)]
pub struct FakePlaceholders {
    pub placeholders: Option<BTreeMap<PathBuf, bool>>,
}

impl Placeholders for FakePlaceholders {
    fn is_placeholder(&self, path: &Path) -> PortResult<bool> {
        let known = self.placeholders.as_ref().ok_or(PortError::Unsupported)?;
        Ok(known.get(path).copied().unwrap_or(false))
    }
}

/// A fixed list of sync roots; `None` makes the port `Unsupported`.
#[derive(Debug, Default, Clone)]
pub struct FakeSyncRoots {
    pub roots: Option<Vec<SyncRoot>>,
}

impl SyncRoots for FakeSyncRoots {
    fn sync_roots(&self) -> PortResult<Vec<SyncRoot>> {
        self.roots.clone().ok_or(PortError::Unsupported)
    }
}

/// A fixed permission status; `None` makes the port `Unsupported` (like Linux).
#[derive(Debug, Default, Clone)]
pub struct FakePermissions {
    pub status: Option<PermissionStatus>,
}

impl Permissions for FakePermissions {
    fn status(&self) -> PortResult<PermissionStatus> {
        self.status.ok_or(PortError::Unsupported)
    }
}

/// Download URLs by path; `None` makes the port `Unsupported`.
#[derive(Debug, Default, Clone)]
pub struct FakeDownloadOrigins {
    pub origins: Option<BTreeMap<PathBuf, String>>,
}

impl DownloadOrigins for FakeDownloadOrigins {
    fn origin_of(&self, path: &Path) -> PortResult<Option<String>> {
        let known = self.origins.as_ref().ok_or(PortError::Unsupported)?;
        Ok(known.get(path).cloned())
    }
}

/// The paths that are screenshots; `None` makes the port `Unsupported`.
#[derive(Debug, Default, Clone)]
pub struct FakeScreenshots {
    pub screenshots: Option<BTreeSet<PathBuf>>,
}

impl Screenshots for FakeScreenshots {
    fn is_screenshot(&self, path: &Path) -> PortResult<bool> {
        let known = self.screenshots.as_ref().ok_or(PortError::Unsupported)?;
        Ok(known.contains(path))
    }
}

/// Last-use signals by path; `None` makes the port `Unsupported`. A path can have several.
#[derive(Debug, Default, Clone)]
pub struct FakeLastUsed {
    pub signals: Option<Vec<(PathBuf, LastUsedSignal)>>,
}

impl LastUsed for FakeLastUsed {
    fn last_used_under(&self, root: &Path) -> PortResult<Vec<(PathBuf, LastUsedSignal)>> {
        let known = self.signals.as_ref().ok_or(PortError::Unsupported)?;
        Ok(known
            .iter()
            .filter(|(path, _)| path.starts_with(root))
            .cloned()
            .collect())
    }
}

/// PNG bytes by path; a path that isn't listed has no OS thumbnail (`Ok(None)`). `None` makes
/// the port `Unsupported`. Counts the calls, so tests can tell a cache hit from a new thumbnail.
#[derive(Debug, Default)]
pub struct FakeThumbnails {
    pub thumbnails: Option<BTreeMap<PathBuf, Vec<u8>>>,
    pub calls: std::sync::atomic::AtomicUsize,
}

impl Thumbnails for FakeThumbnails {
    fn thumbnail(&self, path: &Path, _size: u32) -> PortResult<Option<Vec<u8>>> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let known = self.thumbnails.as_ref().ok_or(PortError::Unsupported)?;
        Ok(known.get(path).cloned())
    }
}

/// A fixed list of installed apps; `None` makes the port `Unsupported`.
#[derive(Debug, Default, Clone)]
pub struct FakeInstalledApps {
    pub apps: Option<Vec<InstalledApp>>,
}

impl InstalledApps for FakeInstalledApps {
    fn installed_apps(&self) -> PortResult<Vec<InstalledApp>> {
        self.apps.clone().ok_or(PortError::Unsupported)
    }
}
