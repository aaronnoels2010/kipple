// SPDX-License-Identifier: GPL-3.0-or-later
//! Cleanup detectors, as pure rules (ARCHITECTURE §7.3, FUNCTIONAL_PLAN §3). A rule looks at one
//! [`Row`] (what the index knows about an Item) and answers with a [`Verdict`]: a confidence and a
//! [`Reason`] made of a stable code and numeric parameters, never text (ADR-0004). The engine
//! streams rows out of the index through SQL pre-filters and runs these rules over them; nothing
//! here reads a file or the clock.
//!
//! Age is always measured from `max(last_used_at, modified_at)` (the K-2.8 rule): the OS's
//! last-used signals are sparse, and a file that was changed lately was used lately.

use std::path::PathBuf;

use crate::category::TypeCategory;
use crate::identity::{FileId, VolumeId};
use crate::item::{ItemId, ItemKind};
use crate::location::LocationId;
use crate::time::Timestamp;

/// A stable detector ID (ARCHITECTURE §7.3). Stored in `candidate.detector` and in marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DetectorId {
    Duplicate,
    InstallerOld,
    ArchiveExtracted,
    DownloadIncomplete,
    EmptyFile,
    EmptyDir,
    LargeOld,
    ScreenshotOld,
}

impl DetectorId {
    pub const ALL: [DetectorId; 8] = [
        Self::Duplicate,
        Self::InstallerOld,
        Self::ArchiveExtracted,
        Self::DownloadIncomplete,
        Self::EmptyFile,
        Self::EmptyDir,
        Self::LargeOld,
        Self::ScreenshotOld,
    ];

    /// The stable code stored in the index and sent to the UI. Never change an existing code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Duplicate => "duplicate",
            Self::InstallerOld => "installer_old",
            Self::ArchiveExtracted => "archive_extracted",
            Self::DownloadIncomplete => "download_incomplete",
            Self::EmptyFile => "empty_file",
            Self::EmptyDir => "empty_dir",
            Self::LargeOld => "large_old",
            Self::ScreenshotOld => "screenshot_old",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.code() == code)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Confidence {
    High,
    Medium,
    Low,
}

impl Confidence {
    pub const ALL: [Confidence; 3] = [Self::High, Self::Medium, Self::Low];

    pub const fn code(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == code)
    }
}

/// Why something is a candidate: a stable code the UI turns into a sentence (ADR-0004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReasonCode {
    /// Same content as other files. Params: `copies` (how many files share it), `keep` (the
    /// Item ID of the copy to keep).
    DuplicateOf,
    /// An installer whose app appears installed. Params: `age_days`.
    InstallerAppInstalled,
    /// An installer for another OS. Params: `age_days`, `target` (a [`TargetOs`] code).
    InstallerOtherOs,
    /// An archive next to a folder of the same name. Params: none.
    ArchiveExtracted,
    /// An unfinished download that stopped changing. Params: `idle_days`.
    DownloadIncomplete,
    /// A file of 0 bytes. Params: none.
    EmptyFile,
    /// A folder with nothing in it. Params: none.
    EmptyDir,
    /// A large file nobody opened for a long time. Params: `age_days`, `size`.
    LargeOld,
    /// A screenshot older than the threshold. Params: `age_days`.
    ScreenshotOld,
}

impl ReasonCode {
    pub const fn code(self) -> &'static str {
        match self {
            Self::DuplicateOf => "duplicate_of",
            Self::InstallerAppInstalled => "installer_app_installed",
            Self::InstallerOtherOs => "installer_other_os",
            Self::ArchiveExtracted => "archive_extracted",
            Self::DownloadIncomplete => "download_incomplete",
            Self::EmptyFile => "empty_file",
            Self::EmptyDir => "empty_dir",
            Self::LargeOld => "large_old",
            Self::ScreenshotOld => "screenshot_old",
        }
    }
}

