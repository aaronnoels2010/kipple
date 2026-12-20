// SPDX-License-Identifier: GPL-3.0-or-later
use kipple_core::detect::Reason;
use kipple_core::detect::ReasonCode;
use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::location::{
    Location, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
};

use super::*;

use kipple_core::time::DAY_NS as DAY;
const NOW: i64 = 1_000 * DAY;

fn location(id: i64, root: &str, kind: LocationKind) -> Location {
    Location {
        id: LocationId(id),
        path: root.into(),
        kind,
        enabled: true,
        volume: VolumeId("v".into()),
        online: true,
        last_seen_online: None,
        caps: VolumeCaps {
            trash: TrashSupport::Yes,
            case_sensitive: false,
            stable_file_ids: true,
            storage: StorageKind::Ssd,
        },
        in_sync_root: false,
    }
}

struct Fixture {
    db: IndexDb,
    next_file_id: u128,
}

impl Fixture {
    fn new() -> Self {
        let mut db = IndexDb::open_in_memory().unwrap();
        db.put_location(&location(
            1,
            "/d",
            LocationKind::UserFolder(UserFolder::Downloads),
        ))
        .unwrap();
        db.put_location(&location(
            2,
            "/docs",
            LocationKind::UserFolder(UserFolder::Documents),
        ))
        .unwrap();
        Self {
            db,
            next_file_id: 1,
        }
    }

