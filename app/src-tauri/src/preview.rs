// SPDX-License-Identifier: GPL-3.0-or-later
//! Previews (K-3.1): `preview_open` and the `kipple-preview://` scheme (ADR-0007). The webview
//! sends an Item ID and gets a short-lived token and a URL; the scheme answers requests for
//! that token only. The logic lives in `kipple-preview`; this file connects it to the index and
//! the Locations, and to Tauri's request and response types.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kipple_core::item::ItemId;
use kipple_core::location::Location;
use kipple_index::IndexDb;
use kipple_platform::{NativePlaceholders, ProtectedPaths};
use kipple_preview::{Catalog, Previewer, Response, Target};
use serde::Serialize;
use specta::Type;
use tauri::http;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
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
    index: Mutex<IndexDb>,
    locations: Box<dyn Fn() -> Vec<Location> + Send + Sync>,
}

impl AppCatalog {
    fn index(&self) -> MutexGuard<'_, IndexDb> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Catalog for AppCatalog {
    fn target(&self, id: ItemId) -> Option<Target> {
        let item = self.index().item(id).ok()??;
        let online = (self.locations)()
            .iter()
            .find(|l| l.id == item.location)
            .is_some_and(|l| l.online);
        Some(Target {
            path: item.identity.path,
            kind: item.kind,
            is_placeholder: item.is_placeholder,
            location_online: online,
            // There's no exclusions setting yet (scans.rs); when it lands, it goes here too.
            excluded: false,
        })
    }
}

/// The managed state behind the commands and the scheme.
pub struct PreviewState {
    previewer: Previewer,
}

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
        let catalog = AppCatalog {
            index: Mutex::new(index),
            locations: Box::new(move || handle.state::<LocationsState>().locations()),
        };
        Ok(Self::new(Arc::new(catalog), locations.protected().clone()))
    }

    fn new(catalog: Arc<dyn Catalog>, protected: ProtectedPaths) -> Self {
        Self {
            previewer: Previewer::new(catalog, Arc::new(NativePlaceholders), protected),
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
        to_http(
            self.previewer
                .respond(request.method().as_str(), token, range),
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
    open(&state, item_id)
}

fn open(state: &PreviewState, item_id: u32) -> Result<PreviewOpened, Coded> {
    let opened = state
        .previewer
        .open(ItemId(i64::from(item_id)))
        .map_err(|refusal| Coded::new(refusal.code()))?;
    Ok(PreviewOpened {
        url: url_for(&opened.token),
        kind: opened.kind.code().into(),
        mime: opened.mime.into(),
        size: opened.size as f64,
    })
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
    use std::path::PathBuf;

    fn location(online: bool) -> Location {
        Location {
            id: LocationId(1),
            path: PathBuf::from("/x"),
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
    fn state_with_item(path: &std::path::Path, online: bool) -> PreviewState {
        let mut index = IndexDb::open_in_memory().unwrap();
        index.put_location(&location(online)).unwrap();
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
            index: Mutex::new(index),
            locations: Box::new(move || vec![location(online)]),
        };
        PreviewState::new(
            Arc::new(catalog),
            ProtectedPaths::for_os(
                Os::current(),
                std::path::Path::new("/nowhere"),
                std::path::Path::new("/"),
                &[],
            ),
        )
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
        let dir = tempfile::tempdir_in(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
                .join("target"),
        )
        .unwrap();
        let path = dir.path().join("note.txt");
        std::fs::write(&path, "hello").unwrap();
        let state = state_with_item(&path, true);

        let opened = open(&state, 1).unwrap();
        assert_eq!(opened.kind, "text");
        assert_eq!(opened.size, 5.0);
        assert!(opened.url.contains(SCHEME));

        let response = state.respond(&request(&opened.url, Some("bytes=1-3")));
        assert_eq!(response.status(), 206);
        assert_eq!(response.body(), b"ell");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }

    #[test]
    fn a_url_with_anything_but_a_live_token_is_a_404() {
        let state = state_with_item(std::path::Path::new("/nowhere/a.txt"), true);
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
    fn refusals_become_codes() {
        let state = state_with_item(std::path::Path::new("/nowhere/a.txt"), false);
        assert_eq!(open(&state, 1).unwrap_err(), Coded::new("preview_offline"));
        assert_eq!(
            open(&state, 2).unwrap_err(),
            Coded::new("preview_not_found")
        );
    }
}
