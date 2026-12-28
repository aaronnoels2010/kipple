// SPDX-License-Identifier: GPL-3.0-or-later
//! K-2.9 benchmark: a browse page (filter, sort, search) stays fast at 1M Items.
//! Ignored by default (it builds a 1M-row index); run it in release:
//!   cargo test -p kipple-index --release --test browse_benchmark -- --ignored --nocapture

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kipple_core::category::TypeCategory;
use kipple_core::identity::{ContentStamp, FileId, Identity, VolumeId};
use kipple_core::item::{Item, ItemKind};
use kipple_core::location::{
    Location, LocationId, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
};
use kipple_core::time::Timestamp;
use kipple_index::{IndexDb, ItemFilter, ItemStatus, Sort, SortKey, StorageAt};

const ITEMS: u64 = 1_000_000;
const PAGE: usize = 100;
const NOW: i64 = 1_760_000_000_000_000_000;
const DAY: i64 = 86_400_000_000_000;
/// A page of the list: scrolling must feel instant.
const BUDGET: Duration = Duration::from_millis(100);
/// A page in the middle of a walk through a long list.
const WALK_BUDGET: Duration = Duration::from_millis(400);
/// A name search sorted by name with a very common word has to sort every match.
const SEARCH_BUDGET: Duration = Duration::from_millis(400);

/// A level of the storage map adds up every file in it: a moment, behind "Adding up sizes…".
const STORAGE_BUDGET: Duration = Duration::from_secs(3);

const WORDS: &[&str] = &[
    "report",
    "invoice",
    "holiday",
    "photo",
    "scan",
    "contract",
    "notes",
    "draft",
    "budget",
    "meeting",
    "receipt",
    "presentation",
    "backup",
    "screenshot",
    "export",
    "final",
    "copy",
    "aangifte",
    "factuur",
    "vakantie",
    "verslag",
    "offerte",
    "planning",
    "foto",
    "kopie",
];
const EXTS: &[&str] = &[
    "jpg", "pdf", "docx", "png", "xlsx", "mp4", "zip", "txt", "heic", "dmg",
];

/// A deterministic pseudo-random sequence (no extra crates).
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn item(n: u64, seed: &mut u64) -> Item {
    let word = |s: &mut u64| WORDS[(next(s) % WORDS.len() as u64) as usize];
    let ext = EXTS[(next(seed) % EXTS.len() as u64) as usize];
    let name = format!(
        "{} {} {:05}.{ext}",
        word(seed),
        word(seed),
        next(seed) % 100_000
    );
    let location = if n.is_multiple_of(50) { 2 } else { 1 };
    let path = PathBuf::from(format!(
        "/Users/zoe/Documents{location}/folder {:04}/{name}",
        n % 2000
    ));
    let hidden = next(seed).is_multiple_of(100);
    let placeholder = next(seed).is_multiple_of(100);
    Item {
        id: None,
        location: LocationId(location),
        kind: ItemKind::File,
        category: TypeCategory::of(ItemKind::File, &name, false),
        identity: Identity {
            volume: VolumeId("v".into()),
            file: Some(FileId(n.into())),
            path,
        },
        content: ContentStamp {
            size: next(seed) % 100_000_000,
            modified: Timestamp(NOW - (next(seed) % 1500) as i64 * DAY),
            changed: None,
            hash: None,
        },
        created: None,
        is_hidden: hidden,
        is_placeholder: placeholder,
        is_screenshot: false,
        is_os_metadata: false,
    }
}

/// The best of 5 runs (the first warms the cache).
fn time(mut f: impl FnMut() -> usize) -> (Duration, usize) {
    (0..5)
        .map(|_| {
            let start = Instant::now();
            let found = f();
            (start.elapsed(), found)
        })
        .min_by_key(|(t, _)| *t)
        .unwrap()
}

