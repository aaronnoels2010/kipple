// SPDX-License-Identifier: GPL-3.0-or-later
//! The rest of the performance targets that run headless (K-8.4): browse pages (common and rare
//! filters, every sort), name search, thumbnails through the platform port, and building and
//! validating a plan of 10,000 operations. All of it runs on the tree `bench` has scanned.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kipple_core::category::TypeCategory;
use kipple_core::item::{Item, ItemId, ItemKind};
use kipple_core::location::Location;
use kipple_core::plan::PlanKind;
use kipple_engine::plans::{PlanStore, trash_operations};
use kipple_engine::platform_facts::{PlatformFacts, Ports};
use kipple_engine::validator::validate;
use kipple_index::{IndexDb, ItemFilter, ItemStatus, Sort, SortKey, StateDb};
use kipple_platform::{
    NativeFileOps, NativePlaceholders, NativeSyncRoots, NativeThumbnails, NativeTrash,
    NativeVolumes, Os, ProtectedPaths, SyncRoot, SyncRoots,
};
use kipple_preview::thumbs::{DEFAULT_CAP, ThumbCache, Thumbnailer};

use crate::CliError;

/// Rows of a browse page, like the app's.
const PAGE: usize = 300;
/// Operations in the plan benchmark (a big cleanup).
pub const PLAN_OPS: usize = 10_000;
/// Pictures the thumbnail benchmark asks for.
const PICTURES: usize = 30;

#[derive(Debug, Clone, Copy, Default)]
pub struct More {
    /// The first page of everything, by name: what opening Browse costs.
    pub browse_first: Duration,
    /// The slowest page over every filter below and every sort.
    pub browse_worst: Duration,
    /// The slowest page of a rare filter (a few percent of the Items or fewer).
    pub browse_rare_worst: Duration,
    /// The slowest page when walking 30 pages deep by name.
    pub browse_walk_worst: Duration,
    /// A search for a common word and for a rare one, sorted by name.
    pub search_common: Duration,
    pub search_rare: Duration,
    /// Thumbnails made out of the pictures asked for, and the time per picture.
    pub thumbnails_made: u64,
    pub thumbnail_each: Duration,
    /// Operations in the plan, and the time to validate them alone and to build and store.
    pub plan_ops: u64,
    pub plan_validate: Duration,
    pub plan_build: Duration,
}

/// The best of 3 runs; the first warms the cache.
fn best(mut f: impl FnMut() -> Result<(), CliError>) -> Result<Duration, CliError> {
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        f()?;
        best = best.min(started.elapsed());
    }
    Ok(best)
}

pub fn run(
    index: &IndexDb,
    location: &Location,
    volumes: &NativeVolumes,
    protected: &ProtectedPaths,
    scratch: &Path,
) -> Result<More, CliError> {
    let mut more = More::default();
    browse(index, &mut more)?;
    more.search_common = best(|| {
        index.search_items(
            "invoice",
            &ItemFilter::default(),
            by(SortKey::Name),
            None,
            PAGE,
        )?;
        Ok(())
    })?;
    more.search_rare = best(|| {
        index.search_items(
            "0000042",
            &ItemFilter::default(),
            by(SortKey::Name),
            None,
            PAGE,
        )?;
        Ok(())
    })?;
    thumbnails(scratch, &mut more)?;
    plan(index, location, volumes, protected, scratch, &mut more)?;
    Ok(more)
}

fn by(key: SortKey) -> Sort {
    Sort {
        key,
        descending: false,
    }
}

fn browse(index: &IndexDb, more: &mut More) -> Result<(), CliError> {
    let category = |c| ItemFilter {
        categories: vec![c],
        ..Default::default()
    };
    // (filter, rare?)
    let filters = [
        (ItemFilter::default(), false),
        (category(TypeCategory::Images), false),
        (category(TypeCategory::Documents), false),
        (category(TypeCategory::Installers), true),
        (category(TypeCategory::Archives), true),
        (
            ItemFilter {
                statuses: vec![ItemStatus::Hidden],
                ..Default::default()
            },
            true,
        ),
        (
            ItemFilter {
                statuses: vec![ItemStatus::Placeholder],
                ..Default::default()
            },
            true,
        ),
        (
            ItemFilter {
                min_size: Some(1 << 40),
                ..Default::default()
            },
            true,
        ),
    ];
    more.browse_first = best(|| {
        index.query_items(&ItemFilter::default(), by(SortKey::Name), None, PAGE)?;
        Ok(())
    })?;
    for (filter, rare) in &filters {
        for key in [
            SortKey::Name,
            SortKey::Size,
            SortKey::Modified,
            SortKey::LastUsed,
        ] {
            for descending in [false, true] {
                let sort = Sort { key, descending };
                let took = best(|| {
                    index.query_items(filter, sort, None, PAGE)?;
                    Ok(())
                })?;
                more.browse_worst = more.browse_worst.max(took);
                if *rare {
                    more.browse_rare_worst = more.browse_rare_worst.max(took);
                }
            }
        }
    }
    // Walk deep by name with cursors, as scrolling does.
    let mut cursor = None;
    for _ in 0..30 {
        let started = Instant::now();
        let page = index.query_items(
            &ItemFilter::default(),
            by(SortKey::Name),
            cursor.as_ref(),
            PAGE,
        )?;
        more.browse_walk_worst = more.browse_walk_worst.max(started.elapsed());
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    Ok(())
}

// --- Thumbnails ---

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend(data);
    out.extend(&body);
    out.extend(crc32(&body).to_be_bytes());
}

