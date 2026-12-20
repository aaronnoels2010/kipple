// SPDX-License-Identifier: GPL-3.0-or-later
//! The detector framework (K-5.1..K-5.4, ARCHITECTURE §7.3). A **detector** streams rows out of
//! index.db through a SQL-backed iterator (`IndexDb::for_each_row`: a coarse SQL pre-filter on an
//! index) and decides each with a pure rule from `kipple_core::detect`. It never loads the index:
//! candidates are written in batches of [`BATCH`] to a staging table, and a finished run replaces
//! the detector's old candidates in one transaction, so a reader never sees half a run and a
//! cancelled run changes nothing.
//!
//! - **Scope.** Only enabled Locations that are online (by the index's flag and a fresh check)
//!   are read, and only theirs are replaced: an offline Location keeps its Items and its stored
//!   candidates, which the index hides until it is back (`IndexDb::candidates`).
//! - **Incremental runs.** [`detect_in`] re-runs the detectors for some Locations only (the
//!   ones a scan changed): each per-Location detector costs a SQL scan of those Locations' rows.
//!   Duplicates span Locations, so that detector always runs over every online one (a SQL
//!   `GROUP BY` over the full hashes, then one lookup per set of copies).
//! - **Marks** are the last step: a candidate a mark hides is never stored (`MarkSet`). A
//!   folder mark is found by its folder's file ID; where the index has no folder with that ID
//!   (a volume without stable IDs, a folder not scanned yet), the path the mark was made with
//!   still counts, so a mark errs on the side of hiding.
//! - **Hard links** are one file: copies with the same volume and file ID count once among
//!   duplicates, since trashing a link frees nothing.
//! - **Placeholders** are never opened. They stay in the metadata-only detectors with 0
//!   reclaimable bytes; the UI shows those rows disabled.
//! - **Re-running** is the engine's job after the index changes (a scan, enrich or hash pass, a
//!   mark cleared): call [`detect`] with the detectors that can have changed, [`detect_all`] for
//!   all of them. A run costs a SQL scan per detector, not a walk of the disk (§ benchmarks in
//!   MVP_TASKS K-5.1).

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use kipple_core::detect::{
    AppKeys, Candidate, Confidence, DetectorId, DupCopy, ExtractedFolder, GroupId, KeepRule,
    Reason, ReasonCode, Row, TargetOs, Thresholds, Verdict, archive_extracted, archive_stem,
    download_incomplete, empty_dir, empty_file, installer_old, large_old, screenshot_old,
    suggest_keep,
};
use kipple_core::identity::VolumeId;
use kipple_core::item::{Item, ItemId};
use kipple_core::location::{Location, LocationId};
use kipple_core::marks::MarkSet;
use kipple_core::time::Timestamp;
use kipple_index::{DuplicateGroupWrite, IndexDb, RowScan, StateDb, StateError};
use kipple_platform::{Directories, EntryKind, InstalledApps, Os, Volumes};

use crate::archive_listing::{ArchiveEntry, zip_listing};
use crate::jobs::JobError;
use crate::locations::is_online;
use crate::scan::{Control, is_os_metadata};

/// Candidates per write to the staging table.
pub const BATCH: usize = 2048;
/// Rows between two checks for pause and cancel.
const CHECK_EVERY: u64 = 1024;
/// Duplicate groups per write.
const GROUP_BATCH: usize = 256;

/// The OS facts the detectors need.
pub struct DetectPorts<'a> {
    pub volumes: &'a dyn Volumes,
    /// To check that a folder really is empty before it is suggested.
    pub directories: &'a dyn Directories,
    /// For `installer_old`: asked once per run that needs it.
    pub installed: &'a dyn InstalledApps,
}

impl std::fmt::Debug for DetectPorts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DetectPorts").finish_non_exhaustive()
    }
}

/// What the user can configure, and the OS Kipple runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectConfig {
    pub thresholds: Thresholds,
    /// Which copy of a group of duplicates is suggested to keep.
    pub keep_rule: KeepRule,
    /// What counts as "an installer for another OS".
    pub os: TargetOs,
}

