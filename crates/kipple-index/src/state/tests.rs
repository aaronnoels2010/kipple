// SPDX-License-Identifier: GPL-3.0-or-later

// Test fixtures plant stale backup files in a temp dir; they never touch user files.
#![allow(clippy::disallowed_methods)]

use std::path::Path;

use kipple_core::plan::{OpKind, PlanKind, PlanStatus};
use rusqlite::{Connection, params};

use super::*;

fn db_in(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("state.db")
}

fn columns(db: &StateDb, table: &str) -> Vec<String> {
    let mut stmt = db
        .conn()
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn strings(db: &StateDb, sql: &str) -> Vec<String> {
    let mut stmt = db.conn().prepare(sql).unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn the_schema_matches_architecture_6_2() {
    let db = StateDb::open_in_memory().unwrap();
    #[rustfmt::skip]
    let expected: &[(&str, &[&str])] = &[
        ("plan", &["id", "kind", "created_at", "expires_at", "ops_json", "issues_json", "validated_at", "status"]),
        ("batch", &["id", "plan_id", "source_kind", "source_ref", "status", "created_at", "started_at",
                    "finished_at", "op_count", "bytes", "summary_code", "summary_params_json"]),
        ("journal_entry", &["id", "batch_id", "seq", "op_kind", "step", "src_path", "dst_path", "tmp_path",
                            "status", "identity_json", "content_json", "undo_json", "error_code",
                            "error_params_json", "updated_at"]),
        ("mark", &["id", "kind", "scope", "path", "file_id", "volume_id", "detector_id", "rule_id", "created_at"]),
        ("tag", &["id", "name", "color"]),
        ("item_tag", &["tag_id", "path", "file_id", "volume_id"]),
        ("stat_daily", &["day", "bytes_reclaimed", "files_trashed", "files_moved", "files_renamed"]),
        ("location_size_daily", &["day", "location_id", "bytes", "files"]),
    ];
    for (table, want) in expected {
        assert_eq!(columns(&db, table), *want, "{table}");
    }
    let tables = strings(
        &db,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    );
    let mut names: Vec<_> = expected.iter().map(|(t, _)| t.to_string()).collect();
    names.sort();
    assert_eq!(tables, names, "no table beyond ARCHITECTURE §6.2");
    assert_eq!(db.schema_version().unwrap(), STATE_SCHEMA_VERSION);
}

#[test]
fn a_file_database_is_wal_with_synchronous_full_and_foreign_keys() {
    let dir = tempfile::tempdir().unwrap();
    let db = StateDb::open(&db_in(&dir)).unwrap();
    let pragma = |name: &str| -> String {
        db.conn()
            .query_row(&format!("PRAGMA {name}"), [], |r| {
                r.get::<_, rusqlite::types::Value>(0).map(|v| match v {
                    rusqlite::types::Value::Integer(i) => i.to_string(),
                    rusqlite::types::Value::Text(t) => t,
                    other => format!("{other:?}"),
                })
            })
            .unwrap()
    };
    assert_eq!(pragma("synchronous"), "2", "2 is FULL");
    assert_eq!(pragma("journal_mode"), "wal");
    assert_eq!(pragma("foreign_keys"), "1");
}

#[test]
fn a_fresh_database_is_not_backed_up_and_reopening_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop(StateDb::open(&path).unwrap());
    let db = StateDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), STATE_SCHEMA_VERSION);
    assert!(!backup_path(&path, 0).exists(), "nothing worth keeping");
    assert!(!backup_path(&path, 1).exists());
    assert!(!sibling(&path, ".bak.tmp").exists());
}

#[test]
fn the_real_history_is_numbered_in_order_and_ends_at_this_version() {
    for (migration, n) in MIGRATIONS.iter().zip(1..) {
        assert_eq!(migration.version, n);
    }
    assert_eq!(MIGRATIONS.last().unwrap().version, STATE_SCHEMA_VERSION);
}

