// SPDX-License-Identifier: GPL-3.0-or-later
//! Previews (K-3.1): `preview_open` and the `kipple-preview://` scheme (ADR-0007). The webview
//! sends an Item ID and gets a short-lived token and a URL; the scheme answers requests for
//! that token only. The logic lives in `kipple-preview`; this file connects it to the index and
//! the Locations, and to Tauri's request and response types.

use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kipple_core::item::ItemId;
use kipple_core::location::{Location, LocationId};
use kipple_engine::jobs::{JobSpec, Priority, Scheduler};
use kipple_index::IndexDb;
use kipple_platform::{NativePlaceholders, NativeThumbnails, ProtectedPaths};
use kipple_preview::thumbs::{DEFAULT_CAP, ThumbCache, Thumbnailer};
use kipple_preview::{Catalog, Opened, Previewer, Response, Target};
use serde::Serialize;
use specta::Type;
use tauri::http;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::item_access::preview_target;
use crate::locations::LocationsState;

/// The scheme's name, registered in `lib.rs`.
pub const SCHEME: &str = "kipple-preview";

/// Where a token is fetched. WebView2 (Windows) serves custom schemes as
/// `http://<scheme>.localhost`; WKWebView and WebKitGTK use the scheme itself. The CSP lists
/// both (`tauri.conf.json`).
fn url_for(token: &str) -> String {
    if cfg!(windows) {
        format!("http://{SCHEME}.localhost/{token}")
    } else {
        format!("{SCHEME}://localhost/{token}")
    }
}

/// The token in a preview URL (`url_for`'s last segment).
fn token_of(url: &str) -> Option<&str> {
    url.rsplit('/')
        .next()
        .filter(|t| kipple_preview::token::is_token(t))
}

/// The Item a preview URL was issued for, if its token is alive.
pub fn previewed_item(state: &PreviewState, url: &str) -> Option<u32> {
    let item = state.previewer.previewed_item(token_of(url)?)?;
    u32::try_from(item.0).ok()
}

/// What the UI gets from `preview_open`: enough to pick a renderer and fetch the content.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct PreviewOpened {
    pub url: String,
    /// `image`, `pdf`, `video`, `audio`, `text`, `markdown` or `csv`.
    pub kind: String,
    pub mime: String,
    /// In bytes (`f64`: specta has no 64-bit integers).
    pub size: f64,
}

/// Looks Items up in the index and their Locations in the Locations state.
struct AppCatalog {
    /// `None` once the data is being removed (`PreviewState::release_index`).
    index: Arc<Mutex<Option<IndexDb>>>,
    location: Box<dyn Fn(LocationId) -> Option<Location> + Send + Sync>,
}

impl AppCatalog {
    fn index(&self) -> MutexGuard<'_, Option<IndexDb>> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Catalog for AppCatalog {
    fn target(&self, id: ItemId) -> Option<Target> {
        let item = self.index().as_ref()?.item(id).ok()??;
        let location = (self.location)(item.location);
        Some(preview_target(item, location))
    }
}

/// The managed state behind the commands and the scheme.
pub struct PreviewState {
    previewer: Arc<Previewer>,
    /// Thumbnails are jobs at the lowest priority: a scan or enrich run goes first.
    scheduler: Arc<Scheduler>,
    /// Thumbnail jobs not finished, by (Item, size bucket), with everyone waiting for each.
    pending: Arc<Mutex<Pending>>,
    /// The catalog's connection to index.db, kept to close it ([`Self::release_index`]).
    index: Option<Arc<Mutex<Option<IndexDb>>>>,
}

type ThumbAnswer = Result<Option<PreviewOpened>, Coded>;
type Pending = HashMap<(u32, u32), Vec<Sender<ThumbAnswer>>>;

/// Thumbnail jobs allowed to wait at once. A grid scrolled fast asks for hundreds; the ones
/// beyond this answer `preview_busy` and the UI asks again when they scroll back.
const MAX_PENDING_THUMBNAILS: usize = 32;

