// SPDX-License-Identifier: GPL-3.0-or-later
//! A temp tree, an index file and fake ports for the detector and hash tests.
// Test fixtures change files.
#![allow(clippy::disallowed_methods, dead_code)]

pub mod zip;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use kipple_core::identity::VolumeId;
use kipple_core::item::Item;
use kipple_core::location::{
    Location, LocationId, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
};
use kipple_core::time::Timestamp;
use kipple_engine::jobs::JobError;
use kipple_engine::scan::{Control, ScanOptions, ScanPorts, scan};
use kipple_index::{IndexDb, StateDb};
use kipple_platform::fake::{FakePlaceholders, FakeVolumes};
use kipple_platform::{NativeDirectories, Os, ProtectedPaths};

pub const CAPS: VolumeCaps = VolumeCaps {
    trash: TrashSupport::Yes,
    case_sensitive: true,
    stable_file_ids: true,
    storage: StorageKind::Ssd,
};

pub struct World {
    pub _dir: tempfile::TempDir,
    pub base: PathBuf,
    pub db: PathBuf,
    pub index: IndexDb,
    pub state: StateDb,
    pub volumes: FakeVolumes,
    pub protected: ProtectedPaths,
    pub placeholders: FakePlaceholders,
    pub locations: Vec<Location>,
}

pub fn now() -> Timestamp {
    Timestamp::from_system_time(SystemTime::now())
}

pub fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let base = kipple_platform::canonical(dir.path()).unwrap();
    let db = base.join("index.db");
    World {
        index: IndexDb::open(&db).unwrap(),
        state: StateDb::open_in_memory().unwrap(),
        volumes: FakeVolumes::single("temp", base.clone(), CAPS),
        protected: ProtectedPaths::for_os(Os::Linux, &base, Path::new("/"), &[]),
        placeholders: FakePlaceholders::default(),
        locations: Vec::new(),
        db,
        base,
        _dir: dir,
    }
}

impl World {
    /// A Location on a new folder `name` under the temp folder.
    pub fn location(&mut self, name: &str, kind: LocationKind) -> PathBuf {
        let root = self.base.join(name);
        fs::create_dir_all(&root).unwrap();
        let location = Location {
            id: LocationId(self.locations.len() as i64 + 1),
            path: root.clone(),
            kind,
            enabled: true,
            volume: VolumeId("temp".into()),
            online: true,
            last_seen_online: None,
            caps: CAPS,
            in_sync_root: false,
        };
        self.index.put_location(&location).unwrap();
        self.locations.push(location);
        root
    }

    pub fn downloads(&mut self) -> PathBuf {
        self.location("Downloads", LocationKind::UserFolder(UserFolder::Downloads))
    }

    pub fn documents(&mut self) -> PathBuf {
        self.location("Documents", LocationKind::UserFolder(UserFolder::Documents))
    }

    pub fn scan(&mut self) {
        let ports = ScanPorts {
            directories: &NativeDirectories,
            volumes: &self.volumes,
            protected: &self.protected,
        };
        let options = ScanOptions {
            threads: 2,
            exclusions: Default::default(),
        };
        for location in &self.locations {
            scan(
                location,
                &mut self.index,
                &ports,
                &options,
                &(),
                Timestamp(1),
            )
            .unwrap();
        }
    }

    pub fn sql(&self, sql: &str) {
        rusqlite::Connection::open(&self.db)
            .unwrap()
            .execute(sql, [])
            .unwrap();
    }

    /// The Item at `path`, from the index.
    pub fn item(&self, path: &Path) -> Item {
        let location = self
            .locations
            .iter()
            .find(|l| path.starts_with(&l.path))
            .unwrap();
        self.index
            .item_at(location.id, path)
            .unwrap()
            .expect("scanned")
    }

    /// The paths of the candidates of `detector` (all when `None`), sorted, relative to the temp
    /// folder.
    pub fn found(&self, detector: Option<kipple_core::detect::DetectorId>) -> Vec<String> {
        let page = self.index.candidates(detector, None, 10_000).unwrap();
        let mut found: Vec<String> = page
            .candidates
            .iter()
            .map(|c| {
                let item = self.index.item(c.item).unwrap().unwrap();
                item.identity
                    .path
                    .strip_prefix(&self.base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        found.sort();
        found
    }
}

pub fn file(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// Sets the modified time of `path` to `days` days ago.
pub fn age(path: &Path, days: u64) {
    let when = SystemTime::now() - Duration::from_secs(days * 86_400);
    let mut options = fs::OpenOptions::new();
    options.write(true);
    // Windows opens a folder only with FILE_FLAG_BACKUP_SEMANTICS.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0200_0000);
    options
        .open(path)
        .or_else(|_| fs::File::open(path))
        .unwrap()
        .set_modified(when)
        .unwrap();
}

/// A `Control` that cancels at its n-th checkpoint.
pub struct CancelAt {
    pub at: u64,
    pub seen: Mutex<u64>,
}

impl CancelAt {
    pub fn new(at: u64) -> Self {
        Self {
            at,
            seen: Mutex::new(0),
        }
    }
}

impl Control for CancelAt {
    fn checkpoint(&self) -> Result<(), JobError> {
        let mut n = self.seen.lock().unwrap();
        *n += 1;
        if *n >= self.at {
            Err(JobError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn progress(&self, _done: u64, _total: Option<u64>) {}
}

pub fn map<K: Ord, V>(pairs: impl IntoIterator<Item = (K, V)>) -> BTreeMap<K, V> {
    pairs.into_iter().collect()
}