/// One parameter of a [`Reason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    Int(i64),
    /// A stable code (an OS name…), never user-visible text.
    Code(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub code: ReasonCode,
    pub params: Vec<(&'static str, Param)>,
}

impl Reason {
    pub fn new(code: ReasonCode) -> Self {
        Self {
            code,
            params: Vec::new(),
        }
    }

    #[must_use]
    pub fn int(mut self, key: &'static str, value: i64) -> Self {
        self.params.push((key, Param::Int(value)));
        self
    }

    #[must_use]
    pub fn code_param(mut self, key: &'static str, value: &'static str) -> Self {
        self.params.push((key, Param::Code(value)));
        self
    }

    /// The parameters as a JSON object (`{"age_days":214}`), or `None` without any. Keys and
    /// codes are plain identifiers, so nothing needs escaping.
    pub fn params_json(&self) -> Option<String> {
        if self.params.is_empty() {
            return None;
        }
        let fields: Vec<String> = self
            .params
            .iter()
            .map(|(key, value)| match value {
                Param::Int(n) => format!("\"{key}\":{n}"),
                Param::Code(c) => format!("\"{key}\":\"{c}\""),
            })
            .collect();
        Some(format!("{{{}}}", fields.join(",")))
    }
}

/// What a rule says about a row: it is a candidate, with this confidence, for this reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub confidence: Confidence,
    pub reason: Reason,
}

/// Identifies a duplicate group within one index (`duplicate_group.id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub i64);

/// A detector's finding, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub item: ItemId,
    pub detector: DetectorId,
    pub confidence: Confidence,
    pub reason: Reason,
    /// Bytes that trashing it frees on this machine: 0 for an online-only cloud file.
    pub reclaim_bytes: u64,
    pub group: Option<GroupId>,
}

/// The thresholds the user can change (FUNCTIONAL_PLAN §7 "Configurable thresholds"). The
/// defaults are what the plan's examples say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    /// An installer counts once it is this old.
    pub installer_age_days: u32,
    /// A partial download counts once it hasn't changed for this long: a running download
    /// changes all the time.
    pub download_idle_hours: u32,
    /// An empty file or folder counts once it is this old.
    pub empty_age_days: u32,
    /// "Large": at least this many bytes.
    pub large_bytes: u64,
    /// "Old" for a large file: not used or changed for this long.
    pub large_age_days: u32,
    pub screenshot_age_days: u32,
    /// Files below this size are never compared as duplicates: they free nothing and there are
    /// very many of them.
    pub duplicate_min_bytes: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            installer_age_days: 30,
            download_idle_hours: 24,
            empty_age_days: 7,
            large_bytes: 500 * 1024 * 1024,
            large_age_days: 365,
            screenshot_age_days: 30,
            duplicate_min_bytes: 1024,
        }
    }
}

const DAY_NS: i64 = 86_400 * 1_000_000_000;
const HOUR_NS: i64 = 3_600 * 1_000_000_000;

impl Thresholds {
    /// Items last active at or before this time count as `days` old at `now`.
    pub fn cutoff_days(now: Timestamp, days: u32) -> Timestamp {
        Timestamp(now.0.saturating_sub(i64::from(days).saturating_mul(DAY_NS)))
    }

    pub fn cutoff_hours(now: Timestamp, hours: u32) -> Timestamp {
        Timestamp(
            now.0
                .saturating_sub(i64::from(hours).saturating_mul(HOUR_NS)),
        )
    }
}

/// What a rule needs to know about an Item: the index's columns, read once per streamed row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: ItemId,
    pub location: LocationId,
    pub kind: ItemKind,
    pub path: PathBuf,
    pub name: String,
    pub ext: Option<String>,
    pub size: u64,
    pub created: Option<Timestamp>,
    pub modified: Timestamp,
    /// An OS signal (or Kipple's own open) for when it was used: sparse, see the module docs.
    pub last_used: Option<Timestamp>,
    pub category: TypeCategory,
    pub is_hidden: bool,
    pub is_placeholder: bool,
    pub volume: VolumeId,
    pub file: Option<FileId>,
}

impl Row {
    /// When the file was last used or changed: `max(last_used_at, modified_at)`.
    pub fn last_active(&self) -> Timestamp {
        self.last_used
            .map_or(self.modified, |u| u.max(self.modified))
    }

