// SPDX-License-Identifier: GPL-3.0-or-later
//! The OS file dialogs, opened by Rust (ADR-0007: a picked path never passes through the
//! webview). One dialog at a time for the whole app: a second request while one is open (a
//! double click) gets `Ok(None)`, like a cancel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

/// What the user is asked to pick.
pub enum Pick {
    Folder,
    /// A file with one of these extensions.
    File(&'static [&'static str]),
    /// A place to save, with a suggested name.
    Save {
        name: &'static str,
        extensions: &'static [&'static str],
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum PickError {
    /// The dialog task failed.
    Failed,
    /// The OS answered with something that isn't a path.
    NotAPath,
}

/// Opens the dialog off the async runtime's threads (it blocks until the user answers). `None`
/// if they cancelled, or a dialog is already open.
pub async fn pick(app: &AppHandle, what: Pick) -> Result<Option<PathBuf>, PickError> {
    if DIALOG_OPEN.swap(true, Ordering::SeqCst) {
        return Ok(None);
    }
    let window = app.get_webview_window(crate::MAIN_WINDOW);
    let picker = app.clone();
    let answer = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = picker.dialog().file();
        if let Some(window) = &window {
            dialog = dialog.set_parent(window);
        }
        match what {
            Pick::Folder => dialog.blocking_pick_folder(),
            Pick::File(extensions) => dialog.add_filter("Kipple", extensions).blocking_pick_file(),
            Pick::Save { name, extensions } => dialog
                .add_filter("Kipple", extensions)
                .set_file_name(name)
                .blocking_save_file(),
        }
    })
    .await;
    DIALOG_OPEN.store(false, Ordering::SeqCst);
    match answer.map_err(|_| PickError::Failed)? {
        None => Ok(None),
        Some(path) => path.into_path().map(Some).map_err(|_| PickError::NotAPath),
    }
}
