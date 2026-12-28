// SPDX-License-Identifier: GPL-3.0-or-later
//! OS port traits with macOS, Windows and Linux adapters, plus in-memory fakes (ADR-0005).
//! The core and the engine only see the traits; the app picks [`current`] adapters.

// FFI to OS APIs lives here, so `unsafe` is allowed in this crate; clippy requires a
// `// SAFETY:` comment on every unsafe block (undocumented_unsafe_blocks).

pub mod fake;
pub mod fsops;
mod os;
mod protected;
mod trash;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use kipple_core::detect::InstalledApp;
use kipple_core::enrichment::LastUsedSignal;
use kipple_core::identity::{FileId, VolumeId};
use kipple_core::location::VolumeCaps;
use kipple_core::time::Timestamp;

pub use fsops::{FileOps, NativeFileOps};
pub use os::{
    Activity, ActivityMonitor, AppDetails, AppUse, BackgroundIo, CacheEffect, ContainerCleanup,
    Containers, ContainersCleaned, DiskPart, Engine, KnownCache, NativeDirectories,
    NativeDownloadOrigins, NativeInstalledApps, NativeLastUsed, NativePermissions,
    NativePlaceholders, NativeScreenshots, NativeSyncRoots, NativeThumbnails, NativeTrash,
    NativeVolumes, PartKind, Several, StartupItem, Volume, app_details, cache_folders, canonical,
    clean_containers, close_app, containers, disk_parts, disk_space, folder_sizes,
    folder_sizes_without, known_caches, local_utc_offset_secs, never_download_placeholders,
    open_for_read, path_of_open_file, peak_memory, running_programs, startup_items, system_drive,
};
pub use protected::ProtectedPaths;
#[cfg(any(test, feature = "fakes"))]
pub use trash::{FakeBackend, FakeTrash};
pub use trash::{
    GuardedTrash, Trash, TrashBackend, TrashError, TrashLocation, TrashUsage,
    is_windows_network_path,
};

/// The size of the disk a folder is on, and what the user can still write to it, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Os {
    MacOs,
    Windows,
    Linux,
}

impl Os {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PortError {
    /// This OS doesn't offer it: the UI hides the feature instead of failing (ADR-0005).
    #[error("not supported on this platform")]
    Unsupported,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type PortResult<T> = Result<T, PortError>;

/// The volume a path is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    /// Stable across reboots and remounts (a filesystem UUID or volume GUID where available).
    pub id: VolumeId,
    /// Where the volume is mounted. On macOS this needn't be a prefix of the paths on it:
    /// `/Users` and `/private/var` are firmlinks into the Data volume at `/System/Volumes/Data`.
    pub mount_point: PathBuf,
    /// The filesystem type as the OS names it (`apfs`, `NTFS`, `ext4`…), for logs and rules.
    pub fs_type: String,
    pub read_only: bool,
    pub caps: VolumeCaps,
}

pub trait Volumes: Send + Sync {
    /// The volume holding `path` (which must exist).
    fn volume_of(&self, path: &Path) -> PortResult<VolumeInfo>;
}

/// What a directory entry is. Links (symlinks, junctions) are reported, never followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    /// Sockets, pipes, devices: never Items.
    Other,
}

/// One entry of a directory listing, with the metadata the listing (or an `lstat`) gives: no
/// file is opened, so a placeholder is never downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: OsString,
    pub kind: EntryKind,
    /// Zero for folders.
    pub size: u64,
    pub modified: Timestamp,
    /// ctime on macOS and Linux, ChangeTime on Windows.
    pub changed: Option<Timestamp>,
    pub created: Option<Timestamp>,
    /// Whether it survives renames depends on the volume (`VolumeCaps::stable_file_ids`).
    pub file_id: Option<FileId>,
    /// Hidden by the OS (`UF_HIDDEN`, `FILE_ATTRIBUTE_HIDDEN`). Dotfiles are the caller's call.
    pub hidden: bool,
    /// Online-only cloud file: its contents must never be read.
    pub placeholder: bool,
    /// A folder another volume is mounted on (Unix: another `st_dev`, which also covers btrfs
    /// subvolumes and ZFS datasets). Windows reports mounted folders as links.
    pub mount_point: bool,
}

pub trait Directories: Send + Sync {
    /// The entries of `dir`, without `.` and `..`. Fails as a whole rather than return a
    /// partial listing: a missing entry would look deleted.
    fn list(&self, dir: &Path) -> PortResult<Vec<DirEntry>>;
}