const M1: Migration = Migration {
    version: 1,
    sql: "CREATE TABLE note (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
};
const M2: Migration = Migration {
    version: 2,
    sql: "ALTER TABLE note ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
          UPDATE note SET pinned = 1 WHERE body LIKE '!%';",
};
const M3: Migration = Migration {
    version: 3,
    sql: "CREATE TABLE tag_note (note_id INTEGER NOT NULL REFERENCES note (id), tag TEXT NOT NULL);
          INSERT INTO tag_note SELECT id, 'old' FROM note;",
};

fn notes(db: &StateDb) -> Vec<String> {
    strings(db, "SELECT body FROM note ORDER BY id")
}

#[test]
fn an_older_database_is_backed_up_and_then_migrated_with_its_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    {
        let db = StateDb::open_with(&path, &[M1]).unwrap();
        db.conn()
            .execute_batch("INSERT INTO note (body) VALUES ('one'), ('!two');")
            .unwrap();
        // No checkpoint: the rows are still in the WAL file when the backup is taken.
    }
    let db = StateDb::open_with(&path, &[M1, M2, M3]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 3);
    assert_eq!(notes(&db), ["one", "!two"]);
    assert_eq!(
        strings(&db, "SELECT CAST(pinned AS TEXT) FROM note ORDER BY id"),
        ["0", "1"]
    );
    assert_eq!(strings(&db, "SELECT tag FROM tag_note"), ["old", "old"]);

    // The backup is the database as it was: version 1, the rows, none of the new schema.
    let backup = backup_path(&path, 1);
    let old = Connection::open(&backup).unwrap();
    let version: i32 = old
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let rows: i64 = old
        .query_row("SELECT count(*) FROM note", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    assert!(old.prepare("SELECT pinned FROM note").is_err());
    assert!(!sibling(&path, ".bak.tmp").exists());
}

#[test]
fn a_migration_that_fails_changes_nothing_and_the_backup_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop({
        let db = StateDb::open_with(&path, &[M1, M2]).unwrap();
        db.conn()
            .execute("INSERT INTO note (body) VALUES ('keep')", [])
            .unwrap();
        db
    });
    // Its first statement works, its second doesn't: the first must not stay.
    let broken = Migration {
        version: 3,
        sql: "CREATE TABLE half_done (x); INSERT INTO nowhere VALUES (1);",
    };
    let err = StateDb::open_with(&path, &[M1, M2, broken]).unwrap_err();
    assert!(
        matches!(err, StateError::Migration { version: 3, .. }),
        "{err}"
    );

    let conn = Connection::open(&path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 2, "still the old version");
    let half: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'half_done'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(half, 0, "atomic: nothing of the failed migration stays");
    let ok: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    assert!(backup_path(&path, 2).exists());

    // A fixed migration then goes through from where it was.
    let db = StateDb::open_with(&path, &[M1, M2, M3]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 3);
    assert_eq!(notes(&db), ["keep"]);
}

#[test]
fn a_failure_part_way_through_a_long_history_keeps_the_steps_that_worked() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop(StateDb::open_with(&path, &[M1]).unwrap());
    let broken = Migration {
        version: 3,
        sql: "SELECT * FROM nowhere;",
    };
    let err = StateDb::open_with(&path, &[M1, M2, broken]).unwrap_err();
    assert!(matches!(err, StateError::Migration { version: 3, .. }));
    // Version 2 committed on its own, so the database is a valid version 2.
    let conn = Connection::open(&path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 2);
    conn.prepare("SELECT pinned FROM note").unwrap();
}

#[test]
fn a_database_from_a_newer_kipple_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop(StateDb::open_with(&path, &[M1, M2, M3]).unwrap());
    let before = std::fs::read(&path).unwrap();
    let err = StateDb::open_with(&path, &[M1, M2]).unwrap_err();
    assert!(
        matches!(err, StateError::NewerSchema { found: 3, known: 2 }),
        "{err}"
    );
    assert!(!backup_path(&path, 3).exists());
    assert!(!backup_path(&path, 2).exists());
    let state = Connection::open(&path).unwrap();
    let version: i32 = state
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 3);
    // Nothing was written to the main file.
    assert_eq!(std::fs::read(&path).unwrap().len(), before.len());
}