    /// Whole days since [`Row::last_active`] (0 for a time in the future).
    pub fn age_days(&self, now: Timestamp) -> i64 {
        ((now.0 - self.last_active().0) / DAY_NS).max(0)
    }

    /// What trashing it frees here: an online-only cloud file frees nothing.
    pub fn reclaim_bytes(&self) -> u64 {
        if self.is_placeholder { 0 } else { self.size }
    }

    fn is_old(&self, now: Timestamp, days: u32) -> bool {
        self.last_active() <= Thresholds::cutoff_days(now, days)
    }
}

// ---- Installers ----------------------------------------------------------------------------

/// The OS an installer is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetOs {
    MacOs,
    Windows,
    Linux,
    /// `.apk`: no desktop OS Kipple runs on.
    Android,
}

impl TargetOs {
    pub const fn code(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Android => "android",
        }
    }

    /// The OS an installer with this (lowercase) extension is for.
    pub fn of_installer_extension(ext: &str) -> Option<Self> {
        match ext {
            "dmg" | "pkg" | "mpkg" => Some(Self::MacOs),
            "exe" | "msi" | "msix" | "msixbundle" | "appx" => Some(Self::Windows),
            "deb" | "rpm" | "appimage" | "snap" | "flatpakref" => Some(Self::Linux),
            "apk" => Some(Self::Android),
            _ => None,
        }
    }
}

/// An app the OS says is installed (the `InstalledApps` port, ARCHITECTURE §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    /// A bundle ID (macOS), an Uninstall key (Windows), a package or application ID (Linux).
    pub id: String,
    /// The name people know it by: `Google Chrome`.
    pub name: String,
    pub version: Option<String>,
}

/// Words in an installer's file name that say nothing about which app it installs.
const NOISE: [&str; 28] = [
    "setup",
    "installer",
    "install",
    "x64",
    "x86",
    "x86_64",
    "amd64",
    "arm64",
    "aarch64",
    "universal",
    "mac",
    "macos",
    "osx",
    "darwin",
    "win",
    "win32",
    "win64",
    "windows",
    "linux",
    "portable",
    "intel",
    "silicon",
    "latest",
    "release",
    "stable",
    "64bit",
    "32bit",
    "offline",
];

/// The words of a name that identify an app: lowercase, split at anything that isn't a letter or
/// digit, without version numbers (`1.2.3`, `v4`) and the [`NOISE`] words.
fn identifying_words(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| !w.starts_with(|c: char| c.is_ascii_digit()))
        .filter(|w| !(w.starts_with('v') && w[1..].starts_with(|c: char| c.is_ascii_digit())))
        .filter(|w| !NOISE.contains(w))
        .map(str::to_owned)
        .collect()
}

/// Whether the installer file `installer` (a name with or without extension) looks like the
/// installer of `app`. Matches the words of the installer's name with the app's name, and with
/// the last part of its ID (`org.mozilla.firefox`), ignoring versions and words such as `setup`
/// or `arm64`. A guess: the detector reports it at a confidence that says so.
pub fn installer_matches_app(installer: &str, app: &InstalledApp) -> bool {
    let stem = installer
        .rsplit_once('.')
        .map_or(installer, |(stem, _)| stem);
    let wanted = identifying_words(stem).concat();
    if wanted.chars().count() < 4 {
        return false;
    }
    let matches = |candidate: String| {
        candidate.chars().count() >= 4
            && (candidate == wanted || candidate.contains(&wanted) || wanted.contains(&candidate))
    };
    let id_tail = app.id.rsplit(['.', '_']).next().unwrap_or(&app.id);
    matches(identifying_words(&app.name).concat()) || matches(identifying_words(id_tail).concat())
}

