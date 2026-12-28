// SPDX-License-Identifier: GPL-3.0-or-later
//! What the detectors (K-5.1) need from index.db: SQL-backed row streams, candidate storage and
//! the hash columns. Everything streams: rows go through a callback one at a time, and writes are
//! batched, so nothing here holds more than a batch (ARCHITECTURE §7.1 step 7).
//!
//! Only Locations in the caller's `scope` are read (the enabled, online ones): an offline
//! Location keeps its Items and its stored candidates, but they are hidden ([`IndexDb::candidates`]
//! joins on the Location) and never recomputed.

use std::path::{Path, PathBuf};

use kipple_core::category::TypeCategory;
use kipple_core::detect::{Candidate, Confidence, DetectorId, GroupId, Row};
use kipple_core::identity::{FileId, VolumeId};
use kipple_core::item::{Item, ItemId, ItemKind};
use kipple_core::location::LocationId;
use kipple_core::time::Timestamp;
use rusqlite::{
    OptionalExtension, Result, Row as SqlRow, Transaction, TransactionBehavior, params,
};

use super::{ITEM_COLUMN_COUNT, ITEM_COLUMNS, IndexDb, code, normal, read_item};
use crate::path_bytes;

/// Which rows a detector run streams: each is a coarse SQL filter over an index, and the pure
/// rule in `kipple_core::detect` decides. The time cutoffs are `max(last_used_at, modified_at)`
/// at or before the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowScan {
    /// Installers (by category) at least this old.
    Installers { last_active_before: Timestamp },
    /// Every archive.
    Archives,
    /// Files and bundles named like a partial download, unchanged since `modified_before`.
    PartialDownloads { modified_before: Timestamp },
    /// Files of 0 bytes at least this old.
    EmptyFiles { last_active_before: Timestamp },
    /// Folders without any child (OS metadata aside) at least this old.
    EmptyDirs { last_active_before: Timestamp },
    /// Files of at least `min_size` bytes at least this old.
    LargeFiles {
        min_size: u64,
        last_active_before: Timestamp,
    },
    /// Screenshots at least this old.
    Screenshots { last_active_before: Timestamp },
}

/// The `location_id IN (…)` filter of a scope: the numbers are our own IDs, so it is built as
/// text (a list parameter would need a statement per length).
fn in_scope(scope: &[LocationId]) -> String {
    let ids: Vec<String> = scope.iter().map(|l| l.0.to_string()).collect();
    format!("location_id IN ({})", ids.join(","))
}

const SCAN_ROW_COLUMNS: &str = "id, location_id, path, name, ext, kind, size, created_at, \
     modified_at, last_used_at, type_category, is_hidden, is_placeholder, volume_id, file_id";

const LAST_ACTIVE: &str = "MAX(modified_at, coalesce(last_used_at, 0))";

fn scan_sql(scan: &RowScan, scope: &[LocationId]) -> (String, Vec<i64>) {
    let scope = in_scope(scope);
    let (filter, params): (String, Vec<i64>) = match *scan {
        RowScan::Installers { last_active_before } => (
            format!(
                "type_category = 'installers' AND kind = 'file' AND is_os_metadata = 0 \
                 AND {LAST_ACTIVE} <= ?1"
            ),
            vec![last_active_before.0],
        ),
        RowScan::Archives => (
            "type_category = 'archives' AND kind = 'file' AND is_os_metadata = 0".into(),
            vec![],
        ),
        RowScan::PartialDownloads { modified_before } => (
            "ext IN ('crdownload', 'part', 'download', 'tmp') AND kind IN ('file', 'bundle') \
             AND modified_at <= ?1"
                .into(),
            vec![modified_before.0],
        ),
        RowScan::EmptyFiles { last_active_before } => (
            format!(
                "size = 0 AND kind = 'file' AND is_os_metadata = 0 AND is_placeholder = 0 \
                 AND {LAST_ACTIVE} <= ?1"
            ),
            vec![last_active_before.0],
        ),
        RowScan::EmptyDirs { last_active_before } => (
            format!(
                "kind = 'dir' AND is_placeholder = 0 AND {LAST_ACTIVE} <= ?1 AND NOT EXISTS \
                 (SELECT 1 FROM item c WHERE c.location_id = item.location_id \
                    AND c.parent_path = item.path AND c.is_os_metadata = 0)"
            ),
            vec![last_active_before.0],
        ),
        RowScan::LargeFiles {
            min_size,
            last_active_before,
        } => (
            format!(
                "size >= ?1 AND kind = 'file' AND is_os_metadata = 0 AND is_placeholder = 0 \
                 AND {LAST_ACTIVE} <= ?2"
            ),
            vec![
                i64::try_from(min_size).unwrap_or(i64::MAX),
                last_active_before.0,
            ],
        ),
        RowScan::Screenshots { last_active_before } => (
            format!(
                "type_category = 'screenshots' AND kind = 'file' AND is_os_metadata = 0 \
                 AND {LAST_ACTIVE} <= ?1"
            ),
            vec![last_active_before.0],
        ),
    };
    (
        format!("SELECT {SCAN_ROW_COLUMNS} FROM item WHERE {scope} AND {filter}"),
        params,
    )
}

