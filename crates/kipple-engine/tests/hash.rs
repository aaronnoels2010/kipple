// SPDX-License-Identifier: GPL-3.0-or-later
//! Lazy hashing and the duplicate detector (K-5.2) against real temp trees: size groups, quick
//! hashes, full hashes only for collisions, placeholders never read, keep rules, marks, and the
//! re-hash that confirms a copy at apply time.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

#[path = "index_world/mod.rs"]
mod common;

use common::*;
use kipple_core::detect::{DetectorId, KeepRule};
use kipple_core::location::LocationId;
use kipple_core::marks::MarkKind;
use kipple_engine::detect::{DetectConfig, DetectPorts, detect, keep_for_group};
use kipple_engine::hash::{
    HashPorts, HashSummary, QUICK_BLOCK, confirm_full_hash, hash_slice, readable_scope,
};
use kipple_engine::marks::{MarkRequest, keep_copy, set_mark};
use kipple_platform::fake::{FakeInstalledApps, FakePlaceholders};
use kipple_platform::{NativeDirectories, Os};

fn hash_all(w: &mut World) -> HashSummary {
    let ports = HashPorts {
        volumes: &w.volumes,
        placeholders: &w.placeholders,
    };
    let scope = readable_scope(&w.index, &w.volumes).unwrap();
    kipple_engine::hash::hash_all(&scope, 1024, &mut w.index, &ports, &(), now()).unwrap()
}

fn find_duplicates(w: &mut World, rule: KeepRule) {
    let installed = FakeInstalledApps::default();
    let ports = DetectPorts {
        volumes: &w.volumes,
        directories: &NativeDirectories,
        installed: &installed,
    };
    let mut config = DetectConfig::new(Os::MacOs);
    config.keep_rule = rule;
    detect(
        &mut w.index,
        &mut w.state,
        &ports,
        &config,
        &[DetectorId::Duplicate],
        &(),
        now(),
    )
    .unwrap();
}

