// SPDX-License-Identifier: GPL-3.0-or-later
//! The Trash adapters (K-4.6): `NSFileManager` on macOS (K-0.4/S1), the `trash` crate on
//! Windows and Linux (S9), each with the `supports` rule spike S9 proved safe.
//!
//! One of the few modules allowed to change files (ARCHITECTURE §8 allowlist).
#![allow(clippy::disallowed_methods)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::os::NativeVolumes;
use crate::trash::{GuardedTrash, TrashBackend, TrashError, TrashLocation, TrashUsage};
use crate::{Os, PortResult, Trash, VolumeInfo};

/// The Trash of the OS Kipple runs on, behind the guard that never trashes where there is none.
#[derive(Debug)]
pub struct NativeTrash(GuardedTrash<NativeBackend>);

impl NativeTrash {
    /// `home` is the user's home folder.
    pub fn new(home: PathBuf) -> Self {
        Self(GuardedTrash::new(
            NativeBackend { home: home.clone() },
            Arc::new(NativeVolumes::new(home)),
            Os::current(),
        ))
    }
}

impl Trash for NativeTrash {
    fn supports(&self, volume: &VolumeInfo) -> bool {
        self.0.supports(volume)
    }

    fn trash(&self, path: &Path) -> Result<Option<TrashLocation>, TrashError> {
        self.0.trash(path)
    }

    fn restore(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        self.0.restore(item, to)
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        self.0.usage()
    }
}

#[derive(Debug)]
struct NativeBackend {
    /// Where the macOS Trash (`~/.Trash`) and the Linux home Trash are.
    #[cfg_attr(windows, allow(dead_code))]
    home: PathBuf,
}

#[cfg(target_os = "macos")]
impl TrashBackend for NativeBackend {
    fn volume_has_trash(&self, volume: &VolumeInfo) -> bool {
        // S9: the volume is local and writable (the guard checked), and the system can name a
        // Trash folder for it, creating `<volume>/.Trashes/<uid>` like Finder does.
        super::macos_trash::has_trash_folder(&volume.mount_point)
    }