#[test]
#[ignore = "builds a 1M-row index; run in release with --ignored"]
fn browse_pages_stay_fast_at_1m_items() {
    // KIPPLE_BENCH_INDEX=<file> keeps the 1M-row index between runs (built when missing).
    let dir = tempfile::tempdir().unwrap();
    let kept = std::env::var_os("KIPPLE_BENCH_INDEX").map(PathBuf::from);
    let reuse = kept.as_ref().is_some_and(|p| p.exists());
    let path = kept.unwrap_or_else(|| dir.path().join("index.db"));
    let mut db = IndexDb::open(&path).unwrap();
    if !reuse {
        fill(&mut db, &path);
    }
    if std::env::var_os("KIPPLE_BENCH_ANALYZE").is_some() {
        let start = Instant::now();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("ANALYZE").unwrap();
        println!("ANALYZE took {:.1?}", start.elapsed());
        drop(db);
        db = IndexDb::open(&path).unwrap();
    }
    queries(&db);
    storage_map(&db);
}

fn storage_map(db: &IndexDb) {
    for at in [StorageAt::All, StorageAt::Location(LocationId(1))] {
        let (took, entries) = time(|| {
            let level = db.storage_level(at, 40).unwrap().unwrap();
            assert!(level.bytes > 0);
            level.entries.len()
        });
        println!("storage map {at:?}: {took:.1?} ({entries} entries)");
        assert!(took < STORAGE_BUDGET, "{at:?} took {took:?}");
    }
}

fn fill(db: &mut IndexDb, path: &std::path::Path) {
    for (id, online) in [(1, true), (2, false)] {
        db.put_location(&Location {
            id: LocationId(id),
            path: format!("/Users/zoe/Documents{id}").into(),
            kind: LocationKind::UserFolder(UserFolder::Documents),
            enabled: true,
            volume: VolumeId("v".into()),
            online,
            last_seen_online: None,
            caps: VolumeCaps {
                trash: TrashSupport::Yes,
                case_sensitive: false,
                stable_file_ids: true,
                storage: StorageKind::Ssd,
            },
            in_sync_root: false,
        })
        .unwrap();
    }
    let start = Instant::now();
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    for batch in 0..ITEMS / 10_000 {
        let items: Vec<_> = (0..10_000)
            .map(|i| item(batch * 10_000 + i, &mut seed))
            .collect();
        db.upsert_items(&items, Timestamp(1)).unwrap();
    }
    // A third of the Items have a last-used time.
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE item SET last_used_at = modified_at + id WHERE id % 3 = 0",
            [],
        )
        .unwrap();
    println!("inserted {ITEMS} items in {:.1?}", start.elapsed());
}

