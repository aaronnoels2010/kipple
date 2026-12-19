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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kipple_core::item::{ItemId, ItemKind};
use kipple_platform::{Placeholders, PortError, ProtectedPaths, open_for_read, path_of_open_file};

use crate::kind::{PreviewKind, kind_of, looks_like_text, mime_of};
use crate::thumbs::{Thumbnailer, bucket};
use crate::token::{Grant, TOKEN_IDLE_TTL, TokenStore};

/// Largest slice of a file in one response. Players ask for open-ended ranges (`bytes=0-`):
/// answering a part keeps memory flat, and they come back for the rest.
pub const MAX_CHUNK: u64 = 16 * 1024 * 1024;
/// Largest file answered whole when no Range is asked. Beyond it, the first [`MAX_CHUNK`] bytes
/// come back as a 206, which players handle and other renderers report as an error the UI
/// turns into "open in default app". Renderers that can read large files (pdf.js) ask for
/// ranges.
pub const MAX_WHOLE: u64 = MAX_CHUNK;
/// Responses bigger than [`BIG_BODY`] being built at once: more get a 503 and are asked again.
/// Each holds its whole body in memory.
const MAX_BIG_RESPONSES: usize = 4;
const BIG_BODY: u64 = 1024 * 1024;
/// Pages that may fetch from the scheme: the app's own origins (macOS and Linux, Windows, and
/// the Vite dev server).
const APP_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "http://localhost:1420",
];
/// How much of an unknown file decides whether it is text.
const SNIFF_BYTES: usize = 8 * 1024;

/// What the index and the Locations say about an Item, for one request.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: PathBuf,
    pub kind: ItemKind,
    /// The index's flag: an online-only cloud file.
    pub is_placeholder: bool,
    pub location_root: PathBuf,
    pub case_sensitive: bool,
    pub location_enabled: bool,
    pub location_online: bool,
    /// Under a folder the user excluded.
    pub excluded: bool,
}

impl Target {
    fn subject(&self) -> Subject<'_> {
        self.subject_at(&self.path, &self.location_root)
    }

    fn subject_at<'a>(
        &'a self,
        path: &'a std::path::Path,
        root: &'a std::path::Path,
    ) -> Subject<'a> {
        Subject {
            path,
            kind: self.kind,
            location_root: root,
            case_sensitive: self.case_sensitive,
            enabled: self.location_enabled,
            online: self.location_online,
            excluded: self.excluded,
        }
    }
}

pub trait Catalog: Send + Sync {
    /// The Item `id`, as the index has it now (so a moved or renamed file is found at its new
    /// path). `None`: unknown Item.
    fn target(&self, id: ItemId) -> Option<Target>;
}

pub use crate::vet::{Purpose, Refusal, Subject, vet};

