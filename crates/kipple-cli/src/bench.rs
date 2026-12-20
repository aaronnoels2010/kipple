// SPDX-License-Identifier: GPL-3.0-or-later
//! `bench`: the K-2.6 scan benchmark (targets from spike S4, K-0.5) on a generated tree: first
//! scan, rescan without changes, rescan after about 1% of the files changed, and one search; then
//! the enrich pass over the whole tree with the OS's last-used signals (spike S3, K-2.8), timed
//! apart from the rest of the pass. Then browse, search, thumbnails, plans and preview opening
//! (K-8.4), and with `--trash N` a real Trash of N files and its Undo.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use kipple_core::detect::DetectorId;
use kipple_core::enrichment::LastUsedSignal;
use kipple_core::location::{
    Location, LocationId, LocationKind, StorageKind, TrashSupport, VolumeCaps,
};
use kipple_core::time::Timestamp;
use kipple_engine::detect::{DetectConfig, DetectPorts, detect};
use kipple_engine::enrich::{EnrichPorts, EnrichSummary, PassSignals, enrich_in_pass};
use kipple_engine::hash::{HashPorts, HashSummary, hash_all, readable_scope};
use kipple_engine::scan::ScanSummary;
use kipple_index::{IndexDb, StateDb};
use kipple_platform::{
    LastUsed, NativeDirectories, NativeDownloadOrigins, NativeInstalledApps, NativeLastUsed,
    NativePlaceholders, NativeScreenshots, NativeVolumes, Os, PortResult, ProtectedPaths, Volumes,
    canonical,
};

use crate::CliError;
use crate::bench_more::{More, run as run_more};
use crate::bench_preview::PreviewReport;
use crate::bench_trash::TrashReport;
use crate::scan::run_scan;
use crate::tree::{ensure_missing_or_empty, fill_some, gen_tree, touch_some};

/// One timed pass.
#[derive(Debug, Clone, Copy)]
pub struct Timed<S = ScanSummary> {
    pub summary: S,
    pub took: Duration,
}

/// What the OS's last-used signals cost during the enrich pass.
#[derive(Debug, Clone, Copy)]
pub struct LastUsedReport {
    /// Time inside the port, over all its calls.
    pub took: Duration,
    /// One call per pass.
    pub calls: u64,
    /// Signals the biggest answer held.
    pub signals: u64,
    /// Items of the tree that got a last-used time.
    pub items: u64,
    /// The port asked about `--last-used-in`'s folder alone: time and signals.
    pub folder: Option<(Duration, u64)>,
}

/// The hash and detect phase (K-5.2, K-5.1): some files get content (duplicates of each other),
/// the tree is scanned again, hashed lazily, and every detector runs over the 1M-row index with
/// "now" far enough ahead that everything counts as old.
#[derive(Debug, Clone, Copy)]
pub struct DetectReport {
    /// Files that were given content.
    pub filled: u64,
    pub rescan: Timed,
    pub hash: Timed<HashSummary>,
    pub detect: Timed<DetectTotals>,
}

/// What the detectors stored.
#[derive(Debug, Clone, Copy, Default)]
pub struct DetectTotals {
    pub candidates: u64,
    pub duplicates: u64,
    pub empty_files: u64,
    pub empty_dirs: u64,
    pub groups: u64,
    /// Time and candidates of each detector, in `DetectorId::ALL` order.
    pub per_detector: [(Duration, u64); DetectorId::ALL.len()],
    /// The process's peak memory just before the detectors ran: the difference to the final
    /// peak is what hashing and detecting cost.
    pub peak_before: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub files: u64,
    pub first_scan: Timed,
    /// `IndexDb::optimize` after the first scan, as the app runs it.
    pub optimize: Duration,
    pub rescan: Timed,
    /// How many files changed before the last rescan.
    pub changed: u64,
    pub changed_rescan: Timed,
    pub search: Duration,
    /// The enrich pass over the whole tree, the signals included.
    pub enrich: Timed<EnrichSummary>,
    pub last_used: LastUsedReport,
    /// Browse, search, thumbnails and plans (K-8.4).
    pub more: More,
    pub preview: PreviewReport,
    pub detect: DetectReport,
    /// `--trash N`: N files to the Trash and back.
    pub trash: Option<TrashReport>,
    /// The most memory the process has had resident at once, in bytes. It's the process's
    /// peak so far: a run after a bigger one in the same process reports the bigger one's.
    pub peak_memory: Option<u64>,
}

