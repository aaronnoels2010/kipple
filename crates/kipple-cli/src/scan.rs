// SPDX-License-Identifier: GPL-3.0-or-later
//! `scan`: one folder into an index, the way the app adds and scans a Location.

use std::path::Path;
use std::time::SystemTime;

use kipple_core::location::{Location, LocationId, LocationKind};
use kipple_core::time::Timestamp;
use kipple_engine::locations::{AddError, Ports, new_location};
use kipple_engine::scan::{ScanOptions, ScanPorts, ScanSummary, scan, walker_threads};
use kipple_index::IndexDb;
use kipple_platform::{
    NativeDirectories, NativeSyncRoots, NativeVolumes, Os, PortError, ProtectedPaths, Volumes,
    never_download_placeholders, system_drive,
};

use crate::CliError;

/// Scans `dir` into the index at `index` (a throwaway one when `None`). The folder goes through
/// the checks a Location the user adds goes through (protected folders, nesting), with one gap:
/// the CLI doesn't know the app's own folders (Tauri resolves them), so it doesn't refuse them,
/// and `--index` may name the app's live `index.db`. Scanning the same folder into the same
/// index again is a rescan.
pub fn scan_dir(dir: &Path, index: Option<&Path>) -> Result<ScanSummary, CliError> {
    // The scanner never opens files, but make sure nothing downloads a cloud file either.
    match never_download_placeholders() {
        Ok(()) | Err(PortError::Unsupported) => {}
        Err(e) => return Err(e.into()),
    }
    let home = std::env::home_dir().ok_or(CliError::NoHome)?;
    let protected = ProtectedPaths::for_os(Os::current(), &home, &system_drive(), &[]);
    let volumes = NativeVolumes::new(home.clone());
    let sync_roots = NativeSyncRoots::new(home);

    // Kept alive until the scan is done: dropping it removes the throwaway index.
    let mut throwaway = None;
    let index_path = match index {
        Some(path) => path.to_path_buf(),
        None => throwaway
            .insert(tempfile::tempdir()?)
            .path()
            .join("index.db"),
    };
    let mut db = IndexDb::open_for_scan(&index_path)?;

    let now = Timestamp::from_system_time(SystemTime::now());
    let ports = Ports {
        volumes: &volumes,
        sync_roots: &sync_roots,
        protected: &protected,
    };
    let location = location_for(dir, &mut db, &ports, now)?;
    run_scan(&location, &mut db, &volumes, &protected, now)
}

/// One scan of `location` with the walker the app would use for its kind of storage.
pub(crate) fn run_scan(
    location: &Location,
    index: &mut IndexDb,
    volumes: &dyn Volumes,
    protected: &ProtectedPaths,
    now: Timestamp,
) -> Result<ScanSummary, CliError> {
    let ports = ScanPorts {
        directories: &NativeDirectories,
        volumes,
        protected,
    };
    let options = ScanOptions {
        threads: walker_threads(location.caps.storage),
        exclusions: Default::default(),
    };
    Ok(scan(location, index, &ports, &options, &(), now)?)
}

/// The Location `index` already has for `dir`, or a new one added to it.
fn location_for(
    dir: &Path,
    index: &mut IndexDb,
    ports: &Ports,
    now: Timestamp,
) -> Result<Location, CliError> {
    let existing = index.locations()?;
    let id = LocationId(existing.iter().map(|l| l.id.0).max().unwrap_or(0) + 1);
    match new_location(dir, LocationKind::Custom, id, &existing, ports, now) {
        Ok(location) => {
            index.put_location(&location)?;
            Ok(location)
        }
        Err(AddError::AlreadyAdded(id)) => Ok(existing
            .into_iter()
            .find(|l| l.id == id)
            .expect("new_location only names existing Locations")),
        Err(e) => Err(e.into()),
    }
}
