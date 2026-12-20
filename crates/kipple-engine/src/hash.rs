// SPDX-License-Identifier: GPL-3.0-or-later
//! Lazy hashing for the duplicate detector (ARCHITECTURE §7.1 step 6, K-5.2): group the files by
//! size, give the members of a group a **quick hash** (the size plus the first and last 64 KiB),
//! and read a file whole for a **full BLAKE3 hash** only where quick hashes collide. A file whose
//! size nobody else shares is never opened, and neither is a file nobody else matches by quick
//! hash.
//!
//! A pass pages through the size groups of the enabled, online Locations, smallest first, in
//! slices ([`SLICE_SIZES`] sizes at most): a job does one slice and ends, saying where the next
//! one starts, so a scan queued meanwhile gets its turn (`Priority::Hash` is below scan and
//! enrich). Pause and cancel take effect between batches of files, and every 64 MiB inside a big
//! one. Cloud placeholders are never read: reading one downloads it (Windows), so the index's flag
//! is checked again against the port before every open, and the file is opened without recall.
//! A hash is stored only where the file still looks as it did in the index; a rescan that saw a
//! change cleared the hashes, and the next pass reads the file again.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use kipple_core::item::Item;
use kipple_core::location::LocationId;
use kipple_core::time::Timestamp;
use kipple_index::{HashUpdate, IndexDb};
use kipple_platform::{Placeholders, PortError, Volumes};

use crate::enrich::open;
use crate::jobs::JobError;
use crate::locations::is_online;
use crate::scan::Control;

/// The first and the last this many bytes of a file make its quick hash.
pub const QUICK_BLOCK: u64 = 64 * 1024;
/// Files per batch: read outside any transaction, then stored in one.
pub const BATCH: usize = 128;
/// Size groups per slice: what one job does before it ends and the next slice is queued.
pub const SLICE_SIZES: usize = 64;
/// How much of a file is read between two checks for pause and cancel.
const CHECK_EVERY: u64 = 64 * 1024 * 1024;

/// The OS facts a hash pass needs.
pub struct HashPorts<'a> {
    pub volumes: &'a dyn Volumes,
    /// Asked again before any read: the index's flag is as of the last scan.
    pub placeholders: &'a dyn Placeholders,
}

impl std::fmt::Debug for HashPorts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HashPorts").finish_non_exhaustive()
    }
}

/// What a slice (or a whole pass, added up) did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HashSummary {
    /// Size groups looked at.
    pub sizes: u64,
    /// Files that got a quick hash.
    pub quick: u64,
    /// Files that got a full hash.
    pub full: u64,
    /// Bytes read.
    pub bytes: u64,
    /// Where the next slice starts (the last size done); `None` when this one reached the end.
    pub next: Option<u64>,
}

impl std::ops::AddAssign for HashSummary {
    /// Adds the counts; `next` is the later slice's.
    fn add_assign(&mut self, slice: Self) {
        self.sizes += slice.sizes;
        self.quick += slice.quick;
        self.full += slice.full;
        self.bytes += slice.bytes;
        self.next = slice.next;
    }
}

/// Why a slice stopped. Each has a stable code for the UI (ADR-0004).
#[derive(Debug, thiserror::Error)]
pub enum HashError {
    #[error(transparent)]
    Index(#[from] kipple_index::Error),
    #[error("cancelled")]
    Cancelled,
}

impl HashError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Index(_) => "hash_index_failed",
            Self::Cancelled => "hash_cancelled",
        }
    }
}

impl From<HashError> for JobError {
    fn from(error: HashError) -> Self {
        match error {
            HashError::Cancelled => JobError::Cancelled,
            other => JobError::Failed(other.code()),
        }
    }
}

/// The Locations a pass may read: enabled, and online by the index's flag and by a fresh check.
pub fn readable_scope(
    index: &IndexDb,
    volumes: &dyn Volumes,
) -> Result<Vec<LocationId>, HashError> {
    Ok(index
        .locations()?
        .iter()
        .filter(|l| l.enabled && l.online && is_online(l, volumes))
        .map(|l| l.id)
        .collect())
}