fn read_row(r: &SqlRow) -> Result<Row> {
    let file: Option<[u8; 16]> = r.get(14)?;
    Ok(Row {
        id: ItemId(r.get(0)?),
        location: LocationId(r.get(1)?),
        path: path_bytes::decode(&r.get::<_, Vec<u8>>(2)?),
        name: r.get(3)?,
        ext: r.get(4)?,
        kind: code(r, 5, ItemKind::from_code)?,
        size: u64::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
        created: r.get::<_, Option<i64>>(7)?.map(Timestamp),
        modified: Timestamp(r.get(8)?),
        last_used: r.get::<_, Option<i64>>(9)?.map(Timestamp),
        category: code(r, 10, TypeCategory::from_code)?,
        is_hidden: r.get(11)?,
        is_placeholder: r.get(12)?,
        volume: VolumeId(r.get(13)?),
        file: file.map(|b| FileId(u128::from_be_bytes(b))),
    })
}

/// A stored candidate, as the UI's queries read it: codes and parameters only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCandidate {
    pub item: ItemId,
    pub detector: DetectorId,
    pub confidence: Confidence,
    pub reason_code: String,
    pub reason_params_json: Option<String>,
    pub reclaim_bytes: u64,
    pub group: Option<GroupId>,
}

/// Where the next page of candidates starts: after this (reclaim, item), biggest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CandidateCursor {
    pub reclaim_bytes: u64,
    pub item: ItemId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidatePage {
    pub candidates: Vec<StoredCandidate>,
    /// `None` on the last page.
    pub next: Option<CandidateCursor>,
}

/// How many candidates a detector has, and what trashing them all would free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectorSummary {
    pub detector: DetectorId,
    pub count: u64,
    pub reclaim_bytes: u64,
}

/// A group of identical files to store, with its candidates (every copy but the one to keep).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroupWrite {
    pub size: u64,
    pub full_hash: [u8; 32],
    pub keep: ItemId,
    /// The candidates of the group; their `group` field is set when it is stored.
    pub candidates: Vec<Candidate>,
}

/// A stored group of duplicates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub id: GroupId,
    pub size: u64,
    pub full_hash: [u8; 32],
    pub suggested_keep: Option<ItemId>,
}

/// What a hash job learned about one Item, and what it looked like when it was read. A rescan
/// that changed the Item meanwhile makes the stamp differ, and the hash is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashUpdate {
    pub item: ItemId,
    pub file: Option<FileId>,
    pub size: u64,
    pub modified: Timestamp,
    pub changed: Option<Timestamp>,
    pub quick: [u8; 32],
    /// Set when the whole file was read (small files, or a quick-hash collision).
    pub full: Option<[u8; 32]>,
}

/// The Items a size group holds that the hash jobs may read: files with content, not
/// placeholders (reading one downloads it), not OS metadata.
const HASHABLE: &str = "kind = 'file' AND size >= ?1 AND is_placeholder = 0 AND is_os_metadata = 0";

