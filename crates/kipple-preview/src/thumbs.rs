// SPDX-License-Identifier: GPL-3.0-or-later
//! Thumbnails (K-3.2): the provider chain and its disk cache. A thumbnail comes from the OS's
//! own generator (the `Thumbnails` port), else from Kipple's decoders (the `image` crate), else
//! there is none and the UI draws the file type's icon. Results, including "there is none", are
//! cached by `(path hash, size, mtime)`, so an unchanged file is never decoded twice and a
//! changed one is never shown stale. The cache is a folder of Kipple's own with a size cap; the
//! least recently used entries go first.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use image::{ImageFormat, ImageReader, Limits};
use kipple_platform::Thumbnails;
use sha2::{Digest, Sha256};

/// The sizes thumbnails come in (longer side, pixels). A request is rounded up to one of these,
/// so the cache holds few variants and the UI scales a little at most.
pub const SIZES: [u32; 4] = [64, 128, 256, 512];

/// Default cache cap.
pub const DEFAULT_CAP: u64 = 256 * 1024 * 1024;

/// Files larger than this are not decoded by Kipple's own decoders (the OS is trusted with
/// them: it's sandboxed and made for it). Bounds the memory a hostile image can take.
const MAX_DECODE_FILE: u64 = 64 * 1024 * 1024;
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;
/// Longest side Kipple decodes (a 100000 x 100000 image of a few KB would still be allocated).
const MAX_DECODE_EDGE: u32 = 16_384;

/// The smallest cache size that holds `wanted` pixels.
pub fn bucket(wanted: u32) -> u32 {
    SIZES
        .into_iter()
        .find(|&s| s >= wanted)
        .unwrap_or(SIZES[SIZES.len() - 1])
}

/// What the cache knows about a file at one size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cached {
    Png(Vec<u8>),
    /// Looked and found none: the next ask answers at once.
    NoThumbnail,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(String);

impl Key {
    /// `salt` is the cache's own random value: two installs name the same path differently, so
    /// a file name in the cache folder says nothing about what it holds.
    pub fn new(salt: &[u8; 16], path: &Path, size: u32, modified_nanos: i64) -> Self {
        let mut hash = Sha256::new();
        hash.update(salt);
        hash.update(path.as_os_str().as_encoded_bytes());
        let hex: String = hash.finalize()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Self(format!("{hex}-{size}-{modified_nanos}.png"))
    }
}

#[derive(Debug)]
struct Entry {
    bytes: u64,
    /// Higher is more recent.
    used: u64,
}

#[derive(Debug, Default)]
struct State {
    entries: HashMap<String, Entry>,
    total: u64,
    clock: u64,
}

#[derive(Debug)]
pub struct ThumbCache {
    dir: PathBuf,
    salt: [u8; 16],
    cap: u64,
    state: Mutex<State>,
}

impl ThumbCache {
    /// Opens (and creates) the cache folder, counting what is in it: the oldest files by
    /// modification time are the least recently used (a hit touches its file).
    #[allow(clippy::disallowed_methods)] // Kipple's own cache folder, not a user's file
    pub fn open(dir: PathBuf, cap: u64) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let salt = load_salt(&dir.join("salt"))?;
        let mut found: Vec<(String, u64, SystemTime)> = Vec::new();
        for entry in std::fs::read_dir(&dir)?.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            if name.ends_with(".tmp") {
                // A write that never finished.
                let _ = std::fs::remove_file(entry.path());
            } else if meta.is_file() && name.ends_with(".png") {
                found.push((
                    name,
                    meta.len(),
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                ));
            }
        }
        found.sort_by_key(|(_, _, modified)| *modified);
        let mut state = State::default();
        for (name, bytes, _) in found {
            state.clock += 1;
            state.total += bytes;
            state.entries.insert(
                name,
                Entry {
                    bytes,
                    used: state.clock,
                },
            );
        }
        let cache = Self {
            dir,
            salt,
            cap,
            state: Mutex::new(state),
        };
        cache.evict(&mut cache.state());
        Ok(cache)
    }

    pub fn key(&self, path: &Path, size: u32, modified_nanos: i64) -> Key {
        Key::new(&self.salt, path, size, modified_nanos)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, key: &Key) -> Option<Cached> {
        {
            let mut state = self.state();
            state.clock += 1;
            let clock = state.clock;
            state.entries.get_mut(&key.0)?.used = clock;
        }
        // Read without the lock: other thumbnails are looked up meanwhile.
        let path = self.dir.join(&key.0);
        let Ok(bytes) = std::fs::read(&path) else {
            // Gone behind our back (someone cleaned the folder).
            let mut state = self.state();
            if let Some(gone) = state.entries.remove(&key.0) {
                state.total -= gone.bytes;
            }
            return None;
        };
        touch(&path);
        Some(if bytes.is_empty() {
            Cached::NoThumbnail
        } else {
            Cached::Png(bytes)
        })
    }

    /// Stores a result, then makes room if the cap is passed. Best effort: a cache that can't
    /// write is slower, never wrong.
    pub fn put(&self, key: &Key, value: &Cached) {
        let bytes: &[u8] = match value {
            Cached::Png(png) => png,
            Cached::NoThumbnail => &[],
        };
        if write_atomic(&self.dir.join(&key.0), bytes).is_err() {
            return;
        }
        let mut state = self.state();
        state.clock += 1;
        let used = state.clock;
        let len = bytes.len() as u64;
        if let Some(old) = state
            .entries
            .insert(key.0.clone(), Entry { bytes: len, used })
        {
            state.total -= old.bytes;
        }
        state.total += len;
        self.evict(&mut state);
    }

    #[allow(clippy::disallowed_methods)] // Kipple's own cache folder
    fn evict(&self, state: &mut State) {
        if state.total <= self.cap {
            return;
        }
        // Down to 90% of the cap, so the next put doesn't evict again.
        let target = self.cap / 10 * 9;
        let mut by_age: Vec<(String, u64)> = state
            .entries
            .iter()
            .map(|(name, e)| (name.clone(), e.used))
            .collect();
        by_age.sort_by_key(|(_, used)| *used);
        for (name, _) in by_age {
            if state.total <= target {
                break;
            }
            let _ = std::fs::remove_file(self.dir.join(&name));
            if let Some(gone) = state.entries.remove(&name) {
                state.total -= gone.bytes;
            }
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.state().total
    }
}