/// (quick hash set, full hash set) of the file at `rel` under the temp folder.
fn hashes(w: &World, rel: &str) -> (bool, bool) {
    let path = w.base.join(rel);
    let item = w.item(&path);
    rusqlite::Connection::open(&w.db)
        .unwrap()
        .query_row(
            "SELECT quick_hash IS NOT NULL, full_hash IS NOT NULL FROM item WHERE id = ?1",
            [item.id.unwrap().0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn block(byte: u8, len: usize) -> Vec<u8> {
    vec![byte; len]
}

#[test]
fn only_files_that_share_a_size_are_hashed_and_only_collisions_are_read_whole() {
    let mut w = world();
    let d = w.downloads();
    let big = 3 * QUICK_BLOCK as usize;
    file(&d.join("a.bin"), block(1, 2000));
    file(&d.join("b.bin"), block(1, 2000));
    file(&d.join("c.bin"), block(2, 2000));
    file(&d.join("alone.bin"), block(3, 3000));
    // Same size, same first and last block, different middle: a quick-hash collision that the
    // full hash must settle.
    let mut x = block(5, big);
    let mut y = block(5, big);
    x[big / 2] = 6;
    y[big / 2] = 7;
    file(&d.join("x.bin"), x);
    file(&d.join("y.bin"), y);
    // Same size, different ends: the quick hash already tells them apart.
    file(&d.join("p.bin"), block(8, big + 1));
    file(&d.join("q.bin"), block(9, big + 1));
    w.scan();
    let summary = hash_all(&mut w);

    assert_eq!(
        hashes(&w, "Downloads/alone.bin"),
        (false, false),
        "no other file this size"
    );
    assert_eq!(
        hashes(&w, "Downloads/c.bin"),
        (true, true),
        "small files come whole"
    );
    assert_eq!(
        hashes(&w, "Downloads/p.bin"),
        (true, false),
        "told apart by the ends alone"
    );
    assert_eq!(
        hashes(&w, "Downloads/x.bin"),
        (true, true),
        "a collision: read whole"
    );
    assert_eq!(hashes(&w, "Downloads/y.bin"), (true, true));
    assert_eq!(summary.quick, 8 - 1);
    assert_eq!(summary.sizes, 3);
    // Reads: 3 small files whole, 2×128 KiB of ends for each pair, and 2 full passes of `big`.
    let expected = 3 * 2000 + 4 * 2 * QUICK_BLOCK + 2 * big as u64;
    assert_eq!(summary.bytes, expected);
}

#[test]
fn duplicates_are_groups_of_the_same_size_and_hash_with_a_suggested_copy() {
    let mut w = world();
    let d = w.downloads();
    let docs = w.documents();
    file(&d.join("cv.pdf"), block(1, 5000));
    file(&docs.join("cv.pdf"), block(1, 5000));
    file(&d.join("cv (1).pdf"), block(1, 5000));
    file(&d.join("other.pdf"), block(2, 5000));
    file(&d.join("tiny"), block(1, 10));
    file(&d.join("tiny2"), block(1, 10));
    w.scan();
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::InDocuments);

    assert_eq!(
        w.found(Some(DetectorId::Duplicate)),
        ["Downloads/cv (1).pdf", "Downloads/cv.pdf"]
    );
    let page = w
        .index
        .candidates(Some(DetectorId::Duplicate), None, 10)
        .unwrap();
    let c = &page.candidates[0];
    assert_eq!(
        (c.reason_code.as_str(), c.reclaim_bytes, c.confidence.code()),
        ("duplicate_of", 5000, "high")
    );
    let keep = w.item(&docs.join("cv.pdf")).id.unwrap();
    assert_eq!(
        c.reason_params_json.as_deref().unwrap(),
        format!("{{\"copies\":3,\"keep\":{}}}", keep.0)
    );
    let group = w.index.duplicate_groups(None, 10).unwrap();
    assert_eq!(group.len(), 1);
    assert_eq!((group[0].size, group[0].suggested_keep), (5000, Some(keep)));
    assert_eq!(c.group, Some(group[0].id));
    assert_eq!(w.index.group_members(group[0].id).unwrap().len(), 3);
}

#[test]
fn the_keep_rule_decides_which_copy_survives() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("deep/er/copy.txt"), block(1, 2000));
    file(&d.join("shallow.txt"), block(1, 2000));
    age(&d.join("deep/er/copy.txt"), 400);
    w.scan();
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::Oldest);
    assert_eq!(
        w.found(None),
        ["Downloads/shallow.txt"],
        "the older copy is kept"
    );
    find_duplicates(&mut w, KeepRule::ShortestPath);
    assert_eq!(
        w.found(None),
        ["Downloads/deep/er/copy.txt"],
        "the shallower copy is kept"
    );
}

#[test]
fn the_resolver_can_ask_which_copy_each_rule_would_keep() {
    let mut w = world();
    let d = w.downloads();
    let docs = w.documents();
    file(&d.join("deep/er/old.txt"), block(1, 2000));
    file(&d.join("new.txt"), block(1, 2000));
    file(&docs.join("a/b/in docs.txt"), block(1, 2000));
    age(&d.join("deep/er/old.txt"), 400);
    w.scan();
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::Oldest);
    let group = w.index.duplicate_groups(None, 10).unwrap()[0].id;
    let id = |rel: &str| w.item(&w.base.join(rel)).id;
    assert_eq!(
        keep_for_group(&w.index, group, KeepRule::InDocuments).unwrap(),
        id("Documents/a/b/in docs.txt")
    );
    assert_eq!(
        keep_for_group(&w.index, group, KeepRule::Oldest).unwrap(),
        id("Downloads/deep/er/old.txt")
    );
    assert_eq!(
        keep_for_group(&w.index, group, KeepRule::ShortestPath).unwrap(),
        id("Downloads/new.txt")
    );
}

