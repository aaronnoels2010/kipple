// SPDX-License-Identifier: GPL-3.0-or-later
//! The file operations the Executor performs, behind one trait (ADR-0002, ADR-0005).
//!
//! **Every Move, Rename and Restore uses an atomic "fail if the target exists" call**, never
//! `std::fs::rename`, which silently replaces an existing file (spike S1, ADR-0002 §9):
//! - macOS: `renamex_np(RENAME_EXCL)`, falling back to `NSFileManager moveItemAtURL:toURL:` on
//!   `ENOTSUP` (ExFAT),
//! - Linux: `renameat2(RENAME_NOREPLACE)`, falling back, for file systems without it, to a hard
//!   link (atomic: `EEXIST`) and unlink, and for those without links to an existence check,
//! - Windows: `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`.
//!
//! A target that exists is [`io::ErrorKind::AlreadyExists`]: the Executor turns it into a
//! conflict and never resolves it silently.
//!
//! This is one of the few modules allowed to change files (the Executor's own adapter): see the
//! allowlist in ARCHITECTURE §8.
#![allow(clippy::disallowed_methods)]

use std::io;
use std::path::Path;

use crate::DirEntry;

/// What the Executor does to the file system. The real adapter is [`NativeFileOps`]; the
/// Executor's tests wrap it to inject faults.
pub trait FileOps: Send + Sync {
    /// What is at `path` (a link is reported, not followed): the same facts a directory listing
    /// gives for it. `NotFound` if nothing is there.
    fn stat(&self, path: &Path) -> io::Result<DirEntry>;
    /// Moves `from` to `to`, a full path. Fails with `AlreadyExists` and changes nothing if
    /// `to` exists. Within one volume.
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Makes one folder (its parent must exist). `AlreadyExists` if something is there.
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    /// Removes a folder if it is empty; fails (and changes nothing) if it is not.
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()>;
    /// Deletes for good, without the Trash; a folder with everything in it. Only for the user's
    /// explicit, per-batch consent (ADR-0002 §5). Never follows a link, and refuses a folder
    /// that is another drive or has one mounted in it, or that holds something `keep` names
    /// (`PermissionDenied`). It looks at everything before it removes anything; a removal that
    /// fails halfway keeps what is left.
    fn remove_permanently(&self, path: &Path, keep: &dyn Fn(&Path) -> bool) -> io::Result<()>;
    /// Makes the changes to the entries of the folder `dir` durable (a rename, create or remove
    /// is a change to a folder, and the file system may hold it in memory for a while). The
    /// Executor calls it for the folders an operation changed, before the operation counts as
    /// done in the journal: after a power loss the journal must not say done for a rename the
    /// disk lost. Nothing to do on Windows: NTFS journals its metadata, and a folder handle
    /// can't be flushed (`FlushFileBuffers` needs write access to a file).
    fn sync_dir(&self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct NativeFileOps;

impl FileOps for NativeFileOps {
    fn stat(&self, path: &Path) -> io::Result<DirEntry> {
        stat(path)
    }

    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        rename_no_replace(from, to)
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir(path)
    }

    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_dir(path)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            // std's `sync_all` is `F_FULLFSYNC` on macOS (the drive's cache, too) and `fsync`
            // elsewhere.
            std::fs::File::open(dir)?.sync_all()
        }
        #[cfg(windows)]
        {
            let _ = dir;
            Ok(())
        }
    }

    fn remove_permanently(&self, path: &Path, keep: &dyn Fn(&Path) -> bool) -> io::Result<()> {
        // Doesn't follow a link: removing one removes the link, not what it points to.
        let meta = std::fs::symlink_metadata(path)?;
        if meta.is_dir() {
            // The volume of the folder it is in: a mounted drive's own root is refused, too.
            let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
            check_tree(path, volume_of(&std::fs::metadata(parent)?), keep)?;
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
    }
}

/// The device a file is on. Windows mounts are reparse points, which neither `check_tree` nor
/// `remove_dir_all` enters, so there is nothing to compare there.
#[cfg(unix)]
fn volume_of(meta: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(meta)
}

#[cfg(windows)]
fn volume_of(_: &std::fs::Metadata) -> u64 {
    0
}

