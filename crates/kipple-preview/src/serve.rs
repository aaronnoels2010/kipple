// SPDX-License-Identifier: GPL-3.0-or-later
//! The responder behind `kipple-preview://` (ADR-0007). A request names a token; the token
//! names an Item; the Item's path comes from the catalog (the index) and is checked on every
//! request. The webview never supplies, and the responder never reads, a path.
//!
//! Every refusal happens *before* the file is opened: opening an online-only cloud file would
//! download it, so the placeholder check comes first and the open is the last step.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kipple_core::item::{ItemId, ItemKind};
use kipple_platform::{Placeholders, PortError, ProtectedPaths};

use crate::kind::{PreviewKind, kind_of, looks_like_text, mime_of};
use crate::thumbs::{Thumbnailer, bucket};
use crate::token::{Grant, TOKEN_IDLE_TTL, TokenStore};

/// Largest slice of a file in one response. Players ask for open-ended ranges (`bytes=0-`):
/// answering a part keeps memory flat, and they come back for the rest.
pub const MAX_CHUNK: u64 = 16 * 1024 * 1024;
/// Largest file answered whole when no Range is asked (images, PDFs). Beyond it, the first
/// [`MAX_CHUNK`] bytes come back as a 206, which players handle and other renderers report as
/// an error the UI turns into "open in default app".
pub const MAX_WHOLE: u64 = 128 * 1024 * 1024;
/// How much of an unknown file decides whether it is text.
const SNIFF_BYTES: usize = 8 * 1024;

/// What the index and the Locations say about an Item, for one request.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: PathBuf,
    pub kind: ItemKind,
    /// The index's flag: an online-only cloud file.
    pub is_placeholder: bool,
    pub location_online: bool,
    /// Under a folder the user excluded.
    pub excluded: bool,
}

pub trait Catalog: Send + Sync {
    /// The Item `id`, as the index has it now (so a moved or renamed file is found at its new
    /// path). `None`: unknown Item.
    fn target(&self, id: ItemId) -> Option<Target>;
}

/// Why a preview isn't offered. The codes are what the UI turns into text (ADR-0004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotFound,
    NotAFile,
    Placeholder,
    Protected,
    Excluded,
    Offline,
    Unsupported,
    Unreadable,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::NotFound => "preview_not_found",
            Self::NotAFile => "preview_not_a_file",
            Self::Placeholder => "preview_placeholder",
            Self::Protected => "preview_protected",
            Self::Excluded => "preview_excluded",
            Self::Offline => "preview_offline",
            Self::Unsupported => "preview_unsupported",
            Self::Unreadable => "preview_unreadable",
        }
    }

    const fn status(self) -> u16 {
        match self {
            Self::NotFound => 404,
            Self::NotAFile
            | Self::Placeholder
            | Self::Protected
            | Self::Excluded
            | Self::Offline => 403,
            Self::Unsupported => 415,
            Self::Unreadable => 500,
        }
    }
}

/// What `preview.open` hands to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub token: String,
    pub kind: PreviewKind,
    pub mime: &'static str,
    pub size: u64,
}

/// A response for the webview, independent of the HTTP library the shell uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Where the bytes of a response come from.
enum Source {
    File(File),
    /// A thumbnail, from the cache.
    Bytes(Vec<u8>),
}

impl Source {
    fn read(&mut self, start: u64, length: u64) -> std::io::Result<Vec<u8>> {
        match self {
            Self::File(file) => {
                let mut body = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
                file.seek(SeekFrom::Start(start))?;
                file.by_ref().take(length).read_to_end(&mut body)?;
                Ok(body)
            }
            Self::Bytes(bytes) => {
                let from = usize::try_from(start)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                let to = usize::try_from(start + length)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                Ok(bytes[from..to].to_vec())
            }
        }
    }
}

/// A file that passed every check, open and measured.
struct Ready {
    source: Source,
    size: u64,
    kind: PreviewKind,
    mime: &'static str,
}

