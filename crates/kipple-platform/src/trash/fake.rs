// SPDX-License-Identifier: GPL-3.0-or-later
//! A Trash for tests (the `fakes` feature): a folder on the real disk instead of the OS Trash.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kipple_core::location::TrashSupport;

use super::{GuardedTrash, TrashBackend, TrashError, TrashLocation, TrashUsage, folder_usage};
use crate::{Os, PortResult, VolumeInfo, Volumes};

/// A Trash for tests: a folder on the real disk. Trashing moves the file into it under a unique
/// name (which keeps its file ID, like the real ones) and restoring moves it back with the same
/// no-overwrite primitive. It reads the volumes' `caps.trash` like the real adapters do:
/// `Yes` has a Trash, anything else doesn't.
#[derive(Debug)]
pub struct FakeBackend {
    dir: PathBuf,
    state: Mutex<FakeState>,
}

#[derive(Debug, Default)]
struct FakeState {
    next: u64,
    /// Every path `trash_item` was called with, in order: tests assert on what reached the OS.
    trashed: Vec<PathBuf>,
    /// Make the next `trash_item` report success but leave the location unknown.
    forget_location: bool,
}

impl FakeBackend {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            state: Mutex::new(FakeState::default()),
        }
    }

    /// The paths that reached the "OS" for trashing.
    pub fn trashed(&self) -> Vec<PathBuf> {
        self.state.lock().expect("fake trash").trashed.clone()
    }

    /// The next `trash_item` moves the file but can't say where (`Ok(None)`).
    pub fn forget_next_location(&self) {
        self.state.lock().expect("fake trash").forget_location = true;
    }
}

#[allow(clippy::disallowed_methods)] // the fake's "Trash" is a real folder in a temp dir
impl TrashBackend for FakeBackend {
    fn volume_has_trash(&self, volume: &VolumeInfo) -> bool {
        volume.caps.trash == TrashSupport::Yes
    }

    fn trash_item(
        &self,
        path: &Path,
        _volume: &VolumeInfo,
    ) -> Result<Option<TrashLocation>, TrashError> {
        let (number, forget) = {
            let mut state = self.state.lock().expect("fake trash");
            state.trashed.push(path.to_owned());
            state.next += 1;
            (state.next, std::mem::take(&mut state.forget_location))
        };
        std::fs::create_dir_all(&self.dir)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let target = self.dir.join(format!("{number}-{name}"));
        crate::fsops::rename_no_replace(path, &target)?;
        Ok((!forget).then_some(TrashLocation::Path { path: target }))
    }

    fn restore_item(&self, item: &TrashLocation, to: &Path) -> Result<(), TrashError> {
        let TrashLocation::Path { path } = item else {
            return Err(TrashError::Unsupported);
        };
        crate::fsops::rename_no_replace(path, to).map_err(|error| {
            // The source is gone: the user emptied the Trash. A missing target folder is the
            // same error kind, so tell them apart by the source.
            if error.kind() == io::ErrorKind::NotFound && !path.exists() {
                TrashError::GoneFromTrash
            } else {
                error.into()
            }
        })
    }

    fn usage(&self) -> PortResult<TrashUsage> {
        Ok(folder_usage(&self.dir).into())
    }
}

/// A [`GuardedTrash`] over the [`FakeBackend`].
pub type FakeTrash = GuardedTrash<FakeBackend>;

impl FakeTrash {
    /// A fake Trash in `dir`, for files on `volumes`, following `os`'s rules.
    pub fn in_dir(dir: PathBuf, volumes: Arc<dyn Volumes>, os: Os) -> Self {
        Self::new(FakeBackend::new(dir), volumes, os)
    }
}