    fn add(
        &mut self,
        location: i64,
        path: &str,
        kind: ItemKind,
        size: u64,
        age_days: i64,
    ) -> ItemId {
        let name = Path::new(path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        self.next_file_id += 1;
        let item = Item {
            id: None,
            location: LocationId(location),
            kind,
            identity: Identity {
                volume: VolumeId("v".into()),
                file: Some(FileId(self.next_file_id)),
                path: path.into(),
            },
            content: ContentStamp {
                size,
                modified: Timestamp(NOW - age_days * DAY),
                changed: Some(Timestamp(NOW - age_days * DAY)),
                hash: None,
            },
            created: None,
            category: TypeCategory::of(kind, &name, false),
            is_hidden: false,
            is_placeholder: false,
            is_screenshot: false,
            is_os_metadata: name.starts_with("._"),
        };
        self.db
            .upsert_items(&[item], Timestamp(1))
            .unwrap()
            .remove(0)
    }

    fn sql(&self, sql: &str, p: impl rusqlite::Params) {
        self.db.conn.execute(sql, p).unwrap();
    }

    fn rows(&self, scan: RowScan) -> Vec<String> {
        let mut found = Vec::new();
        self.db
            .for_each_row(&scan, &[LocationId(1), LocationId(2)], &mut |r| {
                found.push(r.name);
                true
            })
            .unwrap();
        found.sort();
        found
    }
}

fn before(days: i64) -> Timestamp {
    Timestamp(NOW - days * DAY)
}

#[test]
fn the_row_scans_select_what_their_rule_could_accept() {
    let mut f = Fixture::new();
    f.add(1, "/d/old.dmg", ItemKind::File, 5, 90);
    f.add(1, "/d/new.dmg", ItemKind::File, 5, 2);
    let used = f.add(1, "/d/used.pkg", ItemKind::File, 5, 90);
    f.sql(
        "UPDATE item SET last_used_at = ?1 WHERE id = ?2",
        params![NOW - DAY, used.0],
    );
    assert_eq!(
        f.rows(RowScan::Installers {
            last_active_before: before(30)
        }),
        ["old.dmg"]
    );

    f.add(1, "/d/a.zip", ItemKind::File, 5, 1);
    f.add(1, "/d/a.txt", ItemKind::File, 5, 1);
    assert_eq!(f.rows(RowScan::Archives), ["a.zip"]);

    f.add(1, "/d/x.crdownload", ItemKind::File, 5, 3);
    f.add(1, "/d/fresh.part", ItemKind::File, 5, 0);
    assert_eq!(
        f.rows(RowScan::PartialDownloads {
            modified_before: before(1)
        }),
        ["x.crdownload"]
    );

    f.add(1, "/d/zero.txt", ItemKind::File, 0, 30);
    f.add(1, "/d/._zero", ItemKind::File, 0, 30);
    assert_eq!(
        f.rows(RowScan::EmptyFiles {
            last_active_before: before(7)
        }),
        ["zero.txt"],
        "OS metadata is left out"
    );

    f.add(1, "/d/big.iso", ItemKind::File, 5000, 500);
    f.add(1, "/d/medium.iso", ItemKind::File, 500, 500);
    assert_eq!(
        f.rows(RowScan::LargeFiles {
            min_size: 1000,
            last_active_before: before(365)
        }),
        ["big.iso"]
    );

    let shot = f.add(1, "/d/shot.png", ItemKind::File, 5, 60);
    f.sql(
        "UPDATE item SET type_category = 'screenshots', is_screenshot = 1 WHERE id = ?1",
        [shot.0],
    );
    assert_eq!(
        f.rows(RowScan::Screenshots {
            last_active_before: before(30)
        }),
        ["shot.png"]
    );
}

#[test]
fn empty_dirs_have_no_children_but_os_metadata_and_a_scope_limits_the_scan() {
    let mut f = Fixture::new();
    f.add(1, "/d/empty", ItemKind::Dir, 0, 30);
    f.add(1, "/d/full", ItemKind::Dir, 0, 30);
    f.add(1, "/d/full/a.txt", ItemKind::File, 1, 30);
    f.add(1, "/d/meta only", ItemKind::Dir, 0, 30);
    f.add(1, "/d/meta only/._x", ItemKind::File, 4096, 30);
    f.add(1, "/d/fresh", ItemKind::Dir, 0, 1);
    let scan = RowScan::EmptyDirs {
        last_active_before: before(7),
    };
    assert_eq!(f.rows(scan), ["empty", "meta only"]);

    let mut seen = 0;
    f.db.for_each_row(&scan, &[LocationId(2)], &mut |_| {
        seen += 1;
        true
    })
    .unwrap();
    assert_eq!(seen, 0, "another Location");
    f.db.for_each_row(&scan, &[], &mut |_| unreachable!())
        .unwrap();
    let mut first_only = 0;
    f.db.for_each_row(&scan, &[LocationId(1)], &mut |_| {
        first_only += 1;
        false
    })
    .unwrap();
    assert_eq!(first_only, 1, "the callback can stop the stream");
}

#[test]
fn an_extracted_folder_must_have_children() {
    let mut f = Fixture::new();
    f.add(1, "/d/Foo", ItemKind::Dir, 0, 1);
    f.add(1, "/d/Foo/readme", ItemKind::File, 1, 1);
    f.add(1, "/d/Bar", ItemKind::Dir, 0, 1);
    f.add(1, "/d/Baz", ItemKind::File, 1, 1);
    let has = |name| {
        f.db.nonempty_dir(LocationId(1), Path::new("/d"), name)
            .unwrap()
            .is_some()
    };
    assert!(has("foo"), "names compare without case");
    assert_eq!(
        f.db.nonempty_dir(LocationId(1), Path::new("/d"), "foo")
            .unwrap(),
        Some(PathBuf::from("/d/Foo")),
        "its real name"
    );
    assert!(!has("Bar"), "empty");
    assert!(!has("Baz"), "a file");
    assert!(!has("Nope"));
}

fn candidate(item: ItemId, detector: DetectorId, reclaim: u64) -> Candidate {
    Candidate {
        item,
        detector,
        confidence: Confidence::Medium,
        reason: Reason::new(ReasonCode::EmptyFile).int("age_days", 9),
        reclaim_bytes: reclaim,
        group: None,
    }
}

#[test]
fn a_run_replaces_the_detectors_candidates_in_scope_only_when_published() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 10, 1);
    let b = f.add(1, "/d/b", ItemKind::File, 20, 1);
    let other = f.add(2, "/docs/c", ItemKind::File, 30, 1);
    let all = [LocationId(1), LocationId(2)];
    f.db.stage_candidates(
        &[
            candidate(a, DetectorId::EmptyFile, 10),
            candidate(other, DetectorId::EmptyFile, 30),
        ],
        Timestamp(5),
    )
    .unwrap();
    assert!(
        f.db.candidates(None, None, 10)
            .unwrap()
            .candidates
            .is_empty(),
        "staged is invisible"
    );
    f.db.replace_candidates(DetectorId::EmptyFile, &all)
        .unwrap();
    let got = f.db.candidates(None, None, 10).unwrap();
    assert_eq!(
        got.candidates.iter().map(|c| c.item).collect::<Vec<_>>(),
        [other, a],
        "biggest first"
    );
    assert_eq!(
        got.candidates[0].reason_params_json.as_deref(),
        Some(r#"{"age_days":9}"#)
    );

    // A second run for Location 1 only: Location 2's candidates stay, a is replaced by b.
    f.db.stage_candidates(&[candidate(b, DetectorId::EmptyFile, 20)], Timestamp(6))
        .unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1)])
        .unwrap();
    let got = f.db.candidates(None, None, 10).unwrap();
    assert_eq!(
        got.candidates.iter().map(|c| c.item).collect::<Vec<_>>(),
        [other, b]
    );

    // Another detector isn't touched.
    f.db.stage_candidates(&[candidate(a, DetectorId::LargeOld, 10)], Timestamp(7))
        .unwrap();
    f.db.replace_candidates(DetectorId::LargeOld, &all).unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &all)
        .unwrap();
    assert_eq!(
        f.db.candidates(None, None, 10).unwrap().candidates.len(),
        1,
        "an empty run clears the detector"
    );
    assert_eq!(
        f.db.candidates(Some(DetectorId::LargeOld), None, 10)
            .unwrap()
            .candidates
            .len(),
        1
    );
}