const fn status_of(refusal: Refusal) -> u16 {
    match refusal {
        Refusal::NotFound => 404,
        Refusal::NotAFile
        | Refusal::Link
        | Refusal::Placeholder
        | Refusal::Protected
        | Refusal::Excluded
        | Refusal::Offline
        | Refusal::Outside => 403,
        Refusal::Unsupported => 415,
        Refusal::Unreadable => 500,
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
    target: Target,
    name: Option<String>,
}

pub struct Previewer {
    catalog: Arc<dyn Catalog>,
    placeholders: Arc<dyn Placeholders>,
    protected: ProtectedPaths,
    thumbnailer: Option<Arc<Thumbnailer>>,
    tokens: Mutex<TokenStore>,
    big_responses: AtomicUsize,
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
            big_responses: AtomicUsize::new(0),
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

    /// The Item a live content token (from [`Self::open`]) stands for: proof that the UI really
    /// previewed it. A thumbnail token doesn't count.
    pub fn previewed_item(&self, token: &str) -> Option<ItemId> {
        let grant = self.tokens().resolve(token, Instant::now())?;
        grant.thumbnail.is_none().then_some(grant.item)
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
        let path = self.verified_path(id)?;
        let Some(png) = thumbnailer.thumbnail(&path, size) else {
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
        self.respond_from(None, method, token, range)
    }

    /// [`Self::respond`] for a request with an `Origin` header: a page of the app (and only
    /// one) is allowed to read the answer with `fetch`.
    pub fn respond_from(
        &self,
        origin: Option<&str>,
        method: &str,
        token: &str,
        range: Option<&str>,
    ) -> Response {
        let mut response = self.respond_inner(method, token, range);
        if let Some(origin) = origin.filter(|o| APP_ORIGINS.contains(o)) {
            response
                .headers
                .push(("Access-Control-Allow-Origin", origin.to_string()));
            response.headers.push(("Vary", "Origin".into()));
        }
        response
    }

    fn respond_inner(&self, method: &str, token: &str, range: Option<&str>) -> Response {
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
        let ready = match ready {
            Ok(ready) => ready,
            Err(refusal) => return refused(refusal),
        };
        let big = ready.size > BIG_BODY;
        if big && self.big_responses.fetch_add(1, Ordering::SeqCst) >= MAX_BIG_RESPONSES {
            self.big_responses.fetch_sub(1, Ordering::SeqCst);
            return plain(503, Vec::new());
        }
        let response = answer(method, ready, range);
        if big {
            self.big_responses.fetch_sub(1, Ordering::SeqCst);
        }
        response
    }

    /// A thumbnail already in the cache: serving never decodes (that is a low-priority job,
    /// `thumbnail`), so a cache miss is a 404.
    fn cached_thumbnail(&self, id: ItemId, size: u32) -> Result<Ready, Refusal> {
        let thumbnailer = self.thumbnailer.as_ref().ok_or(Refusal::Unsupported)?;
        let path = self.verified_path(id)?;
        let png = thumbnailer.cached(&path, size).ok_or(Refusal::NotFound)?;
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
        vet(&target.subject(), &self.protected, Purpose::Preview)?;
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
        let name = target
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        Ok(Checked { target, name })
    }

    /// [`Self::check`], then the open, and then the check again on where the open file really
    /// is. A check on a path isn't a check on what gets opened: a parent folder swapped for a
    /// link after the scan would otherwise lead out of the Location, or into a protected
    /// folder. The link as the last component is refused by the open itself.
    fn open_verified(&self, id: ItemId) -> Result<(Checked, File), Refusal> {
        let checked = self.check(id)?;
        let file = open_for_read(&checked.target.path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Refusal::NotFound,
            // O_NOFOLLOW on a link answers ELOOP (or similar): not a plain file.
            _ if std::fs::symlink_metadata(&checked.target.path).is_ok_and(|m| !m.is_file()) => {
                Refusal::NotAFile
            }
            _ => Refusal::Unreadable,
        })?;
        if !file.metadata().map_err(|_| Refusal::Unreadable)?.is_file() {
            return Err(Refusal::NotAFile);
        }
        let real = path_of_open_file(&file).map_err(|_| Refusal::Unreadable)?;
        let root = kipple_platform::canonical(&checked.target.location_root)
            .map_err(|_| Refusal::Unreadable)?;
        vet(
            &checked.target.subject_at(&real, &root),
            &self.protected,
            Purpose::Preview,
        )?;
        Ok((checked, file))
    }

    /// The real path of the Item's file, after the same checks as [`Self::open_verified`]: what
    /// thumbnail generators are given.
    fn verified_path(&self, id: ItemId) -> Result<PathBuf, Refusal> {
        let (_, file) = self.open_verified(id)?;
        path_of_open_file(&file).map_err(|_| Refusal::Unreadable)
    }

    /// [`Self::open_verified`], then what the content is: the only place a file's content is read.
    fn check_and_open(&self, id: ItemId) -> Result<Ready, Refusal> {
        let (Checked { name, .. }, mut file) = self.open_verified(id)?;
        let known = name.as_deref().and_then(kind_of);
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
    // An empty file has no bytes a range could name: answer 200 with nothing, so the UI says
    // "empty" instead of "unreadable".
    let range = range.filter(|_| ready.size > 0);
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
    let mut response = plain(status_of(refusal), Vec::new());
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
