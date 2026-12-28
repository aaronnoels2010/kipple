// SPDX-License-Identifier: GPL-3.0-or-later
//! The Trash port (ADR-0005, ARCHITECTURE §8): move a file to the Trash or Recycle Bin, put it
//! back, and say whether a volume has a Trash at all.
//!
//! **Safety first.** Spike S9 found that on a Windows network drive (and a UNC path) the
//! shell's "recycle" is a silent permanent delete that reports success. So [`GuardedTrash`]
//! checks [`Trash::supports`] before every call and never reaches the OS for a volume without a
//! Trash: a file is only ever trashed where it really lands in a Trash. An unknown volume counts
//! as "no Trash".
//!
//! The adapter for each OS is a [`TrashBackend`] inside a [`GuardedTrash`]; the fake is one too,
//! so the guard is the same code in tests and in the app.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use kipple_core::identity::VolumeId;
use kipple_core::location::{StorageKind, TrashSupport};
use serde::{Deserialize, Serialize};

use crate::{Os, PortError, PortResult, VolumeInfo, Volumes};

/// Where an item is in the Trash: what restore needs. Stored in the journal (`undo_json`).
/// macOS and the freedesktop Trash give a path, the Windows Recycle Bin an opaque ID.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrashLocation {
    /// macOS: the item's path in the Trash (`resultingItemURL`). Linux: the item's
    /// `.trashinfo` file, from which the file in `files/` follows.
    Path {
        #[serde(with = "kipple_core::path_serde")]
        path: PathBuf,
    },
    /// Windows: the Shell's parsing name of the item in the Recycle Bin.
    Id { id: String },
}

impl TrashLocation {
    /// The path, for the locations that are one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Path { path } => Some(path),
            Self::Id { .. } => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TrashError {
    /// The volume has no Trash (or we can't tell): nothing was touched.
    #[error("the volume has no Trash")]
    NoTrash,
    #[error("not found")]
    NotFound,
    /// Restore: something is at the target already, and was left alone.
    #[error("something is already there")]
    Exists,
    /// Restore: the item isn't in the Trash any more (the user emptied it or took it out).
    #[error("the item is no longer in the Trash")]
    GoneFromTrash,
    #[error("permission denied")]
    PermissionDenied,
    #[error(transparent)]
    Io(io::Error),
    #[error("not supported on this platform")]
    Unsupported,
}

impl From<io::Error> for TrashError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::AlreadyExists => Self::Exists,
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            _ => Self::Io(error),
        }
    }
}

/// How much is in the Trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashUsage {
    Available {
        bytes: u64,
        items: u64,
    },
    /// The OS won't say: macOS keeps `~/.Trash` from apps without Full Disk Access (S1).
    Unavailable,
}

pub trait Trash: Send + Sync {
    /// Whether a file on `volume` really lands in a Trash when it is trashed. `false` when it
    /// doesn't, and when that can't be told (S9: guessing "yes" is unsafe).
    fn supports(&self, volume: &VolumeInfo) -> bool;

    /// Moves `path` to the Trash. Refuses with [`TrashError::NoTrash`], before any OS call, if
    /// its volume has none. `Ok(None)`: it went to the Trash but where can't be told, so it
    /// can't be restored by Kipple (the Executor records it as `unknown`).
    fn trash(&self, path: &Path) -> Result<Option<TrashLocation>, TrashError>;

    /// Puts the item back at `to` (a full path), never replacing what is there
    /// ([`TrashError::Exists`]).
    fn restore(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError>;

    fn usage(&self) -> PortResult<TrashUsage>;
}

/// What differs per OS (and in the fake): the calls that touch a Trash. Used through
/// [`GuardedTrash`], which makes the calls safe.
pub trait TrashBackend: Send + Sync {
    /// Whether the volume has a Trash that [`TrashBackend::trash_item`] will use. The caller has
    /// ruled out read-only and network volumes already.
    fn volume_has_trash(&self, volume: &VolumeInfo) -> bool;
    /// `volume` is the one `path` is on, already known to have a Trash.
    fn trash_item(
        &self,
        path: &Path,
        volume: &VolumeInfo,
    ) -> Result<Option<TrashLocation>, TrashError>;
    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError>;
    fn usage(&self) -> PortResult<TrashUsage>;
}

/// A Windows network location: a UNC path (`\\host\share`, `\\?\UNC\host\share`) or a device
/// path. Judged from the text, so it holds on any host and doesn't need the volume to be told.
pub fn is_windows_network_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    // Bytes, not `text[..n]`: that panics when a multi-byte character straddles `n`.
    let has = |prefix: &str| {
        let bytes = text.as_bytes();
        bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    };
    // `\\?\C:\…` is a plain local drive written the long way; the rest of `\\…` is not.
    if has(r"\\?\UNC\") {
        return true;
    }
    if has(r"\\?\") {
        let bytes = text.as_bytes();
        let local_drive =
            bytes.get(4).is_some_and(u8::is_ascii_alphabetic) && bytes.get(5) == Some(&b':');
        return !local_drive;
    }
    has(r"\\") || has("//")
}