pub trait Placeholders: Send + Sync {
    /// Whether `path` is an online-only cloud file (its contents must never be read: that
    /// would download it). `Unsupported` where the OS has no such files (Linux).
    fn is_placeholder(&self, path: &Path) -> PortResult<bool>;
}

pub trait DownloadOrigins: Send + Sync {
    /// The URL `path` was downloaded from, if the OS recorded one (`None`: no record). Reads
    /// metadata only, never the content, and doesn't follow links.
    fn origin_of(&self, path: &Path) -> PortResult<Option<String>>;
}

/// Called for every new image, so adapters work out what they need once, when they're made.
pub trait Screenshots: Send + Sync {
    /// Whether `path` is a screenshot the OS's own tool took. Never reads the content.
    fn is_screenshot(&self, path: &Path) -> PortResult<bool>;
}

pub trait LastUsed: Send + Sync {
    /// What the OS says about when files under `root` were last used: Spotlight on macOS, the
    /// Recent shortcuts on Windows, the recent-files lists on Linux. One call covers a whole
    /// folder, because asking per file is far slower. A file can come back more than once, from
    /// several sources: the caller keeps the newest. Best effort: Spotlight off, a folder that
    /// isn't indexed or a missing list gives fewer files, not an error. Never opens the files.
    fn last_used_under(&self, root: &Path) -> PortResult<Vec<(PathBuf, LastUsedSignal)>>;
}

pub trait Thumbnails: Send + Sync {
    /// A thumbnail of the file at `path`, as PNG bytes, at most `size` pixels on its longer
    /// side, made by the OS's own generators (QuickLook, the Windows shell, freedesktop
    /// thumbnailers). `Ok(None)`: the OS has no generator for this file, so the caller falls
    /// back to its own decoders. `Unsupported`: this machine has no generator service at all.
    /// Opens the file: callers check [`Placeholders`] first, a cloud file would be downloaded.
    fn thumbnail(&self, path: &Path, size: u32) -> PortResult<Option<Vec<u8>>>;
}

pub trait InstalledApps: Send + Sync {
    /// The apps the OS says are installed, one entry per app ID: bundle IDs in `/Applications`
    /// and `~/Applications` (macOS), the `Uninstall` registry keys of the machine and the user
    /// (Windows), the dpkg and rpm databases, Flatpak apps and `.desktop` files (Linux). Reads
    /// the OS's lists only, never an app's files. A source that can't be read gives fewer apps,
    /// not an error: `installer_old` then treats fewer installers as "app installed".
    fn installed_apps(&self) -> PortResult<Vec<InstalledApp>>;
}

/// What the OS's privacy features let Kipple do (the onboarding permissions guide). `None`
/// means unknown, or not a feature of this OS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PermissionStatus {
    /// macOS Full Disk Access. Kipple only needs it to show how much the Trash holds: the
    /// same check as [`TrashUsage::Unavailable`] (can `~/.Trash` be listed?).
    pub full_disk_access: Option<bool>,
    /// Windows Controlled Folder Access in block mode: it may stop Kipple changing files in
    /// protected folders unless the user allows Kipple.
    pub controlled_folder_access: Option<bool>,
}

pub trait Permissions: Send + Sync {
    /// What the OS allows now. Reads settings only, never asks the user. `Unsupported` on
    /// Linux, where no OS permission stands between Kipple and the user's own folders.
    fn status(&self) -> PortResult<PermissionStatus>;
}

/// Who syncs a folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SyncProvider {
    ICloudDrive,
    OneDrive,
    Dropbox,
    GoogleDrive,
    /// Another sync client, by the name the OS gives it.
    Other(String),
}

impl SyncProvider {
    /// The stable code the UI and plans use (`onedrive`…); every other client is `other`.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ICloudDrive => "icloud_drive",
            Self::OneDrive => "onedrive",
            Self::Dropbox => "dropbox",
            Self::GoogleDrive => "google_drive",
            Self::Other(_) => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRoot {
    pub path: PathBuf,
    pub provider: SyncProvider,
}

pub trait SyncRoots: Send + Sync {
    /// The folders cloud sync clients manage for this user. `Unsupported` on Linux.
    fn sync_roots(&self) -> PortResult<Vec<SyncRoot>>;
}

/// The sync root `path` lies in, if any.
pub fn sync_root_of<'a>(
    path: &Path,
    roots: &'a [SyncRoot],
    case_sensitive: bool,
) -> Option<&'a SyncRoot> {
    roots
        .iter()
        .find(|root| kipple_core::paths::is_within(&root.path, path, case_sensitive))
}