/// The quick hash of a file of `size` bytes: BLAKE3 of the size, the first and the last
/// [`QUICK_BLOCK`] bytes. A file up to twice that is read whole, so its full hash comes with it.
pub fn quick_hash(file: &mut File, size: u64) -> io::Result<([u8; 32], Option<[u8; 32]>)> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&size.to_le_bytes());
    if size <= 2 * QUICK_BLOCK {
        let mut whole = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        file.take(size).read_to_end(&mut whole)?;
        if whole.len() as u64 != size {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let block = usize::try_from(QUICK_BLOCK)
            .unwrap_or(usize::MAX)
            .min(whole.len());
        hasher.update(&whole[..block]);
        hasher.update(&whole[whole.len() - block..]);
        return Ok((
            *hasher.finalize().as_bytes(),
            Some(*blake3::hash(&whole).as_bytes()),
        ));
    }
    let mut block = vec![0u8; usize::try_from(QUICK_BLOCK).unwrap_or(0)];
    file.read_exact(&mut block)?;
    hasher.update(&block);
    file.seek(SeekFrom::Start(size - QUICK_BLOCK))?;
    file.read_exact(&mut block)?;
    hasher.update(&block);
    Ok((*hasher.finalize().as_bytes(), None))
}

/// The full BLAKE3 hash of the first `size` bytes of `file`. `between` runs every 64 MiB (to
/// check for a pause or cancel) and may stop the read.
pub fn full_hash(
    file: &mut File,
    size: u64,
    between: &mut dyn FnMut() -> Result<(), JobError>,
) -> Result<[u8; 32], FullHashError> {
    let mut hasher = blake3::Hasher::new();
    // A small file needs no MiB of buffer.
    let mut buffer = vec![0u8; usize::try_from(size.clamp(1, 1024 * 1024)).unwrap_or(1)];
    let mut left = size;
    let mut since_check = 0;
    while left > 0 {
        let want = usize::try_from(left.min(buffer.len() as u64)).unwrap_or(buffer.len());
        let got = file.read(&mut buffer[..want])?;
        if got == 0 {
            // Shorter than it was: changed while reading.
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
        hasher.update(&buffer[..got]);
        left -= got as u64;
        since_check += got as u64;
        if since_check >= CHECK_EVERY {
            since_check = 0;
            between().map_err(|_| FullHashError::Stopped)?;
        }
    }
    Ok(*hasher.finalize().as_bytes())
}

#[derive(Debug, thiserror::Error)]
pub enum FullHashError {
    #[error(transparent)]
    Io(#[from] io::Error),
    /// A pause/cancel check said stop.
    #[error("stopped")]
    Stopped,
}

/// Whether the file at `path` still has this size and this full hash: the check the Executor
/// makes right before it trashes a duplicate (K-5.2: files are **re-hashed at apply time**), so
/// a copy that changed since the scan is never deleted as a duplicate. Reads the whole file.
/// Anything unexpected (missing, a link, a placeholder it can't tell is one, unreadable) is
/// `false`: the copy isn't confirmed.
pub fn confirm_full_hash(
    path: &Path,
    size: u64,
    expected: &[u8; 32],
    placeholders: &dyn Placeholders,
) -> bool {
    // No placeholder service on this OS: nothing is one. Any other failure: unknown counts as one.
    let placeholder = match placeholders.is_placeholder(path) {
        Ok(p) => p,
        Err(PortError::Unsupported) => false,
        Err(PortError::Io(_)) => true,
    };
    if placeholder {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != size {
        return false;
    }
    let Ok(mut file) = open(path) else {
        return false;
    };
    full_hash(&mut file, size, &mut || Ok(())).is_ok_and(|h| &h == expected)
}

/// A whole pass: every slice, one after the other (tests, benchmarks and the CLI; the app runs
/// slices as separate jobs so a scan can go between them).
pub fn hash_all(
    scope: &[LocationId],
    min_size: u64,
    index: &mut IndexDb,
    ports: &HashPorts,
    control: &dyn Control,
    now: Timestamp,
) -> Result<HashSummary, HashError> {
    let mut total = HashSummary::default();
    loop {
        let slice = hash_slice(scope, min_size, total.next, index, ports, control, now)?;
        total += slice;
        if total.next.is_none() {
            return Ok(total);
        }
    }
}

/// The apply-time re-hash of duplicates (K-5.2), as the Executor's last check before a file goes
/// to the Trash: when the file is a stored duplicate candidate, the copy its group keeps must
/// still be there with the group's full hash, and the file itself must still have it. Each is
/// read whole ([`confirm_full_hash`]). A file that isn't a duplicate candidate passes: it is
/// trashed as the user chose it, after the Executor's usual same-file, same-content check.
pub struct ConfirmDuplicates<'a> {
    index: &'a IndexDb,
    locations: Vec<kipple_core::location::Location>,
    placeholders: &'a dyn Placeholders,
}

impl std::fmt::Debug for ConfirmDuplicates<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfirmDuplicates").finish_non_exhaustive()
    }
}