impl IndexDb {
    /// Streams the rows `scan` selects in `scope`, one at a time, in no particular order. `f`
    /// returns whether to go on (a cancelled run stops early). Nothing is collected.
    pub fn for_each_row(
        &self,
        scan: &RowScan,
        scope: &[LocationId],
        f: &mut dyn FnMut(Row) -> bool,
    ) -> Result<()> {
        if scope.is_empty() {
            return Ok(());
        }
        let (sql, params) = scan_sql(scan, scope);
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
        while let Some(r) = rows.next()? {
            if !f(read_row(r)?) {
                break;
            }
        }
        Ok(())
    }

    /// The folder called `name` (case-insensitively) in `parent` of `location` that has at least
    /// one child that isn't OS metadata, if there is one: what `archive_extracted` looks for.
    pub fn nonempty_dir(
        &self,
        location: LocationId,
        parent: &Path,
        name: &str,
    ) -> Result<Option<PathBuf>> {
        self.conn
            .query_row(
                "SELECT d.path FROM item d WHERE d.location_id = ?1 AND d.parent_path = ?2 \
                   AND d.name = ?3 AND d.kind = 'dir' AND EXISTS \
                   (SELECT 1 FROM item c WHERE c.location_id = ?1 AND c.parent_path = d.path \
                      AND c.is_os_metadata = 0) LIMIT 1",
                params![location.0, path_bytes::encode(&normal(parent)), name],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()
            .map(|path| path.map(|p| path_bytes::decode(&p)))
    }

    /// The Item at exactly this path of `location`, if the index has it.
    pub fn item_at(&self, location: LocationId, path: &Path) -> Result<Option<Item>> {
        self.conn
            .query_row(
                &format!("SELECT {ITEM_COLUMNS} FROM item WHERE location_id = ?1 AND path = ?2"),
                params![location.0, path_bytes::encode(&normal(path))],
                read_item,
            )
            .optional()
    }

    /// Where the folder with this file ID is now, if the index knows it: a folder mark follows
    /// its folder across moves (through the `item_dir_file_id` index).
    pub fn dir_path_by_file_id(&self, volume: &VolumeId, file: FileId) -> Result<Option<PathBuf>> {
        self.conn
            .query_row(
                "SELECT path FROM item WHERE file_id = ?1 AND volume_id = ?2 AND kind = 'dir' LIMIT 1",
                params![file.0.to_be_bytes(), volume.0],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()
            .map(|path| path.map(|p| path_bytes::decode(&p)))
    }

    // ---- candidates ----

    /// Adds candidates to the staging table. Nothing is visible until
    /// [`IndexDb::replace_candidates`].
    pub fn stage_candidates(&self, candidates: &[Candidate], at: Timestamp) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut insert = tx.prepare_cached(STAGE_INSERT)?;
            for c in candidates {
                stage_one(&mut insert, c, c.group.map(|g| g.0), at)?;
            }
        }
        tx.commit()
    }

    /// Stages groups of duplicates and their candidates, in one transaction. Like the
    /// candidates, the groups stay out of sight until [`IndexDb::replace_candidates`] publishes
    /// them; their IDs are taken above every stored and staged one, so they keep them then.
    pub fn stage_duplicate_groups(
        &self,
        groups: &[DuplicateGroupWrite],
        at: Timestamp,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut next: i64 = tx.query_row(
                "SELECT max(coalesce((SELECT max(id) FROM duplicate_group), 0),                    coalesce((SELECT max(id) FROM duplicate_group_stage), 0))",
                [],
                |r| r.get(0),
            )?;
            let mut insert_group = tx.prepare_cached(
                "INSERT INTO duplicate_group_stage (id, size, full_hash, suggested_keep_item_id) \
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            let mut insert = tx.prepare_cached(STAGE_INSERT)?;
            for g in groups {
                next += 1;
                insert_group.execute(params![
                    next,
                    i64::try_from(g.size).unwrap_or(i64::MAX),
                    g.full_hash,
                    g.keep.0
                ])?;
                for c in &g.candidates {
                    stage_one(&mut insert, c, Some(next), at)?;
                }
            }
        }
        tx.commit()
    }