impl std::fmt::Debug for PreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewState").finish_non_exhaustive()
    }
}

impl PreviewState {
    pub fn from_app(app: &AppHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let locations = app.state::<LocationsState>();
        let index = IndexDb::open(&locations.index_path())?;
        let handle = app.clone();
        let index = Arc::new(Mutex::new(Some(index)));
        let catalog = AppCatalog {
            index: Arc::clone(&index),
            location: Box::new(move |id| handle.state::<LocationsState>().location(id)),
        };
        // The thumbnail cache lives in the app's cache folder (a protected path of Kipple's own).
        let thumbnails = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())
            .and_then(|dir| {
                ThumbCache::open(dir.join("thumbnails"), DEFAULT_CAP).map_err(|e| e.to_string())
            })
            .map(|cache| Thumbnailer::new(Arc::new(NativeThumbnails::new()), cache))
            .inspect_err(|e| tracing::warn!(error = %e, "no thumbnail cache: no thumbnails"))
            .ok();
        let mut state = Self::new(
            Arc::new(catalog),
            locations.protected().clone(),
            thumbnails,
            app.state::<crate::scans::Scans>().scheduler(),
        );
        state.index = Some(index);
        Ok(state)
    }

    /// Closes the index file (Settings → Remove all Kipple data): Windows can't delete an open
    /// file. Previews find nothing afterwards.
    pub fn release_index(&self) {
        if let Some(index) = &self.index {
            index.lock().unwrap_or_else(PoisonError::into_inner).take();
        }
    }

    /// A second handle on the same previewer, scheduler and pending jobs.
    fn clone_handles(&self) -> Self {
        Self {
            previewer: Arc::clone(&self.previewer),
            scheduler: Arc::clone(&self.scheduler),
            pending: Arc::clone(&self.pending),
            index: self.index.clone(),
        }
    }

    fn new(
        catalog: Arc<dyn Catalog>,
        protected: ProtectedPaths,
        thumbnails: Option<Thumbnailer>,
        scheduler: Arc<Scheduler>,
    ) -> Self {
        let mut previewer = Previewer::new(catalog, Arc::new(NativePlaceholders), protected);
        if let Some(thumbnails) = thumbnails {
            previewer = previewer.with_thumbnailer(Arc::new(thumbnails));
        }
        Self {
            previewer: Arc::new(previewer),
            scheduler,
            pending: Arc::default(),
            index: None,
        }
    }

    /// Answers a request of the scheme. The token is the URL's path, and nothing else of the
    /// URL is read: host, query and fragment never reach a lookup.
    fn respond(&self, request: &http::Request<Vec<u8>>) -> http::Response<Vec<u8>> {
        let token = request.uri().path().trim_start_matches('/');
        let range = request
            .headers()
            .get(http::header::RANGE)
            .and_then(|v| v.to_str().ok());
        let origin = request
            .headers()
            .get(http::header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        to_http(
            self.previewer
                .respond_from(origin, request.method().as_str(), token, range),
        )
    }
}

fn to_http(response: Response) -> http::Response<Vec<u8>> {
    let mut builder = http::Response::builder().status(response.status);
    for (name, value) in response.headers {
        builder = builder.header(name, value);
    }
    builder
        .body(response.body)
        .unwrap_or_else(|_| http::Response::new(Vec::new()))
}

/// The scheme handler registered on the builder (`lib.rs`).
pub fn handle_scheme(
    app: &AppHandle,
    request: http::Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    let app = app.clone();
    // Reading a file (a video chunk, a slow disk) must not block the webview's thread.
    tauri::async_runtime::spawn_blocking(move || {
        let response = match app.try_state::<PreviewState>() {
            Some(state) => state.respond(&request),
            None => to_http(Response {
                status: 503,
                headers: Vec::new(),
                body: Vec::new(),
            }),
        };
        responder.respond(response);
    });
}