#[test]
fn a_migration_list_with_gaps_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let err = StateDb::open_with(&db_in(&dir), &[M1, M3]).unwrap_err();
    assert!(matches!(err, StateError::BadMigrations));
    let err = StateDb::open_with(&db_in(&dir), &[M2]).unwrap_err();
    assert!(matches!(err, StateError::BadMigrations));
}

#[test]
fn a_backup_never_replaces_an_earlier_one_and_a_stale_temp_file_is_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    std::fs::write(backup_path(&path, 1), b"an earlier backup").unwrap();
    std::fs::write(sibling(&path, ".bak.tmp"), b"half written").unwrap();
    {
        let db = StateDb::open_with(&path, &[M1]).unwrap();
        db.conn()
            .execute("INSERT INTO note (body) VALUES ('x')", [])
            .unwrap();
    }
    StateDb::open_with(&path, &[M1, M2]).unwrap();
    assert_eq!(
        std::fs::read(backup_path(&path, 1)).unwrap(),
        b"an earlier backup"
    );
    let second = sibling(&path, ".v1.bak.2");
    let backup = Connection::open(&second).unwrap();
    let rows: i64 = backup
        .query_row("SELECT count(*) FROM note", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    assert!(!sibling(&path, ".bak.tmp").exists());
}

#[test]
fn a_retried_failed_migration_keeps_every_backup_and_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop(StateDb::open_with(&path, &[M1]).unwrap());
    let broken = Migration {
        version: 2,
        sql: "SELECT * FROM nowhere;",
    };
    for _ in 0..2 {
        assert!(matches!(
            StateDb::open_with(&path, &[M1, broken]).unwrap_err(),
            StateError::Migration { version: 2, .. }
        ));
    }
    assert!(backup_path(&path, 1).exists());
    assert!(sibling(&path, ".v1.bak.2").exists());
    assert_eq!(
        StateDb::open_with(&path, &[M1, M2])
            .unwrap()
            .schema_version()
            .unwrap(),
        2
    );
    assert!(sibling(&path, ".v1.bak.3").exists());
}

#[test]
fn a_migration_that_another_process_already_ran_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop(StateDb::open_with(&path, &[M1]).unwrap());
    let mut stale = Connection::open(&path).unwrap();
    // The other process migrates first; M2 would fail now ("duplicate column").
    drop(StateDb::open_with(&path, &[M1, M2]).unwrap());
    apply(&mut stale, &M2).unwrap();
    let version: i32 = stale
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 2);
}

#[test]
fn a_backup_that_cannot_be_made_stops_the_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    drop(StateDb::open_with(&path, &[M1]).unwrap());
    // A directory where the temp file must go: the copy can't be written.
    std::fs::create_dir(sibling(&path, ".bak.tmp")).unwrap();
    let err = StateDb::open_with(&path, &[M1, M2]).unwrap_err();
    assert!(matches!(err, StateError::Backup(_)), "{err}");
    let conn = Connection::open(&path).unwrap();
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1, "no backup, so no migration");
}

#[test]
fn an_unversioned_database_with_tables_counts_as_having_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE note (id INTEGER PRIMARY KEY, body TEXT NOT NULL); INSERT INTO note (body) VALUES ('legacy');")
        .unwrap();
    let broken_first = Migration {
        version: 1,
        sql: "CREATE TABLE note2 (x);",
    };
    StateDb::open_with(&path, &[broken_first]).unwrap();
    assert!(backup_path(&path, 0).exists());
}

// -- the codes in the CHECK constraints ----------------------------------------------------------

fn insert_plan(db: &StateDb, kind: &str, status: &str) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO plan (id, kind, created_at, expires_at, ops_json, issues_json, status) \
         VALUES (?1, ?2, 1, 2, '[]', '[]', ?3)",
        params![format!("{kind}-{status}"), kind, status],
    )
}

fn insert_batch(db: &StateDb, source_kind: &str, status: &str) -> rusqlite::Result<i64> {
    db.conn().execute(
        "INSERT INTO batch (source_kind, status, created_at, op_count, bytes) VALUES (?1, ?2, 1, 0, 0)",
        params![source_kind, status],
    )?;
    Ok(db.conn().last_insert_rowid())
}