#[test]
fn candidates_of_an_offline_location_are_kept_but_hidden() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 10, 1);
    let c = f.add(2, "/docs/c", ItemKind::File, 30, 1);
    f.db.stage_candidates(
        &[
            candidate(a, DetectorId::EmptyFile, 10),
            candidate(c, DetectorId::EmptyFile, 30),
        ],
        Timestamp(5),
    )
    .unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1), LocationId(2)])
        .unwrap();
    let mut offline = location(2, "/docs", LocationKind::UserFolder(UserFolder::Documents));
    offline.online = false;
    f.db.put_location(&offline).unwrap();
    assert_eq!(f.db.candidates(None, None, 10).unwrap().candidates.len(), 1);
    assert_eq!(
        f.db.candidate_summary().unwrap(),
        [DetectorSummary {
            detector: DetectorId::EmptyFile,
            count: 1,
            reclaim_bytes: 10
        }]
    );
    // A run for the online Location leaves the offline one's stored candidates alone.
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1)])
        .unwrap();
    let mut online = offline.clone();
    online.online = true;
    f.db.put_location(&online).unwrap();
    assert_eq!(
        f.db.candidates(None, None, 10).unwrap().candidates.len(),
        1,
        "c is back, a was cleared by the run"
    );
}

#[test]
fn candidates_page_by_keyset_and_vanish_with_their_item() {
    let mut f = Fixture::new();
    let ids: Vec<_> = (0..5)
        .map(|i| f.add(1, &format!("/d/f{i}"), ItemKind::File, 10, 1))
        .collect();
    let cs: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| candidate(*id, DetectorId::EmptyFile, if i < 3 { 10 } else { 50 }))
        .collect();
    f.db.stage_candidates(&cs, Timestamp(5)).unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1)])
        .unwrap();
    let first = f.db.candidates(None, None, 2).unwrap();
    let second = f.db.candidates(None, first.next, 2).unwrap();
    let third = f.db.candidates(None, second.next, 2).unwrap();
    let all: Vec<_> = [first.clone(), second.clone(), third.clone()]
        .iter()
        .flat_map(|p| p.candidates.iter().map(|c| c.item))
        .collect();
    assert_eq!(all, [ids[3], ids[4], ids[0], ids[1], ids[2]]);
    assert!(third.next.is_none() && first.next.is_some());
    f.db.delete_items(&[ids[0]]).unwrap();
    assert_eq!(
        f.db.candidate_summary().unwrap()[0].count,
        4,
        "the foreign key cascades"
    );
}

#[test]
fn marks_can_delete_candidates_by_item_folder_or_detector() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/x/a", ItemKind::File, 1, 1);
    let b = f.add(1, "/d/x/y/b", ItemKind::File, 1, 1);
    let c = f.add(1, "/d/xx/c", ItemKind::File, 1, 1);
    let cs = [a, b, c].map(|i| candidate(i, DetectorId::EmptyFile, 1));
    f.db.stage_candidates(&cs, Timestamp(5)).unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1)])
        .unwrap();
    assert_eq!(
        f.db.delete_candidates_under(LocationId(1), Path::new("/d/x"))
            .unwrap(),
        2,
        "not the sibling /d/xx"
    );
    assert_eq!(f.db.delete_candidates_of_item(c).unwrap(), 1);
    f.db.stage_candidates(&cs, Timestamp(6)).unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1)])
        .unwrap();
    assert_eq!(
        f.db.delete_candidates_of_detector(DetectorId::EmptyFile)
            .unwrap(),
        3
    );
}