/// `preview.open`: checks the Item and returns a token URL for it, or why it can't be
/// previewed (a code the UI turns into text: `preview_placeholder`, `preview_offline`…).
#[tauri::command]
#[specta::specta]
pub async fn preview_open(
    state: tauri::State<'_, PreviewState>,
    item_id: u32,
) -> Result<PreviewOpened, Coded> {
    // Opening the file, sniffing it and the index lock are blocking work.
    let previewer = state.previewer.clone();
    tauri::async_runtime::spawn_blocking(move || open(&previewer, item_id))
        .await
        .unwrap_or_else(|_| Err(Coded::new("preview_failed")))
}

fn open(previewer: &Previewer, item_id: u32) -> Result<PreviewOpened, Coded> {
    let opened = previewer
        .open(ItemId(i64::from(item_id)))
        .map_err(|refusal| Coded::new(refusal.code()))?;
    Ok(opened_view(opened))
}

fn opened_view(opened: Opened) -> PreviewOpened {
    PreviewOpened {
        url: url_for(&opened.token),
        kind: opened.kind.code().into(),
        mime: opened.mime.into(),
        size: opened.size as f64,
    }
}

/// Makes the thumbnail as a `Thumbnails`-priority job and waits for it. Blocks: call from a
/// blocking thread. The same (Item, size) asked for twice while a job is out shares that job;
/// past [`MAX_PENDING_THUMBNAILS`] jobs the answer is `preview_busy`.
fn make_thumbnail(state: &PreviewState, item_id: u32, size: u32) -> ThumbAnswer {
    let key = (item_id, kipple_preview::thumbs::bucket(size));
    let (tx, rx) = channel();
    let first = {
        let mut pending = state.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waiting) = pending.get_mut(&key) {
            waiting.push(tx);
            false
        } else if pending.len() >= MAX_PENDING_THUMBNAILS {
            return Err(Coded::new("preview_busy"));
        } else {
            pending.insert(key, vec![tx]);
            true
        }
    };
    if first {
        let previewer = Arc::clone(&state.previewer);
        let pending = Arc::clone(&state.pending);
        state
            .scheduler
            .submit(JobSpec::new(Priority::Thumbnails), move |_ctx| {
                let answer: ThumbAnswer =
                    match previewer.thumbnail(ItemId(i64::from(item_id)), size) {
                        Ok(opened) => Ok(opened.map(opened_view)),
                        Err(refusal) => Err(Coded::new(refusal.code())),
                    };
                let waiting = pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&key)
                    .unwrap_or_default();
                for tx in waiting {
                    let _ = tx.send(answer.clone());
                }
                Ok(())
            });
    }
    // The job never ran (the scheduler is shutting down): `recv` fails.
    rx.recv()
        .unwrap_or_else(|_| Err(Coded::new("preview_failed")))
}