/// Generates `files` files and benchmarks scanning them. The tree goes into `keep` (missing or
/// empty) and stays there, or into a temp folder that is removed afterwards.
pub fn bench(
    files: u64,
    keep: Option<&Path>,
    last_used_in: Option<&Path>,
    trash: u64,
) -> Result<Report, CliError> {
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
    // The app gathers query statistics after each scan (K-2.9): browse and search plans need
    // them. Later scans find them up to date.
    let started = Instant::now();
    setup.index.optimize()?;
    let optimize = started.elapsed();
    let rescan = setup.scan()?;
    let changed = touch_some(&root, 100)?;
    let changed_rescan = setup.scan()?;
    let started = Instant::now();
    setup.index.search("invoice", None, 100)?;
    let search = started.elapsed();
    let (enrich, last_used) = setup.enrich(last_used_in)?;
    let more = run_more(
        &setup.index,
        &setup.location,
        &setup.volumes,
        &setup.protected,
        temp.path(),
    )?;
    let preview = crate::bench_preview::run(temp.path(), &setup.protected)?;
    let detect = setup.detect(&root)?;
    // Last: it moves files of the tree (and puts them back).
    let trash = (trash > 0)
        .then(|| {
            crate::bench_trash::run(
                &setup.index,
                &setup.location,
                &setup.volumes,
                &setup.protected,
                temp.path(),
                usize::try_from(trash).unwrap_or(usize::MAX),
            )
        })
        .transpose()?;

    Ok(Report {
        files,
        first_scan,
        optimize,
        rescan,
        changed,
        changed_rescan,
        search,
        enrich,
        last_used,
        more,
        preview,
        detect,
        trash,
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

    /// Enriches every Item the way the app's job does, slice by slice, with the native ports.
    /// The last-used port is timed apart; `folder` is also asked about, once, on its own.
    fn enrich(
        &mut self,
        folder: Option<&Path>,
    ) -> Result<(Timed<EnrichSummary>, LastUsedReport), CliError> {
        let home = std::env::home_dir().ok_or(CliError::NoHome)?;
        let placeholders = NativePlaceholders;
        let origins = NativeDownloadOrigins;
        let screenshots = NativeScreenshots::new(home.clone());
        let last_used = TimedLastUsed::new(NativeLastUsed::new(home));
        let ports = EnrichPorts {
            volumes: &self.volumes,
            placeholders: &placeholders,
            origins: &origins,
            screenshots: &screenshots,
            last_used: &last_used,
        };
        let started = Instant::now();
        let mut total = EnrichSummary::default();
        let mut from = None;
        let signals = PassSignals::new();
        loop {
            let slice = enrich_in_pass(
                &self.location,
                from,
                &mut self.index,
                &ports,
                &(),
                Timestamp(2),
                &signals,
            )?;
            total.items += slice.items;
            total.stored += slice.stored;
            from = slice.next;
            if from.is_none() {
                break;
            }
        }
        let took = started.elapsed();
        let stats = last_used.stats();
        let folder = folder
            .map(|dir| -> Result<_, CliError> {
                let started = Instant::now();
                let found = last_used.inner.last_used_under(&canonical(dir)?)?;
                Ok((started.elapsed(), found.len() as u64))
            })
            .transpose()?;
        let report = LastUsedReport {
            took: stats.took,
            calls: stats.calls,
            signals: stats.most,
            items: self.index.count_last_used(self.location.id)?,
            folder,
        };
        Ok((
            Timed {
                summary: total,
                took,
            },
            report,
        ))
    }

    /// Gives one file in 100 content, scans again, hashes lazily and runs every detector with
    /// "now" a few years ahead, each phase timed.
    fn detect(&mut self, root: &Path) -> Result<DetectReport, CliError> {
        let filled = fill_some(root, 100, 50)?;
        let rescan = self.scan()?;

        let ports = HashPorts {
            volumes: &self.volumes,
            placeholders: &NativePlaceholders,
        };
        let scope = readable_scope(&self.index, &self.volumes)?;
        let started = Instant::now();
        let total = hash_all(&scope, 1024, &mut self.index, &ports, &(), Timestamp(3))
            .map_err(|_| CliError::NoHome)?;
        let hash = Timed {
            summary: total,
            took: started.elapsed(),
        };

        let home = std::env::home_dir().ok_or(CliError::NoHome)?;
        let installed = NativeInstalledApps::new(home);
        let detect_ports = DetectPorts {
            volumes: &self.volumes,
            directories: &NativeDirectories,
            installed: &installed,
        };
        let config = DetectConfig::new(Os::current());
        let mut state = StateDb::open_in_memory()?;
        // Three years ahead: every file is old enough for every detector.
        let now = Timestamp::from_system_time(
            std::time::SystemTime::now() + Duration::from_secs(3 * 365 * 86_400),
        );
        let peak_before = kipple_platform::peak_memory();
        let started = Instant::now();
        let mut per_detector = [(Duration::ZERO, 0u64); DetectorId::ALL.len()];
        for (slot, id) in per_detector.iter_mut().zip(DetectorId::ALL) {
            let one = Instant::now();
            let summary = detect(
                &mut self.index,
                &mut state,
                &detect_ports,
                &config,
                &[id],
                &(),
                now,
            )?;
            *slot = (
                one.elapsed(),
                summary.candidates.iter().map(|(_, n)| n).sum(),
            );
        }
        let took = started.elapsed();
        let count = |id: DetectorId| {
            per_detector[DetectorId::ALL.iter().position(|d| *d == id).unwrap_or(0)].1
        };
        let totals = DetectTotals {
            candidates: per_detector.iter().map(|(_, n)| n).sum(),
            duplicates: count(DetectorId::Duplicate),
            empty_files: count(DetectorId::EmptyFile),
            empty_dirs: count(DetectorId::EmptyDir),
            groups: self.index.duplicate_groups(None, usize::MAX >> 1)?.len() as u64,
            per_detector,
            peak_before,
        };
        Ok(DetectReport {
            filled,
            rescan,
            hash,
            detect: Timed {
                summary: totals,
                took,
            },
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

#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    took: Duration,
    calls: u64,
    most: u64,
}

/// A [`LastUsed`] that times the calls it passes on.
struct TimedLastUsed {
    inner: NativeLastUsed,
    stats: Mutex<Stats>,
}

impl TimedLastUsed {
    fn new(inner: NativeLastUsed) -> Self {
        Self {
            inner,
            stats: Mutex::default(),
        }
    }

    fn stats(&self) -> Stats {
        *self.stats.lock().unwrap()
    }
}

impl LastUsed for TimedLastUsed {
    fn last_used_under(&self, root: &Path) -> PortResult<Vec<(PathBuf, LastUsedSignal)>> {
        let started = Instant::now();
        let found = self.inner.last_used_under(root);
        let mut stats = self.stats.lock().unwrap();
        stats.took += started.elapsed();
        stats.calls += 1;
        stats.most = stats.most.max(found.as_ref().map_or(0, Vec::len) as u64);
        found
    }
}