    /// Makes what was staged for `detector` the detector's candidates in `scope`: the old ones
    /// of those Locations go, in one transaction, so a reader never sees half of a run. The
    /// candidates of Locations outside `scope` (offline ones) are left alone. Staged rows of
    /// Items a scan removed meanwhile are dropped. For duplicates, the staged groups are
    /// published too, and groups nothing refers to any more are dropped.
    pub fn replace_candidates(&mut self, detector: DetectorId, scope: &[LocationId]) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            &format!(
                "DELETE FROM candidate WHERE detector = ?1 AND item_id IN \
                   (SELECT id FROM item WHERE {})",
                in_scope(scope)
            ),
            [detector.code()],
        )?;
        if detector == DetectorId::Duplicate {
            tx.execute(
                "INSERT INTO duplicate_group (id, size, full_hash, suggested_keep_item_id) \
                 SELECT g.id, g.size, g.full_hash, \
                   (SELECT id FROM item WHERE id = g.suggested_keep_item_id) \
                 FROM duplicate_group_stage g",
                [],
            )?;
            tx.execute("DELETE FROM duplicate_group_stage", [])?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO candidate SELECT * FROM candidate_stage s \
             WHERE s.detector = ?1 AND EXISTS (SELECT 1 FROM item WHERE id = s.item_id)",
            [detector.code()],
        )?;
        tx.execute(
            "DELETE FROM candidate_stage WHERE detector = ?1",
            [detector.code()],
        )?;
        if detector == DetectorId::Duplicate {
            tx.execute(
                "DELETE FROM duplicate_group WHERE NOT EXISTS \
                   (SELECT 1 FROM candidate WHERE group_id = duplicate_group.id)",
                [],
            )?;
        }
        tx.commit()
    }

    /// Drops what a run staged but never published (it was cancelled or failed).
    pub fn discard_staged_candidates(&self, detector: DetectorId) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM candidate_stage WHERE detector = ?1",
            [detector.code()],
        )?;
        if detector == DetectorId::Duplicate {
            tx.execute("DELETE FROM duplicate_group_stage", [])?;
        }
        tx.commit()
    }

    /// Deletes every stored candidate of this Item (a mark just hid it).
    pub fn delete_candidates_of_item(&self, item: ItemId) -> Result<usize> {
        self.conn
            .execute("DELETE FROM candidate WHERE item_id = ?1", [item.0])
    }

    /// Deletes the stored candidates of the Items inside `dir` of `location`, `dir` included.
    pub fn delete_candidates_under(&self, location: LocationId, dir: &Path) -> Result<usize> {
        let dir = normal(dir);
        let mut prefix = path_bytes::encode(&dir.join("x"));
        prefix.truncate(prefix.len() - path_bytes::encode(Path::new("x")).len());
        let mut end = prefix.clone();
        *end.last_mut().expect("a separator") += 1;
        self.conn.execute(
            "DELETE FROM candidate WHERE item_id IN (SELECT id FROM item WHERE location_id = ?1 \
               AND ((path >= ?2 AND path < ?3) OR path = ?4))",
            params![location.0, prefix, end, path_bytes::encode(&dir)],
        )
    }

    pub fn delete_candidates_of_detector(&self, detector: DetectorId) -> Result<usize> {
        self.conn.execute(
            "DELETE FROM candidate WHERE detector = ?1",
            [detector.code()],
        )
    }

    /// One page of candidates, biggest first, of `detector` or of all. Candidates of offline or
    /// disabled Locations are hidden. Each page seeks in an index (`candidate_rank`, or
    /// `candidate_detector_rank` for one detector): no sort, whichever page it is.
    pub fn candidates(
        &self,
        detector: Option<DetectorId>,
        after: Option<CandidateCursor>,
        limit: usize,
    ) -> Result<CandidatePage> {
        let after_bytes = after.map_or(i64::MAX, |a| {
            i64::try_from(a.reclaim_bytes).unwrap_or(i64::MAX)
        });
        let after_item = after.map_or(i64::MIN, |a| a.item.0);
        let mut stmt = self
            .conn
            .prepare_cached(&candidates_sql(detector.is_some(), limit))?;
        let read = |r: &SqlRow| {
            Ok(StoredCandidate {
                item: ItemId(r.get(0)?),
                detector: code(r, 1, DetectorId::from_code)?,
                confidence: code(r, 2, Confidence::from_code)?,
                reason_code: r.get(3)?,
                reason_params_json: r.get(4)?,
                reclaim_bytes: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
                group: r.get::<_, Option<i64>>(6)?.map(GroupId),
            })
        };
        let mut candidates = match detector {
            Some(d) => stmt
                .query_map(params![after_bytes, after_item, d.code()], read)?
                .collect::<Result<Vec<_>>>()?,
            None => stmt
                .query_map(params![after_bytes, after_item], read)?
                .collect::<Result<Vec<_>>>()?,
        };
        let next = (candidates.len() > limit).then(|| {
            candidates.truncate(limit);
            let last = candidates.last().expect("a page of limit > 0 candidates");
            CandidateCursor {
                reclaim_bytes: last.reclaim_bytes,
                item: last.item,
            }
        });
        Ok(CandidatePage { candidates, next })
    }

    /// The stored candidate of `detector` for this Item, if any (and if its Location is
    /// enabled and online).
    pub fn candidate_of(
        &self,
        item: ItemId,
        detector: DetectorId,
    ) -> Result<Option<StoredCandidate>> {
        self.conn
            .query_row(
                "SELECT c.item_id, c.detector, c.confidence, c.reason_code, c.reason_params_json, \
                   c.reclaim_bytes, c.group_id FROM candidate c \
                 JOIN item i ON i.id = c.item_id JOIN location l ON l.id = i.location_id \
                 WHERE c.item_id = ?1 AND c.detector = ?2 AND l.enabled = 1 AND l.online = 1",
                params![item.0, detector.code()],
                |r| {
                    Ok(StoredCandidate {
                        item: ItemId(r.get(0)?),
                        detector: code(r, 1, DetectorId::from_code)?,
                        confidence: code(r, 2, Confidence::from_code)?,
                        reason_code: r.get(3)?,
                        reason_params_json: r.get(4)?,
                        reclaim_bytes: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
                        group: r.get::<_, Option<i64>>(6)?.map(GroupId),
                    })
                },
            )
            .optional()
    }

    /// Candidates and bytes per detector, over the enabled, online Locations.
    pub fn candidate_summary(&self) -> Result<Vec<DetectorSummary>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.detector, count(*), coalesce(sum(c.reclaim_bytes), 0) FROM candidate c \
             JOIN item i ON i.id = c.item_id JOIN location l ON l.id = i.location_id \
             WHERE l.enabled = 1 AND l.online = 1 GROUP BY c.detector ORDER BY c.detector",
        )?;
        stmt.query_map([], |r| {
            Ok(DetectorSummary {
                detector: code(r, 0, DetectorId::from_code)?,
                count: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                reclaim_bytes: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
            })
        })?
        .collect()
    }

    /// Files and their bytes in the enabled, online Locations (OS metadata left out): what the
    /// kipple meter measures the reclaimable bytes against.
    pub fn scanned_totals(&self) -> Result<(u64, u64)> {
        self.conn.query_row(
            "SELECT count(*), coalesce(sum(i.size), 0) FROM item i \
             JOIN location l ON l.id = i.location_id \
             WHERE l.enabled = 1 AND l.online = 1 AND i.kind = 'file' AND i.is_os_metadata = 0",
            [],
            |r| {
                Ok((
                    u64::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                    u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                ))
            },
        )
    }

    // ---- duplicates ----

    /// The stored duplicate group `id`.
    pub fn duplicate_group(&self, id: GroupId) -> Result<Option<DuplicateGroup>> {
        self.conn
            .query_row(
                "SELECT id, size, full_hash, suggested_keep_item_id FROM duplicate_group WHERE id = ?1",
                [id.0],
                read_group,
            )
            .optional()
    }

    /// Stored groups with at least one candidate in an enabled, online Location, by their ID, after `after`.
    pub fn duplicate_groups(
        &self,
        after: Option<GroupId>,
        limit: usize,
    ) -> Result<Vec<DuplicateGroup>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT g.id, g.size, g.full_hash, g.suggested_keep_item_id FROM duplicate_group g \
             WHERE g.id > ?1 AND EXISTS (SELECT 1 FROM candidate c JOIN item i ON i.id = c.item_id \
               JOIN location l ON l.id = i.location_id \
               WHERE c.group_id = g.id AND l.enabled = 1 AND l.online = 1) \
             ORDER BY g.id LIMIT ?2",
        )?;
        stmt.query_map(
            params![
                after.map_or(i64::MIN, |g| g.0),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            read_group,
        )?
        .collect()
    }

    /// The Items of a stored group (the copy to keep and the candidates, by ID), each with
    /// whether it lies in a Documents Location.
    pub fn group_members(&self, id: GroupId) -> Result<Vec<(Item, bool)>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ITEM_COLUMNS}, {IN_DOCUMENTS} FROM item WHERE id IN \
               (SELECT item_id FROM candidate WHERE group_id = ?1 \
                UNION SELECT suggested_keep_item_id FROM duplicate_group WHERE id = ?1) ORDER BY id"
        ))?;
        stmt.query_map([id.0], read_item_in_documents)?.collect()
    }

    /// Makes `keep` the copy to keep of group `id`, which must be one of its members: the
    /// copy kept so far becomes a candidate in its place, with the same reason. `false` when
    /// `keep` isn't a candidate of that group (nothing changes).
    pub fn set_group_keep(&mut self, id: GroupId, keep: ItemId, at: Timestamp) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(old) = tx
            .query_row(
                "SELECT suggested_keep_item_id FROM duplicate_group WHERE id = ?1",
                [id.0],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?
        else {
            return Ok(false);
        };
        if old == Some(keep.0) {
            return Ok(true);
        }
        let old_exists = match old {
            Some(o) => tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM item WHERE id = ?1)",
                [o],
                |r| r.get::<_, bool>(0),
            )?,
            None => false,
        };
        // The copy kept so far takes the new keep's candidate row; gone, the row just goes.
        let changed = if old_exists {
            tx.execute(
                "UPDATE candidate SET item_id = ?3, computed_at = ?4, \
                   reclaim_bytes = (SELECT CASE WHEN is_placeholder THEN 0 ELSE size END \
                                    FROM item WHERE id = ?3) \
                 WHERE group_id = ?1 AND item_id = ?2 AND detector = 'duplicate'",
                params![id.0, keep.0, old, at.0],
            )?
        } else {
            tx.execute(
                "DELETE FROM candidate WHERE group_id = ?1 AND item_id = ?2 AND detector = 'duplicate'",
                params![id.0, keep.0],
            )?
        };
        if changed != 1 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE duplicate_group SET suggested_keep_item_id = ?2 WHERE id = ?1",
            params![id.0, keep.0],
        )?;
        // The reason names the copy kept.
        tx.execute(
            "UPDATE candidate SET reason_params_json = \
               json_set(coalesce(reason_params_json, '{}'), '$.keep', ?2) \
             WHERE group_id = ?1 AND detector = 'duplicate'",
            params![id.0, keep.0],
        )?;
        tx.commit()?;
        Ok(true)
    }

    // ---- hashing ----

    /// Up to `limit` sizes, above `after`, that two or more hashable Items in `scope` share
    /// (files below `min_size` are left out), smallest first: the size groups of ARCHITECTURE §7.1.
    pub fn shared_sizes(
        &self,
        scope: &[LocationId],
        min_size: u64,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<u64>> {
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT size FROM item WHERE {} AND {HASHABLE} AND size > ?2 \
             GROUP BY size HAVING count(*) > 1 ORDER BY size LIMIT ?3",
            in_scope(scope)
        ))?;
        stmt.query_map(
            params![
                i64::try_from(min_size).unwrap_or(i64::MAX),
                after.map_or(-1, |s| i64::try_from(s).unwrap_or(i64::MAX)),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            |r| Ok(u64::try_from(r.get::<_, i64>(0)?).unwrap_or(0)),
        )?
        .collect()
    }

    /// Up to `limit` hashable Items of this size in `scope` that have no quick hash, by ID
    /// after `after`.
    pub fn unhashed_of_size(
        &self,
        scope: &[LocationId],
        size: u64,
        after: Option<ItemId>,
        limit: usize,
    ) -> Result<Vec<Item>> {
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ITEM_COLUMNS} FROM item WHERE {} AND {HASHABLE} AND size = ?1 \
               AND quick_hash IS NULL AND id > ?2 ORDER BY id LIMIT ?3",
            in_scope(scope)
        ))?;
        let size = i64::try_from(size).unwrap_or(i64::MAX);
        stmt.query_map(
            params![
                size,
                after.map_or(i64::MIN, |i| i.0),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            read_item,
        )?
        .collect()
    }

    /// The quick hashes two or more hashable Items of this size share, of which some Item still
    /// lacks its full hash: the collisions the full hash has to settle.
    pub fn quick_collisions(&self, scope: &[LocationId], size: u64) -> Result<Vec<[u8; 32]>> {
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT quick_hash FROM item WHERE {} AND {HASHABLE} AND size = ?1 AND quick_hash IS NOT NULL \
             GROUP BY quick_hash HAVING count(*) > 1 AND count(full_hash) < count(*)",
            in_scope(scope)
        ))?;
        stmt.query_map([i64::try_from(size).unwrap_or(i64::MAX)], |r| r.get(0))?
            .collect()
    }

    /// Up to `limit` Items of this size and quick hash that lack a full hash, by ID after `after`.
    pub fn without_full_hash(
        &self,
        scope: &[LocationId],
        size: u64,
        quick: &[u8; 32],
        after: Option<ItemId>,
        limit: usize,
    ) -> Result<Vec<Item>> {
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ITEM_COLUMNS} FROM item WHERE {} AND {HASHABLE} AND size = ?1 \
               AND quick_hash = ?2 AND full_hash IS NULL AND id > ?3 ORDER BY id LIMIT ?4",
            in_scope(scope)
        ))?;
        stmt.query_map(
            params![
                i64::try_from(size).unwrap_or(i64::MAX),
                quick,
                after.map_or(i64::MIN, |i| i.0),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            read_item,
        )?
        .collect()
    }

    /// Stores hashes, in one transaction, and marks those Items hashed at `at`. An Item that is
    /// gone, or whose ID or content stamp changed since the hash job read it, is skipped (its
    /// hashes were cleared by the rescan that saw the change). Returns how many were stored.
    pub fn store_hashes(&mut self, hashes: &[HashUpdate], at: Timestamp) -> Result<usize> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stored = 0;
        {
            let mut update = tx.prepare_cached(
                "UPDATE item SET quick_hash = ?1, full_hash = coalesce(?2, full_hash), hashed_at = ?3 \
                 WHERE id = ?4 AND file_id IS ?5 AND size = ?6 AND modified_at = ?7 \
                   AND changed_at IS ?8 AND is_placeholder = 0",
            )?;
            for h in hashes {
                stored += update.execute(params![
                    h.quick,
                    h.full,
                    at.0,
                    h.item.0,
                    h.file.map(|f| f.0.to_be_bytes()),
                    i64::try_from(h.size).unwrap_or(i64::MAX),
                    h.modified.0,
                    h.changed.map(|t| t.0),
                ])?;
            }
        }
        tx.commit()?;
        Ok(stored)
    }

    /// The sets of hashable Items in `scope` that share a size and a full hash, as `(size, hash)`
    /// pairs, streamed to `f` (which returns whether to go on).
    pub fn for_each_duplicate_set(
        &self,
        scope: &[LocationId],
        min_size: u64,
        f: &mut dyn FnMut(u64, [u8; 32]) -> Result<bool>,
    ) -> Result<()> {
        if scope.is_empty() {
            return Ok(());
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT size, full_hash FROM item WHERE full_hash IS NOT NULL AND {} AND {HASHABLE} \
             GROUP BY full_hash, size HAVING count(*) > 1",
            in_scope(scope)
        ))?;
        let mut rows = stmt.query([i64::try_from(min_size).unwrap_or(i64::MAX)])?;
        while let Some(r) = rows.next()? {
            let size = u64::try_from(r.get::<_, i64>(0)?).unwrap_or(0);
            if !f(size, r.get(1)?)? {
                break;
            }
        }
        Ok(())
    }

    /// The hashable Items in `scope` with this size and full hash, with the kind of their Location
    /// (a Documents folder makes a copy preferred), by ID.
    pub fn items_with_hash(
        &self,
        scope: &[LocationId],
        size: u64,
        full_hash: &[u8; 32],
    ) -> Result<Vec<(Item, bool)>> {
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ITEM_COLUMNS}, {IN_DOCUMENTS} \
             FROM item WHERE {} AND is_placeholder = 0 AND kind = 'file' AND size = ?1 AND full_hash = ?2 \
             ORDER BY id",
            in_scope(scope)
        ))?;
        stmt.query_map(
            params![i64::try_from(size).unwrap_or(i64::MAX), full_hash],
            read_item_in_documents,
        )?
        .collect()
    }
}