    fn trash_item(
        &self,
        path: &Path,
        _volume: &VolumeInfo,
    ) -> Result<Option<TrashLocation>, TrashError> {
        // `None`: it is in the Trash but the system didn't say where. That is not a failure.
        let location = super::macos_trash::trash_item(path)?;
        Ok(location.map(|path| TrashLocation::Path { path }))
    }

    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        let TrashLocation::Path { path } = item else {
            return Err(TrashError::Unsupported);
        };
        // renamex_np(RENAME_EXCL), then NSFileManager on ExFAT (S1, scenarios d, e, j).
        crate::fsops::rename_no_replace(path, to).map_err(|error| restore_error(error, path))
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        // `~/.Trash` can't be listed without Full Disk Access (S1, scenario g).
        let dir = self.home.join(".Trash");
        match std::fs::read_dir(&dir) {
            Ok(_) => Ok(crate::trash::folder_usage(&dir).into()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Ok(TrashUsage::Unavailable)
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// A restore that failed: if the item itself is missing, the user emptied the Trash.
#[cfg_attr(windows, allow(dead_code))]
fn restore_error(error: std::io::Error, item: &Path) -> TrashError {
    if error.kind() == std::io::ErrorKind::NotFound && std::fs::symlink_metadata(item).is_err() {
        TrashError::GoneFromTrash
    } else {
        error.into()
    }
}

/// Windows and Linux: the `trash` crate. It doesn't say where it put an item, so the Trash is
/// listed before and after and the new entry for the path is the item.
#[cfg(not(target_os = "macos"))]
mod crate_trash {
    #[cfg(windows)]
    use std::collections::HashSet;
    #[cfg(windows)]
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use super::TrashError;

    /// Where the `trash` crate reports `path` to have been: its folder canonicalised and without
    /// `\\?\` on Windows (so not `std::fs::canonicalize`, whose result never matches there).
    pub(super) fn wanted(path: &Path) -> Option<PathBuf> {
        let parent = crate::os::canonical(path.parent()?).ok()?;
        Some(kipple_core::paths::child(&parent, path.file_name()?))
    }

    #[cfg(windows)]
    pub(super) fn ids() -> Result<HashSet<OsString>, TrashError> {
        Ok(trash::os_limited::list()
            .map_err(convert)?
            .into_iter()
            .map(|item| item.id)
            .collect())
    }

    /// The item that appeared for `path` since `before`, if exactly one did. `None` also when the
    /// Trash can't be listed or the item can't be told apart: the file is in the Trash by then
    /// and "unknown where" is the truthful answer, not a failure.
    #[cfg(windows)]
    pub(super) fn find_new(before: &HashSet<OsString>, path: &Path) -> Option<trash::TrashItem> {
        let wanted = wanted(path)?;
        let mut found = trash::os_limited::list()
            .ok()?
            .into_iter()
            .filter(|item| !before.contains(&item.id))
            .filter(|item| {
                crate::os::recycle_bin::original_path_of(Path::new(&item.id))
                    .is_some_and(|original| same_path(&original, &wanted))
            });
        let first = found.next();
        // Two candidates: can't tell which is ours, so say nothing rather than guess.
        if found.next().is_some() { None } else { first }
    }

    /// Windows paths compare without regard to case.
    #[cfg(windows)]
    fn same_path(a: &Path, b: &Path) -> bool {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    }

    pub(super) fn convert(error: trash::Error) -> TrashError {
        use trash::Error;
        match error {
            #[cfg(unix)]
            Error::FileSystem { source, .. } => source.into(),
            Error::CouldNotAccess { .. } | Error::CanonicalizePath { .. } => TrashError::NotFound,
            Error::RestoreCollision { .. } => TrashError::Exists,
            // The crate's text names files; keep only that something failed.
            _ => TrashError::Io(std::io::Error::other("the trash crate failed")),
        }
    }
}

#[cfg(target_os = "linux")]
impl TrashBackend for NativeBackend {
    fn volume_has_trash(&self, volume: &VolumeInfo) -> bool {
        use kipple_core::location::TrashSupport;
        // S9: on the same device as the home Trash (the volumes port checked), or a topdir
        // Trash is possible on the mount (freedesktop spec).
        volume.caps.trash == TrashSupport::Yes || topdir_trash_possible(&volume.mount_point)
    }

    fn trash_item(
        &self,
        path: &Path,
        _volume: &VolumeInfo,
    ) -> Result<Option<TrashLocation>, TrashError> {
        // Only the names of the entries are listed before, and only the new ones are read after:
        // the crate's own listing would parse every `.trashinfo` in the Trash, twice.
        let before: std::collections::HashSet<PathBuf> = info_files(&self.home)?
            .into_iter()
            .map(|(info, _)| info)
            .collect();
        trash::delete(path).map_err(crate_trash::convert)?;
        // The file is in the Trash now: not finding the entry is "unknown", not a failure.
        let Some(wanted) = crate_trash::wanted(path) else {
            return Ok(None);
        };
        let Ok(after) = info_files(&self.home) else {
            return Ok(None);
        };
        let mut ours = after
            .into_iter()
            .filter(|(info, _)| !before.contains(info))
            .filter(|(info, topdir)| {
                std::fs::read_to_string(info)
                    .ok()
                    .and_then(|text| super::trashinfo::original_path(&text, topdir))
                    .is_some_and(|original| original == wanted)
            });
        let first = ours.next();
        // Two candidates: can't tell which is ours, so say nothing rather than guess.
        Ok(match (first, ours.next()) {
            (Some((info, _)), None) => Some(TrashLocation::Path { path: info }),
            _ => None,
        })
    }

    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        let TrashLocation::Path { path: info } = item else {
            return Err(TrashError::Unsupported);
        };
        let file = trashed_file(info).ok_or(TrashError::GoneFromTrash)?;
        // The crate's own restore checks that the target is free and then renames: another
        // process could slip in between. The no-overwrite rename has no such gap.
        crate::fsops::rename_no_replace(&file, to).map_err(|e| restore_error(e, &file))?;
        // The file is back. A record that can't be removed must not turn that into an error:
        // the caller would think nothing was restored. (There is no logging yet: K-8.)
        let _ = std::fs::remove_file(info);
        Ok(())
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        let (mut bytes, mut items) = (0, 0);
        for folder in trash_folders(&self.home)
            .map_err(|_| std::io::Error::other("the trash folders can't be listed"))?
        {
            let (b, i) = crate::trash::folder_usage(&folder.join("files"));
            (bytes, items) = (bytes + b, items + i);
        }
        Ok(TrashUsage::Available { bytes, items })
    }
}

/// Every Trash folder. None on an account that has never trashed anything: the crate reports a
/// missing home Trash as an error, and makes it on the first delete.
#[cfg(target_os = "linux")]
fn trash_folders(home: &Path) -> Result<std::collections::HashSet<PathBuf>, TrashError> {
    // Looked at first: a Trash made meanwhile must not turn "none yet" into an error.
    let had_home_trash = std::fs::symlink_metadata(home_trash(home)).is_ok();
    match trash::os_limited::trash_folders() {
        Ok(folders) => Ok(folders),
        Err(_) if !had_home_trash => Ok(Default::default()),
        Err(error) => Err(crate_trash::convert(error)),
    }
}

/// The home Trash as the freedesktop spec (and the crate) finds it.
#[cfg(target_os = "linux")]
fn home_trash(home: &Path) -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME").filter(|data| !data.is_empty()) {
        Some(data) => PathBuf::from(data).join("Trash"),
        None => home.join(".local/share/Trash"),
    }
}

