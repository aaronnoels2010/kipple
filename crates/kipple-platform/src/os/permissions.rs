// SPDX-License-Identifier: GPL-3.0-or-later
//! The `Permissions` port (ARCHITECTURE §8): what the OS's privacy features let Kipple do, for
//! the onboarding permissions guide. Reads settings only; it never triggers an OS prompt.

use std::path::PathBuf;

#[cfg(any(target_os = "macos", windows))]
use crate::PermissionStatus;
use crate::{Permissions, PortResult};

#[derive(Debug)]
pub struct NativePermissions {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    home: PathBuf,
}

impl NativePermissions {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }
}

impl Permissions for NativePermissions {
    #[cfg(target_os = "macos")]
    fn status(&self) -> PortResult<PermissionStatus> {
        // The same check as the Trash usage (S1, scenario g): TCC keeps `~/.Trash` from apps
        // without Full Disk Access. Listing it never shows a prompt.
        let full_disk_access = match std::fs::read_dir(self.home.join(".Trash")) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Some(false),
            Err(_) => None,
        };
        Ok(PermissionStatus {
            full_disk_access,
            controlled_folder_access: None,
        })
    }

    #[cfg(windows)]
    fn status(&self) -> PortResult<PermissionStatus> {
        const KEY: &str = r"SOFTWARE\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access";
        const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access";
        const VALUE: &str = "EnableControlledFolderAccess";
        Ok(PermissionStatus {
            full_disk_access: None,
            controlled_folder_access: controlled_folder_access(
                machine_dword(POLICY, VALUE),
                machine_dword(KEY, VALUE),
            ),
        })
    }

    #[cfg(target_os = "linux")]
    fn status(&self) -> PortResult<crate::PermissionStatus> {
        Err(crate::PortError::Unsupported)
    }
}

/// Whether Controlled Folder Access blocks apps it doesn't trust from changing files. A Group
/// Policy value wins over the Windows Security one. `1` blocks; `0` (off), `2` (audit only),
/// `3` and `4` (disk sectors only) let file changes through.
#[cfg_attr(not(windows), allow(dead_code))]
fn controlled_folder_access(policy: Option<u32>, setting: Option<u32>) -> Option<bool> {
    policy.or(setting).map(|mode| mode == 1)
}

/// A DWORD under `HKEY_LOCAL_MACHINE`, if it can be read.
#[cfg(windows)]
fn machine_dword(subkey: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
    };

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (subkey, name) = (wide(subkey), wide(name));
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: both names are NUL-terminated; `value` has `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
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

#[cfg(test)]
mod tests {
    use super::controlled_folder_access;

    #[test]
    fn only_block_mode_counts_and_a_policy_wins() {
        assert_eq!(controlled_folder_access(None, None), None);
        assert_eq!(controlled_folder_access(None, Some(1)), Some(true));
        for mode in [0, 2, 3, 4] {
            assert_eq!(controlled_folder_access(None, Some(mode)), Some(false));
        }
        assert_eq!(controlled_folder_access(Some(0), Some(1)), Some(false));
        assert_eq!(controlled_folder_access(Some(1), Some(0)), Some(true));
    }
}