impl<'a> ConfirmDuplicates<'a> {
    pub fn new(index: &'a IndexDb, placeholders: &'a dyn Placeholders) -> Result<Self, HashError> {
        Ok(Self {
            locations: index.locations()?,
            index,
            placeholders,
        })
    }

    /// Why `path` may not be trashed as a duplicate, if it may not.
    fn refusal(&self, path: &Path) -> Result<Option<&'static str>, kipple_index::Error> {
        let Some(location) = self.locations.iter().find(|l| l.contains(path)) else {
            return Ok(None);
        };
        let Some(id) = self.index.item_at(location.id, path)?.and_then(|i| i.id) else {
            return Ok(None);
        };
        let Some(group) = self
            .index
            .candidate_of(id, kipple_core::detect::DetectorId::Duplicate)?
            .and_then(|c| c.group)
        else {
            return Ok(None);
        };
        let Some(group) = self.index.duplicate_group(group)? else {
            return Ok(Some("duplicate_keep_missing"));
        };
        let keep = match group.suggested_keep {
            Some(keep) => self.index.item(keep)?,
            None => None,
        };
        let Some(keep) = keep.filter(|k| k.identity.path != path) else {
            return Ok(Some("duplicate_keep_missing"));
        };
        let confirmed =
            |p: &Path| confirm_full_hash(p, group.size, &group.full_hash, self.placeholders);
        Ok(if !confirmed(&keep.identity.path) {
            Some("duplicate_keep_changed")
        } else if !confirmed(path) {
            Some("duplicate_changed")
        } else {
            None
        })
    }
}

impl crate::executor::TrashCheck for ConfirmDuplicates<'_> {
    fn before_trash(&self, target: &kipple_core::plan::Source) -> Result<(), &'static str> {
        match self.refusal(target.path()) {
            Ok(None) => Ok(()),
            Ok(Some(reason)) => Err(reason),
            // The index can't say whether it is a duplicate: don't guess.
            Err(_) => Err("duplicate_unconfirmed"),
        }
    }
}

/// Hashes one slice of the size groups of `scope` above `from`: quick hashes for the members of
/// each group that lack one, then full hashes for the quick-hash collisions. A pass starts at
/// `None` and goes on from each slice's [`HashSummary::next`] until that is `None`. The thread
/// reads at background I/O priority meanwhile, so the user's own disk work goes first.
pub fn hash_slice(
    scope: &[LocationId],
    min_size: u64,
    from: Option<u64>,
    index: &mut IndexDb,
    ports: &HashPorts,
    control: &dyn Control,
    now: Timestamp,
) -> Result<HashSummary, HashError> {
    let _background = kipple_platform::BackgroundIo::begin();
    let mut summary = HashSummary::default();
    let sizes = index.shared_sizes(scope, min_size, from, SLICE_SIZES)?;
    for &size in &sizes {
        // Quick hashes, in batches by ID.
        let mut after = None;
        loop {
            check(control)?;
            let items = index.unhashed_of_size(scope, size, after, BATCH)?;
            let Some(last) = items.last().and_then(|i| i.id) else {
                break;
            };
            after = Some(last);
            let updates: Vec<HashUpdate> = items
                .iter()
                .filter_map(|item| {
                    let (update, read) = hash_item(item, false, ports, control)?;
                    summary.bytes += read;
                    Some(update)
                })
                .collect();
            summary.quick += updates.len() as u64;
            summary.full += updates.iter().filter(|u| u.full.is_some()).count() as u64;
            index.store_hashes(&updates, now)?;
            control.progress(summary.quick, None);
            if items.len() < BATCH {
                break;
            }
        }
        // Full hashes where quick hashes collide.
        for quick in index.quick_collisions(scope, size)? {
            let mut after = None;
            loop {
                check(control)?;
                let items = index.without_full_hash(scope, size, &quick, after, BATCH)?;
                let Some(last) = items.last().and_then(|i| i.id) else {
                    break;
                };
                after = Some(last);
                let updates: Vec<HashUpdate> = items
                    .iter()
                    .filter_map(|item| {
                        let (mut update, read) = hash_item(item, true, ports, control)?;
                        summary.bytes += read;
                        update.quick = quick;
                        Some(update)
                    })
                    .collect();
                summary.full += updates.len() as u64;
                index.store_hashes(&updates, now)?;
                if items.len() < BATCH {
                    break;
                }
            }
        }
        summary.sizes += 1;
    }
    if sizes.len() == SLICE_SIZES {
        summary.next = sizes.last().copied();
    }
    Ok(summary)
}

fn check(control: &dyn Control) -> Result<(), HashError> {
    control.checkpoint().map_err(|_| HashError::Cancelled)
}