/// A `size`x`size` RGB gradient PNG (uncompressed deflate blocks): a plain picture any
/// thumbnailer can read.
pub(crate) fn png(size: u32) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..size {
        raw.push(0);
        for x in 0..size {
            raw.extend([(x * 255 / size) as u8, (y * 255 / size) as u8, 128]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend(*block);
    }
    z.extend(adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(size.to_be_bytes());
    header.extend(size.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Asks for 128 px thumbnails of 30 generated 512 px pictures through the app's provider chain
/// (the OS generator, then Kipple's own decoders, with the disk cache in between), each a cache
/// miss: what the first look at a folder of pictures costs.
#[allow(clippy::disallowed_methods)] // the benchmark writes its own pictures into a temp folder
fn thumbnails(scratch: &Path, more: &mut More) -> Result<(), CliError> {
    let dir = scratch.join("pictures");
    std::fs::create_dir_all(&dir)?;
    let bytes = png(512);
    let cache = ThumbCache::open(scratch.join("thumbnails"), DEFAULT_CAP)?;
    let thumbnailer = Thumbnailer::new(Arc::new(NativeThumbnails::new()), cache);
    let mut took = Duration::ZERO;
    for n in 0..PICTURES {
        let path = dir.join(format!("picture {n}.png"));
        std::fs::write(&path, &bytes)?;
        let started = Instant::now();
        if thumbnailer.thumbnail(&path, 128).is_some() {
            took += started.elapsed();
            more.thumbnails_made += 1;
        }
    }
    if more.thumbnails_made > 0 {
        more.thumbnail_each = took / u32::try_from(more.thumbnails_made).unwrap_or(1);
    }
    Ok(())
}

// --- Plans ---

/// The first `count` files of the tree, by ID: files that exist, so the checks hit the disk.
pub(crate) fn first_files(index: &IndexDb, count: usize) -> Result<Vec<Item>, CliError> {
    let mut items = Vec::new();
    let mut id = 1i64;
    while items.len() < count {
        match index.item(ItemId(id))? {
            Some(item) if item.kind == ItemKind::File => items.push(item),
            Some(_) => {}
            None if id > 4 * count as i64 => break,
            None => {}
        }
        id += 1;
    }
    Ok(items)
}

/// The native ports the Validator and the Executor need, owned, so facts can borrow them.
pub(crate) struct Machine {
    pub files: NativeFileOps,
    placeholders: NativePlaceholders,
    pub trash: NativeTrash,
    sync_roots: Vec<SyncRoot>,
}

impl Machine {
    pub(crate) fn new() -> Result<Self, CliError> {
        let home = std::env::home_dir().ok_or(CliError::NoHome)?;
        Ok(Self {
            files: NativeFileOps,
            placeholders: NativePlaceholders,
            trash: NativeTrash::new(home.clone()),
            sync_roots: NativeSyncRoots::new(home).sync_roots().unwrap_or_default(),
        })
    }

    pub(crate) fn facts<'a>(
        &'a self,
        volumes: &'a NativeVolumes,
        protected: &'a ProtectedPaths,
        location: &Location,
    ) -> PlatformFacts<'a> {
        PlatformFacts::new(
            Os::current(),
            Ports {
                volumes,
                files: &self.files,
                placeholders: &self.placeholders,
                trash: &self.trash,
                protected,
            },
            vec![location.clone()],
            self.sync_roots.clone(),
        )
    }
}

fn plan(
    index: &IndexDb,
    location: &Location,
    volumes: &NativeVolumes,
    protected: &ProtectedPaths,
    scratch: &Path,
    more: &mut More,
) -> Result<(), CliError> {
    let items = first_files(index, PLAN_OPS)?;
    let operations = trash_operations(&items);
    more.plan_ops = operations.len() as u64;
    let machine = Machine::new()?;
    let facts = machine.facts(volumes, protected, location);
    let started = Instant::now();
    validate(&operations, &facts);
    more.plan_validate = started.elapsed();

    let other = |e: &dyn std::fmt::Display| CliError::Io(std::io::Error::other(e.to_string()));
    let mut state = StateDb::open(&scratch.join("state.db")).map_err(|e| other(&e))?;
    let started = Instant::now();
    PlanStore::new(&mut state)
        .build(PlanKind::Cleanup, operations, &facts)
        .map_err(|e| other(&e))?;
    more.plan_build = started.elapsed();
    Ok(())
}
