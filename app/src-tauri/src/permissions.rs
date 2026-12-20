// SPDX-License-Identifier: GPL-3.0-or-later
//! The permissions guide of onboarding (K-8.1): what the OS's privacy features allow Kipple
//! (the `Permissions` port), and a way to the right page of the OS settings. The webview names
//! a page; Rust holds the fixed list of URLs, so it can't open anything else (ADR-0007).

use kipple_platform::{NativePermissions, PermissionStatus, Permissions, PortError};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::ipc::Coded;

/// What the OS allows now. `None`: unknown, or not a feature of this OS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Type)]
pub struct PermissionsView {
    /// macOS Full Disk Access: only needed to show how much the Trash holds.
    pub full_disk_access: Option<bool>,
    /// Windows Controlled Folder Access in block mode: it may stop Kipple changing files in
    /// protected folders until the user allows Kipple.
    pub controlled_folder_access: Option<bool>,
}

impl From<PermissionStatus> for PermissionsView {
    fn from(status: PermissionStatus) -> Self {
        Self {
            full_disk_access: status.full_disk_access,
            controlled_folder_access: status.controlled_folder_access,
        }
    }
}

/// A page of the OS settings the guide can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SettingsPane {
    /// macOS: Privacy & Security → Files and Folders (the folder prompts' answers).
    FilesAndFolders,
    /// macOS: Privacy & Security → Full Disk Access.
    FullDiskAccess,
    /// Windows Security → Virus & threat protection (Ransomware protection is on that page).
    ControlledFolderAccess,
}

/// The URL that opens `pane` on `os` (`std::env::consts::OS`), if that OS has it.
fn pane_url(pane: SettingsPane, os: &str) -> Option<&'static str> {
    match (pane, os) {
        (SettingsPane::FilesAndFolders, "macos") => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders")
        }
        (SettingsPane::FullDiskAccess, "macos") => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
        }
        (SettingsPane::ControlledFolderAccess, "windows") => Some("windowsdefender://threat/"),
        _ => None,
    }
}

fn status(home: std::path::PathBuf) -> PermissionsView {
    match NativePermissions::new(home).status() {
        Ok(status) => status.into(),
        Err(PortError::Unsupported) => PermissionsView::default(),
        Err(e) => {
            tracing::warn!(error = %e, "couldn't read the permission status");
            PermissionsView::default()
        }
    }
}

/// What the OS's privacy features allow Kipple now. Never shows an OS prompt.
#[tauri::command]
#[specta::specta]
pub async fn permissions_status(app: AppHandle) -> Result<PermissionsView, Coded> {
    let home = app
        .path()
        .home_dir()
        .map_err(|_| Coded::new("permissions_unavailable"))?;
    tauri::async_runtime::spawn_blocking(move || status(home))
        .await
        .map_err(|_| Coded::new("permissions_unavailable"))
}

/// Opens a page of the OS settings, so the user can grant what the guide explains.
#[tauri::command]
#[specta::specta]
pub async fn permissions_open_settings(app: AppHandle, pane: SettingsPane) -> Result<(), Coded> {
    let url = pane_url(pane, std::env::consts::OS)
        .ok_or_else(|| Coded::new("permissions_pane_unsupported"))?;
    app.opener().open_url(url, None::<&str>).map_err(|e| {
        tracing::warn!(error = %e, "couldn't open the OS settings");
        Coded::new("permissions_open_failed")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_os_opens_only_its_own_pages() {
        use SettingsPane::*;
        let opens = |os| {
            [FilesAndFolders, FullDiskAccess, ControlledFolderAccess]
                .into_iter()
                .filter(|&pane| pane_url(pane, os).is_some())
                .collect::<Vec<_>>()
        };
        assert_eq!(opens("macos"), [FilesAndFolders, FullDiskAccess]);
        assert_eq!(opens("windows"), [ControlledFolderAccess]);
        assert!(opens("linux").is_empty());
        assert!(
            pane_url(FullDiskAccess, "macos")
                .unwrap()
                .starts_with("x-apple.systempreferences:")
        );
    }

    #[test]
    fn the_status_reports_only_this_os_features() {
        let dir = tempfile::tempdir().unwrap();
        let view = status(dir.path().to_path_buf());
        assert_eq!(view.full_disk_access, None, "no ~/.Trash: unknown");
        if !cfg!(windows) {
            assert_eq!(view.controlled_folder_access, None);
        }
    }
}