#[test]
fn hash_jobs_walk_size_groups_and_collisions() {
    let mut f = Fixture::new();
    let all = [LocationId(1), LocationId(2)];
    let a = f.add(1, "/d/a", ItemKind::File, 2000, 1);
    let b = f.add(2, "/docs/b", ItemKind::File, 2000, 1);
    let c = f.add(1, "/d/c", ItemKind::File, 2000, 1);
    f.add(1, "/d/lonely", ItemKind::File, 3000, 1);
    f.add(1, "/d/tiny1", ItemKind::File, 10, 1);
    f.add(1, "/d/tiny2", ItemKind::File, 10, 1);
    let cloud = f.add(1, "/d/cloud1", ItemKind::File, 4000, 1);
    let cloud2 = f.add(1, "/d/cloud2", ItemKind::File, 4000, 1);
    f.sql(
        "UPDATE item SET is_placeholder = 1 WHERE id IN (?1, ?2)",
        [cloud.0, cloud2.0],
    );
    assert_eq!(
        f.db.shared_sizes(&all, 1024, None, 10).unwrap(),
        [2000],
        "no singles, tiny files or placeholders"
    );
    assert_eq!(
        f.db.shared_sizes(&all, 1024, Some(2000), 10).unwrap(),
        Vec::<u64>::new()
    );
    assert_eq!(
        f.db.shared_sizes(&[LocationId(1)], 1024, None, 10).unwrap(),
        [2000],
        "a and c"
    );
    assert_eq!(
        f.db.shared_sizes(&[LocationId(2)], 1024, None, 10).unwrap(),
        Vec::<u64>::new()
    );

    let todo = f.db.unhashed_of_size(&all, 2000, None, 2).unwrap();
    assert_eq!(
        todo.iter().map(|i| i.id.unwrap()).collect::<Vec<_>>(),
        [a, b]
    );
    let next = f.db.unhashed_of_size(&all, 2000, Some(b), 2).unwrap();
    assert_eq!(next.iter().map(|i| i.id.unwrap()).collect::<Vec<_>>(), [c]);

    let stamp = |i: &Item, quick: u8| HashUpdate {
        item: i.id.unwrap(),
        file: i.identity.file,
        size: i.content.size,
        modified: i.content.modified,
        changed: i.content.changed,
        quick: [quick; 32],
        full: None,
    };
    let mut updates: Vec<_> = todo.iter().map(|i| stamp(i, 1)).collect();
    updates.push(stamp(&next[0], 2));
    assert_eq!(f.db.store_hashes(&updates, Timestamp(9)).unwrap(), 3);
    assert!(
        f.db.unhashed_of_size(&all, 2000, None, 10)
            .unwrap()
            .is_empty()
    );

    assert_eq!(
        f.db.quick_collisions(&all, 2000).unwrap(),
        [[1; 32]],
        "a and b collide, c doesn't"
    );
    let need =
        f.db.without_full_hash(&all, 2000, &[1; 32], None, 10)
            .unwrap();
    assert_eq!(
        need.iter().map(|i| i.id.unwrap()).collect::<Vec<_>>(),
        [a, b]
    );

    let full = |i: &Item| HashUpdate {
        full: Some([7; 32]),
        ..stamp(i, 1)
    };
    f.db.store_hashes(&need.iter().map(full).collect::<Vec<_>>(), Timestamp(10))
        .unwrap();
    assert!(
        f.db.quick_collisions(&all, 2000).unwrap().is_empty(),
        "settled"
    );

    let mut sets = Vec::new();
    f.db.for_each_duplicate_set(&all, 1024, &mut |size, hash| {
        sets.push((size, hash));
        Ok(true)
    })
    .unwrap();
    assert_eq!(sets, [(2000, [7; 32])]);
    let with = f.db.items_with_hash(&all, 2000, &[7; 32]).unwrap();
    assert_eq!(
        with.iter()
            .map(|(i, d)| (i.id.unwrap(), *d))
            .collect::<Vec<_>>(),
        [(a, false), (b, true)]
    );
}

