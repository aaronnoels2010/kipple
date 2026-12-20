// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows Recycle Bin, as far as Kipple relies on it (K-4.6): what its settings say about a
//! drive, and how to put an item back without the Shell (which can replace a file).
//!
//! The decisions are plain functions so they are tested on every OS; only the registry reads
//! are Windows code.
#![allow(clippy::disallowed_methods)]
#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::io;
use std::path::{Path, PathBuf};

use crate::fsops::rename_no_replace;
use crate::trash::TrashError;

/// What the registry says about one scope (a drive, or all drives). `None`: not set there.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BinSettings {
    /// `NukeOnDelete`: non-zero means "Don't move files to the Recycle Bin. Remove files
    /// immediately when deleted". The Shell then deletes for good and reports success.
    pub nuke_on_delete: Option<u32>,
    /// `MaxCapacity`, in MiB. An item larger than this is deleted for good, too.
    pub max_capacity_mib: Option<u32>,
}

/// What a drive's Recycle Bin will do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BinPolicy {
    /// Deleting here is permanent.
    pub nuke: bool,
    /// The largest item the bin keeps, if the settings say.
    pub max_bytes: Option<u64>,
}

/// The drive's own settings win; what it leaves out comes from the global ones.
pub(crate) fn policy(drive: BinSettings, global: BinSettings) -> BinPolicy {
    BinPolicy {
        nuke: drive.nuke_on_delete.or(global.nuke_on_delete).unwrap_or(0) != 0,
        max_bytes: drive
            .max_capacity_mib
            .or(global.max_capacity_mib)
            .map(|mib| u64::from(mib) * 1024 * 1024),
    }
}

impl BinPolicy {
    /// Whether an item of `size` bytes really goes to the bin.
    pub(crate) fn keeps(&self, size: u64) -> bool {
        !self.nuke && self.max_bytes.is_none_or(|max| size <= max)
    }
}

/// The `$R<id><ext>` file (the content) and the `$I<id><ext>` record (the original path) of an
/// item in a Recycle Bin, from either of them. The Shell's own ID for an item is the `$R` path.
pub(crate) fn pair_of(item: &Path) -> Option<(PathBuf, PathBuf)> {
    let name = item.file_name()?.to_str()?;
    let rest = name
        .strip_prefix("$R")
        .or_else(|| name.strip_prefix("$I"))?;
    let parent = item.parent()?;
    Some((
        parent.join(format!("$R{rest}")),
        parent.join(format!("$I{rest}")),
    ))
}

/// The original path in an item's `$I` record, as UTF-16 without the closing NUL. Version 1
/// (Windows Vista to 8.1) has room for 260 characters; version 2 (Windows 10 on) says how many
/// it has. Both start with the version, the size and the deletion time (8 bytes each).
pub(crate) fn original_path(record: &[u8]) -> Option<Vec<u16>> {
    let version = u64::from_le_bytes(record.get(..8)?.try_into().ok()?);
    let text = match version {
        1 => record.get(24..)?,
        2 => {
            let chars = u32::from_le_bytes(record.get(24..28)?.try_into().ok()?);
            let end = usize::try_from(chars)
                .ok()?
                .checked_mul(2)?
                .checked_add(28)?;
            record.get(28..end)?
        }
        _ => return None,
    };
    let (pairs, _) = text.as_chunks::<2>();
    let units: Vec<u16> = pairs
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&unit| unit != 0)
        .collect();
    (!units.is_empty()).then_some(units)
}

/// Where the item with Shell ID `item` (its `$R` path) was before it was recycled, from its `$I`
/// record. Not the `trash` crate's `original_path()`: its name follows Explorer's "Hide
/// extensions for known file types" (on by default), so `a.txt` comes back as `a`.
#[cfg(windows)]
pub(crate) fn original_path_of(item: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let (_, record) = pair_of(item)?;
    let units = original_path(&std::fs::read(record).ok()?)?;
    Some(std::ffi::OsString::from_wide(&units).into())
}

/// Puts the item back at `to` with a no-overwrite move of its `$R` file (ADR-0002 §9), then
/// removes its `$I` record. The Shell's own restore is not used: it checks that `to` is free
/// and then replaces whatever appeared since.
///
/// If the record can't be removed the file is still restored: the item is back, the leftover
/// only makes the bin list an item that has no content.
pub(crate) fn restore(item: &Path, to: &Path) -> Result<(), TrashError> {
    let (content, record) = pair_of(item).ok_or(TrashError::Unsupported)?;
    rename_no_replace(&content, to).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound && std::fs::symlink_metadata(&content).is_err() {
            TrashError::GoneFromTrash
        } else {
            error.into()
        }
    })?;
    // Best effort, by design: the restore itself has happened.
    let _ = std::fs::remove_file(record);
    Ok(())
}

/// The settings of the drive with volume GUID `guid` (`{...}`) and the global ones.
#[cfg(windows)]
pub(crate) fn read_policy(guid: &str) -> BinPolicy {
    const BIN: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket";
    let read = |subkey: &str| BinSettings {
        nuke_on_delete: dword(subkey, "NukeOnDelete"),
        max_capacity_mib: dword(subkey, "MaxCapacity"),
    };
    policy(read(&format!(r"{BIN}\Volume\{guid}")), read(BIN))
}