/// An item that passed every check that needs no read of the file.
struct Checked {
    path: PathBuf,
    name: Option<String>,
}

pub struct Previewer {
    catalog: Arc<dyn Catalog>,
    placeholders: Arc<dyn Placeholders>,
    protected: ProtectedPaths,
    thumbnailer: Option<Arc<Thumbnailer>>,
    tokens: Mutex<TokenStore>,
}

impl std::fmt::Debug for Previewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Previewer").finish_non_exhaustive()
    }
}

impl Previewer {
    pub fn new(
        catalog: Arc<dyn Catalog>,
        placeholders: Arc<dyn Placeholders>,
        protected: ProtectedPaths,
    ) -> Self {
        Self::with_ttl(catalog, placeholders, protected, TOKEN_IDLE_TTL)
    }

    pub fn with_ttl(
        catalog: Arc<dyn Catalog>,
        placeholders: Arc<dyn Placeholders>,
        protected: ProtectedPaths,
        ttl: Duration,
    ) -> Self {
        Self {
            catalog,
            placeholders,
            protected,
            thumbnailer: None,
            tokens: Mutex::new(TokenStore::new(ttl)),
        }
    }

    /// Turns on thumbnails (`thumbnail`, and the scheme serving them).
    #[must_use]
    pub fn with_thumbnailer(mut self, thumbnailer: Arc<Thumbnailer>) -> Self {
        self.thumbnailer = Some(thumbnailer);
        self
    }

    fn tokens(&self) -> MutexGuard<'_, TokenStore> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `preview.open`: checks the Item and issues a token for it.
    pub fn open(&self, id: ItemId) -> Result<Opened, Refusal> {
        let ready = self.check_and_open(id)?;
        let token = self.tokens().issue(
            Grant {
                item: id,
                thumbnail: None,
            },
            Instant::now(),
        );
        Ok(Opened {
            token,
            kind: ready.kind,
            mime: ready.mime,
            size: ready.size,
        })
    }

    /// `preview.thumbnail`: a token for a PNG thumbnail of the Item, about `size` pixels, or
    /// `None` when no provider has one (the UI draws an icon). Makes the thumbnail now (OS
    /// generator, then our decoders) so that fetching it is a cache hit; the caller runs this
    /// as a low-priority job. A placeholder is refused before anything reads it.
    pub fn thumbnail(&self, id: ItemId, size: u32) -> Result<Option<Opened>, Refusal> {
        let (Some(thumbnailer), size) = (&self.thumbnailer, bucket(size)) else {
            return Ok(None);
        };
        let checked = self.check(id)?;
        let Some(png) = thumbnailer.thumbnail(&checked.path, size) else {
            return Ok(None);
        };
        let token = self.tokens().issue(
            Grant {
                item: id,
                thumbnail: Some(size),
            },
            Instant::now(),
        );
        Ok(Some(Opened {
            token,
            kind: PreviewKind::Image,
            mime: "image/png",
            size: png.len() as u64,
        }))
    }

    /// Answers one request of the scheme. `token` is the first path segment of the URL and
    /// `range` the `Range` header, both exactly as received.
    pub fn respond(&self, method: &str, token: &str, range: Option<&str>) -> Response {
        match method {
            "OPTIONS" => return plain(204, Vec::new()),
            "GET" | "HEAD" => {}
            _ => return plain(405, Vec::new()),
        }
        let Some(grant) = self.tokens().resolve(token, Instant::now()) else {
            return plain(404, Vec::new());
        };
        // Everything is checked again: the file may have become a placeholder, moved into a
        // protected folder or gone offline since the token was issued.
        let ready = match grant.thumbnail {
            None => self.check_and_open(grant.item),
            Some(size) => self.cached_thumbnail(grant.item, size),
        };
        match ready {
            Ok(ready) => answer(method, ready, range),
            Err(refusal) => refused(refusal),
        }
    }