/// `installer_old` (needs the `InstalledApps` port): an installer that is old enough and either
/// its app appears installed, or it is for another OS. An installer for this OS whose app isn't
/// installed is left alone: it may be exactly what the user wants to keep.
pub fn installer_old(
    row: &Row,
    t: &Thresholds,
    now: Timestamp,
    this_os: TargetOs,
    installed: &[InstalledApp],
) -> Option<Verdict> {
    if row.kind != ItemKind::File
        || row.category != TypeCategory::Installers
        || !row.is_old(now, t.installer_age_days)
    {
        return None;
    }
    let target = TargetOs::of_installer_extension(row.ext.as_deref()?)?;
    let age = row.age_days(now);
    if target != this_os {
        return Some(Verdict {
            confidence: Confidence::Medium,
            reason: Reason::new(ReasonCode::InstallerOtherOs)
                .int("age_days", age)
                .code_param("target", target.code()),
        });
    }
    installed
        .iter()
        .any(|app| installer_matches_app(&row.name, app))
        .then(|| Verdict {
            confidence: Confidence::High,
            reason: Reason::new(ReasonCode::InstallerAppInstalled).int("age_days", age),
        })
}

// ---- Archives ------------------------------------------------------------------------------

/// The folder name an archive would extract to: `foo.zip` → `foo`, `foo.tar.gz` → `foo`.
/// `None` when the name isn't an archive's.
pub fn archive_stem(name: &str) -> Option<&str> {
    const ARCHIVES: [&str; 11] = [
        "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "cab",
    ];
    let (stem, ext) = name.rsplit_once('.')?;
    if !ARCHIVES.contains(&ext.to_lowercase().as_str()) {
        return None;
    }
    let stem = stem
        .len()
        .checked_sub(4)
        .and_then(|at| stem.get(at..).zip(stem.get(..at)))
        .filter(|(tail, _)| tail.eq_ignore_ascii_case(".tar"))
        .map_or(stem, |(_, head)| head);
    (!stem.is_empty()).then_some(stem)
}

/// `archive_extracted`: an archive with a non-empty folder of the same name beside it
/// (`folder_has_children`, which the engine looks up). The folder's contents aren't compared with
/// the archive's, so the confidence stays medium (v1 adds the listing comparison).
pub fn archive_extracted(row: &Row, folder_has_children: bool) -> Option<Verdict> {
    (row.kind == ItemKind::File && archive_stem(&row.name).is_some() && folder_has_children).then(
        || Verdict {
            confidence: Confidence::Medium,
            reason: Reason::new(ReasonCode::ArchiveExtracted),
        },
    )
}

// ---- Partial downloads ---------------------------------------------------------------------

/// `download_incomplete`: a browser's temporary file (`.crdownload`, `.part`, `.download`,
/// `.tmp`) that hasn't changed for the idle time: a running download changes all the time. Only
/// the file's own modified time counts, not a last-used signal.
pub fn download_incomplete(row: &Row, t: &Thresholds, now: Timestamp) -> Option<Verdict> {
    if !matches!(row.kind, ItemKind::File | ItemKind::Bundle) {
        return None;
    }
    let confidence = match row.ext.as_deref()? {
        "crdownload" | "part" | "download" => Confidence::High,
        // Plenty of programs use `.tmp` for what they're still writing.
        "tmp" => Confidence::Medium,
        _ => return None,
    };
    (row.modified <= Thresholds::cutoff_hours(now, t.download_idle_hours)).then(|| Verdict {
        confidence,
        reason: Reason::new(ReasonCode::DownloadIncomplete)
            .int("idle_days", ((now.0 - row.modified.0) / DAY_NS).max(0)),
    })
}

// ---- Empty files and folders ---------------------------------------------------------------

/// File names that are empty on purpose: placeholders that keep a folder in version control or a
/// directory a Python package.
fn is_deliberately_empty(name: &str) -> bool {
    matches!(
        name,
        ".gitkeep" | ".keep" | ".gitignore" | "__init__.py" | ".nomedia"
    )
}

/// `empty_file`: 0 bytes, old enough that nobody is about to write to it.
pub fn empty_file(row: &Row, t: &Thresholds, now: Timestamp) -> Option<Verdict> {
    if row.kind != ItemKind::File
        || row.size != 0
        || row.is_placeholder
        || !row.is_old(now, t.empty_age_days)
    {
        return None;
    }
    let confidence = if row.is_hidden || is_deliberately_empty(&row.name) {
        Confidence::Low
    } else {
        Confidence::Medium
    };
    Some(Verdict {
        confidence,
        reason: Reason::new(ReasonCode::EmptyFile),
    })
}

