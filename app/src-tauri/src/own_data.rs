// SPDX-License-Identifier: GPL-3.0-or-later
//! Kipple's own folders (settings, index, journal, caches, logs) and "Remove all Kipple data"
//! (K-8.2): the `.dmg`, AppImage and portable `.exe` have no uninstaller, so the app does it.
//! Only these folders are ever deleted, never a user file, and a folder that could hold anything
//! else (the home folder or a parent of it, a drive root) is refused.

use std::path::{Component, Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::own_files::remove_own_dir;

/// What the UI sends to confirm the removal. The UI also makes the user type a word; this is
/// the part the backend checks, so a call without that step can't remove anything.
pub const REMOVE_ALL_CONFIRMATION: &str = "remove-all-kipple-data";

/// Where Kipple keeps its own files.
#[derive(Debug, Clone)]
pub struct OwnDirs {
    /// Holds `config/settings.json`.
    pub config: PathBuf,
    /// Holds index.db, state.db, locations.json and the log key.
    pub data: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub home: PathBuf,
    pub portable: bool,
}

impl OwnDirs {
    pub fn from_app(app: &AppHandle) -> Option<Self> {
        let paths = app.path();
        Some(Self {
            config: paths.app_config_dir().ok()?,
            data: paths.app_data_dir().ok()?,
            cache: paths.app_cache_dir().ok()?,
            logs: paths.app_log_dir().ok()?,
            home: paths.home_dir().ok()?,
            portable: crate::portable::is_portable(app),
        })
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("config").join("settings.json")
    }

    pub fn key_file(&self) -> PathBuf {
        self.data.join("redaction.key")
    }

    fn all(&self) -> [&Path; 4] {
        [&self.config, &self.data, &self.cache, &self.logs]
    }
}

/// Can `dir` be deleted as a whole? Not if it is, or contains, the home folder, or is a root.
/// The home folder is compared without regard to case too (macOS and Windows ignore it), and a
/// `..` could lead anywhere.
fn is_safe_to_remove(dir: &Path, home: &Path) -> bool {
    dir.is_absolute()
        && dir.file_name().is_some()
        && !dir.components().any(|c| c == Component::ParentDir)
        && dir.components().count() >= 3
        && !home.starts_with(dir)
        && !kipple_core::paths::is_within(dir, home, false)
}

/// Deletes Kipple's folders. Each unsafe one is left alone; the result says how many couldn't be
/// removed (unsafe, or still locked by the OS).
pub fn remove_all(dirs: &OwnDirs) -> Result<(), usize> {
    let mut failed = 0;
    for dir in dirs.all() {
        if !is_safe_to_remove(dir, &dirs.home) {
            tracing::error!("refusing to remove a folder that isn't clearly Kipple's own");
            failed += 1;
        } else if let Err(e) = remove_own_dir(dir) {
            tracing::warn!(error = %e, "couldn't remove one of Kipple's folders");
            failed += 1;
        }
    }
    if failed == 0 { Ok(()) } else { Err(failed) }
}

/// Lets go of every file Kipple holds open in its own folders: Windows can't delete a file that
/// is open. Scans stop first (they write to the index); logging stops last.
fn release_handles(app: &AppHandle) {
    if let Some(scans) = app.try_state::<crate::scans::Scans>() {
        scans.cancel(None);
        scans.wait(std::time::Duration::from_secs(5));
    }
    if let Some(browse) = app.try_state::<crate::items::Browse>() {
        browse.close();
    }
    if let Some(preview) = app.try_state::<crate::preview::PreviewState>() {
        preview.release_index();
    }
    if let Some(locations) = app.try_state::<crate::locations::LocationsState>() {
        locations.release_index();
    }
    crate::logging::close();
}

/// The removal in order, with the parts that touch the app passed in: nothing is touched unless
/// the confirmation is the right one.
fn remove_data(
    dirs: &OwnDirs,
    confirmation: &str,
    release: impl FnOnce(),
    disable_login: impl FnOnce(),
) -> Result<(), Coded> {
    if confirmation != REMOVE_ALL_CONFIRMATION {
        return Err(Coded::new("data_remove_not_confirmed"));
    }
    release();
    // The OS login entry is Kipple's own too.
    disable_login();
    remove_all(dirs).map_err(|_| Coded::new("data_remove_incomplete"))
}

/// Removes everything Kipple stores, then restarts it: with no files, it starts like new.
#[tauri::command]
#[specta::specta]
pub async fn data_remove_all(app: AppHandle, confirmation: String) -> Result<(), Coded> {
    let dirs = OwnDirs::from_app(&app).ok_or_else(|| Coded::new("data_remove_failed"))?;
    let worker = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        remove_data(
            &dirs,
            &confirmation,
            || release_handles(&worker),
            || {
                let _ = tauri_plugin_autostart::ManagerExt::autolaunch(&worker).disable();
            },
        )
    })
    .await
    .map_err(|_| Coded::new("data_remove_failed"))??;
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(root: &Path) -> OwnDirs {
        OwnDirs {
            config: root.join("config/kipple"),
            data: root.join("data/kipple"),
            cache: root.join("cache/kipple"),
            logs: root.join("logs/kipple"),
            home: root.join("home/zoe"),
            portable: false,
        }
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }

    #[test]
    fn removes_kipples_folders_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        for file in [
            d.config.join("config/settings.json"),
            d.data.join("index.db"),
            d.data.join("state.db"),
            d.cache.join("thumbs/a.png"),
            d.logs.join("kipple.log"),
            // User files and a neighbour's folder.
            d.home.join("Documents/report.pdf"),
            root.path().join("config/other-app/settings.json"),
        ] {
            touch(&file);
        }
        remove_all(&d).unwrap();
        for gone in [&d.config, &d.data, &d.cache, &d.logs] {
            assert!(!gone.exists());
        }
        assert!(d.home.join("Documents/report.pdf").exists());
        assert!(root.path().join("config/other-app/settings.json").exists());
    }

    #[test]
    fn folders_that_were_never_created_are_fine() {
        let root = tempfile::tempdir().unwrap();
        remove_all(&dirs(root.path())).unwrap();
    }

    #[test]
    fn refuses_the_home_folder_a_parent_of_it_and_a_root() {
        // A root of the OS the tests run on: `/Users` has no drive on Windows, so isn't absolute.
        let root = PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" });
        let home = root.join("Users").join("zoe");
        assert!(!is_safe_to_remove(&home, &home));
        assert!(!is_safe_to_remove(&root.join("Users"), &home));
        assert!(!is_safe_to_remove(&root.join("USERS").join("Zoe"), &home));
        assert!(!is_safe_to_remove(&root, &home));
        assert!(!is_safe_to_remove(Path::new("relative/kipple"), &home));
        assert!(!is_safe_to_remove(&home.join("kipple").join(".."), &home));
        assert!(is_safe_to_remove(
            &home
                .join("Library")
                .join("Application Support")
                .join("kipple"),
            &home
        ));
    }

    #[test]
    fn a_misconfigured_folder_is_left_alone_and_counted() {
        let root = tempfile::tempdir().unwrap();
        let mut d = dirs(root.path());
        touch(&d.home.join("Documents/report.pdf"));
        d.cache = d.home.clone(); // would delete the user's files
        assert_eq!(remove_all(&d), Err(1));
        assert!(d.home.join("Documents/report.pdf").exists());
        assert!(!d.data.exists());
    }

    #[test]
    fn a_wrong_confirmation_touches_nothing() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        touch(&d.data.join("index.db"));
        let calls = std::cell::Cell::new(0);
        for word in ["", "remove", "REMOVE-ALL-KIPPLE-DATA"] {
            let err = remove_data(
                &d,
                word,
                || calls.set(calls.get() + 1),
                || calls.set(calls.get() + 1),
            )
            .unwrap_err();
            assert_eq!(err.code, "data_remove_not_confirmed");
        }
        assert_eq!(calls.get(), 0);
        assert!(d.data.join("index.db").exists());
    }

    #[test]
    fn handles_are_released_and_the_login_entry_removed_before_the_folders_go() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        touch(&d.data.join("index.db"));
        let log = std::cell::RefCell::new(Vec::new());
        let data = d.data.clone();
        remove_data(
            &d,
            REMOVE_ALL_CONFIRMATION,
            || log.borrow_mut().push(("release", data.exists())),
            || log.borrow_mut().push(("login", data.exists())),
        )
        .unwrap();
        assert_eq!(*log.borrow(), [("release", true), ("login", true)]);
        assert!(!d.data.exists());
    }

    #[test]
    fn folders_that_could_not_be_removed_are_an_error_not_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let mut d = dirs(root.path());
        d.cache = d.home.clone();
        let err = remove_data(&d, REMOVE_ALL_CONFIRMATION, || {}, || {}).unwrap_err();
        assert_eq!(err.code, "data_remove_incomplete");
    }
}
