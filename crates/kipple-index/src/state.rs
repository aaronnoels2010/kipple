// SPDX-License-Identifier: GPL-3.0-or-later
//! `state.db`: the precious store (ADR-0003): plans, the journal, marks, tags and statistics.
//!
//! WAL with **`synchronous=FULL`**, so the write-ahead commit of a batch survives a power cut
//! (ADR-0002). The schema only moves forward: each [`Migration`] runs in its own transaction, and
//! the whole file is copied (`state.db.v<N>.bak`, made durable, never replacing an earlier backup)
//! before the first one runs. A file written by a
//! newer Kipple is refused and left alone: an older build must never guess at a schema it
//! doesn't know.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior};

use crate::conn::{open_wal, sibling};
use crate::state_schema::MIGRATIONS;
pub use crate::state_schema::{Migration, STATE_SCHEMA_VERSION};

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    /// The file was written by a newer Kipple. Nothing was changed.
    #[error("state.db is at schema version {found}, but this build only knows version {known}")]
    NewerSchema { found: i32, known: i32 },
    /// The copy before a migration failed, so no migration ran.
    #[error("couldn't back up state.db before migrating: {0}")]
    Backup(String),
    /// A migration failed and was rolled back: the database is as it was (see the backup).
    #[error("migration to schema version {version} failed: {source}")]
    Migration {
        version: i32,
        #[source]
        source: rusqlite::Error,
    },
    /// The migration list is not numbered 1, 2, 3… (a bug in Kipple, caught by a test).
    #[error("the migrations are not numbered 1..n in order")]
    BadMigrations,
}

#[derive(Debug)]
pub struct StateDb {
    conn: Connection,
}

/// Where the copy taken before leaving schema `version` goes: next to the database. If that name
/// is taken (an earlier attempt that failed later), the copy gets `.2`, `.3`… after it: a backup
/// is never replaced.
pub fn backup_path(db: &Path, version: i32) -> PathBuf {
    sibling(db, &format!(".v{version}.bak"))
}

fn backup_path_nth(db: &Path, version: i32, n: u32) -> PathBuf {
    match n {
        1 => backup_path(db, version),
        _ => sibling(db, &format!(".v{version}.bak.{n}")),
    }
}

impl StateDb {
    /// Opens (or creates) state.db at `path`, migrating it to this build's schema.
    pub fn open(path: &Path) -> Result<Self, StateError> {
        Self::open_with(path, MIGRATIONS)
    }

    /// Like [`StateDb::open`], with a given migration history (for tests).
    pub fn open_with(path: &Path, migrations: &[Migration]) -> Result<Self, StateError> {
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path), migrations)
    }

    pub fn open_in_memory() -> Result<Self, StateError> {
        Self::init(Connection::open_in_memory()?, None, MIGRATIONS)
    }

    fn init(
        mut conn: Connection,
        path: Option<&Path>,
        migrations: &[Migration],
    ) -> Result<Self, StateError> {
        if !migrations
            .iter()
            .zip(1..)
            .all(|(migration, n)| migration.version == n)
        {
            return Err(StateError::BadMigrations);
        }
        open_wal(&conn)?;
        // The point of this file: a commit is on disk when it returns.
        conn.pragma_update(None, "synchronous", "FULL")?;
        migrate(&mut conn, path, migrations)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(Self { conn })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub fn schema_version(&self) -> Result<i32, StateError> {
        Ok(user_version(&self.conn)?)
    }
}

fn user_version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

fn migrate(
    conn: &mut Connection,
    path: Option<&Path>,
    migrations: &[Migration],
) -> Result<(), StateError> {
    let current = user_version(conn)?;
    let latest = migrations.last().map_or(0, |m| m.version);
    if current > latest {
        return Err(StateError::NewerSchema {
            found: current,
            known: latest,
        });
    }
    if current == latest {
        return Ok(());
    }
    // Nothing worth keeping in a database that was only just created.
    let has_content: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name NOT LIKE 'sqlite_%')",
        [],
        |r| r.get(0),
    )?;
    if let (Some(path), true) = (path, has_content) {
        back_up(conn, path, current)?;
    }
    for migration in migrations.iter().filter(|m| m.version > current) {
        apply(conn, migration).map_err(|source| StateError::Migration {
            version: migration.version,
            source,
        })?;
    }
    Ok(())
}

/// One migration, atomically: if any statement fails, none of it stays.
fn apply(conn: &mut Connection, migration: &Migration) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another process may have migrated while this one waited for the write lock.
    if user_version(&tx)? >= migration.version {
        return Ok(());
    }
    tx.execute_batch(migration.sql)?;
    tx.pragma_update(None, "user_version", migration.version)?;
    tx.commit()
}

/// A consistent copy of the database (WAL included) at [`backup_path`]. It is written under a
/// temporary name, flushed to disk, and only then given its final name (and the folder is flushed
/// too), so neither a crash while copying nor a power cut after the migration can leave a
/// truncated "backup", and an earlier backup is never replaced.
// Kipple's own data file, not a user file: ADR-0002's Executor rule covers managed locations.
#[allow(clippy::disallowed_methods)]
fn back_up(conn: &Connection, path: &Path, from: i32) -> Result<(), StateError> {
    let temp = sibling(path, ".bak.tmp");
    let fail = |e: &dyn std::fmt::Display| StateError::Backup(e.to_string());
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(fail(&e)),
    }
    let target = temp
        .to_str()
        .ok_or_else(|| fail(&"the path isn't Unicode"))?;
    conn.execute("VACUUM INTO ?1", [target])
        .map_err(|e| fail(&e))?;
    // Write access: on Windows, sync_all is FlushFileBuffers, which a read-only handle may not call.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&temp)
        .and_then(|file| file.sync_all())
        .map_err(|e| fail(&e))?;
    let free = (1..)
        .map(|n| backup_path_nth(path, from, n))
        .find(|candidate| !candidate.exists())
        .unwrap_or_else(|| backup_path(path, from));
    std::fs::rename(&temp, free).map_err(|e| fail(&e))?;
    sync_folder(path.parent().unwrap_or(Path::new(".")));
    Ok(())
}

/// Flushes a folder's entries (a new file name) to disk. Windows can't open a folder like a file;
/// NTFS journals the rename itself.
fn sync_folder(dir: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests;