fn queries(db: &IndexDb) {
    let none = ItemFilter::default();
    let images = ItemFilter {
        categories: vec![TypeCategory::Images],
        ..Default::default()
    };
    let installers = ItemFilter {
        categories: vec![TypeCategory::Installers],
        ..Default::default()
    };
    let docs_big = ItemFilter {
        categories: vec![TypeCategory::Documents],
        min_size: Some(50_000_000),
        ..Default::default()
    };
    let recent = ItemFilter {
        modified_from: Some(Timestamp(NOW - 30 * DAY)),
        ..Default::default()
    };
    let huge = ItemFilter {
        min_size: Some(99_990_000),
        ..Default::default()
    };
    let hidden = ItemFilter {
        statuses: vec![ItemStatus::Hidden],
        ..Default::default()
    };
    let offline = ItemFilter {
        statuses: vec![ItemStatus::Offline],
        ..Default::default()
    };
    let either = ItemFilter {
        statuses: vec![ItemStatus::Hidden, ItemStatus::Placeholder],
        ..Default::default()
    };
    let loc2 = ItemFilter {
        locations: vec![LocationId(2)],
        ..Default::default()
    };
    let loc1 = ItemFilter {
        locations: vec![LocationId(1)],
        ..Default::default()
    };
    let sorts = [
        ("name", SortKey::Name),
        ("size", SortKey::Size),
        ("modified", SortKey::Modified),
        ("last used", SortKey::LastUsed),
    ];
    let mut slowest = Duration::ZERO;
    let filters = [
        ("all", &none),
        ("location 1", &loc1),
        ("location 2 (2%)", &loc2),
        ("images (~10%)", &images),
        ("installers (~10%)", &installers),
        ("big documents", &docs_big),
        ("modified 30 days", &recent),
        ("size >= 99.99M", &huge),
        ("hidden (1%)", &hidden),
        ("hidden or cloud", &either),
        ("offline", &offline),
    ];
    for (fname, filter) in filters {
        for (sname, key) in sorts {
            for descending in [false, true] {
                let sort = Sort { key, descending };
                let (took, found) = time(|| {
                    db.query_items(filter, sort, None, PAGE)
                        .unwrap()
                        .items
                        .len()
                });
                println!(
                    "{fname:<18} by {sname:<9} {} {found:>3} rows {took:>9.2?}",
                    if descending { "desc" } else { "asc " }
                );
                slowest = slowest.max(took);
            }
        }
    }
    // A deep page: 500k rows in.
    for (sname, key) in sorts {
        let sort = Sort {
            key,
            descending: false,
        };
        let mut cursor = None;
        for _ in 0..5000 {
            cursor = db
                .query_items(&none, sort, cursor.as_ref(), 100)
                .unwrap()
                .next;
        }
        let (took, found) = time(|| {
            db.query_items(&none, sort, cursor.as_ref(), PAGE)
                .unwrap()
                .items
                .len()
        });
        println!(
            "{:<18} by {sname:<9} page 5001 {found:>3} rows {took:>9.2?}",
            "all"
        );
        slowest = slowest.max(took);
    }
    let mut slowest_search = Duration::ZERO;
    for (text, filter) in [
        ("vakantie aangifte", &none),
        ("invoice", &none),
        ("invoice", &images),
        ("invoice", &recent),
        ("screenshot", &loc1),
        (".jpg", &none),
        ("fo", &none),
        ("zz-nothing", &none),
    ] {
        for (sname, key) in sorts {
            let sort = Sort {
                key,
                descending: false,
            };
            let (took, found) = time(|| {
                db.search_items(text, filter, sort, None, PAGE)
                    .unwrap()
                    .items
                    .len()
            });
            println!("search {text:<18} by {sname:<9} {found:>3} hits {took:>9.2?}");
            slowest_search = slowest_search.max(took);
        }
    }
    let mut slowest_walk = Duration::ZERO;
    // Walks a whole rare list page by page: the slowest page of the walk.
    for (fname, filter) in [
        ("hidden (1%)", &hidden),
        ("hidden or cloud", &either),
        ("location 2 (2%)", &loc2),
        ("images (~10%)", &images),
    ] {
        for (sname, key) in [("name", SortKey::Name), ("size", SortKey::Size)] {
            let sort = Sort {
                key,
                descending: false,
            };
            let (mut cursor, mut pages, mut worst, mut all) =
                (None, 0, Duration::ZERO, Duration::ZERO);
            // At most 120 pages: enough to cross the rare list from end to end.
            while pages < 120 {
                let start = Instant::now();
                let page = db.query_items(filter, sort, cursor.as_ref(), PAGE).unwrap();
                let took = start.elapsed();
                worst = worst.max(took);
                all += took;
                pages += 1;
                match page.next {
                    Some(next) => cursor = Some(next),
                    None => break,
                }
            }
            println!(
                "walk {fname:<18} by {sname:<9} {pages:>3} pages, slowest {worst:>9.2?}, mean {:.2?}",
                all / pages
            );
            slowest_walk = slowest_walk.max(worst);
        }
    }
    println!(
        "slowest page: {slowest:.2?}, slowest page of a walk: {slowest_walk:.2?}, slowest search: {slowest_search:.2?}"
    );
    // Each page of a walk reads rows nobody has read yet, so it runs on a cold cache.
    assert!(
        slowest_walk < WALK_BUDGET,
        "slowest walked page took {slowest_walk:?}, budget {WALK_BUDGET:?}"
    );
    assert!(
        slowest < BUDGET,
        "slowest page took {slowest:?}, budget {BUDGET:?}"
    );
    assert!(
        slowest_search < SEARCH_BUDGET,
        "slowest search took {slowest_search:?}, budget {SEARCH_BUDGET:?}"
    );
}