#[allow(clippy::disallowed_methods)] // Kipple's own cache folder
fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().append(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// The cache's salt: made once, kept in the folder (private to the user).
#[allow(clippy::disallowed_methods)] // Kipple's own cache folder
fn load_salt(path: &Path) -> std::io::Result<[u8; 16]> {
    if let Ok(bytes) = std::fs::read(path)
        && let Ok(salt) = <[u8; 16]>::try_from(bytes.as_slice())
    {
        return Ok(salt);
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).expect("the OS random source is available");
    write_atomic(path, &salt)?;
    Ok(salt)
}

/// Writes through a temporary file of its own name (two jobs writing the same entry don't share
/// one) that is synced before the rename: a power loss leaves the old entry or the new one,
/// never a torn PNG. Files are private to the user.
#[allow(clippy::disallowed_methods)] // Kipple's own cache folder
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = (|| {
        let mut file = options.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The provider chain over a cache.
pub struct Thumbnailer {
    native: Arc<dyn Thumbnails>,
    cache: ThumbCache,
}

impl std::fmt::Debug for Thumbnailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Thumbnailer").finish_non_exhaustive()
    }
}

impl Thumbnailer {
    pub fn new(native: Arc<dyn Thumbnails>, cache: ThumbCache) -> Self {
        Self { native, cache }
    }

    pub fn cache(&self) -> &ThumbCache {
        &self.cache
    }

    /// A PNG thumbnail of the file at `path`, about `wanted` pixels on its longer side, or
    /// `None` when no provider has one (the UI shows the icon). The caller has already made
    /// sure the file may be read (not a placeholder, not protected): this opens it.
    pub fn thumbnail(&self, path: &Path, wanted: u32) -> Option<Vec<u8>> {
        let size = bucket(wanted);
        let modified = std::fs::metadata(path)
            .ok()?
            .modified()
            .ok()
            .map(|t| kipple_core::time::Timestamp::from_system_time(t).0)?;
        let key = self.cache.key(path, size, modified);
        match self.cache.get(&key) {
            Some(Cached::Png(png)) => return Some(png),
            Some(Cached::NoThumbnail) => return None,
            None => {}
        }
        let made = self.make(path, size);
        self.cache
            .put(&key, &made.clone().map_or(Cached::NoThumbnail, Cached::Png));
        made
    }

    /// The thumbnail if it's in the cache already; never makes one.
    pub fn cached(&self, path: &Path, wanted: u32) -> Option<Vec<u8>> {
        let modified = std::fs::metadata(path)
            .ok()?
            .modified()
            .ok()
            .map(|t| kipple_core::time::Timestamp::from_system_time(t).0)?;
        match self
            .cache
            .get(&self.cache.key(path, bucket(wanted), modified))?
        {
            Cached::Png(png) => Some(png),
            Cached::NoThumbnail => None,
        }
    }

    /// OS generator first, then our own decoders.
    fn make(&self, path: &Path, size: u32) -> Option<Vec<u8>> {
        if let Ok(Some(png)) = self.native.thumbnail(path, size) {
            return Some(png);
        }
        decode_and_shrink(path, size)
    }
}

/// Kipple's own decoders: the formats the `image` crate reads in pure Rust.
fn decode_and_shrink(path: &Path, size: u32) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > MAX_DECODE_FILE {
        return None;
    }
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits.max_image_width = Some(MAX_DECODE_EDGE);
    limits.max_image_height = Some(MAX_DECODE_EDGE);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    // Never scale up: a small image stays as it is.
    let small = if image.width() <= size && image.height() <= size {
        image
    } else {
        image.thumbnail(size, size)
    };
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests;
