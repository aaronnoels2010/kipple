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
    /// Where the macOS Trash is (`~/.Trash`).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    home: PathBuf,
}

#[cfg(target_os = "macos")]
impl TrashBackend for NativeBackend {
    fn volume_has_trash(&self, volume: &VolumeInfo) -> bool {
        // S9: the volume is local and writable (the guard checked), and the system can name a
        // Trash folder for it, creating `<volume>/.Trashes/<uid>` like Finder does.
        super::macos_trash::has_trash_folder(&volume.mount_point)
    }

    fn trash_item(&self, path: &Path) -> Result<Option<TrashLocation>, TrashError> {
        let location = super::macos_trash::trash_item(path)?;
        Ok(Some(TrashLocation::Path { path: location }))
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
        match std::fs::read_dir(self.home.join(".Trash")) {
            Ok(_) => Ok(crate::trash::folder_usage(&self.home.join(".Trash")).into()),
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
    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::path::Path;

    use super::TrashError;

    pub(super) fn ids() -> Result<HashSet<OsString>, TrashError> {
        Ok(trash::os_limited::list()
            .map_err(convert)?
            .into_iter()
            .map(|item| item.id)
            .collect())
    }

    /// The item that appeared for `path` since `before`, if exactly one did.
    pub(super) fn find_new(
        before: &HashSet<OsString>,
        path: &Path,
    ) -> Result<Option<trash::TrashItem>, TrashError> {
        // The crate canonicalises the folder, so compare against that.
        let wanted = path
            .parent()
            .and_then(|p| std::fs::canonicalize(p).ok())
            .zip(path.file_name())
            .map(|(parent, name)| kipple_core::paths::child(&parent, name));
        let mut found = trash::os_limited::list()
            .map_err(convert)?
            .into_iter()
            .filter(|item| !before.contains(&item.id))
            .filter(|item| {
                wanted
                    .as_deref()
                    .is_some_and(|w| same_path(&item.original_path(), w))
            });
        let first = found.next();
        // Two candidates: can't tell which is ours, so say nothing rather than guess.
        Ok(if found.next().is_some() { None } else { first })
    }

    fn same_path(a: &Path, b: &Path) -> bool {
        if cfg!(windows) {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        } else {
            a == b
        }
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

    fn trash_item(&self, path: &Path) -> Result<Option<TrashLocation>, TrashError> {
        let before = crate_trash::ids()?;
        trash::delete(path).map_err(crate_trash::convert)?;
        Ok(
            crate_trash::find_new(&before, path)?.map(|item| TrashLocation::Path {
                // `id` is the item's `.trashinfo` file.
                path: PathBuf::from(item.id),
            }),
        )
    }

    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        let TrashLocation::Path { path: info } = item else {
            return Err(TrashError::Unsupported);
        };
        let file = trashed_file(info).ok_or(TrashError::GoneFromTrash)?;
        // The crate's own restore checks that the target is free and then renames: another
        // process could slip in between. The no-overwrite rename has no such gap.
        crate::fsops::rename_no_replace(&file, to).map_err(|e| restore_error(e, &file))?;
        match std::fs::remove_file(info) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        let (mut bytes, mut items) = (0, 0);
        for folder in trash::os_limited::trash_folders()
            .map_err(|_| std::io::Error::other("the trash folders can't be listed"))?
        {
            let (b, i) = crate::trash::folder_usage(&folder.join("files"));
            (bytes, items) = (bytes + b, items + i);
        }
        Ok(TrashUsage::Available { bytes, items })
    }
}

/// `<trash>/info/<name>.trashinfo` → `<trash>/files/<name>`, if that exists.
#[cfg(target_os = "linux")]
fn trashed_file(info: &Path) -> Option<PathBuf> {
    let name = info.file_name()?.to_str()?.strip_suffix(".trashinfo")?;
    let file = info.parent()?.parent()?.join("files").join(name);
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
        // S9: a fixed drive (NTFS, FAT32 and exFAT alike) whose Recycle Bin answers.
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            i64Size: 0,
            i64NumItems: 0,
        };
        // SAFETY: `root` is NUL-terminated and `info` is a correctly sized, initialised struct.
        fixed && unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) } == 0
    }

    fn trash_item(&self, path: &Path) -> Result<Option<TrashLocation>, TrashError> {
        let before = crate_trash::ids()?;
        trash::delete(path).map_err(crate_trash::convert)?;
        Ok(
            crate_trash::find_new(&before, path)?.map(|item| TrashLocation::Id {
                id: item.id.to_string_lossy().into_owned(),
            }),
        )
    }

    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        let TrashLocation::Id { id } = item else {
            return Err(TrashError::Unsupported);
        };
        let wanted = std::ffi::OsString::from(id);
        let found = trash::os_limited::list()
            .map_err(crate_trash::convert)?
            .into_iter()
            .find(|candidate| candidate.id == wanted)
            .ok_or(TrashError::GoneFromTrash)?;
        // The Recycle Bin restores to the original place only. The crate checks that nothing is
        // there and the Shell's restore never replaces (FOF_NO_UI), but a Restore to another
        // place isn't possible: report it instead of putting the file somewhere unexpected.
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        if lower(&found.original_path()) != lower(to) {
            return Err(TrashError::Unsupported);
        }
        trash::os_limited::restore_all([found]).map_err(crate_trash::convert)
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