/// `preview.thumbnail`: a token URL for a PNG thumbnail of the Item (about `size` pixels on the
/// longer side), or `None` when nothing can make one and the UI should draw the file type's
/// icon. A cloud placeholder is a refusal code, never read.
#[tauri::command]
#[specta::specta]
pub async fn preview_thumbnail(
    state: tauri::State<'_, PreviewState>,
    item_id: u32,
    size: u32,
) -> Result<Option<PreviewOpened>, Coded> {
    let state = state.inner().clone_handles();
    tauri::async_runtime::spawn_blocking(move || make_thumbnail(&state, item_id, size))
        .await
        .unwrap_or_else(|_| Err(Coded::new("preview_failed")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kipple_core::category::TypeCategory;
    use kipple_core::identity::{ContentStamp, Identity, VolumeId};
    use kipple_core::item::{Item, ItemKind};
    use kipple_core::location::{LocationId, LocationKind, StorageKind, TrashSupport, VolumeCaps};
    use kipple_core::time::Timestamp;
    use kipple_platform::Os;

    fn location(root: &std::path::Path, online: bool) -> Location {
        Location {
            id: LocationId(1),
            path: root.to_path_buf(),
            kind: LocationKind::Custom,
            enabled: true,
            volume: VolumeId("v".into()),
            online,
            last_seen_online: None,
            caps: VolumeCaps {
                trash: TrashSupport::Yes,
                case_sensitive: true,
                stable_file_ids: true,
                storage: StorageKind::Ssd,
            },
            in_sync_root: false,
        }
    }

    /// An index holding one text file Item at `path`, id 1.
    fn state_with_item(
        path: &std::path::Path,
        online: bool,
        thumbnails: Option<Thumbnailer>,
    ) -> PreviewState {
        let mut index = IndexDb::open_in_memory().unwrap();
        let root = path.parent().unwrap().to_path_buf();
        index.put_location(&location(&root, online)).unwrap();
        let stamp = ContentStamp {
            size: 5,
            modified: Timestamp(0),
            changed: None,
            hash: None,
        };
        let item = Item {
            id: None,
            location: LocationId(1),
            kind: ItemKind::File,
            identity: Identity {
                volume: VolumeId("v".into()),
                file: None,
                path: path.to_path_buf(),
            },
            content: stamp,
            created: None,
            category: TypeCategory::Documents,
            is_hidden: false,
            is_placeholder: false,
            is_screenshot: false,
            is_os_metadata: false,
        };
        index.upsert_items(&[item], Timestamp(0)).unwrap();
        let catalog = AppCatalog {
            index: Arc::new(Mutex::new(Some(index))),
            location: Box::new(move |_| Some(location(&root, online))),
        };
        let scheduler = Arc::new(Scheduler::new(2, |_| {}).unwrap());
        PreviewState::new(
            Arc::new(catalog),
            ProtectedPaths::for_os(
                Os::current(),
                std::path::Path::new("/nowhere"),
                std::path::Path::new("/"),
                &[],
            ),
            thumbnails,
            scheduler,
        )
    }

    /// A folder under `target/`: the system temp folder is protected by the OS rules.
    #[allow(clippy::disallowed_methods)] // test fixture
    fn fixture_dir() -> tempfile::TempDir {
        tempfile::tempdir_in(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
                .join("target"),
        )
        .unwrap()
    }

    fn request(uri: &str, range: Option<&str>) -> http::Request<Vec<u8>> {
        let mut builder = http::Request::builder().uri(uri);
        if let Some(range) = range {
            builder = builder.header("Range", range);
        }
        builder.body(Vec::new()).unwrap()
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn the_command_and_the_scheme_serve_a_file_by_token() {
        let dir = fixture_dir();
        let path = dir.path().join("note.txt");
        std::fs::write(&path, "hello").unwrap();
        let state = state_with_item(&path, true, None);

        let opened = open(&state.previewer, 1).unwrap();
        assert_eq!(opened.kind, "text");
        assert_eq!(opened.size, 5.0);
        assert!(opened.url.contains(SCHEME));

        let response = state.respond(&request(&opened.url, Some("bytes=1-3")));
        assert_eq!(response.status(), 206);
        assert_eq!(response.body(), b"ell");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn a_thumbnail_is_made_by_a_low_priority_job_and_served_by_token() {
        let dir = fixture_dir();
        let path = dir.path().join("photo.png");
        image::RgbImage::new(400, 200).save(&path).unwrap();
        let cache = ThumbCache::open(dir.path().join("cache"), DEFAULT_CAP).unwrap();
        let native = kipple_platform::fake::FakeThumbnails {
            thumbnails: Some(Default::default()),
            ..Default::default()
        };
        let thumbnails = Thumbnailer::new(Arc::new(native), cache);
        let state = state_with_item(&path, true, Some(thumbnails));

        let view = make_thumbnail(&state, 1, 100).unwrap().unwrap();
        assert_eq!(
            (view.kind.as_str(), view.mime.as_str()),
            ("image", "image/png")
        );
        let response = state.respond(&request(&view.url, None));
        assert_eq!(response.status(), 200);
        let thumb = image::load_from_memory(response.body()).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (128, 64));
        // An unknown Item is a code.
        assert_eq!(
            make_thumbnail(&state, 2, 100),
            Err(Coded::new("preview_not_found"))
        );
    }

    #[test]
    fn thumbnails_of_one_item_and_size_share_a_job_and_the_queue_is_capped() {
        let dir = fixture_dir();
        let path = dir.path().join("photo.png");
        image::RgbImage::new(400, 200).save(&path).unwrap();
        let cache = ThumbCache::open(dir.path().join("cache"), DEFAULT_CAP).unwrap();
        let native = kipple_platform::fake::FakeThumbnails {
            thumbnails: Some(Default::default()),
            ..Default::default()
        };
        let state = state_with_item(&path, true, Some(Thumbnailer::new(Arc::new(native), cache)));
        // A full queue refuses a new key at once, and a key that is out joins its job.
        {
            let mut pending = state.pending.lock().unwrap();
            for item in 100..100 + MAX_PENDING_THUMBNAILS as u32 {
                pending.insert((item, 128), Vec::new());
            }
        }
        assert_eq!(
            make_thumbnail(&state, 1, 100),
            Err(Coded::new("preview_busy"))
        );
        let (tx, rx) = channel();
        state.pending.lock().unwrap().insert((1, 128), vec![tx]);
        let joiner = {
            let state = state.clone_handles();
            std::thread::spawn(move || make_thumbnail(&state, 1, 100))
        };
        while state.pending.lock().unwrap()[&(1, 128)].len() < 2 {
            std::thread::yield_now();
        }
        // The first requester's job finishes: both get the one answer.
        let waiting = state.pending.lock().unwrap().remove(&(1, 128)).unwrap();
        for tx in waiting {
            tx.send(Err(Coded::new("preview_busy"))).unwrap();
        }
        assert_eq!(rx.recv().unwrap(), Err(Coded::new("preview_busy")));
        assert_eq!(joiner.join().unwrap(), Err(Coded::new("preview_busy")));
    }

    #[test]
    fn a_url_with_anything_but_a_live_token_is_a_404() {
        let state = state_with_item(std::path::Path::new("/nowhere/a.txt"), true, None);
        for uri in [
            "kipple-preview://localhost/../../etc/hosts",
            "kipple-preview://localhost/",
            "kipple-preview://localhost/etc/hosts",
            "kipple-preview://localhost/00000000000000000000000000000000",
        ] {
            assert_eq!(state.respond(&request(uri, None)).status(), 404, "{uri}");
        }
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn only_a_live_content_token_proves_an_item_was_previewed() {
        let dir = fixture_dir();
        let path = dir.path().join("note.txt");
        std::fs::write(&path, "hello").unwrap();
        let state = state_with_item(&path, true, None);
        let url = open(&state.previewer, 1).unwrap().url;
        assert_eq!(previewed_item(&state, &url), Some(1));
        for bad in [
            "",
            "kipple-preview://localhost/",
            "kipple-preview://localhost/00000000000000000000000000000000",
            "kipple-preview://localhost/not-a-token",
        ] {
            assert_eq!(previewed_item(&state, bad), None, "{bad}");
        }
    }

    #[test]
    fn refusals_become_codes() {
        let state = state_with_item(std::path::Path::new("/nowhere/a.txt"), false, None);
        assert_eq!(
            open(&state.previewer, 1).unwrap_err(),
            Coded::new("preview_offline")
        );
        assert_eq!(
            open(&state.previewer, 2).unwrap_err(),
            Coded::new("preview_not_found")
        );
    }
}
