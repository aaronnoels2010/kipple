// SPDX-License-Identifier: GPL-3.0-or-later
//! Marks in state.db (ARCHITECTURE §6.2): what the user pinned or never wants suggested again.
//! A mark names its file or folder by `(volume_id, file_id)` with the path as fallback, so it
//! survives a move (CONTEXT.md, "Identity"); a detector mark names the detector.
//!
//! The `mark` table keeps `scope` (`file` | `folder` | `detector`) and the target in separate
//! columns: `path` / `file_id` / `volume_id` for a file or folder, `detector_id` for a detector.

use std::path::Path;

use kipple_core::detect::DetectorId;
use kipple_core::identity::{FileId, Identity, VolumeId};
use kipple_core::marks::{Mark, MarkId, MarkKind, MarkTarget};
use kipple_core::time::Timestamp;
use rusqlite::{OptionalExtension, Result, Row, TransactionBehavior, params};

use crate::path_bytes;
use crate::state::StateDb;

impl StateDb {
    /// Marks `target`. Marking the same target the same way again is no change: it returns the
    /// mark that is there.
    pub fn set_mark(
        &mut self,
        kind: MarkKind,
        target: &MarkTarget,
        at: Timestamp,
    ) -> Result<MarkId> {
        let (path, file, volume, detector) = columns(target);
        let tx = self
            .conn_mut()
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM mark WHERE kind = ?1 AND scope = ?2 \
                   AND file_id IS ?4 AND (?4 IS NOT NULL OR path IS ?3) AND volume_id IS ?5 AND detector_id IS ?6",
                params![
                    kind.code(),
                    target.scope_code(),
                    path,
                    file,
                    volume,
                    detector
                ],
                |r| r.get(0),
            )
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                tx.execute(
                    "INSERT INTO mark (kind, scope, path, file_id, volume_id, detector_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![kind.code(), target.scope_code(), path, file, volume, detector, at.0],
                )?;
                tx.last_insert_rowid()
            }
        };
        tx.commit()?;
        Ok(MarkId(id))
    }

    /// Removes a mark. Returns whether it was there.
    pub fn clear_mark(&mut self, id: MarkId) -> Result<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM mark WHERE id = ?1", [id.0])?
            > 0)
    }

    /// Removes every mark of this kind on exactly this target. Returns how many there were.
    pub fn clear_target(&mut self, kind: MarkKind, target: &MarkTarget) -> Result<usize> {
        let (path, file, volume, detector) = columns(target);
        self.conn().execute(
            "DELETE FROM mark WHERE kind = ?1 AND scope = ?2 \
               AND file_id IS ?4 AND (?4 IS NOT NULL OR path IS ?3) AND volume_id IS ?5 AND detector_id IS ?6",
            params![
                kind.code(),
                target.scope_code(),
                path,
                file,
                volume,
                detector
            ],
        )
    }

    /// Every mark, oldest first.
    pub fn marks(&self) -> Result<Vec<Mark>> {
        let mut stmt = self.conn().prepare_cached(
            "SELECT id, kind, scope, path, file_id, volume_id, detector_id, created_at \
             FROM mark ORDER BY id",
        )?;
        stmt.query_map([], read_mark)?.collect()
    }

    /// Records where a folder mark's folder was found, so the next run starts from there.
    pub fn update_mark_path(&mut self, id: MarkId, path: &Path) -> Result<()> {
        self.conn().execute(
            "UPDATE mark SET path = ?1 WHERE id = ?2 AND scope = 'folder'",
            params![path_bytes::encode(path), id.0],
        )?;
        Ok(())
    }
}

type Columns = (
    Option<Vec<u8>>,
    Option<[u8; 16]>,
    Option<String>,
    Option<&'static str>,
);

/// The `path`, `file_id`, `volume_id` and `detector_id` columns for a target.
fn columns(target: &MarkTarget) -> Columns {
    match target {
        // The path is only a fallback where there is no file ID: with one, it would go stale
        // (and make "the same mark" depend on where the file was when it was marked).
        MarkTarget::File(id) => identity_columns(id, id.file.is_none()),
        MarkTarget::Folder(id) => identity_columns(id, true),
        MarkTarget::Detector(d) => (None, None, None, Some(d.code())),
    }
}

fn identity_columns(id: &Identity, with_path: bool) -> Columns {
    (
        with_path.then(|| path_bytes::encode(&id.path)),
        id.file.map(|f| f.0.to_be_bytes()),
        Some(id.volume.0.clone()),
        None,
    )
}

fn bad<T>(idx: usize, what: &str) -> Result<T> {
    Err(rusqlite::Error::FromSqlConversionFailure(
        idx,
        rusqlite::types::Type::Text,
        format!("unknown {what}").into(),
    ))
}