impl DetectConfig {
    /// The default thresholds and keep rule, for `os`.
    pub fn new(os: Os) -> Self {
        Self {
            thresholds: Thresholds::default(),
            keep_rule: KeepRule::default(),
            os: match os {
                Os::MacOs => TargetOs::MacOs,
                Os::Windows => TargetOs::Windows,
                Os::Linux => TargetOs::Linux,
            },
        }
    }
}

/// What a run found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectSummary {
    /// Candidates stored, per detector run.
    pub candidates: Vec<(DetectorId, u64)>,
}

/// Why a run stopped. Each has a stable code for the UI (ADR-0004).
#[derive(Debug, thiserror::Error)]
pub enum DetectError {
    #[error(transparent)]
    Index(#[from] kipple_index::Error),
    #[error(transparent)]
    State(#[from] StateError),
    #[error("cancelled")]
    Cancelled,
}

impl DetectError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Index(_) => "detect_index_failed",
            Self::State(_) => "detect_state_failed",
            Self::Cancelled => "detect_cancelled",
        }
    }
}

impl From<DetectError> for JobError {
    fn from(error: DetectError) -> Self {
        match error {
            DetectError::Cancelled => JobError::Cancelled,
            other => JobError::Failed(other.code()),
        }
    }
}

/// Runs every detector.
pub fn detect_all(
    index: &mut IndexDb,
    state: &mut StateDb,
    ports: &DetectPorts,
    config: &DetectConfig,
    control: &dyn Control,
    now: Timestamp,
) -> Result<DetectSummary, DetectError> {
    detect(index, state, ports, config, &DetectorId::ALL, control, now)
}

/// Runs these detectors, one after the other, each replacing its candidates in the Locations
/// that are online. A detector that fails or is cancelled leaves its old candidates as they were.
pub fn detect(
    index: &mut IndexDb,
    state: &mut StateDb,
    ports: &DetectPorts,
    config: &DetectConfig,
    detectors: &[DetectorId],
    control: &dyn Control,
    now: Timestamp,
) -> Result<DetectSummary, DetectError> {
    detect_in(index, state, ports, config, detectors, None, control, now)
}

/// [`detect`] for the Locations in `only` (when given): what a scan of those Locations can have
/// changed. The duplicate detector still looks at every online Location: a copy anywhere can
/// make or break a group.
#[allow(clippy::too_many_arguments)]
pub fn detect_in(
    index: &mut IndexDb,
    state: &mut StateDb,
    ports: &DetectPorts,
    config: &DetectConfig,
    detectors: &[DetectorId],
    only: Option<&[LocationId]>,
    control: &dyn Control,
    now: Timestamp,
) -> Result<DetectSummary, DetectError> {
    let locations = index.locations()?;
    let online: Vec<LocationId> = locations
        .iter()
        .filter(|l| l.enabled && l.online && is_online(l, ports.volumes))
        .map(|l| l.id)
        .collect();
    let narrowed: Vec<LocationId> = online
        .iter()
        .copied()
        .filter(|l| only.is_none_or(|only| only.contains(l)))
        .collect();
    let marks = load_marks(index, state)?;
    let mut summary = DetectSummary::default();
    for (done, &detector) in detectors.iter().enumerate() {
        checkpoint(control)?;
        control.progress(done as u64, Some(detectors.len() as u64));
        let scope = if detector == DetectorId::Duplicate {
            &online
        } else {
            &narrowed
        };
        let run = Run {
            index,
            scope,
            locations: &locations,
            marks: &marks,
            ports,
            config,
            control,
            now,
            installed: OnceCell::new(),
        };
        // Whatever an earlier run that never finished left behind.
        index.discard_staged_candidates(detector)?;
        let found = match run.detector(detector) {
            Ok(found) => found,
            Err(e) => {
                index.discard_staged_candidates(detector)?;
                return Err(e);
            }
        };
        index.replace_candidates(detector, scope)?;
        summary.candidates.push((detector, found));
    }
    Ok(summary)
}

