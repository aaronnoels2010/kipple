// SPDX-License-Identifier: GPL-3.0-or-later
//! macOS Trash through `NSFileManager`, the approach spike S1 proved: `trashItemAtURL:
//! resultingItemURL:` hands back where the item went (the Trash renames clashing names, so it
//! can't be guessed), and restores work without Full Disk Access. Spike S9 supplied the
//! "does this volume have a Trash" probe.
//!
//! Errors keep the `NSError` code and never its description, which names the file.
#![allow(clippy::disallowed_methods)]

use std::io;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_foundation::{NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSURL};

/// The URL of `path`, from its bytes: a name that isn't Unicode must not be changed on the way
/// (a lossy string would trash or move some other file).
fn url(path: &Path) -> io::Result<Retained<NSURL>> {
    let is_dir = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
    let url = if is_dir {
        NSURL::from_directory_path(path)
    } else {
        NSURL::from_file_path(path)
    };
    url.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

/// `NSFileWriteFileExistsError`, `NSFileNoSuchFileError`, `NSFileReadNoSuchFileError`,
/// `NSFileWriteNoPermissionError`, `NSFileReadNoPermissionError`, `NSFileWriteOutOfSpaceError`.
fn io_error(code: isize) -> io::Error {
    match code {
        516 => io::Error::from(io::ErrorKind::AlreadyExists),
        4 | 260 => io::Error::from(io::ErrorKind::NotFound),
        513 | 257 => io::Error::from(io::ErrorKind::PermissionDenied),
        640 => io::Error::from_raw_os_error(libc::ENOSPC),
        code => io::Error::other(format!("NSError {code}")),
    }
}

/// Moves `path` to the Trash and returns where the item is now. `Ok(None)`: the move worked but
/// the system gave no usable location, so the item is in the Trash and can't be found again.
pub(crate) fn trash_item(path: &Path) -> io::Result<Option<PathBuf>> {
    let manager = NSFileManager::defaultManager();
    let mut resulting: Option<Retained<NSURL>> = None;
    let source = url(path)?;
    let outcome = manager.trashItemAtURL_resultingItemURL_error(&source, Some(&mut resulting));
    outcome.map_err(|e| io_error(e.code()))?;
    Ok(resulting.and_then(|u| u.to_file_path()))
}

/// A move that refuses to replace an existing item (`AlreadyExists`): the fallback of
/// `renamex_np(RENAME_EXCL)` on file systems without it (ExFAT).
pub(crate) fn move_item(from: &Path, to: &Path) -> io::Result<()> {
    let manager = NSFileManager::defaultManager();
    let (source, target) = (url(from)?, url(to)?);
    let outcome = manager.moveItemAtURL_toURL_error(&source, &target);
    outcome.map_err(|e| io_error(e.code()))
}

/// Whether the system can give a Trash folder for items on the volume that holds `dir`.
/// `create: YES` makes `<volume>/.Trashes/<uid>` where it is missing, like Finder does: with
/// `create: NO` an external drive reads as "unsupported" until the first time something is
/// trashed there (S9).
pub(crate) fn has_trash_folder(dir: &Path) -> bool {
    let manager = NSFileManager::defaultManager();
    let Ok(dir_url) = url(dir) else {
        return false;
    };
    let found = manager.URLForDirectory_inDomain_appropriateForURL_create_error(
        NSSearchPathDirectory::TrashDirectory,
        NSSearchPathDomainMask::UserDomainMask,
        Some(&dir_url),
        true,
    );
    found.is_ok()
}