/// Reads `item` for its quick hash, or its full hash when `want_full` (then the quick field is
/// the caller's to fill). `None` when it has to wait: gone, no longer a plain file, a
/// placeholder, or changed since the scan saw it. Returns the update and the bytes read.
fn hash_item(
    item: &Item,
    want_full: bool,
    ports: &HashPorts,
    control: &dyn Control,
) -> Option<(HashUpdate, u64)> {
    let path = &item.identity.path;
    let size = item.content.size;
    // Unsupported (Linux has no placeholders) or unreadable: as scanned.
    if ports
        .placeholders
        .is_placeholder(path)
        .unwrap_or(item.is_placeholder)
        || item.is_placeholder
    {
        return None;
    }
    let looks_the_same = |meta: &std::fs::Metadata| {
        meta.is_file()
            && meta.len() == size
            && meta.modified().map(Timestamp::from_system_time).ok() == Some(item.content.modified)
    };
    if !std::fs::symlink_metadata(path).is_ok_and(|m| looks_the_same(&m)) {
        return None;
    }
    let mut file = open(path).ok()?;
    let (quick, full_hash_value, read) = if want_full {
        let hash = full_hash(&mut file, size, &mut || control.checkpoint()).ok()?;
        ([0; 32], Some(hash), size)
    } else {
        let (quick, small_full) = quick_hash(&mut file, size).ok()?;
        let read = if small_full.is_some() {
            size
        } else {
            2 * QUICK_BLOCK
        };
        (quick, small_full, read)
    };
    // Changed while it was read: its hashes would describe neither version.
    if !file.metadata().is_ok_and(|m| looks_the_same(&m)) {
        return None;
    }
    Some((
        HashUpdate {
            item: item.id?,
            file: item.identity.file,
            size,
            modified: item.content.modified,
            changed: item.content.changed,
            quick,
            full: full_hash_value,
        },
        read,
    ))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn temp_file(content: &[u8]) -> (tempfile::NamedTempFile, File) {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(content).unwrap();
        let file = File::open(tmp.path()).unwrap();
        (tmp, file)
    }

    fn quick_of(content: &[u8]) -> ([u8; 32], Option<[u8; 32]>) {
        let (_tmp, mut file) = temp_file(content);
        quick_hash(&mut file, content.len() as u64).unwrap()
    }

    #[test]
    fn a_small_file_is_read_whole_and_gets_both_hashes() {
        let content = vec![7u8; 1000];
        let (quick, full) = quick_of(&content);
        assert_eq!(full, Some(*blake3::hash(&content).as_bytes()));
        assert_ne!(Some(quick), full, "the quick hash is another hash");
        assert_eq!(quick_of(&content), (quick, full), "deterministic");
    }

    #[test]
    fn a_big_file_is_quick_hashed_from_its_ends_only() {
        let size = 10 * QUICK_BLOCK as usize;
        let mut a = vec![1u8; size];
        let (quick, full) = quick_of(&a);
        assert_eq!(full, None, "not read whole");
        // A change in the middle isn't seen by the quick hash…
        a[size / 2] = 9;
        assert_eq!(quick_of(&a).0, quick);
        // …a change in the first or last block is, and so is a different size.
        a[10] = 9;
        assert_ne!(quick_of(&a).0, quick);
        a[10] = 1;
        a[size - 10] = 9;
        assert_ne!(quick_of(&a).0, quick);
        let (_tmp, mut file) = temp_file(&vec![1u8; size + 1]);
        assert_ne!(quick_hash(&mut file, size as u64 + 1).unwrap().0, quick);
    }

    #[test]
    fn the_full_hash_sees_the_middle_and_can_be_stopped() {
        let size = 10 * QUICK_BLOCK as usize;
        let mut content = vec![1u8; size];
        let (_tmp, mut file) = temp_file(&content);
        let before = full_hash(&mut file, size as u64, &mut || Ok(())).unwrap();
        assert_eq!(before, *blake3::hash(&content).as_bytes());
        content[size / 2] = 9;
        let (_tmp2, mut file2) = temp_file(&content);
        assert_ne!(
            full_hash(&mut file2, size as u64, &mut || Ok(())).unwrap(),
            before
        );
    }

    #[test]
    fn a_file_shorter_than_expected_is_an_error_not_a_hash() {
        let (_tmp, mut file) = temp_file(&[1u8; 10]);
        assert!(full_hash(&mut file, 20, &mut || Ok(())).is_err());
        let (_tmp2, mut file2) = temp_file(&[1u8; 10]);
        assert!(quick_hash(&mut file2, 20).is_err());
    }
}
