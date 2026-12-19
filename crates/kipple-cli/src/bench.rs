// SPDX-License-Identifier: GPL-3.0-or-later
//! `bench`: the K-2.6 scan benchmark (targets from spike S4, K-0.5) on a generated tree: first
//! scan, rescan without changes, rescan after about 1% of the files changed, and one search.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kipple_core::location::{
    Location, LocationId, LocationKind, StorageKind, TrashSupport, VolumeCaps,
};
use kipple_core::time::Timestamp;
use kipple_engine::scan::ScanSummary;
use kipple_index::IndexDb;
use kipple_platform::{NativeVolumes, Os, ProtectedPaths, Volumes, canonical};

use crate::CliError;
use crate::scan::run_scan;
use crate::tree::{ensure_missing_or_empty, gen_tree, touch_some};

/// One timed scan.
#[derive(Debug, Clone, Copy)]
pub struct Timed {
    pub summary: ScanSummary,
    pub took: Duration,
}

#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub files: u64,
    pub first_scan: Timed,
    pub rescan: Timed,
    /// How many files changed before the last rescan.
    pub changed: u64,
    pub changed_rescan: Timed,
    pub search: Duration,
    /// The most memory the process has had resident at once, in bytes. It's the process's
    /// peak so far: a run after a bigger one in the same process reports the bigger one's.
    pub peak_memory: Option<u64>,
}

/// Generates `files` files and benchmarks scanning them. The tree goes into `keep` (missing or
/// empty) and stays there, or into a temp folder that is removed afterwards.
pub fn bench(files: u64, keep: Option<&Path>) -> Result<Report, CliError> {
    let temp = tempfile::tempdir()?;
    let work = match keep {
        Some(dir) => {
            ensure_missing_or_empty(dir)?;
            dir.to_path_buf()
        }
        None => temp.path().to_path_buf(),
    };
    let root = work.join("tree");
    gen_tree(&root, files)?;
    let mut setup = Setup::new(&root, &temp.path().join("index.db"))?;

    let first_scan = setup.scan()?;
    let rescan = setup.scan()?;
    let changed = touch_some(&root, 100)?;
    let changed_rescan = setup.scan()?;
    let started = Instant::now();
    setup.index.search("invoice", None, 100)?;
    let search = started.elapsed();

    Ok(Report {
        files,
        first_scan,
        rescan,
        changed,
        changed_rescan,
        search,
        peak_memory: kipple_platform::peak_memory(),
    })
}

struct Setup {
    location: Location,
    index: IndexDb,
    volumes: NativeVolumes,
    protected: ProtectedPaths,
}

impl Setup {
    fn new(root: &Path, index: &Path) -> Result<Self, CliError> {
        let root = canonical(root)?;
        let home: PathBuf = root.parent().unwrap_or(&root).to_path_buf();
        let volumes = NativeVolumes::new(home.clone());
        let volume = volumes.volume_of(&root)?;
        let location = Location {
            id: LocationId(1),
            path: root,
            kind: LocationKind::Custom,
            enabled: true,
            volume: volume.id,
            online: true,
            last_seen_online: None,
            caps: VolumeCaps {
                // The SSD walker on any machine: what users with SSDs get.
                storage: StorageKind::Ssd,
                trash: TrashSupport::Unknown,
                ..volume.caps
            },
            in_sync_root: false,
        };
        let mut index = IndexDb::open_for_scan(index)?;
        index.put_location(&location)?;
        Ok(Self {
            location,
            index,
            volumes,
            // Linux rules don't touch any OS's temp folder (macOS's protect `/private`). The
            // tree is generated, so no protection is needed; the real rules are `scan`'s.
            protected: ProtectedPaths::for_os(Os::Linux, &home, Path::new("/"), &[]),
        })
    }

    /// Times the scan only: generating and changing files happen outside it.
    fn scan(&mut self) -> Result<Timed, CliError> {
        let started = Instant::now();
        let summary = run_scan(
            &self.location,
            &mut self.index,
            &self.volumes,
            &self.protected,
            Timestamp(1),
        )?;
        Ok(Timed {
            summary,
            took: started.elapsed(),
        })
    }
}
