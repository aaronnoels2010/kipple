// SPDX-License-Identifier: GPL-3.0-or-later
//! The facts the Validator is given. It never touches the file system itself: everything it needs
//! to know about the machine comes through [`Facts`], backed by the platform ports in the app and
//! by [`crate::validator::fake::FakeFacts`] in tests (ADR-0005).

use std::path::{Path, PathBuf};

use kipple_core::identity::{FileId, VolumeId};
use kipple_core::location::{Location, StorageKind};
use kipple_core::names::NameRules;
use kipple_platform::{Os, SyncProvider, VolumeInfo};

/// What is at a path right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Existing {
    /// `None` where the volume has no stable file IDs.
    pub file: Option<FileId>,
}

/// A program that holds a file open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockHolder {
    /// `None` when the OS can't say which.
    pub app: Option<String>,
}

pub trait Facts {
    /// Every Location (the Validator only acts in the enabled, online ones).
    fn locations(&self) -> &[Location];
    /// Folders the user picked in a native dialog (destination tokens, already resolved by the
    /// plan store). A destination may lie inside one even when no Location holds it.
    fn destination_roots(&self) -> &[PathBuf];
    /// `path` with its parent folder made real: links, junctions and `..` followed (the canonical
    /// parent) and the final name kept as written, because the operation acts on that name itself
    /// (a link is moved or trashed, not followed). The parent need not exist if an ancestor does
    /// (a folder an earlier operation creates). `None` if it can't be resolved: the Validator then
    /// refuses the path, since containment and protection can't be judged on a spelling.
    fn resolve_parent(&self, path: &Path) -> Option<PathBuf>;
    /// Whether Kipple must never change `path`.
    fn is_protected(&self, path: &Path) -> bool;
    /// Whether `path` must stay even when a folder it is in is deleted as a whole.
    fn is_off_limits(&self, path: &Path) -> bool;
    /// The volume holding `path`, or the nearest existing ancestor of it: a destination folder
    /// that an earlier operation of the plan creates is on its parent's volume. `None` if it
    /// can't be told, which the Validator treats as the worst case.
    fn volume_of(&self, path: &Path) -> Option<VolumeInfo>;
    /// What is at `path` now. On a case-insensitive volume, a path that differs in case only
    /// still finds the entry, like the OS does.
    fn entry(&self, path: &Path) -> Option<Existing>;
    /// Whether `path` is an online-only cloud file (read from its attributes: never its content).
    fn is_placeholder(&self, path: &Path) -> bool;
    /// The cloud sync client that manages the folder holding `path`.
    fn sync_provider_of(&self, path: &Path) -> Option<SyncProvider>;
    /// The program holding `path` open (Windows' Restart Manager; nothing elsewhere).
    fn lock_holder(&self, path: &Path) -> Option<LockHolder>;
    /// The OS Kipple runs on.
    fn os(&self) -> Os;
}

/// What the Validator needs to know about the volume a path is on. Where the volume can't be
/// told, every field takes the cautious value: the strictest names, case and normalisation
/// ignored (so more things count as collisions), and no Trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeView {
    pub id: Option<VolumeId>,
    pub rules: NameRules,
    pub case_sensitive: bool,
    /// The volume treats names that differ only in Unicode form as one (APFS, HFS+).
    pub normalises: bool,
    pub can_trash: bool,
}

impl VolumeView {
    pub fn of(path: &Path, facts: &dyn Facts) -> Self {
        facts.volume_of(path).map_or_else(Self::unknown, |volume| {
            Self::from_volume(&volume, facts.os())
        })
    }

    pub fn from_volume(volume: &VolumeInfo, os: Os) -> Self {
        Self {
            id: Some(volume.id.clone()),
            rules: rules_for(volume, os),
            case_sensitive: volume.caps.case_sensitive,
            normalises: normalises_names(&volume.fs_type, os),
            // A read-only volume can't take a file into its Trash either.
            can_trash: volume.caps.can_trash() && !volume.read_only,
        }
    }

    pub fn unknown() -> Self {
        Self {
            id: None,
            rules: NameRules::Windows,
            case_sensitive: false,
            normalises: true,
            can_trash: false,
        }
    }
}

/// The naming rules a volume enforces. Chosen by the volume's file system and not only by the
/// host OS: an exFAT stick or an SMB share mounted on a Mac or a Linux box obeys the Windows
/// rules, so Kipple checks them there too. A network volume of unknown kind gets them as well,
/// because they are the strictest.
pub fn rules_for(volume: &VolumeInfo, os: Os) -> NameRules {
    let fs = volume.fs_type.to_ascii_lowercase();
    let windows_style = os == Os::Windows
        || volume.caps.storage == StorageKind::Network
        || [
            "ntfs", "ntfs3", "exfat", "vfat", "fat", "msdos", "refs", "smb", "cifs", "fuseblk",
        ]
        .iter()
        .any(|prefix| fs.starts_with(prefix));
    match (windows_style, os) {
        (true, _) => NameRules::Windows,
        (false, Os::MacOs) => NameRules::MacOs,
        (false, Os::Windows | Os::Linux) => NameRules::Linux,
    }
}

/// APFS and HFS+ treat `é` as one character or as `e` plus an accent alike.
pub fn normalises_names(fs_type: &str, os: Os) -> bool {
    let fs = fs_type.to_ascii_lowercase();
    os == Os::MacOs && (fs.starts_with("apfs") || fs.starts_with("hfs"))
}