fn read_mark(r: &Row) -> Result<Mark> {
    let kind: String = r.get(1)?;
    let scope: String = r.get(2)?;
    let path: Option<Vec<u8>> = r.get(3)?;
    let file: Option<[u8; 16]> = r.get(4)?;
    let volume: Option<String> = r.get(5)?;
    let detector: Option<String> = r.get(6)?;
    let identity = || Identity {
        volume: VolumeId(volume.clone().unwrap_or_default()),
        file: file.map(|b| FileId(u128::from_be_bytes(b))),
        path: path.as_deref().map(path_bytes::decode).unwrap_or_default(),
    };
    let target = match scope.as_str() {
        "file" => MarkTarget::File(identity()),
        "folder" => MarkTarget::Folder(identity()),
        "detector" => match detector.as_deref().and_then(DetectorId::from_code) {
            Some(d) => MarkTarget::Detector(d),
            None => return bad(6, "detector"),
        },
        _ => return bad(2, "mark scope"),
    };
    let Some(kind) = MarkKind::from_code(&kind) else {
        return bad(1, "mark kind");
    };
    Ok(Mark {
        id: MarkId(r.get(0)?),
        kind,
        target,
        created: Timestamp(r.get(7)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(file: Option<u128>, path: &str) -> Identity {
        Identity {
            volume: VolumeId("v".into()),
            file: file.map(FileId),
            path: path.into(),
        }
    }

    #[test]
    fn marks_round_trip_by_kind_and_target() {
        let mut db = StateDb::open_in_memory().unwrap();
        let file = MarkTarget::File(id(Some(u128::MAX), "/a/x"));
        let folder = MarkTarget::Folder(id(Some(5), "/a"));
        let detector = MarkTarget::Detector(DetectorId::LargeOld);
        let ids = [
            db.set_mark(MarkKind::NeverSuggest, &file, Timestamp(1))
                .unwrap(),
            db.set_mark(MarkKind::Pinned, &folder, Timestamp(2))
                .unwrap(),
            db.set_mark(MarkKind::NeverSuggest, &detector, Timestamp(3))
                .unwrap(),
        ];
        let marks = db.marks().unwrap();
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[0].id, ids[0]);
        assert_eq!(marks[0].kind, MarkKind::NeverSuggest);
        // The path of a file with an ID isn't kept: the ID is the identity.
        assert_eq!(marks[0].target, MarkTarget::File(id(Some(u128::MAX), "")));
        assert_eq!(
            (marks[1].kind, &marks[1].target),
            (MarkKind::Pinned, &folder)
        );
        assert_eq!(marks[2].target, detector);
        assert_eq!(marks[2].created, Timestamp(3));
    }

    #[test]
    fn marking_twice_is_one_mark_and_other_kinds_are_other_marks() {
        let mut db = StateDb::open_in_memory().unwrap();
        let file = MarkTarget::File(id(Some(1), "/a/x"));
        let first = db
            .set_mark(MarkKind::NeverSuggest, &file, Timestamp(1))
            .unwrap();
        let again = db
            .set_mark(
                MarkKind::NeverSuggest,
                &MarkTarget::File(id(Some(1), "/moved/x")),
                Timestamp(9),
            )
            .unwrap();
        assert_eq!(first, again, "the same file, wherever it is now");
        let pinned = db.set_mark(MarkKind::Pinned, &file, Timestamp(2)).unwrap();
        assert_ne!(first, pinned);
        let other = db
            .set_mark(
                MarkKind::NeverSuggest,
                &MarkTarget::File(id(Some(2), "/a/x")),
                Timestamp(3),
            )
            .unwrap();
        assert_ne!(first, other);
        assert_eq!(db.marks().unwrap().len(), 3);
    }

    #[test]
    fn a_folder_is_the_same_mark_after_a_move() {
        let mut db = StateDb::open_in_memory().unwrap();
        let before = db
            .set_mark(
                MarkKind::Pinned,
                &MarkTarget::Folder(id(Some(5), "/old")),
                Timestamp(1),
            )
            .unwrap();
        let after = db
            .set_mark(
                MarkKind::Pinned,
                &MarkTarget::Folder(id(Some(5), "/new")),
                Timestamp(2),
            )
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn a_file_without_an_id_is_marked_by_path() {
        let mut db = StateDb::open_in_memory().unwrap();
        let a = db
            .set_mark(
                MarkKind::Pinned,
                &MarkTarget::File(id(None, "/a")),
                Timestamp(1),
            )
            .unwrap();
        let b = db
            .set_mark(
                MarkKind::Pinned,
                &MarkTarget::File(id(None, "/b")),
                Timestamp(1),
            )
            .unwrap();
        assert_ne!(a, b);
        assert_eq!(
            db.marks().unwrap()[0].target,
            MarkTarget::File(id(None, "/a"))
        );
    }

    #[test]
    fn marks_clear_by_id_or_by_target() {
        let mut db = StateDb::open_in_memory().unwrap();
        let file = MarkTarget::File(id(Some(1), "/a"));
        let mark = db
            .set_mark(MarkKind::NeverSuggest, &file, Timestamp(1))
            .unwrap();
        db.set_mark(MarkKind::Pinned, &file, Timestamp(1)).unwrap();
        assert!(db.clear_mark(mark).unwrap());
        assert!(!db.clear_mark(mark).unwrap(), "already gone");
        assert_eq!(db.clear_target(MarkKind::Pinned, &file).unwrap(), 1);
        assert!(db.marks().unwrap().is_empty());
    }

    #[test]
    fn a_folder_mark_remembers_where_its_folder_was_found() {
        let mut db = StateDb::open_in_memory().unwrap();
        let mark = db
            .set_mark(
                MarkKind::NeverSuggest,
                &MarkTarget::Folder(id(Some(5), "/old")),
                Timestamp(1),
            )
            .unwrap();
        db.update_mark_path(mark, Path::new("/new")).unwrap();
        assert_eq!(
            db.marks().unwrap()[0].target,
            MarkTarget::Folder(id(Some(5), "/new"))
        );
    }
}