#[test]
fn a_hash_read_before_the_file_changed_is_not_stored() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 2000, 1);
    let item = f.db.item(a).unwrap().unwrap();
    let update = HashUpdate {
        item: a,
        file: item.identity.file,
        size: 2000,
        modified: item.content.modified,
        changed: item.content.changed,
        quick: [1; 32],
        full: None,
    };
    f.sql(
        "UPDATE item SET modified_at = modified_at + 1 WHERE id = ?1",
        [a.0],
    );
    assert_eq!(
        f.db.store_hashes(std::slice::from_ref(&update), Timestamp(1))
            .unwrap(),
        0
    );
    f.sql(
        "UPDATE item SET modified_at = modified_at - 1 WHERE id = ?1",
        [a.0],
    );
    assert_eq!(f.db.store_hashes(&[update], Timestamp(1)).unwrap(), 1);
}

#[test]
fn duplicate_groups_store_their_candidates_and_drop_when_unreferenced() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 2000, 1);
    let b = f.add(1, "/d/b", ItemKind::File, 2000, 1);
    let write = DuplicateGroupWrite {
        size: 2000,
        full_hash: [7; 32],
        keep: a,
        candidates: vec![candidate(b, DetectorId::Duplicate, 2000)],
    };
    f.db.stage_duplicate_groups(&[write], Timestamp(5)).unwrap();
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    let groups = f.db.duplicate_groups(None, 10).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!((groups[0].size, groups[0].suggested_keep), (2000, Some(a)));
    let candidates =
        f.db.candidates(Some(DetectorId::Duplicate), None, 10)
            .unwrap()
            .candidates;
    assert_eq!(candidates[0].group, Some(groups[0].id));
    let members = f.db.group_members(groups[0].id).unwrap();
    assert_eq!(
        members
            .iter()
            .map(|(i, _)| i.id.unwrap())
            .collect::<Vec<_>>(),
        [a, b]
    );
    assert_eq!(
        f.db.duplicate_group(groups[0].id).unwrap().unwrap(),
        groups[0]
    );

    // The next run finds nothing: the group goes too.
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    assert!(f.db.duplicate_groups(None, 10).unwrap().is_empty());
    assert_eq!(f.db.duplicate_group(groups[0].id).unwrap(), None);
}

#[test]
fn a_folder_is_found_by_file_id_after_a_move() {
    let mut f = Fixture::new();
    let id = f.add(1, "/d/new place", ItemKind::Dir, 0, 1);
    let item = f.db.item(id).unwrap().unwrap();
    let found =
        f.db.dir_path_by_file_id(&VolumeId("v".into()), item.identity.file.unwrap())
            .unwrap();
    assert_eq!(found, Some(PathBuf::from("/d/new place")));
    assert_eq!(
        f.db.dir_path_by_file_id(&VolumeId("v".into()), FileId(999))
            .unwrap(),
        None
    );
}

fn dup_write(keep: ItemId, candidate_item: ItemId) -> DuplicateGroupWrite {
    DuplicateGroupWrite {
        size: 2000,
        full_hash: [7; 32],
        keep,
        candidates: vec![Candidate {
            reason: Reason::new(ReasonCode::DuplicateOf)
                .int("copies", 2)
                .int("keep", keep.0),
            ..candidate(candidate_item, DetectorId::Duplicate, 2000)
        }],
    }
}

fn stored_groups(db: &IndexDb) -> i64 {
    db.conn
        .query_row("SELECT count(*) FROM duplicate_group", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn staged_duplicate_groups_are_invisible_until_published_and_go_when_discarded() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 2000, 1);
    let b = f.add(1, "/d/b", ItemKind::File, 2000, 1);
    f.db.stage_duplicate_groups(&[dup_write(a, b)], Timestamp(5))
        .unwrap();
    assert_eq!(stored_groups(&f.db), 0, "staged, not stored");
    // A cancelled run: nothing of it is left.
    f.db.discard_staged_candidates(DetectorId::Duplicate)
        .unwrap();
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    assert_eq!(stored_groups(&f.db), 0);

    // A finished one keeps the group's ID, also for a second group staged later.
    f.db.stage_duplicate_groups(&[dup_write(a, b)], Timestamp(5))
        .unwrap();
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    let first = f.db.duplicate_groups(None, 10).unwrap()[0].id;
    f.db.stage_duplicate_groups(&[dup_write(b, a)], Timestamp(6))
        .unwrap();
    assert_eq!(
        stored_groups(&f.db),
        1,
        "the old group stays until the swap"
    );
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    let groups = f.db.duplicate_groups(None, 10).unwrap();
    assert_eq!(groups.len(), 1);
    assert!(groups[0].id > first, "a fresh ID, never a reused one");
    assert_eq!(groups[0].suggested_keep, Some(b));
}