    fn cached_thumbnail(&self, id: ItemId, size: u32) -> Result<Ready, Refusal> {
        let thumbnailer = self.thumbnailer.as_ref().ok_or(Refusal::Unsupported)?;
        let checked = self.check(id)?;
        let png = thumbnailer
            .thumbnail(&checked.path, size)
            .ok_or(Refusal::NotFound)?;
        Ok(Ready {
            size: png.len() as u64,
            source: Source::Bytes(png),
            kind: PreviewKind::Image,
            mime: "image/png",
        })
    }

    /// Every check that needs no read of the file, in the order that keeps cloud files safe.
    fn check(&self, id: ItemId) -> Result<Checked, Refusal> {
        let target = self.catalog.target(id).ok_or(Refusal::NotFound)?;
        if target.kind != ItemKind::File {
            return Err(Refusal::NotAFile);
        }
        if !target.location_online {
            return Err(Refusal::Offline);
        }
        if target.excluded {
            return Err(Refusal::Excluded);
        }
        if self.protected.is_protected(&target.path) {
            return Err(Refusal::Protected);
        }
        // The index's flag can be stale (a file the cloud client evicted since the scan), so ask
        // the OS as well, and treat an answer we can't get as "yes": refusing is cheap, a
        // download is not.
        if target.is_placeholder {
            return Err(Refusal::Placeholder);
        }
        match self.placeholders.is_placeholder(&target.path) {
            Ok(false) | Err(PortError::Unsupported) => {}
            Ok(true) => return Err(Refusal::Placeholder),
            Err(PortError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Refusal::NotFound);
            }
            Err(PortError::Io(_)) => return Err(Refusal::Unreadable),
        }
        // `symlink_metadata`: a link is never followed, so a link swapped in for a file after
        // the scan can't lead out of the Location.
        let meta = std::fs::symlink_metadata(&target.path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Refusal::NotFound,
            _ => Refusal::Unreadable,
        })?;
        if !meta.is_file() {
            return Err(Refusal::NotAFile);
        }
        let name = target
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        Ok(Checked {
            path: target.path,
            name,
        })
    }

    /// [`Self::check`], then the open: the only place a file's content is read.
    fn check_and_open(&self, id: ItemId) -> Result<Ready, Refusal> {
        let Checked { path, name } = self.check(id)?;
        let known = name.as_deref().and_then(kind_of);
        let mut file = open_without_recall(&path).map_err(|_| Refusal::Unreadable)?;
        let size = file.metadata().map_err(|_| Refusal::Unreadable)?.len();
        let kind = match known {
            Some(kind) => kind,
            None => {
                let mut sample = Vec::with_capacity(SNIFF_BYTES);
                file.by_ref()
                    .take(SNIFF_BYTES as u64)
                    .read_to_end(&mut sample)
                    .map_err(|_| Refusal::Unreadable)?;
                if !looks_like_text(&sample) {
                    return Err(Refusal::Unsupported);
                }
                PreviewKind::Text
            }
        };
        Ok(Ready {
            source: Source::File(file),
            size,
            kind,
            mime: mime_of(kind, name.as_deref().unwrap_or_default()),
        })
    }
}

/// The response for a checked, open source: whole, or the range asked for.
fn answer(method: &str, mut ready: Ready, range: Option<&str>) -> Response {
    let wanted = match range.map(|r| parse_range(r, ready.size)) {
        None | Some(RangeSpec::Ignore) => None,
        Some(RangeSpec::Unsatisfiable) => return not_satisfiable(ready.size),
        Some(RangeSpec::Bytes(start, end)) => Some((start, end)),
    };
    let (start, end, partial) = match wanted {
        Some((start, end)) => (start, end.min(start + MAX_CHUNK - 1), true),
        None if ready.size <= MAX_WHOLE => (0, ready.size.saturating_sub(1), false),
        None => (0, MAX_CHUNK - 1, true),
    };
    let length = if ready.size == 0 { 0 } else { end - start + 1 };
    let mut response = plain(if partial { 206 } else { 200 }, Vec::new());
    response
        .headers
        .push(("Content-Type", ready.mime.to_string()));
    response
        .headers
        .push(("Content-Length", length.to_string()));
    if partial {
        response.headers.push((
            "Content-Range",
            format!("bytes {start}-{end}/{}", ready.size),
        ));
    }
    if method == "GET" && length > 0 {
        match ready.source.read(start, length) {
            Ok(body) => response.body = body,
            Err(_) => return refused(Refusal::Unreadable),
        }
    }
    response
}

