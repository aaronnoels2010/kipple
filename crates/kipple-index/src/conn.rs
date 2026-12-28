// SPDX-License-Identifier: GPL-3.0-or-later
//! What index.db and state.db share when they open.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;

/// What a WAL file keeps on the disk once its content is in the database.
const WAL_KEPT: i64 = 64 * 1024 * 1024;

/// Waits for other connections' transactions (first, so even the pragmas after it wait), then
/// switches to WAL. Each database sets its own `synchronous` after this.
pub fn open_wal(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_secs(30))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // One very large change must not leave its WAL file at that size.
    conn.pragma_update(None, "journal_size_limit", WAL_KEPT)
}

/// The file next to `path` whose name is `path`'s with `suffix` appended (`state.db` + `-wal`).
pub fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{name}{suffix}"))
}