/// The page query of [`IndexDb::candidates`]: `?1`/`?2` the cursor, `?3` the detector. The
/// keyset is written as a range on the index's first column (`reclaim_bytes <= ?1`) plus the
/// tie-break, so SQLite seeks instead of scanning from the top.
fn candidates_sql(one_detector: bool, limit: usize) -> String {
    format!(
        "SELECT c.item_id, c.detector, c.confidence, c.reason_code, c.reason_params_json, \
           c.reclaim_bytes, c.group_id FROM candidate c INDEXED BY {} \
         JOIN item i ON i.id = c.item_id JOIN location l ON l.id = i.location_id \
         WHERE {} c.reclaim_bytes <= ?1 AND (c.reclaim_bytes < ?1 OR c.item_id > ?2) \
           AND l.enabled = 1 AND l.online = 1 \
         ORDER BY c.reclaim_bytes DESC, c.item_id LIMIT {}",
        if one_detector {
            "candidate_detector_rank"
        } else {
            "candidate_rank"
        },
        if one_detector {
            "c.detector = ?3 AND"
        } else {
            ""
        },
        limit + 1
    )
}

const STAGE_INSERT: &str = "INSERT OR REPLACE INTO candidate_stage (item_id, detector, confidence, \
       reason_code, reason_params_json, reclaim_bytes, group_id, computed_at) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";

fn stage_one(
    insert: &mut rusqlite::CachedStatement,
    c: &Candidate,
    group: Option<i64>,
    at: Timestamp,
) -> Result<()> {
    insert.execute(params![
        c.item.0,
        c.detector.code(),
        c.confidence.code(),
        c.reason.code.code(),
        c.reason.params_json(),
        i64::try_from(c.reclaim_bytes).unwrap_or(i64::MAX),
        group,
        at.0,
    ])?;
    Ok(())
}

/// Whether the Item's Location is a Documents folder: a column after [`ITEM_COLUMNS`].
const IN_DOCUMENTS: &str = "(SELECT kind = 'documents' FROM location WHERE id = item.location_id)";

fn read_item_in_documents(r: &SqlRow) -> Result<(Item, bool)> {
    Ok((read_item(r)?, r.get::<_, bool>(ITEM_COLUMN_COUNT)?))
}

fn read_group(r: &SqlRow) -> Result<DuplicateGroup> {
    Ok(DuplicateGroup {
        id: GroupId(r.get(0)?),
        size: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
        full_hash: r.get(2)?,
        suggested_keep: r.get::<_, Option<i64>>(3)?.map(ItemId),
    })
}

#[cfg(test)]
mod tests;