/// Every `.trashinfo` in every Trash, with the top directory its relative paths are under.
#[cfg(target_os = "linux")]
fn info_files(home: &Path) -> Result<Vec<(PathBuf, PathBuf)>, TrashError> {
    let folders = trash_folders(home)?;
    let mut files = Vec::new();
    for folder in folders {
        // `<topdir>/.Trash-<uid>` or `<topdir>/.Trash/<uid>`; the home Trash has absolute paths.
        let topdir = folder
            .ancestors()
            .skip(1)
            .find(|a| {
                a.file_name()
                    .is_none_or(|n| !n.to_string_lossy().starts_with(".Trash"))
            })
            .unwrap_or(Path::new("/"))
            .to_owned();
        if let Ok(entries) = std::fs::read_dir(folder.join("info")) {
            files.extend(entries.flatten().map(|e| (e.path(), topdir.clone())));
        }
    }
    Ok(files)
}

/// `<trash>/info/<name>.trashinfo` → `<trash>/files/<name>`, if that exists.
#[cfg(target_os = "linux")]
fn trashed_file(info: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // As bytes: a name that isn't Unicode is still a name.
    let name = info.file_name()?.as_bytes().strip_suffix(b".trashinfo")?;
    let files = info.parent()?.parent()?.join("files");
    let file = kipple_core::paths::child(&files, std::ffi::OsStr::from_bytes(name));
    std::fs::symlink_metadata(&file).is_ok().then_some(file)
}

/// `<mount>/.Trash-<uid>` exists and is writable, `<mount>/.Trash/<uid>` exists, or the mount
/// itself is writable so the first can be made.
#[cfg(target_os = "linux")]
fn topdir_trash_possible(mount: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let writable = |p: &Path| {
        std::ffi::CString::new(p.as_os_str().as_bytes())
            // SAFETY: a valid NUL-terminated path; access only reads it.
            .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
    };
    // SAFETY: getuid has no arguments and cannot fail.
    let uid = unsafe { libc::getuid() };
    let own = mount.join(format!(".Trash-{uid}"));
    (own.is_dir() && writable(&own))
        || mount.join(".Trash").join(uid.to_string()).is_dir()
        || writable(mount)
}

#[cfg(windows)]
impl TrashBackend for NativeBackend {
    fn volume_has_trash(&self, volume: &VolumeInfo) -> bool {
        use std::os::windows::ffi::OsStrExt;

        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
        use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

        let root: Vec<u16> = volume
            .mount_point
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        // SAFETY: `root` is NUL-terminated.
        let fixed = unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED;
        // S9: a fixed drive (NTFS, FAT32 and exFAT alike) whose Recycle Bin answers...
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            i64Size: 0,
            i64NumItems: 0,
        };
        // SAFETY: `root` is NUL-terminated and `info` is a correctly sized, initialised struct.
        let answers = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) } == 0;
        // ...and that isn't set to "remove files immediately": then the Shell deletes for good
        // and reports success. A drive without a volume GUID can't be asked: no Trash.
        fixed && answers && bin_policy(volume).is_some_and(|policy| !policy.nuke)
    }

    fn trash_item(
        &self,
        path: &Path,
        volume: &VolumeInfo,
    ) -> Result<Option<TrashLocation>, TrashError> {
        // An item over the bin's size limit is deleted for good, too.
        let policy = bin_policy(volume).ok_or(TrashError::NoTrash)?;
        if !policy.keeps(crate::trash::tree_size(path)) {
            return Err(TrashError::NoTrash);
        }
        let before = crate_trash::ids()?;
        trash::delete(path).map_err(crate_trash::convert)?;
        // In the Recycle Bin now: not finding the entry is "unknown", not a failure.
        Ok(
            crate_trash::find_new(&before, path).map(|item| TrashLocation::Id {
                id: item.id.to_string_lossy().into_owned(),
            }),
        )
    }

    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        let TrashLocation::Id { id } = item else {
            return Err(TrashError::Unsupported);
        };
        // Not `trash::os_limited::restore_all`: it checks that the target is free and then lets
        // the Shell move, which replaces a file that appeared in between (ADR-0002 §9). The ID
        // is the item's `$R` file; moving that with MoveFileExW (no replace) is atomic.
        super::recycle_bin::restore(Path::new(id), to)
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            i64Size: 0,
            i64NumItems: 0,
        };
        // SAFETY: a null root asks for all drives; `info` is a correctly sized struct.
        let status = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
        if status != 0 {
            return Err(std::io::Error::from_raw_os_error(status).into());
        }
        Ok(TrashUsage::Available {
            bytes: u64::try_from(info.i64Size).unwrap_or(0),
            items: u64::try_from(info.i64NumItems).unwrap_or(0),
        })
    }
}

/// What the Recycle Bin of `volume` does with an item, from the registry.
#[cfg(windows)]
fn bin_policy(volume: &VolumeInfo) -> Option<super::recycle_bin::BinPolicy> {
    super::recycle_bin::guid_of(&volume.id.0).map(super::recycle_bin::read_policy)
}