#[test]
fn the_copy_the_user_keeps_stays_kept_after_another_run() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a.txt"), block(1, 2000));
    file(&d.join("b.txt"), block(1, 2000));
    file(&d.join("c.txt"), block(1, 2000));
    age(&d.join("a.txt"), 400);
    w.scan();
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::Oldest);
    let group = w.index.duplicate_groups(None, 10).unwrap()[0].id;
    let id = |w: &World, name: &str| w.item(&d.join(name)).id.unwrap();
    let keep = |w: &World| {
        w.index
            .duplicate_group(group)
            .unwrap()
            .unwrap()
            .suggested_keep
    };
    assert_eq!(keep(&w), Some(id(&w, "a.txt")));

    // Keep b: at once, and after the next run.
    let b = id(&w, "b.txt");
    assert!(keep_copy(&mut w.index, &mut w.state, group, b, now()).unwrap());
    assert_eq!(keep(&w), Some(b));
    assert_eq!(w.found(None), ["Downloads/a.txt", "Downloads/c.txt"]);
    find_duplicates(&mut w, KeepRule::Oldest);
    assert_eq!(w.found(None), ["Downloads/a.txt", "Downloads/c.txt"]);

    // Changing one's mind: c is kept, b is a copy again.
    let group = w.index.duplicate_groups(None, 10).unwrap()[0].id;
    let c = id(&w, "c.txt");
    assert!(keep_copy(&mut w.index, &mut w.state, group, c, now()).unwrap());
    find_duplicates(&mut w, KeepRule::Oldest);
    assert_eq!(w.found(None), ["Downloads/a.txt", "Downloads/b.txt"]);
    let pins: Vec<_> = w
        .state
        .marks()
        .unwrap()
        .into_iter()
        .filter(|m| m.kind == MarkKind::Pinned)
        .collect();
    assert_eq!(pins.len(), 1, "only the copy kept is pinned");

    // Not a member of the group: nothing changes.
    let group = w.index.duplicate_groups(None, 10).unwrap()[0].id;
    file(&d.join("other.txt"), block(2, 10));
    w.scan();
    let other = id(&w, "other.txt");
    assert!(!keep_copy(&mut w.index, &mut w.state, group, other, now()).unwrap());
    assert_eq!(w.found(None), ["Downloads/a.txt", "Downloads/b.txt"]);
}

#[test]
fn a_pinned_copy_is_the_one_kept_and_a_hidden_copy_is_no_candidate() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a/x.bin"), block(1, 2000));
    file(&d.join("b/x.bin"), block(1, 2000));
    file(&d.join("c/x.bin"), block(1, 2000));
    w.scan();
    hash_all(&mut w);
    let pinned = w.item(&d.join("c/x.bin")).id.unwrap();
    let never = w.item(&d.join("b/x.bin")).id.unwrap();
    set_mark(
        &mut w.index,
        &mut w.state,
        MarkKind::Pinned,
        MarkRequest::File(pinned),
        now(),
    )
    .unwrap();
    set_mark(
        &mut w.index,
        &mut w.state,
        MarkKind::NeverSuggest,
        MarkRequest::File(never),
        now(),
    )
    .unwrap();
    find_duplicates(&mut w, KeepRule::InDocuments);
    // Both marked copies stay; with only `a` left to offer, it is the candidate: the pool of
    // kept copies is the marked ones.
    assert_eq!(w.found(None), ["Downloads/a/x.bin"]);
    let group = &w.index.duplicate_groups(None, 10).unwrap()[0];
    assert_eq!(
        group.suggested_keep,
        Some(pinned),
        "the pinned copy, not the 'never suggest' one"
    );
}

#[test]
fn nothing_is_a_duplicate_until_its_hashes_are_known_and_a_changed_file_drops_out() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a.bin"), block(1, 2000));
    file(&d.join("b.bin"), block(1, 2000));
    w.scan();
    find_duplicates(&mut w, KeepRule::Oldest);
    assert!(w.found(None).is_empty(), "no hashes yet");
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::Oldest);
    assert_eq!(w.found(None).len(), 1);
    // b changes (same size): the rescan clears its hashes, so it is no duplicate any more.
    file(&d.join("b.bin"), block(2, 2000));
    age(&d.join("b.bin"), 1);
    w.scan();
    find_duplicates(&mut w, KeepRule::Oldest);
    assert!(w.found(None).is_empty());
    // Hashing again finds the new content shares nothing.
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::Oldest);
    assert!(w.found(None).is_empty());
}

