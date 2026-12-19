// SPDX-License-Identifier: GPL-3.0-or-later
//! `rename.preview` (K-6.2): the I/O around the pure rename engine. It groups the items by
//! folder, asks the platform which volume each folder is on (name rules, case, normalisation) and
//! lists each folder so a new name can be checked against what is already there, then hands all
//! of it to [`kipple_core::rename::rename`].
//!
//! It reads; it never changes a file. The plan (`plans.rename`, K-4.4) is built from the same
//! rows by [`kipple_core::rename::operations`].

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use kipple_core::item::ItemKind;
use kipple_core::rename::{FolderContext, RenameContext, RenameItem, RenameOutcome, Step, rename};
use kipple_core::time::Timestamp;
use kipple_platform::{Directories, Os, Volumes};

use crate::validator::VolumeView;

/// One item to rename, as the index knows it. `path` is its full path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewItem {
    pub path: PathBuf,
    pub kind: ItemKind,
    pub created: Option<Timestamp>,
    pub modified: Option<Timestamp>,
    /// When the photo was taken (EXIF).
    pub taken: Option<Timestamp>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A folder can't be listed, so what is in it can't be checked: no preview rather than a
    /// wrong one.
    #[error("cannot list {0}")]
    FolderUnreadable(PathBuf),
    /// An item whose path has no folder or no name (a root).
    #[error("item without a folder")]
    NoFolder,
}

/// What the preview asks the platform.
#[derive(Clone, Copy)]
pub struct Ports<'a> {
    pub volumes: &'a dyn Volumes,
    pub directories: &'a dyn Directories,
    pub os: Os,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports")
            .field("os", &self.os)
            .finish_non_exhaustive()
    }
}

/// The new names `steps` give `items`, with what stops each one. One row per item, in order.
pub fn preview(
    items: &[PreviewItem],
    steps: &[Step],
    ports: Ports<'_>,
    utc_offset_secs: i32,
) -> Result<RenameOutcome, Error> {
    let mut folder_of: HashMap<PathBuf, usize> = HashMap::new();
    let mut folders: Vec<FolderContext> = Vec::new();
    let mut batch: Vec<RenameItem> = Vec::with_capacity(items.len());
    for item in items {
        let (Some(parent), Some(name)) = (item.path.parent(), item.path.file_name()) else {
            return Err(Error::NoFolder);
        };
        let folder = match folder_of.get(parent) {
            Some(&index) => index,
            None => {
                folders.push(folder_context(parent.to_path_buf(), ports)?);
                folder_of.insert(parent.to_path_buf(), folders.len() - 1);
                folders.len() - 1
            }
        };
        batch.push(RenameItem {
            name: name.to_string_lossy().into_owned(),
            kind: item.kind,
            folder,
            created: item.created,
            modified: item.modified,
            taken: item.taken,
        });
    }
    let context = RenameContext {
        folders,
        utc_offset_secs,
    };
    Ok(rename(&batch, steps, &context))
}

fn folder_context(path: PathBuf, ports: Ports<'_>) -> Result<FolderContext, Error> {
    let view = ports.volumes.volume_of(&path).map_or_else(
        |_| VolumeView::unknown(),
        |v| VolumeView::from_volume(&v, ports.os),
    );
    let entries = ports
        .directories
        .list(&path)
        .map_err(|_| Error::FolderUnreadable(path.clone()))?;
    // Names the batch sees are lossy text (that is all an item carries), so the folder's are too:
    // an item must find its own old name among them.
    let siblings = entries
        .into_iter()
        .map(|e| OsString::from(e.name.to_string_lossy().into_owned()))
        .collect();
    Ok(FolderContext {
        path,
        rules: view.rules,
        case_sensitive: view.case_sensitive,
        normalises: view.normalises,
        siblings,
    })
}

#[cfg(test)]
mod tests;