fn insert_entry(
    db: &StateDb,
    batch: i64,
    seq: i64,
    op_kind: &str,
    step: &str,
) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO journal_entry (batch_id, seq, op_kind, step, status, updated_at) \
         VALUES (?1, ?2, ?3, ?4, 'pending', 1)",
        params![batch, seq, op_kind, step],
    )
}

#[test]
fn the_schema_accepts_exactly_the_codes_of_the_core_enums() {
    let db = StateDb::open_in_memory().unwrap();
    for kind in PlanKind::ALL {
        for status in PlanStatus::ALL {
            insert_plan(&db, kind.code(), status.code()).unwrap();
        }
        // batch.source_kind is the same vocabulary as plan kinds (ARCHITECTURE §6.2).
        insert_batch(&db, kind.code(), "running").unwrap();
    }
    for status in [
        "running",
        "completed",
        "partial",
        "interrupted",
        "rolled_back",
    ] {
        insert_batch(&db, "manual", status).unwrap();
    }
    let batch = insert_batch(&db, "manual", "running").unwrap();
    for (seq, kind) in OpKind::ALL.iter().enumerate() {
        insert_entry(&db, batch, seq as i64, kind.code(), "").unwrap();
    }
    // A code this build doesn't know is refused.
    assert!(insert_plan(&db, "teleport", "open").is_err());
    assert!(insert_plan(&db, "manual", "exploded").is_err());
    assert!(insert_batch(&db, "teleport", "running").is_err());
    assert!(insert_batch(&db, "manual", "vanished").is_err());
    assert!(insert_entry(&db, batch, 99, "teleport", "").is_err());
}

/// The quoted codes of `CHECK (<column> IN (...))` in a table's stored SQL.
fn check_list(db: &StateDb, table: &str, column: &str) -> Vec<String> {
    let sql: String = db
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = ?1",
            [table],
            |r| r.get(0),
        )
        .unwrap();
    let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let start = sql
        .find(&format!("CHECK ({column} IN ("))
        .unwrap_or_else(|| panic!("{table}.{column}"));
    let list = &sql[start..];
    let list = &list[..list.find("))").unwrap()];
    let mut codes: Vec<String> = list
        .split('\'')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect();
    codes.sort();
    codes
}