/// `empty_dir`, once the engine has checked that the folder holds nothing but OS metadata, isn't
/// a mount point and isn't a Location's root: old enough that nobody just made it.
pub fn empty_dir(row: &Row, t: &Thresholds, now: Timestamp) -> Option<Verdict> {
    (row.kind == ItemKind::Dir && !row.is_placeholder && row.is_old(now, t.empty_age_days)).then(
        || Verdict {
            confidence: if row.is_hidden {
                Confidence::Low
            } else {
                Confidence::Medium
            },
            reason: Reason::new(ReasonCode::EmptyDir),
        },
    )
}

// ---- Large and old, screenshots ------------------------------------------------------------

/// `large_old`: big, and neither used nor changed for a long time. The confidence says how sure
/// the age is: an OS last-used signal confirms it, the modified time alone is a weaker proof.
pub fn large_old(row: &Row, t: &Thresholds, now: Timestamp) -> Option<Verdict> {
    if row.kind != ItemKind::File
        || row.is_placeholder
        || row.size < t.large_bytes
        || !row.is_old(now, t.large_age_days)
    {
        return None;
    }
    Some(Verdict {
        confidence: if row.last_used.is_some() {
            Confidence::Medium
        } else {
            Confidence::Low
        },
        reason: Reason::new(ReasonCode::LargeOld)
            .int("age_days", row.age_days(now))
            .int("size", i64::try_from(row.size).unwrap_or(i64::MAX)),
    })
}

/// `screenshot_old`: a screenshot (the enrichers' flag, so it also covers localised names).
pub fn screenshot_old(row: &Row, t: &Thresholds, now: Timestamp) -> Option<Verdict> {
    (row.kind == ItemKind::File
        && row.category == TypeCategory::Screenshots
        && row.is_old(now, t.screenshot_age_days))
    .then(|| Verdict {
        confidence: Confidence::Medium,
        reason: Reason::new(ReasonCode::ScreenshotOld).int("age_days", row.age_days(now)),
    })
}

// ---- Duplicates ----------------------------------------------------------------------------

/// How the copy to keep is chosen in a group of duplicates. Every rule ends with the same
/// tie-breakers (oldest, shortest path, lowest ID), so the choice is deterministic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeepRule {
    /// A copy in a Documents folder first, then the oldest.
    #[default]
    InDocuments,
    /// The copy created first.
    Oldest,
    /// The copy with the fewest path components: the one least buried.
    ShortestPath,
}

impl KeepRule {
    pub const ALL: [KeepRule; 3] = [Self::InDocuments, Self::Oldest, Self::ShortestPath];

    pub const fn code(self) -> &'static str {
        match self {
            Self::InDocuments => "in_documents",
            Self::Oldest => "oldest",
            Self::ShortestPath => "shortest_path",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.code() == code)
    }
}

/// One copy in a group of duplicates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DupCopy {
    pub item: ItemId,
    pub path: PathBuf,
    /// The earlier of the created and modified times (the modified time where the volume has no
    /// created time).
    pub born: Timestamp,
    /// Lies inside a Location that is the user's Documents folder.
    pub in_documents: bool,
}

/// The copy to keep: the first by `rule`, then by the other criteria (oldest, shortest path,
/// lowest ID). `None` for an empty group.
pub fn suggest_keep(copies: &[DupCopy], rule: KeepRule) -> Option<ItemId> {
    let key = |c: &DupCopy| {
        let depth = i64::try_from(c.path.components().count()).unwrap_or(i64::MAX);
        match rule {
            KeepRule::InDocuments => [i64::from(!c.in_documents), c.born.0, depth, c.item.0],
            KeepRule::Oldest => [c.born.0, depth, c.item.0, 0],
            KeepRule::ShortestPath => [depth, c.born.0, c.item.0, 0],
        }
    };
    copies.iter().min_by_key(|c| key(c)).map(|c| c.item)
}

#[cfg(test)]
mod tests;