fn checkpoint(control: &dyn Control) -> Result<(), DetectError> {
    control.checkpoint().map_err(|_| DetectError::Cancelled)
}

/// The copy of a stored group of duplicates that `rule` would keep: what the duplicate resolver
/// shows when the user switches the keep rule (K-5.8). Only the group's own members count (the
/// kept copy and its candidates).
pub fn keep_for_group(
    index: &IndexDb,
    group: GroupId,
    rule: KeepRule,
) -> Result<Option<ItemId>, DetectError> {
    let copies: Vec<DupCopy> = index
        .group_members(group)?
        .iter()
        .filter_map(|(item, in_documents)| dup_copy(item, *in_documents))
        .collect();
    Ok(suggest_keep(&copies, rule))
}

fn dup_copy(item: &Item, in_documents: bool) -> Option<DupCopy> {
    Some(DupCopy {
        item: item.id?,
        path: item.identity.path.clone(),
        born: born(item.created, item.content.modified),
        in_documents,
    })
}

/// When a copy's content first existed: the earlier of its created and modified times. A copy
/// keeps its source's modified time but gets a new created time; and Linux keeps the created time
/// even when the modified time is set before it (macOS moves it back).
fn born(created: Option<Timestamp>, modified: Timestamp) -> Timestamp {
    created.map_or(modified, |c| c.min(modified))
}

/// The marks, with each folder mark's folder found where it is now (a folder moved since it was
/// marked is found by its file ID, and the mark remembers the new place).
fn load_marks(index: &IndexDb, state: &mut StateDb) -> Result<MarkSet, DetectError> {
    let marks = state.marks()?;
    let mut moved = Vec::new();
    let set = MarkSet::new(&marks, |id| {
        let file = id.file?;
        // Only worth a lookup when the folder isn't where the mark last saw it.
        let found = index.dir_path_by_file_id(&id.volume, file).ok().flatten()?;
        (found != id.path).then(|| moved.push((id.clone(), found.clone())));
        Some(found)
    });
    for (id, path) in moved {
        if let Some(mark) = marks
            .iter()
            .find(|m| matches!(&m.target, kipple_core::marks::MarkTarget::Folder(f) if *f == id))
        {
            state.update_mark_path(mark.id, &path)?;
        }
    }
    Ok(set)
}

/// One detector run over the shared inputs.
struct Run<'a> {
    index: &'a IndexDb,
    scope: &'a [LocationId],
    locations: &'a [Location],
    marks: &'a MarkSet,
    ports: &'a DetectPorts<'a>,
    config: &'a DetectConfig,
    control: &'a dyn Control,
    now: Timestamp,
    /// Asked at the first installer, so a run without one costs nothing.
    installed: OnceCell<Vec<AppKeys>>,
}

/// Values collected until there are `limit`, then written in one go: candidates and groups go
/// to the staging table in transactions of a batch each.
struct Batch<'w, T> {
    pending: Vec<T>,
    limit: usize,
    write: &'w dyn Fn(&[T]) -> Result<(), DetectError>,
}

impl<'w, T> Batch<'w, T> {
    fn new(limit: usize, write: &'w dyn Fn(&[T]) -> Result<(), DetectError>) -> Self {
        Self {
            pending: Vec::new(),
            limit,
            write,
        }
    }