#[test]
fn the_check_lists_are_exactly_the_core_code_lists() {
    let db = StateDb::open_in_memory().unwrap();
    let sorted = |mut v: Vec<&str>| {
        v.sort_unstable();
        v.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let plan_kinds = sorted(PlanKind::ALL.iter().map(|k| k.code()).collect());
    assert_eq!(check_list(&db, "plan", "kind"), plan_kinds);
    assert_eq!(check_list(&db, "batch", "source_kind"), plan_kinds);
    assert_eq!(
        check_list(&db, "plan", "status"),
        sorted(PlanStatus::ALL.iter().map(|k| k.code()).collect())
    );
    assert_eq!(
        check_list(&db, "journal_entry", "op_kind"),
        sorted(OpKind::ALL.iter().map(|k| k.code()).collect())
    );
    assert_eq!(
        check_list(&db, "batch", "status"),
        sorted(vec![
            "running",
            "completed",
            "partial",
            "interrupted",
            "rolled_back"
        ])
    );
}

#[test]
fn the_journal_is_never_deleted_by_accident() {
    let db = StateDb::open_in_memory().unwrap();
    let batch = insert_batch(&db, "manual", "running").unwrap();
    // An entry needs its batch...
    assert!(insert_entry(&db, batch + 1, 0, "move", "").is_err());
    insert_entry(&db, batch, 0, "move", "").unwrap();
    // ...a batch with entries can't be deleted from under them...
    assert!(
        db.conn()
            .execute("DELETE FROM batch WHERE id = ?1", [batch])
            .is_err()
    );
    // ...an entry has one row per (operation, step)...
    assert!(insert_entry(&db, batch, 0, "move", "").is_err());
    insert_entry(&db, batch, 0, "move", "to_final").unwrap();
    insert_entry(&db, batch, 1, "trash", "").unwrap();
    // ...and a batch ID is never handed out twice, even after deleting the last one.
    let lonely = insert_batch(&db, "manual", "completed").unwrap();
    db.conn()
        .execute("DELETE FROM batch WHERE id = ?1", [lonely])
        .unwrap();
    assert!(insert_batch(&db, "manual", "completed").unwrap() > lonely);
}

#[test]
fn a_plan_row_holds_a_plan_as_json_and_plans_may_be_pruned_without_touching_history() {
    let db = StateDb::open_in_memory().unwrap();
    insert_plan(&db, "tidy", "open").unwrap();
    db.conn()
        .execute("INSERT INTO batch (plan_id, source_kind, status, created_at, op_count, bytes) VALUES ('tidy-open', 'tidy', 'completed', 1, 3, 9)", [])
        .unwrap();
    db.conn().execute("DELETE FROM plan", []).unwrap();
    let kept: i64 = db
        .conn()
        .query_row(
            "SELECT count(*) FROM batch WHERE plan_id = 'tidy-open'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1);
}

#[test]
fn marks_and_tags_follow_the_file_with_the_path_as_fallback() {
    let db = StateDb::open_in_memory().unwrap();
    let c = db.conn();
    c.execute("INSERT INTO tag (name, color) VALUES ('Taxes', '#fff')", [])
        .unwrap();
    let file = 7u128.to_be_bytes().to_vec();
    let tag = |path: &[u8], file: Option<&Vec<u8>>| {
        c.execute(
            "INSERT INTO item_tag (tag_id, path, file_id, volume_id) VALUES (1, ?1, ?2, 'v')",
            params![path, file],
        )
    };
    tag(b"/a/x", Some(&file)).unwrap();
    // The same file under a new path is still the same tag assignment.
    assert!(tag(b"/b/x", Some(&file)).is_err());
    // Without file IDs, the path decides.
    tag(b"/a/y", None).unwrap();
    assert!(tag(b"/a/y", None).is_err());
    // Names are unique whatever the case; removing a tag removes its assignments.
    assert!(
        c.execute("INSERT INTO tag (name) VALUES ('taxes')", [])
            .is_err()
    );
    c.execute("DELETE FROM tag", []).unwrap();
    let left: i64 = c
        .query_row("SELECT count(*) FROM item_tag", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn statistics_keep_one_row_per_day() {
    let db = StateDb::open_in_memory().unwrap();
    let c = db.conn();
    c.execute(
        "INSERT INTO stat_daily (day, files_trashed) VALUES ('2026-12-19', 3)",
        [],
    )
    .unwrap();
    assert!(
        c.execute("INSERT INTO stat_daily (day) VALUES ('2026-12-19')", [])
            .is_err()
    );
    c.execute(
        "INSERT INTO location_size_daily VALUES ('2026-12-19', 1, 10, 2)",
        [],
    )
    .unwrap();
    assert!(
        c.execute(
            "INSERT INTO location_size_daily VALUES ('2026-12-19', 1, 11, 2)",
            []
        )
        .is_err()
    );
    let reclaimed: i64 = c
        .query_row("SELECT bytes_reclaimed FROM stat_daily", [], |r| r.get(0))
        .unwrap();
    assert_eq!(reclaimed, 0, "counters start at zero");
}

#[test]
fn a_committed_write_is_in_the_file_before_the_connection_closes() {
    // `synchronous=FULL` can't be shown by pulling the plug here, but a second connection must
    // see a commit at once (WAL), which is what recovery relies on.
    let dir = tempfile::tempdir().unwrap();
    let path = db_in(&dir);
    let db = StateDb::open(&path).unwrap();
    let batch = insert_batch(&db, "manual", "running").unwrap();
    let other = Connection::open(Path::new(&path)).unwrap();
    let status: String = other
        .query_row("SELECT status FROM batch WHERE id = ?1", [batch], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(status, "running");
}