/// An error if `dir` or a folder in it is on another volume, if it holds something to `keep`, or
/// if a folder can't be read to know. Doesn't follow links.
fn check_tree(dir: &Path, volume: u64, keep: &dyn Fn(&Path) -> bool) -> io::Result<()> {
    if volume_of(&std::fs::symlink_metadata(dir)?) != volume {
        return Err(io::ErrorKind::CrossesDevices.into());
    }
    // A bind mount has the device of the folder it shows: only the mount table tells.
    #[cfg(target_os = "linux")]
    if crate::os::has_mount(&std::fs::canonicalize(dir)?)? {
        return Err(io::ErrorKind::CrossesDevices.into());
    }
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if keep(&path) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if entry.file_type()?.is_dir() {
                if volume_of(&entry.metadata()?) != volume {
                    return Err(io::ErrorKind::CrossesDevices.into());
                }
                pending.push(path);
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn stat(path: &Path) -> io::Result<DirEntry> {
    use std::os::unix::fs::MetadataExt;

    use kipple_core::identity::FileId;
    use kipple_core::time::Timestamp;

    use crate::EntryKind;

    let meta = std::fs::symlink_metadata(path)?;
    let time = |secs: i64, nanos: i64| Timestamp(secs.saturating_mul(1_000_000_000) + nanos);
    let file_type = meta.file_type();
    Ok(DirEntry {
        name: path.file_name().unwrap_or_default().to_owned(),
        kind: if file_type.is_symlink() {
            EntryKind::Symlink
        } else if file_type.is_dir() {
            EntryKind::Dir
        } else if file_type.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        },
        size: if meta.is_dir() { 0 } else { meta.size() },
        modified: time(meta.mtime(), meta.mtime_nsec()),
        changed: Some(time(meta.ctime(), meta.ctime_nsec())),
        created: meta.created().ok().map(Timestamp::from_system_time),
        file_id: Some(FileId(u128::from(meta.ino()))),
        hidden: false,
        placeholder: false,
        mount_point: false,
    })
}

/// One handle and three queries (see `os::stat_path`). If the filesystem refuses them (some
/// network redirectors), the listing of the folder is the fallback: slower, same facts.
#[cfg(windows)]
fn stat(path: &Path) -> io::Result<DirEntry> {
    use crate::{Directories, NativeDirectories, PortError};

    // The verbatim form the Win32 calls here use takes `..` and `.` literally; Win32 and std
    // resolve them in the text for an ordinary path, and so must this.
    let path = &without_dots(path);
    match crate::os::stat_path(path) {
        Ok(entry) => return Ok(entry),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::NotFound));
    };
    let entries = match NativeDirectories.list(parent) {
        Ok(entries) => entries,
        Err(PortError::Io(e)) => return Err(e),
        Err(PortError::Unsupported) => return Err(io::Error::from(io::ErrorKind::Unsupported)),
    };
    entries
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
}

/// `path` with `.` removed and `..` applied to the component before it, in the text (links are
/// not looked at: this is what Win32 does to an ordinary path). A `..` at the root stays at it.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn without_dots(path: &Path) -> std::path::PathBuf {
    use std::path::Component;

    let mut out = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                // Only a real folder name is popped, never the root or prefix.
                let pops = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if pops {
                    out.pop();
                } else if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The no-overwrite move of the OS this runs on.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    return macos_rename_excl(from, to);
    #[cfg(target_os = "linux")]
    return linux_rename_noreplace(from, to);
    #[cfg(windows)]
    return windows_move_no_replace(from, to);
}

#[cfg(unix)]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

#[cfg(target_os = "macos")]
fn macos_rename_excl(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::{c_char, c_int, c_uint};

    unsafe extern "C" {
        /// `renamex_np` (<stdio.h>): rename with flags.
        fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    }
    // Fail with EEXIST instead of replacing.
    const RENAME_EXCL: c_uint = 0x0000_0004;

    let (f, t) = (c_path(from)?, c_path(to)?);
    // SAFETY: both pointers are valid NUL-terminated C strings for the duration of the call.
    if unsafe { renamex_np(f.as_ptr(), t.as_ptr(), RENAME_EXCL) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // ExFAT doesn't implement RENAME_EXCL and says so even when the target is free. The
    // NSFileManager move refuses to replace as well (S1, scenario j).
    if error.raw_os_error() == Some(libc::ENOTSUP) {
        return crate::os::macos_trash::move_item(from, to);
    }
    Err(error)
}

#[cfg(target_os = "linux")]
fn linux_rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // <linux/fs.h>: fail with EEXIST instead of replacing.
    const RENAME_NOREPLACE: libc::c_uint = 1;

    let (f, t) = (c_path(from)?, c_path(to)?);
    // SAFETY: both pointers are valid NUL-terminated C strings for the duration of the call;
    // AT_FDCWD makes them ordinary paths.
    let status = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            RENAME_NOREPLACE,
        )
    };
    if status == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // EINVAL: the file system doesn't know the flag (vfat, exFAT, some FUSE). ENOSYS: a kernel
    // older than 3.15. EOPNOTSUPP: some network file systems.
    match error.raw_os_error() {
        Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => {
            rename_no_replace_fallback(from, to)
        }
        _ => Err(error),
    }
}

/// For file systems without a native no-replace rename. A file is hard-linked to the new name
/// (which fails with `EEXIST`, atomically) and then unlinked from the old one. A folder, or a
/// file system with no hard links (FAT), is checked for the target first and then renamed: not
/// atomic, so another process creating the target in between would lose its file. That window
/// is the best these file systems allow.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn rename_no_replace_fallback(from: &Path, to: &Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(from)?.is_dir() {
        match std::fs::hard_link(from, to) {
            // A file can't be in two places: the old name goes now. If that fails, the new link
            // is undone, so the net effect of a failure is none.
            Ok(()) => {
                return std::fs::remove_file(from).inspect_err(|_| {
                    let _ = std::fs::remove_file(to);
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
            // No hard links here (or a link to a link): use the checked rename below.
            Err(_) => {}
        }
    }
    match std::fs::symlink_metadata(to) {
        Ok(_) => Err(io::Error::from(io::ErrorKind::AlreadyExists)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::rename(from, to),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn windows_move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let (f, t) = (crate::os::verbatim(from), crate::os::verbatim(to));
    // SAFETY: both are NUL-terminated wide strings. Flag 0 is the point: without
    // MOVEFILE_REPLACE_EXISTING the call fails (ERROR_ALREADY_EXISTS / ERROR_FILE_EXISTS)
    // when the target exists.
    if unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests;