#[test]
fn a_cloud_placeholder_is_never_read() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a.bin"), block(1, 2000));
    file(&d.join("cloud.bin"), block(1, 2000));
    file(&d.join("b.bin"), block(1, 2000));
    w.scan();
    // It became a placeholder after the scan: the port says so, the index doesn't know yet.
    w.placeholders = FakePlaceholders {
        placeholders: Some(map([(d.join("cloud.bin"), true)])),
    };
    hash_all(&mut w);
    assert_eq!(hashes(&w, "Downloads/cloud.bin"), (false, false));
    assert_eq!(hashes(&w, "Downloads/a.bin"), (true, true));
    // And one the index already knows to be one is left out of the size groups altogether.
    w.sql("UPDATE item SET is_placeholder = 1, quick_hash = NULL, full_hash = NULL WHERE name = 'b.bin'");
    w.placeholders = FakePlaceholders::default();
    find_duplicates(&mut w, KeepRule::Oldest);
    assert!(w.found(None).is_empty());
}

#[test]
fn a_file_that_changed_after_the_scan_is_not_hashed() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a.bin"), block(1, 2000));
    file(&d.join("b.bin"), block(1, 2000));
    w.scan();
    file(&d.join("b.bin"), block(9, 2000));
    age(&d.join("b.bin"), 5);
    hash_all(&mut w);
    assert_eq!(hashes(&w, "Downloads/b.bin"), (false, false));
}

#[test]
fn offline_locations_are_not_hashed() {
    let mut w = world();
    let d = w.downloads();
    let docs = w.documents();
    file(&d.join("a.bin"), block(1, 2000));
    file(&docs.join("a.bin"), block(1, 2000));
    w.scan();
    let mut offline = w.locations[1].clone();
    offline.online = false;
    w.index.put_location(&offline).unwrap();
    assert_eq!(
        readable_scope(&w.index, &w.volumes).unwrap(),
        [LocationId(1)]
    );
    hash_all(&mut w);
    assert_eq!(
        hashes(&w, "Downloads/a.bin"),
        (false, false),
        "its twin is out of reach"
    );
}

#[test]
fn a_big_pass_is_sliced_and_resumes_where_it_stopped() {
    let mut w = world();
    let d = w.downloads();
    // More size groups than one slice holds.
    let groups = kipple_engine::hash::SLICE_SIZES + 5;
    for i in 0..groups {
        for copy in 0..2 {
            file(&d.join(format!("g{i}/{copy}.bin")), block(1, 1100 + i));
        }
    }
    w.scan();
    let ports = HashPorts {
        volumes: &w.volumes,
        placeholders: &w.placeholders,
    };
    let scope = readable_scope(&w.index, &w.volumes).unwrap();
    let first = hash_slice(&scope, 1024, None, &mut w.index, &ports, &(), now()).unwrap();
    assert_eq!(first.sizes as usize, kipple_engine::hash::SLICE_SIZES);
    let next = first.next.expect("more to do");
    let second = hash_slice(&scope, 1024, Some(next), &mut w.index, &ports, &(), now()).unwrap();
    assert_eq!((second.sizes as usize, second.next), (5, None));
}

#[test]
fn a_cancelled_pass_stops_between_batches() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a.bin"), block(1, 2000));
    file(&d.join("b.bin"), block(1, 2000));
    w.scan();
    let ports = HashPorts {
        volumes: &w.volumes,
        placeholders: &w.placeholders,
    };
    let scope = readable_scope(&w.index, &w.volumes).unwrap();
    let stopped = hash_slice(
        &scope,
        1024,
        None,
        &mut w.index,
        &ports,
        &CancelAt::new(1),
        now(),
    );
    assert!(matches!(
        stopped,
        Err(kipple_engine::hash::HashError::Cancelled)
    ));
}