/// Opens for reading. On Windows, `FILE_FLAG_OPEN_NO_RECALL` makes a cloud file fail instead of
/// downloading, in case one slips past the placeholder check. On macOS the process-wide
/// "dataless files materialise never" policy does the same (`never_download_placeholders`).
fn open_without_recall(path: &std::path::Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0010_0000);
    options.open(path)
}

/// What a `Range` header asks for, against a file of a given size.
#[derive(Debug, PartialEq, Eq)]
enum RangeSpec {
    /// Not a form we serve (units other than bytes, several ranges): answer the whole file.
    Ignore,
    /// First and last byte, both inside the file.
    Bytes(u64, u64),
    Unsatisfiable,
}

fn parse_range(header: &str, size: u64) -> RangeSpec {
    let Some(spec) = header.trim().strip_prefix("bytes=") else {
        return RangeSpec::Ignore;
    };
    if spec.contains(',') {
        return RangeSpec::Ignore;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return RangeSpec::Ignore;
    };
    let (first, last) = (first.trim(), last.trim());
    let parsed = match (first.parse::<u64>(), last.parse::<u64>()) {
        // `bytes=a-b`
        (Ok(a), Ok(b)) if a <= b => Some((a, b)),
        (Ok(_), Ok(_)) => return RangeSpec::Ignore,
        // `bytes=a-`
        (Ok(a), Err(_)) if last.is_empty() => Some((a, u64::MAX)),
        // `bytes=-n`: the last n bytes
        (Err(_), Ok(n)) if first.is_empty() => {
            if n == 0 {
                None
            } else {
                Some((size.saturating_sub(n), u64::MAX))
            }
        }
        _ => return RangeSpec::Ignore,
    };
    match parsed {
        Some((a, b)) if a < size => RangeSpec::Bytes(a, b.min(size - 1)),
        _ => RangeSpec::Unsatisfiable,
    }
}

/// Headers on every answer. `nosniff` plus the explicit type keep the webview from guessing
/// (a "PNG" that holds HTML stays a broken image); the sandboxed, empty CSP is a second wall if
/// a response is ever opened as a document; `no-store` keeps file contents out of the cache.
fn plain(status: u16, body: Vec<u8>) -> Response {
    Response {
        status,
        headers: vec![
            ("X-Content-Type-Options", "nosniff".into()),
            (
                "Content-Security-Policy",
                "sandbox; default-src 'none'".into(),
            ),
            ("Cache-Control", "no-store".into()),
            ("Accept-Ranges", "bytes".into()),
            // Only the app's own page can embed a preview, and only with a live token: a
            // wildcard here lets pdf.js and the text renderer fetch() across the scheme.
            ("Access-Control-Allow-Origin", "*".into()),
            ("Access-Control-Allow-Headers", "Range".into()),
            (
                "Access-Control-Expose-Headers",
                "Content-Length, Content-Range, Accept-Ranges".into(),
            ),
        ],
        body,
    }
}

fn refused(refusal: Refusal) -> Response {
    let mut response = plain(refusal.status(), Vec::new());
    // Not a text body: the UI asks `preview.open` for the reason as a code.
    response
        .headers
        .push(("X-Kipple-Refusal", refusal.code().into()));
    response
}

fn not_satisfiable(size: u64) -> Response {
    let mut response = plain(416, Vec::new());
    response
        .headers
        .push(("Content-Range", format!("bytes */{size}")));
    response
}

#[cfg(test)]
mod tests;
