// SPDX-License-Identifier: GPL-3.0-or-later
//! An in-memory [`Facts`] for tests on any machine (ADR-0005): a pretend file system, Locations,
//! volumes and OS, so every OS's rules can be exercised on the host.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kipple_core::location::Location;
use kipple_core::names::path_key;
use kipple_platform::fake::FakeVolumes;
use kipple_platform::{Os, ProtectedPaths, SyncProvider, SyncRoot, VolumeInfo, Volumes};

use super::facts::{Existing, Facts, LockHolder, normalises_names};

#[derive(Debug)]
pub struct FakeFacts {
    pub os: Os,
    pub locations: Vec<Location>,
    pub destination_roots: Vec<PathBuf>,
    pub protected: ProtectedPaths,
    pub volumes: FakeVolumes,
    /// What exists, by path as it is spelled on disk.
    pub entries: BTreeMap<PathBuf, Existing>,
    pub placeholders: BTreeSet<PathBuf>,
    pub sync_roots: Vec<SyncRoot>,
    pub locks: BTreeMap<PathBuf, Option<String>>,
}

impl FakeFacts {
    /// An empty machine of `os`: no Locations, no files, no volumes.
    pub fn new(os: Os, protected: ProtectedPaths) -> Self {
        Self {
            os,
            locations: Vec::new(),
            destination_roots: Vec::new(),
            protected,
            volumes: FakeVolumes::default(),
            entries: BTreeMap::new(),
            placeholders: BTreeSet::new(),
            sync_roots: Vec::new(),
            locks: BTreeMap::new(),
        }
    }

    fn volume(&self, path: &Path) -> Option<VolumeInfo> {
        self.volumes.volume_of(path).ok()
    }
}

impl Facts for FakeFacts {
    fn locations(&self) -> &[Location] {
        &self.locations
    }

    fn destination_roots(&self) -> &[PathBuf] {
        &self.destination_roots
    }

    fn is_protected(&self, path: &Path) -> bool {
        self.protected.is_protected(path)
    }

    fn volume_of(&self, path: &Path) -> Option<VolumeInfo> {
        self.volume(path)
    }

    fn entry(&self, path: &Path) -> Option<Existing> {
        // Like the OS: the volume decides whether case and Unicode form matter.
        let (case_sensitive, normalises) = self.volume(path).map_or((true, false), |v| {
            (v.caps.case_sensitive, normalises_names(&v.fs_type, self.os))
        });
        let wanted = path_key(path, case_sensitive, normalises);
        self.entries
            .iter()
            .find(|(existing, _)| path_key(existing, case_sensitive, normalises) == wanted)
            .map(|(_, entry)| entry.clone())
    }

    fn is_placeholder(&self, path: &Path) -> bool {
        self.placeholders.contains(path)
    }

    fn sync_provider_of(&self, path: &Path) -> Option<SyncProvider> {
        let case = self.volume(path).is_some_and(|v| v.caps.case_sensitive);
        kipple_platform::sync_root_of(path, &self.sync_roots, case).map(|r| r.provider.clone())
    }

    fn lock_holder(&self, path: &Path) -> Option<LockHolder> {
        self.locks
            .get(path)
            .map(|app| LockHolder { app: app.clone() })
    }

    fn os(&self) -> Os {
        self.os
    }
}