#[test]
fn applying_re_hashes_a_copy_and_refuses_one_that_changed() {
    let mut w = world();
    let d = w.downloads();
    let path = d.join("a.bin");
    file(&path, block(1, 5000));
    let expected = *blake3::hash(&block(1, 5000)).as_bytes();
    let placeholders = FakePlaceholders::default();
    assert!(confirm_full_hash(&path, 5000, &expected, &placeholders));
    file(&path, block(2, 5000));
    assert!(
        !confirm_full_hash(&path, 5000, &expected, &placeholders),
        "same size, other content"
    );
    assert!(
        !confirm_full_hash(&path, 4999, &expected, &placeholders),
        "other size"
    );
    assert!(!confirm_full_hash(
        &d.join("missing"),
        5000,
        &expected,
        &placeholders
    ));
    let cloud = FakePlaceholders {
        placeholders: Some(map([(path.clone(), true)])),
    };
    file(&path, block(1, 5000));
    assert!(
        !confirm_full_hash(&path, 5000, &expected, &cloud),
        "never reads a placeholder"
    );
}

#[test]
fn a_placeholder_check_that_fails_counts_as_a_placeholder() {
    struct Broken;
    impl kipple_platform::Placeholders for Broken {
        fn is_placeholder(&self, _: &std::path::Path) -> kipple_platform::PortResult<bool> {
            Err(std::io::Error::other("boom").into())
        }
    }
    let mut w = world();
    let path = w.downloads().join("a.bin");
    file(&path, block(1, 5000));
    let expected = *blake3::hash(&block(1, 5000)).as_bytes();
    assert!(!confirm_full_hash(&path, 5000, &expected, &Broken));
}

#[test]
fn a_duplicate_is_trashed_only_while_it_and_the_copy_kept_still_match() {
    use kipple_core::detect::DetectorId;
    use kipple_engine::executor::TrashCheck;
    use kipple_engine::hash::ConfirmDuplicates;
    use kipple_engine::plans::source_of;

    let mut w = world();
    let d = w.downloads();
    let docs = w.documents();
    file(&docs.join("keep.bin"), block(3, 5000));
    file(&d.join("copy.bin"), block(3, 5000));
    file(&d.join("alone.bin"), block(4, 6000));
    w.scan();
    hash_all(&mut w);
    find_duplicates(&mut w, KeepRule::InDocuments);
    let copy = w.item(&d.join("copy.bin"));
    assert!(
        w.index
            .candidate_of(copy.id.unwrap(), DetectorId::Duplicate)
            .unwrap()
            .is_some()
    );
    let placeholders = FakePlaceholders::default();
    let check = |w: &World, rel: &std::path::Path| {
        let item = w.item(rel);
        ConfirmDuplicates::new(&w.index, &placeholders)
            .unwrap()
            .before_trash(&source_of(&item))
    };
    assert_eq!(check(&w, &d.join("copy.bin")), Ok(()));
    assert_eq!(
        check(&w, &d.join("alone.bin")),
        Ok(()),
        "not a duplicate: as chosen"
    );

    // The copy kept changed (same size): the duplicate is no longer one.
    file(&docs.join("keep.bin"), block(9, 5000));
    assert_eq!(
        check(&w, &d.join("copy.bin")),
        Err("duplicate_keep_changed")
    );
    file(&docs.join("keep.bin"), block(3, 5000));
    // The candidate itself changed.
    file(&d.join("copy.bin"), block(8, 5000));
    assert_eq!(check(&w, &d.join("copy.bin")), Err("duplicate_changed"));
    file(&d.join("copy.bin"), block(3, 5000));
    // The copy kept is gone.
    std::fs::remove_file(docs.join("keep.bin")).unwrap();
    assert_eq!(
        check(&w, &d.join("copy.bin")),
        Err("duplicate_keep_changed")
    );
}