    fn push(&mut self, value: T) -> Result<(), DetectError> {
        self.pending.push(value);
        if self.pending.len() >= self.limit {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DetectError> {
        if !self.pending.is_empty() {
            (self.write)(&self.pending)?;
            self.pending.clear();
        }
        Ok(())
    }
}

/// Runs one step of a streamed row inside an index callback, which can only say "go on" or
/// "stop": a failure is kept in `failure` for after the stream, and stops it.
fn step(failure: &mut Option<DetectError>, result: Result<(), DetectError>) -> bool {
    match result {
        Ok(()) => true,
        Err(e) => {
            *failure = Some(e);
            false
        }
    }
}

impl Run<'_> {
    fn detector(&self, detector: DetectorId) -> Result<u64, DetectError> {
        let t = &self.config.thresholds;
        let now = self.now;
        match detector {
            DetectorId::Duplicate => self.duplicates(),
            DetectorId::InstallerOld => {
                let scan = RowScan::Installers {
                    last_active_before: Thresholds::cutoff_days(now, t.installer_age_days),
                };
                let installed = self.installed_apps();
                self.stream(detector, &scan, &|row| {
                    Ok(installer_old(row, t, now, self.config.os, installed))
                })
            }
            DetectorId::ArchiveExtracted => self.stream(detector, &RowScan::Archives, &|row| {
                Ok(archive_extracted(row, self.extracted_folder(row)?))
            }),
            DetectorId::DownloadIncomplete => {
                let scan = RowScan::PartialDownloads {
                    modified_before: Thresholds::cutoff_hours(now, t.download_idle_hours),
                };
                self.stream(detector, &scan, &|row| Ok(download_incomplete(row, t, now)))
            }
            DetectorId::EmptyFile => {
                let scan = RowScan::EmptyFiles {
                    last_active_before: Thresholds::cutoff_days(now, t.empty_age_days),
                };
                self.stream(detector, &scan, &|row| Ok(empty_file(row, t, now)))
            }
            DetectorId::EmptyDir => {
                let scan = RowScan::EmptyDirs {
                    last_active_before: Thresholds::cutoff_days(now, t.empty_age_days),
                };
                let facts = DirFacts::new(self.locations);
                self.stream(detector, &scan, &|row| {
                    // The index says it has no children. Ask the disk before saying so: a folder
                    // the walker couldn't list looks empty too, and so does a mount point.
                    Ok(empty_dir(row, t, now).filter(|_| facts.is_really_empty(row, self.ports)))
                })
            }
            DetectorId::LargeOld => {
                let scan = RowScan::LargeFiles {
                    min_size: t.large_bytes,
                    last_active_before: Thresholds::cutoff_days(now, t.large_age_days),
                };
                self.stream(detector, &scan, &|row| Ok(large_old(row, t, now)))
            }
            DetectorId::ScreenshotOld => {
                let scan = RowScan::Screenshots {
                    last_active_before: Thresholds::cutoff_days(now, t.screenshot_age_days),
                };
                self.stream(detector, &scan, &|row| Ok(screenshot_old(row, t, now)))
            }
        }
    }

    /// The installed apps, with their names split into words once for the run. A port that
    /// can't answer (`Unsupported`, unreadable) gives none: only the installers for another OS
    /// are found then.
    fn installed_apps(&self) -> &[AppKeys] {
        self.installed.get_or_init(|| {
            let apps = self.ports.installed.installed_apps().unwrap_or_default();
            apps.iter().map(AppKeys::of).collect()
        })
    }

    /// How the folder an archive would extract to compares with the archive. Only zip archives
    /// are listed (read from their end, never extracted); a placeholder is never read.
    fn extracted_folder(&self, row: &Row) -> Result<ExtractedFolder, DetectError> {
        let Some(stem) = archive_stem(&row.name) else {
            return Ok(ExtractedFolder::Missing);
        };
        let parent = row.path.parent().unwrap_or(Path::new(""));
        let Some(folder) = self.index.nonempty_dir(row.location, parent, stem)? else {
            return Ok(ExtractedFolder::Missing);
        };
        if row.is_placeholder || row.ext.as_deref() != Some("zip") {
            return Ok(ExtractedFolder::Unchecked);
        }
        let listing = crate::enrich::open(&row.path)
            .ok()
            .and_then(|mut file| zip_listing(&mut file, row.size));
        let Some(entries) = listing else {
            return Ok(ExtractedFolder::Unchecked);
        };
        // Extracted as is (`foo/a.jpg` for `a.jpg`), or with the archive's own top folder as
        // the folder (`foo/a.jpg` for `foo/a.jpg`).
        for strip in [false, true] {
            if self.all_extracted(row.location, &folder, &entries, strip)? {
                return Ok(ExtractedFolder::Complete);
            }
        }
        Ok(ExtractedFolder::Partial)
    }

    /// Whether every file of `entries` is in `folder` with its size. With `strip`, an entry's
    /// first component must be the folder's own name, and is left out.
    fn all_extracted(
        &self,
        location: LocationId,
        folder: &Path,
        entries: &[ArchiveEntry],
        strip: bool,
    ) -> Result<bool, DetectError> {
        let folder_name = folder.file_name().map(|n| n.to_string_lossy());
        for entry in entries {
            // OS metadata a zip tool adds (`__MACOSX/`, `._name`, `.DS_Store`) isn't extracted.
            if entry.components[0] == "__MACOSX"
                || entry.components.last().is_some_and(|c| is_os_metadata(c))
            {
                continue;
            }
            let mut parts = entry.components.iter();
            if strip
                && parts.next().map(|first| first.to_lowercase())
                    != folder_name.as_ref().map(|n| n.to_lowercase())
            {
                return Ok(false);
            }
            let rest: Vec<&String> = parts.collect();
            if rest.is_empty() {
                return Ok(false);
            }
            let path = rest.iter().fold(folder.to_path_buf(), |dir, part| {
                kipple_core::paths::child(&dir, std::ffi::OsStr::new(part.as_str()))
            });
            match self.index.item_at(location, &path)? {
                Some(item)
                    if item.kind == kipple_core::item::ItemKind::File
                        && item.content.size == entry.size => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Streams the rows of `scan`, hides what a mark hides, keeps what `decide` accepts.
    fn stream(
        &self,
        detector: DetectorId,
        scan: &RowScan,
        decide: &dyn Fn(&Row) -> Result<Option<Verdict>, DetectError>,
    ) -> Result<u64, DetectError> {
        let write = |batch: &[Candidate]| Ok(self.index.stage_candidates(batch, self.now)?);
        let mut batch = Batch::new(BATCH, &write);
        let mut found = 0u64;
        let mut rows = 0u64;
        let mut failure = None;
        let result = self.index.for_each_row(scan, self.scope, &mut |row| {
            rows += 1;
            let result = (|| {
                if rows.is_multiple_of(CHECK_EVERY) {
                    checkpoint(self.control)?;
                }
                if self.marks.hides(&row.volume, row.file, &row.path, detector) {
                    return Ok(());
                }
                let Some(verdict) = decide(&row)? else {
                    return Ok(());
                };
                found += 1;
                batch.push(Candidate {
                    item: row.id,
                    detector,
                    confidence: verdict.confidence,
                    reason: verdict.reason,
                    reclaim_bytes: row.reclaim_bytes(),
                    group: None,
                })
            })();
            step(&mut failure, result)
        });
        if let Some(e) = failure {
            return Err(e);
        }
        result?;
        batch.flush()?;
        Ok(found)
    }

    /// Groups of files with the same size and full hash (the hash jobs, `crate::hash`, fill the
    /// hashes in): every copy but the one to keep is a candidate. A copy a mark hides is no
    /// candidate, and is the one kept if there is one: a pinned file is the original.
    fn duplicates(&self) -> Result<u64, DetectError> {
        let t = &self.config.thresholds;
        let write = |groups: &[DuplicateGroupWrite]| {
            Ok(self.index.stage_duplicate_groups(groups, self.now)?)
        };
        let mut batch = Batch::new(GROUP_BATCH, &write);
        let mut found = 0u64;
        let mut sets = 0u64;
        let mut failure = None;
        let result = self.index.for_each_duplicate_set(
            self.scope,
            t.duplicate_min_bytes,
            &mut |size, hash| {
                sets += 1;
                let result = (|| {
                    if sets.is_multiple_of(CHECK_EVERY / 8) {
                        checkpoint(self.control)?;
                    }
                    let Some(group) = self.duplicate_group(size, hash)? else {
                        return Ok(());
                    };
                    found += group.candidates.len() as u64;
                    batch.push(group)
                })();
                Ok(step(&mut failure, result))
            },
        );
        if let Some(e) = failure {
            return Err(e);
        }
        result?;
        batch.flush()?;
        Ok(found)
    }

    /// The group of copies with this size and hash: the original to keep and the others as
    /// candidates. The original is chosen among the pinned copies if there are any, else among
    /// the copies a mark hides, else among all; a copy a mark hides is no candidate. `None` when
    /// every copy is hidden.
    fn duplicate_group(
        &self,
        size: u64,
        hash: [u8; 32],
    ) -> Result<Option<DuplicateGroupWrite>, DetectError> {
        let mut members = self.index.items_with_hash(self.scope, size, &hash)?;
        // Hard links of one file are one copy: trashing a link frees nothing. The first (lowest
        // ID) stands for them.
        let mut seen = HashSet::new();
        members.retain(|(item, _)| {
            let id = &item.identity;
            id.file
                .is_none_or(|file| seen.insert((id.volume.clone(), file)))
        });
        if members.len() < 2 {
            return Ok(None);
        }
        // 2: pinned, 1: hidden by another mark, 0: free to suggest.
        let rank: Vec<u8> = members
            .iter()
            .map(|(i, _)| {
                let id = &i.identity;
                if self.marks.is_pinned(&id.volume, id.file, &id.path) {
                    2
                } else {
                    u8::from(
                        self.marks
                            .hides(&id.volume, id.file, &id.path, DetectorId::Duplicate),
                    )
                }
            })
            .collect();
        let best = rank.iter().copied().max().unwrap_or(0);
        let pool: Vec<DupCopy> = members
            .iter()
            .zip(&rank)
            .filter(|(_, r)| best == 0 || **r == best)
            .filter_map(|((item, in_documents), _)| dup_copy(item, *in_documents))
            .collect();
        let Some(keep) = suggest_keep(&pool, self.config.keep_rule) else {
            return Ok(None);
        };
        let copies = i64::try_from(members.len()).unwrap_or(i64::MAX);
        let candidates: Vec<Candidate> = members
            .iter()
            .zip(&rank)
            .filter(|((item, _), r)| **r == 0 && item.id != Some(keep))
            .map(|((item, _), _)| Candidate {
                item: item.id.expect("a stored Item has an ID"),
                detector: DetectorId::Duplicate,
                confidence: Confidence::High,
                reason: Reason::new(ReasonCode::DuplicateOf)
                    .int("copies", copies)
                    .int("keep", keep.0),
                reclaim_bytes: size,
                group: None,
            })
            .collect();
        Ok((!candidates.is_empty()).then_some(DuplicateGroupWrite {
            size,
            full_hash: hash,
            keep,
            candidates,
        }))
    }
}

/// What the disk says about a folder the index thinks is empty.
struct DirFacts {
    /// Each Location's own folder: never "empty".
    roots: HashSet<PathBuf>,
    volume_of_location: HashMap<LocationId, VolumeId>,
}

impl DirFacts {
    fn new(locations: &[Location]) -> Self {
        Self {
            roots: locations.iter().map(|l| l.path.clone()).collect(),
            volume_of_location: locations.iter().map(|l| (l.id, l.volume.clone())).collect(),
        }
    }

    /// Whether the folder at `row.path` holds nothing but OS metadata, isn't a Location's root
    /// and isn't a mount point: another volume's root (an unmounted mount point is an empty
    /// folder on this one), or on a different volume than its Location.
    fn is_really_empty(&self, row: &Row, ports: &DetectPorts) -> bool {
        if self.roots.contains(&row.path) {
            return false;
        }
        let Ok(volume) = ports.volumes.volume_of(&row.path) else {
            return false;
        };
        let same_volume = self.volume_of_location.get(&row.location) == Some(&volume.id);
        if !same_volume || volume.mount_point == row.path {
            return false;
        }
        match ports.directories.list(&row.path) {
            Ok(entries) => entries.iter().all(|e| {
                e.kind == EntryKind::File
                    && !e.mount_point
                    && is_os_metadata(&e.name.to_string_lossy())
            }),
            Err(_) => false,
        }
    }
}