#[test]
fn a_staged_candidate_of_an_item_removed_meanwhile_is_dropped_on_publish() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 2000, 1);
    let b = f.add(1, "/d/b", ItemKind::File, 2000, 1);
    f.db.stage_candidates(&[candidate(a, DetectorId::EmptyFile, 1)], Timestamp(5))
        .unwrap();
    f.db.stage_duplicate_groups(&[dup_write(a, b)], Timestamp(5))
        .unwrap();
    f.db.delete_items(&[a]).unwrap();
    f.db.replace_candidates(DetectorId::EmptyFile, &[LocationId(1)])
        .unwrap();
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    assert!(
        f.db.candidates(None, None, 10)
            .unwrap()
            .candidates
            .iter()
            .all(|c| c.item != a)
    );
    let group = f.db.duplicate_groups(None, 10).unwrap()[0].clone();
    assert_eq!(group.suggested_keep, None, "the kept copy is gone");
}

#[test]
fn the_copy_to_keep_can_be_switched_within_its_group() {
    let mut f = Fixture::new();
    let a = f.add(1, "/d/a", ItemKind::File, 2000, 1);
    let b = f.add(1, "/d/b", ItemKind::File, 2000, 1);
    let stranger = f.add(1, "/d/c", ItemKind::File, 2000, 1);
    f.db.stage_duplicate_groups(&[dup_write(a, b)], Timestamp(5))
        .unwrap();
    f.db.replace_candidates(DetectorId::Duplicate, &[LocationId(1)])
        .unwrap();
    let group = f.db.duplicate_groups(None, 10).unwrap()[0].id;
    assert!(f.db.set_group_keep(group, b, Timestamp(9)).unwrap());
    assert_eq!(
        f.db.duplicate_group(group).unwrap().unwrap().suggested_keep,
        Some(b)
    );
    let c =
        f.db.candidate_of(a, DetectorId::Duplicate)
            .unwrap()
            .unwrap();
    assert_eq!(c.group, Some(group));
    assert_eq!(
        c.reason_params_json.as_deref(),
        Some(&*format!(r#"{{"copies":2,"keep":{}}}"#, b.0))
    );
    assert_eq!(f.db.candidate_of(b, DetectorId::Duplicate).unwrap(), None);
    // Not a member: nothing changes.
    assert!(!f.db.set_group_keep(group, stranger, Timestamp(9)).unwrap());
    assert!(!f.db.set_group_keep(GroupId(999), a, Timestamp(9)).unwrap());
    assert!(
        f.db.set_group_keep(group, b, Timestamp(9)).unwrap(),
        "already kept"
    );
}

/// The query plan of `sql`, one line per step.
fn plan_of(db: &IndexDb, sql: &str) -> String {
    let mut stmt = db
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let rows: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    rows.join("\n")
}

#[test]
fn candidate_pages_and_lookups_seek_in_an_index() {
    let f = Fixture::new();
    for one in [false, true] {
        let sql = candidates_sql(one, 100)
            .replace("?1", "100")
            .replace("?2", "5")
            .replace("?3", "'duplicate'");
        let plan = plan_of(&f.db, &sql);
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        assert!(plan.contains("candidate_"), "{plan}");
    }
    let plan = plan_of(&f.db, "SELECT item_id FROM candidate WHERE group_id = 3");
    assert!(plan.contains("candidate_group"), "{plan}");
    let plan = plan_of(
        &f.db,
        "SELECT path FROM item WHERE file_id = x'00' AND volume_id = 'v' AND kind = 'dir' LIMIT 1",
    );
    assert!(plan.contains("item_dir_file_id"), "{plan}");
}

#[test]
fn scanned_totals_count_the_files_of_online_locations() {
    let mut f = Fixture::new();
    f.add(1, "/d/a", ItemKind::File, 10, 1);
    f.add(1, "/d/._a", ItemKind::File, 4, 1);
    f.add(1, "/d/sub", ItemKind::Dir, 0, 1);
    f.add(2, "/docs/c", ItemKind::File, 30, 1);
    assert_eq!(f.db.scanned_totals().unwrap(), (2, 40));
    let mut offline = location(2, "/docs", LocationKind::UserFolder(UserFolder::Documents));
    offline.online = false;
    f.db.put_location(&offline).unwrap();
    assert_eq!(
        f.db.scanned_totals().unwrap(),
        (1, 10),
        "OS metadata and offline left out"
    );
}
