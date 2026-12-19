// SPDX-License-Identifier: GPL-3.0-or-later
//! The state.db schema (ARCHITECTURE §6.2) as an ordered list of migrations.
//!
//! state.db is precious (ADR-0003): unlike index.db it is never dropped and rebuilt. A change to
//! the schema is a new [`Migration`] at the end of [`MIGRATIONS`]; an existing one is never edited
//! once released. Migrations only go forward, and the file is backed up before one runs.

/// One step of the schema's history: the SQL that takes version `version - 1` to `version`.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i32,
    pub sql: &'static str,
}

/// Every migration, in order, numbered from 1 with no gaps. Stored in `PRAGMA user_version`.
pub static MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: V1,
}];

/// The schema version of this build: the last migration's.
pub const STATE_SCHEMA_VERSION: i32 = 1;

/// The first schema. Times are nanoseconds since the epoch (like index.db), paths are BLOBs
/// (`path_bytes`, lossless), and a file ID is its 16 bytes, big-endian.
///
/// The `CHECK` lists are the stable codes of `kipple-core` (`PlanKind`, `PlanStatus`, `OpKind`)
/// and of `batch.status` (ARCHITECTURE §6.2): a database can never hold a code this build
/// doesn't know. A new code is a new migration, which is the point of forward-only history.
/// A test keeps the lists and the core enums equal. The journal's own status codes are left
/// open, because the Executor (K-4.5) and Recovery (K-4.7) are the ones to settle them.
const V1: &str = r#"
-- Short-lived: a plan lives until it is applied, discarded or expired.
CREATE TABLE plan (
  id           TEXT    PRIMARY KEY,
  kind         TEXT    NOT NULL CHECK (kind IN
                 ('manual', 'cleanup', 'rename', 'move', 'tidy', 'rule', 'undo', 'retry')),
  created_at   INTEGER NOT NULL,
  expires_at   INTEGER NOT NULL,
  ops_json     TEXT    NOT NULL,
  issues_json  TEXT    NOT NULL,
  validated_at INTEGER,
  status       TEXT    NOT NULL CHECK (status IN ('open', 'applied', 'discarded', 'expired'))
);
CREATE INDEX plan_status_expiry ON plan (status, expires_at);

-- The journal: batches and their entries are never deleted by accident, so nothing cascades.
-- `plan_id` is no foreign key: plans are pruned, the history they produced stays.
CREATE TABLE batch (
  id                  INTEGER PRIMARY KEY AUTOINCREMENT,
  plan_id             TEXT,
  source_kind         TEXT    NOT NULL CHECK (source_kind IN
                        ('manual', 'cleanup', 'rename', 'move', 'tidy', 'rule', 'undo', 'retry')),
  source_ref          TEXT,
  status              TEXT    NOT NULL CHECK (status IN
                        ('running', 'completed', 'partial', 'interrupted', 'rolled_back')),
  created_at          INTEGER NOT NULL,
  started_at          INTEGER,
  finished_at         INTEGER,
  op_count            INTEGER NOT NULL,
  bytes               INTEGER NOT NULL,
  summary_code        TEXT,
  summary_params_json TEXT
);
CREATE INDEX batch_created ON batch (created_at);
-- Startup looks for batches that are still `running`.
CREATE INDEX batch_unfinished ON batch (status) WHERE status IN ('running', 'interrupted');

CREATE TABLE journal_entry (
  id                INTEGER PRIMARY KEY AUTOINCREMENT,
  batch_id          INTEGER NOT NULL REFERENCES batch (id),
  seq               INTEGER NOT NULL,   -- the operation's index in the plan
  op_kind           TEXT    NOT NULL CHECK (op_kind IN
                      ('move', 'rename', 'trash', 'create_dir', 'remove_empty_dir')),
  step              TEXT    NOT NULL DEFAULT '',  -- a sub-step of a multi-step operation; '' if it has none
  src_path          BLOB,
  dst_path          BLOB,
  tmp_path          BLOB,
  status            TEXT    NOT NULL,
  identity_json     TEXT,               -- volume_id + file_id (+ path)
  content_json      TEXT,               -- size + mtime + ctime (+ hash when relevant)
  undo_json         TEXT,               -- e.g. the trash location of the item
  error_code        TEXT,
  error_params_json TEXT,
  updated_at        INTEGER NOT NULL,
  UNIQUE (batch_id, seq, step)
);

-- User decisions that survive rescans and moves: they follow `(volume_id, file_id)`, with the
-- path as fallback (ARCHITECTURE §6.2, "Identity across moves").
CREATE TABLE mark (
  id          INTEGER PRIMARY KEY,
  kind        TEXT    NOT NULL,
  scope       TEXT    NOT NULL,
  path        BLOB,
  file_id     BLOB,
  volume_id   TEXT,
  detector_id TEXT,
  rule_id     TEXT,
  created_at  INTEGER NOT NULL
);
CREATE INDEX mark_identity ON mark (volume_id, file_id) WHERE file_id IS NOT NULL;
CREATE INDEX mark_path ON mark (path) WHERE path IS NOT NULL;

CREATE TABLE tag (
  id    INTEGER PRIMARY KEY,
  name  TEXT    NOT NULL UNIQUE COLLATE NOCASE,
  color TEXT
);
CREATE TABLE item_tag (
  tag_id    INTEGER NOT NULL REFERENCES tag (id) ON DELETE CASCADE,
  path      BLOB,
  file_id   BLOB,
  volume_id TEXT
);
CREATE UNIQUE INDEX item_tag_identity ON item_tag (tag_id, volume_id, file_id) WHERE file_id IS NOT NULL;
CREATE UNIQUE INDEX item_tag_path ON item_tag (tag_id, path) WHERE file_id IS NULL;
CREATE INDEX item_tag_by_file ON item_tag (volume_id, file_id) WHERE file_id IS NOT NULL;

CREATE TABLE stat_daily (
  day             TEXT    PRIMARY KEY,   -- 'YYYY-MM-DD', the user's local day
  bytes_reclaimed INTEGER NOT NULL DEFAULT 0,
  files_trashed   INTEGER NOT NULL DEFAULT 0,
  files_moved     INTEGER NOT NULL DEFAULT 0,
  files_renamed   INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

CREATE TABLE location_size_daily (
  day         TEXT    NOT NULL,
  location_id INTEGER NOT NULL,
  bytes       INTEGER NOT NULL,
  files       INTEGER NOT NULL,
  PRIMARY KEY (day, location_id)
) WITHOUT ROWID;
"#;