/// How long an answer of [`TrashBackend::volume_has_trash`] is reused: a batch asks about the
/// same volume for every file, and the probe touches the OS. Short, so a drive that was
/// unmounted or whose Recycle Bin was switched off is noticed.
const SUPPORT_TTL: std::time::Duration = std::time::Duration::from_secs(2);

type SupportCache = Mutex<HashMap<(VolumeId, PathBuf, TrashSupport), (Instant, bool)>>;

pub struct GuardedTrash<B> {
    backend: B,
    volumes: Arc<dyn Volumes>,
    os: Os,
    support: SupportCache,
}

impl<B: std::fmt::Debug> std::fmt::Debug for GuardedTrash<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuardedTrash")
            .field("backend", &self.backend)
            .field("os", &self.os)
            .finish_non_exhaustive()
    }
}

impl<B: TrashBackend> GuardedTrash<B> {
    /// `os` is the OS whose rules apply (the host, outside tests).
    pub fn new(backend: B, volumes: Arc<dyn Volumes>, os: Os) -> Self {
        Self {
            backend,
            volumes,
            os,
            support: Mutex::default(),
        }
    }

    fn backend_has_trash(&self, volume: &VolumeInfo) -> bool {
        let key = (
            volume.id.clone(),
            volume.mount_point.clone(),
            volume.caps.trash,
        );
        let mut cache = self.support.lock().expect("support cache");
        if let Some((at, answer)) = cache.get(&key)
            && at.elapsed() < SUPPORT_TTL
        {
            return *answer;
        }
        let answer = self.backend.volume_has_trash(volume);
        cache.insert(key, (Instant::now(), answer));
        answer
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }
}

impl<B: TrashBackend> Trash for GuardedTrash<B> {
    fn supports(&self, volume: &VolumeInfo) -> bool {
        // The reasons a volume can be ruled out without asking the OS. A network drive never
        // has one, whatever its name or the call's success says.
        volume.caps.trash != TrashSupport::No
            && !volume.read_only
            && volume.caps.storage != StorageKind::Network
            && !(self.os == Os::Windows && is_windows_network_path(&volume.mount_point))
            && self.backend_has_trash(volume)
    }

    fn trash(&self, path: &Path) -> Result<Option<TrashLocation>, TrashError> {
        if self.os == Os::Windows && is_windows_network_path(path) {
            return Err(TrashError::NoTrash);
        }
        let volume = self.volumes.volume_of(path).map_err(|error| match error {
            PortError::Io(e) if e.kind() == io::ErrorKind::NotFound => TrashError::NotFound,
            _ => TrashError::NoTrash,
        })?;
        if !self.supports(&volume) {
            return Err(TrashError::NoTrash);
        }
        self.backend.trash_item(path, &volume)
    }

    fn restore(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        self.backend.restore_item(item, to)
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        self.backend.usage()
    }
}

#[cfg(any(test, feature = "fakes"))]
mod fake;
#[cfg(any(test, feature = "fakes"))]
pub use fake::{FakeBackend, FakeTrash};

/// The size of a file, or of everything under a folder. Links count as themselves.
pub(crate) fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path).map_or(0, |entries| {
        entries.flatten().map(|e| tree_size(&e.path())).sum()
    })
}

/// (bytes, items) of what is directly in `dir`: each file or folder counts as one item. Not the
/// `.DS_Store` that Finder keeps there: a Trash with only that is empty.
#[cfg_attr(windows, allow(dead_code))] // the Windows usage comes from the Shell
pub(crate) fn folder_usage(dir: &Path) -> (u64, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name() != ".DS_Store")
        .fold((0, 0), |(bytes, items), entry| {
            (bytes + tree_size(&entry.path()), items + 1)
        })
}

impl From<(u64, u64)> for TrashUsage {
    fn from((bytes, items): (u64, u64)) -> Self {
        Self::Available { bytes, items }
    }
}

#[cfg(test)]
mod tests;