#[cfg(windows)]
fn dword(subkey: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (subkey, name) = (wide(subkey), wide(name));
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: both names are NUL-terminated; `value` has `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            std::ptr::from_mut(&mut value).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(value)
}

/// `{GUID}` from a volume ID like `\\?\Volume{GUID}\`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn guid_of(volume_id: &str) -> Option<&str> {
    let start = volume_id.find('{')?;
    let end = volume_id.rfind('}')?;
    (end > start).then(|| &volume_id[start..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(nuke: Option<u32>, max: Option<u32>) -> BinSettings {
        BinSettings {
            nuke_on_delete: nuke,
            max_capacity_mib: max,
        }
    }

    #[test]
    fn nuke_on_delete_on_the_drive_means_no_trash() {
        let p = policy(set(Some(1), None), set(Some(0), None));
        assert!(p.nuke && !p.keeps(1));
    }

    #[test]
    fn the_drive_can_switch_the_global_nuke_off_and_on() {
        assert!(!policy(set(Some(0), None), set(Some(1), None)).nuke);
        assert!(policy(BinSettings::default(), set(Some(1), None)).nuke);
        assert!(!policy(BinSettings::default(), BinSettings::default()).nuke);
    }

    #[test]
    fn an_item_over_the_limit_is_not_kept() {
        let p = policy(set(None, Some(10)), BinSettings::default());
        assert!(p.keeps(10 * 1024 * 1024));
        assert!(!p.keeps(10 * 1024 * 1024 + 1));
        assert!(
            policy(BinSettings::default(), set(None, Some(1)))
                .max_bytes
                .is_some()
        );
    }

    #[test]
    fn pairs_come_from_either_file_of_an_item() {
        let dir = Path::new("bin");
        let (r, i) = pair_of(&dir.join("$RABC123.txt")).unwrap();
        assert_eq!(r, dir.join("$RABC123.txt"));
        assert_eq!(i, dir.join("$IABC123.txt"));
        assert_eq!(pair_of(&dir.join("$IABC123.txt")).unwrap().0, r);
        assert!(pair_of(&dir.join("report.txt")).is_none());
    }

    /// A `$I` record of `version` for `path`, as the Shell writes it.
    fn record(version: u64, path: &str) -> Vec<u8> {
        let mut units: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut bytes = version.to_le_bytes().to_vec();
        bytes.extend(1234u64.to_le_bytes()); // size
        bytes.extend(0x01d9_0000_0000_0000u64.to_le_bytes()); // deletion time
        if version == 2 {
            bytes.extend(u32::try_from(units.len()).unwrap().to_le_bytes());
        } else {
            units.resize(260, 0);
        }
        bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        bytes
    }

    #[test]
    fn the_record_names_the_original_path_extension_and_all() {
        let path = r"C:\Users\zoe\Downloads\rapport été.txt";
        let want: Vec<u16> = path.encode_utf16().collect();
        assert_eq!(original_path(&record(2, path)), Some(want.clone()));
        assert_eq!(original_path(&record(1, path)), Some(want));
    }

    #[test]
    fn a_record_that_is_cut_short_or_unknown_names_nothing() {
        let full = record(2, r"C:\a.txt");
        assert_eq!(original_path(&full[..full.len() - 4]), None);
        assert_eq!(original_path(&full[..20]), None);
        assert_eq!(original_path(&record(3, r"C:\a.txt")), None);
        assert_eq!(original_path(&record(2, "")), None);
    }

    #[test]
    fn guid_is_cut_from_the_volume_id() {
        assert_eq!(guid_of(r"\\?\Volume{1234-ab}\"), Some("{1234-ab}"));
        assert_eq!(guid_of("serial:0000:Z:\\"), None);
    }

    fn bin() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path().join("$RXYZ.txt");
        let i = tmp.path().join("$IXYZ.txt");
        std::fs::write(&r, "content").unwrap();
        std::fs::write(&i, "record").unwrap();
        (tmp, r, i)
    }

    #[test]
    fn restore_moves_the_content_and_removes_the_record() {
        let (tmp, r, i) = bin();
        let to = tmp.path().join("back.txt");
        restore(&r, &to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "content");
        assert!(!r.exists() && !i.exists());
    }

    #[test]
    fn restore_never_replaces_a_file_that_is_there() {
        let (tmp, r, i) = bin();
        let to = tmp.path().join("back.txt");
        std::fs::write(&to, "newer").unwrap();
        assert!(matches!(restore(&r, &to), Err(TrashError::Exists)));
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "newer");
        assert!(r.exists() && i.exists(), "nothing changed");
    }

    #[test]
    fn restore_of_an_emptied_bin_item_says_so() {
        let (tmp, r, _) = bin();
        std::fs::remove_file(&r).unwrap();
        let result = restore(&r, &tmp.path().join("back.txt"));
        assert!(matches!(result, Err(TrashError::GoneFromTrash)));
    }

    #[test]
    fn restore_of_something_that_is_no_bin_item_is_unsupported() {
        let tmp = tempfile::tempdir().unwrap();
        let result = restore(&tmp.path().join("plain.txt"), &tmp.path().join("to"));
        assert!(matches!(result, Err(TrashError::Unsupported)));
    }
}
