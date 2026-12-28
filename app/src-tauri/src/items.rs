// SPDX-License-Identifier: GPL-3.0-or-later
//! Browsing (K-2.9): `items_query`, `items_search` and `items_get`, and the `IndexChanged`
//! event. The UI sends Location and Item IDs, filters, sorts and cursors, never a path
//! (ADR-0007); Items come back with display data only. Queries run on their own index.db
//! connections, off the main thread, so a slow search never holds up a scan or a Location
//! change.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use kipple_core::category::TypeCategory;
use kipple_core::item::ItemId;
use kipple_core::location::LocationId;
use kipple_core::time::Timestamp;
use kipple_index::{
    BrowseItem, IndexDb, ItemDetail, ItemFilter, ItemStatus, QueryCursor, QueryKey, Sort, SortKey,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::ipc::Coded;
use crate::preview::{PreviewState, previewed_item};

/// Rows per page when the UI doesn't say, and the most it may ask for.
const DEFAULT_LIMIT: u32 = 200;
const MAX_LIMIT: u32 = 500;
/// Connections kept for the next query; a burst of more opens temporary ones.
const POOL: usize = 2;
const NANOS_PER_MS: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum StatusFilter {
    Hidden,
    Placeholder,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    Name,
    Size,
    Modified,
    LastUsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SortSpec {
    pub field: SortField,
    pub descending: bool,
}

/// Which Items to list. Empty lists and missing values don't filter. Times are milliseconds
/// since the epoch (what JavaScript dates use), sizes are bytes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
pub struct ItemsFilter {
    #[serde(default)]
    pub locations: Vec<u32>,
    /// The ID of a folder: only what is directly in it.
    pub folder: Option<u32>,
    /// Type category codes (`images`, `pdfs`…).
    #[serde(default)]
    pub categories: Vec<String>,
    pub min_size: Option<f64>,
    pub max_size: Option<f64>,
    pub modified_from: Option<f64>,
    pub modified_to: Option<f64>,
    #[serde(default)]
    pub statuses: Vec<StatusFilter>,
}

/// One page of a list: the cursor of the previous page (as the backend gave it), and a size.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PageRequest {
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

/// An Item as a list row. `path` is for display only: the UI never sends it back. Times are
/// milliseconds since the epoch.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ItemView {
    pub id: u32,
    pub location_id: u32,
    pub path: String,
    pub name: String,
    /// `file`, `dir`, `symlink` or `bundle`.
    pub kind: String,
    pub size: f64,
    pub created: Option<f64>,
    pub modified: f64,
    pub last_used: Option<f64>,
    /// A type category code (`images`, `pdfs`…).
    pub category: String,
    pub is_hidden: bool,
    pub is_placeholder: bool,
    pub is_screenshot: bool,
    /// Its Location's volume isn't connected.
    pub offline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ItemsPage {
    pub items: Vec<ItemView>,
    /// Pass it back for the next page; `None` on the last.
    pub next: Option<String>,
}

/// Everything known about one Item, for the details pane.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ItemDetailView {
    pub item: ItemView,
    pub ext: Option<String>,
    pub mime: Option<String>,
    /// Where the last-used time came from (`spotlight`, `recent_files`…).
    pub last_used_source: Option<String>,
    pub origin_url: Option<String>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// When a photo was taken, milliseconds since the epoch.
    pub taken_at: Option<f64>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    /// Pages of a PDF, cached by the preview (`items_cache_meta`).
    pub pages: Option<f64>,
    /// Length of a recording in seconds, cached by the preview.
    pub duration_seconds: Option<f64>,
}

/// Sent when scans changed what the index holds: browse lists refetch (throttled, since a
/// scan reports ten times a second).
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct IndexChanged {
    pub location_ids: Vec<u32>,
}

fn id_u32(id: i64) -> u32 {
    u32::try_from(id).unwrap_or(u32::MAX)
}

/// Nanoseconds in the index → milliseconds for the UI. Nanosecond times pass 2^53, which a
/// JavaScript number holds exactly no more; milliseconds don't.
fn ms(t: Timestamp) -> f64 {
    (t.0 / NANOS_PER_MS) as f64
}

fn from_ms(ms: f64) -> Option<Timestamp> {
    (ms.is_finite()).then(|| Timestamp((ms as i64).saturating_mul(NANOS_PER_MS)))
}

impl From<BrowseItem> for ItemView {
    fn from(i: BrowseItem) -> Self {
        Self {
            id: id_u32(i.id.0),
            location_id: id_u32(i.location.0),
            path: i.path.to_string_lossy().into_owned(),
            name: i.name,
            kind: i.kind.code().into(),
            size: i.size as f64,
            created: i.created.map(ms),
            modified: ms(i.modified),
            last_used: i.last_used.map(ms),
            category: i.category.code().into(),
            is_hidden: i.is_hidden,
            is_placeholder: i.is_placeholder,
            is_screenshot: i.is_screenshot,
            offline: !i.online,
        }
    }
}

/// What the enrichers wrote in `meta_json`: a flat object, times in nanoseconds.
pub(crate) fn parse_meta(meta_json: Option<&str>) -> serde_json::Value {
    meta_json
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default()
}

/// When a photo was taken, from [`parse_meta`]'s object.
pub(crate) fn taken_at(meta: &serde_json::Value) -> Option<Timestamp> {
    meta.get("taken_at")
        .and_then(serde_json::Value::as_i64)
        .map(Timestamp)
}

impl From<ItemDetail> for ItemDetailView {
    fn from(d: ItemDetail) -> Self {
        let meta = parse_meta(d.meta_json.as_deref());
        let number = |key: &str| meta.get(key).and_then(serde_json::Value::as_f64);
        let text = |key: &str| meta.get(key).and_then(|v| v.as_str()).map(str::to_owned);
        Self {
            pages: number("pages"),
            duration_seconds: number("duration_seconds"),
            width: number("width"),
            height: number("height"),
            taken_at: taken_at(&meta).map(ms),
            camera_make: text("camera_make"),
            camera_model: text("camera_model"),
            ext: d.ext,
            mime: d.mime,
            last_used_source: d.last_used_source,
            // A link the UI may show: the file's origin is whatever the website said.
            origin_url: d
                .origin_url
                .filter(|url| url.starts_with("http://") || url.starts_with("https://")),
            item: d.item.into(),
        }
    }
}

fn encode_cursor(cursor: &QueryCursor) -> String {
    match &cursor.key {
        QueryKey::Text(text) => format!("t:{}:{text}", cursor.id.0),
        QueryKey::Number(n) => format!("n:{}:{n}", cursor.id.0),
    }
}

fn decode_cursor(text: &str) -> Option<QueryCursor> {
    let (kind, rest) = text.split_once(':')?;
    let (id, value) = rest.split_once(':')?;
    let key = match kind {
        "t" => QueryKey::Text(value.to_owned()),
        "n" => QueryKey::Number(value.parse().ok()?),
        _ => return None,
    };
    Some(QueryCursor {
        key,
        id: ItemId(id.parse().ok()?),
    })
}

impl From<StatusFilter> for ItemStatus {
    fn from(status: StatusFilter) -> Self {
        match status {
            StatusFilter::Hidden => Self::Hidden,
            StatusFilter::Placeholder => Self::Placeholder,
            StatusFilter::Offline => Self::Offline,
        }
    }
}

impl From<SortSpec> for Sort {
    fn from(sort: SortSpec) -> Self {
        Self {
            key: match sort.field {
                SortField::Name => SortKey::Name,
                SortField::Size => SortKey::Size,
                SortField::Modified => SortKey::Modified,
                SortField::LastUsed => SortKey::LastUsed,
            },
            descending: sort.descending,
        }
    }
}

/// The most entries a filter list may have (there are 14 categories and a few Locations).
const MAX_FILTER_ENTRIES: usize = 64;
/// The longest search text or cursor the backend reads.
const MAX_TEXT_CHARS: usize = 256;

fn too_long(text: &str) -> bool {
    text.chars().count() > MAX_TEXT_CHARS
}

fn filter_from(filter: &ItemsFilter) -> Result<ItemFilter, Coded> {
    let bad_filter = || Coded::new("items_bad_filter");
    if filter.locations.len() > MAX_FILTER_ENTRIES
        || filter.categories.len() > MAX_FILTER_ENTRIES
        || filter.statuses.len() > MAX_FILTER_ENTRIES
    {
        return Err(bad_filter());
    }
    let size = |n: Option<f64>| {
        n.map(|n| {
            if n.is_finite() && n > 0.0 {
                n as u64
            } else {
                0
            }
        })
    };
    Ok(ItemFilter {
        folder: filter.folder.map(|id| ItemId(i64::from(id))),
        locations: filter
            .locations
            .iter()
            .map(|id| LocationId(i64::from(*id)))
            .collect(),
        categories: filter
            .categories
            .iter()
            .map(|code| TypeCategory::from_code(code).ok_or_else(bad_filter))
            .collect::<Result<_, _>>()?,
        min_size: size(filter.min_size),
        max_size: size(filter.max_size),
        modified_from: filter.modified_from.and_then(from_ms),
        modified_to: filter.modified_to.and_then(from_ms),
        statuses: filter
            .statuses
            .iter()
            .copied()
            .map(ItemStatus::from)
            .collect(),
    })
}

/// Read-only connections to index.db for browsing, kept for the next query.
pub struct Browse {
    index: PathBuf,
    pool: Mutex<Vec<IndexDb>>,
    /// Set when the data is being removed: no connection is opened again.
    closed: AtomicBool,
}

impl Browse {
    pub fn new(index: PathBuf) -> Self {
        Self {
            index,
            pool: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
        }
    }

    /// Closes every pooled connection and opens no more (Settings → Remove all Kipple data):
    /// Windows can't delete an open file.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    pub(crate) fn with<T>(
        &self,
        work: impl FnOnce(&IndexDb) -> Result<T, kipple_index::Error>,
    ) -> Result<T, Coded> {
        let pooled = self
            .pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        if self.closed.load(Ordering::SeqCst) {
            return Err(Coded::new("items_closed"));
        }
        let db = match pooled {
            Some(db) => db,
            None => IndexDb::open_for_browse(&self.index).map_err(failed)?,
        };
        let result = work(&db).map_err(failed);
        let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        if pool.len() < POOL && !self.closed.load(Ordering::SeqCst) {
            pool.push(db);
        }
        result
    }

    fn page(
        &self,
        text: Option<&str>,
        filter: &ItemsFilter,
        sort: SortSpec,
        page: &PageRequest,
    ) -> Result<ItemsPage, Coded> {
        if text.is_some_and(too_long) {
            return Err(Coded::new("items_bad_filter"));
        }
        let filter = filter_from(filter)?;
        let after = page
            .cursor
            .as_deref()
            .map(|c| {
                decode_cursor(c)
                    .filter(|_| !too_long(c))
                    .ok_or_else(|| Coded::new("items_bad_cursor"))
            })
            .transpose()?;
        let limit = page.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
        let sort = Sort::from(sort);
        let found = self.with(|db| match text {
            Some(text) => db.search_items(text, &filter, sort, after.as_ref(), limit),
            None => db.query_items(&filter, sort, after.as_ref(), limit),
        })?;
        Ok(ItemsPage {
            next: found.next.as_ref().map(encode_cursor),
            items: found.items.into_iter().map(ItemView::from).collect(),
        })
    }

    pub fn query(
        &self,
        filter: &ItemsFilter,
        sort: SortSpec,
        page: &PageRequest,
    ) -> Result<ItemsPage, Coded> {
        self.page(None, filter, sort, page)
    }

    pub fn search(
        &self,
        text: &str,
        filter: &ItemsFilter,
        sort: SortSpec,
        page: &PageRequest,
    ) -> Result<ItemsPage, Coded> {
        self.page(Some(text), filter, sort, page)
    }

    pub fn get(&self, id: u32) -> Result<ItemDetailView, Coded> {
        self.with(|db| db.item_detail(ItemId(i64::from(id))))?
            .map(ItemDetailView::from)
            .ok_or_else(|| Coded::new("item_not_found"))
    }
}

/// Generous bounds for what a preview can report: a PDF of 100,000 pages, a recording of a year.
const MAX_PAGES: u32 = 100_000;
const MAX_DURATION_SECONDS: u32 = 31_536_000;

impl Browse {
    /// Caches what a preview learned about an Item next to its other metadata. A value out of
    /// bounds is `meta_invalid`; an unknown Item is `item_not_found`. Nothing is stored then.
    pub fn cache_meta(
        &self,
        id: u32,
        pages: Option<u32>,
        duration_seconds: Option<u32>,
    ) -> Result<(), Coded> {
        if pages.is_some_and(|p| p > MAX_PAGES)
            || duration_seconds.is_some_and(|d| d > MAX_DURATION_SECONDS)
        {
            return Err(Coded::new("meta_invalid"));
        }
        let found =
            self.with(|db| db.merge_preview_meta(ItemId(i64::from(id)), pages, duration_seconds))?;
        found
            .then_some(())
            .ok_or_else(|| Coded::new("item_not_found"))
    }
}

/// Logged, never shown: the index is a cache.
fn failed(error: impl std::fmt::Display) -> Coded {
    tracing::error!(error = %error, "browse query failed");
    Coded::new("items_query_failed")
}

/// Runs `work` on a blocking thread: a query at 1M rows is slow enough to hold up the runtime.
async fn off_runtime<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Browse) -> Result<T, Coded> + Send + 'static,
) -> Result<T, Coded> {
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<Browse>()))
        .await
        .map_err(failed)?
}

/// A page of Items, filtered and sorted.
#[tauri::command]
#[specta::specta]
pub async fn items_query(
    app: AppHandle,
    filter: ItemsFilter,
    sort: SortSpec,
    page: PageRequest,
) -> Result<ItemsPage, Coded> {
    off_runtime(app, move |b| b.query(&filter, sort, &page)).await
}

/// A page of Items whose name contains `text`, with the same filters and sorts.
#[tauri::command]
#[specta::specta]
pub async fn items_search(
    app: AppHandle,
    text: String,
    filter: ItemsFilter,
    sort: SortSpec,
    page: PageRequest,
) -> Result<ItemsPage, Coded> {
    off_runtime(app, move |b| b.search(&text, &filter, sort, &page)).await
}

/// One Item with everything known about it.
#[tauri::command]
#[specta::specta]
pub async fn items_get(app: AppHandle, id: u32) -> Result<ItemDetailView, Coded> {
    off_runtime(app, move |b| b.get(id)).await
}

/// Caches the page count or duration a preview found, in the Item's `meta_json`. `url` is the
/// preview URL `preview_open` gave: it proves the Item was previewed (`preview_token_invalid`
/// otherwise), so the UI can't write metadata of Items it never opened.
#[tauri::command]
#[specta::specta]
pub async fn items_cache_meta(
    app: AppHandle,
    url: String,
    pages: Option<u32>,
    duration_seconds: Option<u32>,
) -> Result<(), Coded> {
    let id = previewed_item(&app.state::<PreviewState>(), &url)
        .ok_or_else(|| Coded::new("preview_token_invalid"))?;
    off_runtime(app, move |b| b.cache_meta(id, pages, duration_seconds)).await
}

#[cfg(test)]
mod tests {
    use kipple_core::enrichment::{Enrichment, MediaMeta};
    use kipple_core::identity::{ContentStamp, Identity, VolumeId};
    use kipple_core::item::{Item, ItemKind};
    use kipple_core::location::{
        Location, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
    };

    use super::*;

    const NANOS: i64 = 1_700_000_000_123_456_789;

    fn browse_with(names: &[&str]) -> (tempfile::TempDir, Browse) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        let mut db = IndexDb::open(&path).unwrap();
        db.put_location(&Location {
            id: LocationId(1),
            path: "/r".into(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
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
        })
        .unwrap();
        let items: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(n, name)| Item {
                id: None,
                location: LocationId(1),
                kind: ItemKind::File,
                category: TypeCategory::of(ItemKind::File, name, false),
                identity: Identity {
                    volume: VolumeId("v".into()),
                    file: None,
                    path: PathBuf::from(format!("/r/{name}")),
                },
                content: ContentStamp {
                    size: (n as u64 + 1) * 10,
                    modified: Timestamp(NANOS),
                    changed: None,
                    hash: None,
                },
                created: None,
                is_hidden: false,
                is_placeholder: false,
                is_screenshot: false,
                is_os_metadata: false,
            })
            .collect();
        db.upsert_items(&items, Timestamp(1)).unwrap();
        (dir, Browse::new(path))
    }

    fn by_name() -> SortSpec {
        SortSpec {
            field: SortField::Name,
            descending: false,
        }
    }

    #[test]
    fn pages_through_the_list_with_opaque_cursors() {
        let (_dir, browse) = browse_with(&["a.txt", "b.txt", "c.txt"]);
        let first = browse
            .query(
                &ItemsFilter::default(),
                by_name(),
                &PageRequest {
                    cursor: None,
                    limit: Some(2),
                },
            )
            .unwrap();
        assert_eq!(first.items.len(), 2);
        let second = browse
            .query(
                &ItemsFilter::default(),
                by_name(),
                &PageRequest {
                    cursor: first.next,
                    limit: Some(2),
                },
            )
            .unwrap();
        assert_eq!(second.items.len(), 1);
        assert_eq!(second.items[0].name, "c.txt");
        assert_eq!(second.next, None);
    }

    #[test]
    fn times_reach_the_ui_in_milliseconds() {
        let (_dir, browse) = browse_with(&["a.txt"]);
        let page = browse
            .query(&ItemsFilter::default(), by_name(), &PageRequest::default())
            .unwrap();
        let view = &page.items[0];
        assert_eq!(view.modified, 1_700_000_000_123.0);
        assert_eq!(view.size, 10.0);
        assert_eq!(view.category, "documents");
        assert_eq!(view.kind, "file");
        assert!(!view.offline);
    }

    #[test]
    fn the_filter_takes_milliseconds_and_category_codes() {
        let (_dir, browse) = browse_with(&["a.jpg", "b.pdf"]);
        let images = ItemsFilter {
            categories: vec!["images".into()],
            modified_from: Some(1_700_000_000_000.0),
            ..Default::default()
        };
        let page = browse
            .query(&images, by_name(), &PageRequest::default())
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].name, "a.jpg");
        let later = ItemsFilter {
            modified_from: Some(1_700_000_001_000.0),
            ..Default::default()
        };
        assert!(
            browse
                .query(&later, by_name(), &PageRequest::default())
                .unwrap()
                .items
                .is_empty()
        );
    }

    #[test]
    fn searches_by_name() {
        let (_dir, browse) = browse_with(&["holiday.jpg", "invoice.pdf"]);
        let page = browse
            .search(
                "holi",
                &ItemsFilter::default(),
                by_name(),
                &PageRequest::default(),
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].name, "holiday.jpg");
    }

    #[test]
    fn bad_input_gets_a_code_not_a_panic() {
        let (_dir, browse) = browse_with(&["a.txt"]);
        let unknown = ItemsFilter {
            categories: vec!["nonsense".into()],
            ..Default::default()
        };
        let error = browse
            .query(&unknown, by_name(), &PageRequest::default())
            .unwrap_err();
        assert_eq!(error.code, "items_bad_filter");
        let error = browse
            .query(
                &ItemsFilter::default(),
                by_name(),
                &PageRequest {
                    cursor: Some("garbage".into()),
                    limit: None,
                },
            )
            .unwrap_err();
        assert_eq!(error.code, "items_bad_cursor");
        assert_eq!(browse.get(4242).unwrap_err().code, "item_not_found");
    }

    #[test]
    fn oversized_filters_and_text_are_refused() {
        let (_dir, browse) = browse_with(&["a.txt"]);
        let many = ItemsFilter {
            locations: vec![1; 65],
            ..Default::default()
        };
        let page = PageRequest::default();
        assert_eq!(
            browse.query(&many, by_name(), &page).unwrap_err().code,
            "items_bad_filter"
        );
        let long = "x".repeat(257);
        assert_eq!(
            browse
                .search(&long, &ItemsFilter::default(), by_name(), &page)
                .unwrap_err()
                .code,
            "items_bad_filter"
        );
        let cursor = PageRequest {
            cursor: Some(format!("t:1:{long}")),
            limit: None,
        };
        assert_eq!(
            browse
                .query(&ItemsFilter::default(), by_name(), &cursor)
                .unwrap_err()
                .code,
            "items_bad_cursor"
        );
    }

    #[test]
    fn only_web_links_survive_as_the_origin() {
        let view = |url: &str| {
            ItemDetailView::from(ItemDetail {
                item: BrowseItem {
                    id: ItemId(1),
                    location: LocationId(1),
                    path: PathBuf::from("/r/a"),
                    name: "a".into(),
                    kind: ItemKind::File,
                    size: 0,
                    created: None,
                    modified: Timestamp(0),
                    last_used: None,
                    category: TypeCategory::Other,
                    is_hidden: false,
                    is_placeholder: false,
                    is_screenshot: false,
                    online: true,
                },
                ext: None,
                mime: None,
                last_used_source: None,
                origin_url: Some(url.into()),
                meta_json: None,
            })
            .origin_url
        };
        assert_eq!(
            view("https://example.com/a").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            view("http://example.com/a").as_deref(),
            Some("http://example.com/a")
        );
        assert_eq!(view("javascript:alert(1)"), None);
        assert_eq!(view("file:///etc/passwd"), None);
    }

    #[test]
    fn a_cursor_survives_text_with_colons() {
        let cursor = QueryCursor {
            key: QueryKey::Text("a:b: c".into()),
            id: ItemId(7),
        };
        assert_eq!(decode_cursor(&encode_cursor(&cursor)), Some(cursor));
        let number = QueryCursor {
            key: QueryKey::Number(-5),
            id: ItemId(9),
        };
        assert_eq!(decode_cursor(&encode_cursor(&number)), Some(number));
    }

    #[test]
    fn detail_decodes_the_nanosecond_taken_at_before_it_crosses_ipc() {
        let (_dir, browse) = browse_with(&["photo.jpg"]);
        let id = browse
            .query(&ItemsFilter::default(), by_name(), &PageRequest::default())
            .unwrap()
            .items[0]
            .id;
        // The enrichers store the time in nanoseconds, past 2^53.
        enrich_with_media(&browse.index, id);
        let detail = browse.get(id).unwrap();
        assert_eq!(detail.taken_at, Some(1_700_000_000_123.0));
        assert_eq!(detail.width, Some(4000.0));
        assert_eq!(detail.camera_make.as_deref(), Some("Acme"));
        assert_eq!(detail.ext.as_deref(), Some("jpg"));
    }

    #[test]
    fn cached_preview_meta_shows_in_the_detail_and_keeps_the_exif() {
        let (_dir, browse) = browse_with(&["photo.jpg"]);
        let id = browse
            .query(&ItemsFilter::default(), by_name(), &PageRequest::default())
            .unwrap()
            .items[0]
            .id;
        enrich_with_media(&browse.index, id);
        browse.cache_meta(id, Some(12), Some(93)).unwrap();
        let detail = browse.get(id).unwrap();
        assert_eq!(
            (detail.pages, detail.duration_seconds),
            (Some(12.0), Some(93.0))
        );
        assert_eq!(detail.camera_make.as_deref(), Some("Acme"));
        assert_eq!(
            browse.cache_meta(9999, Some(1), None).unwrap_err().code,
            "item_not_found"
        );
    }

    #[test]
    fn cached_preview_meta_out_of_bounds_is_refused_and_stores_nothing() {
        let (_dir, browse) = browse_with(&["a.pdf"]);
        let id = browse
            .query(&ItemsFilter::default(), by_name(), &PageRequest::default())
            .unwrap()
            .items[0]
            .id;
        for (pages, seconds) in [
            (Some(MAX_PAGES + 1), None),
            (None, Some(MAX_DURATION_SECONDS + 1)),
            (Some(u32::MAX), Some(u32::MAX)),
        ] {
            assert_eq!(
                browse.cache_meta(id, pages, seconds).unwrap_err().code,
                "meta_invalid"
            );
        }
        let detail = browse.get(id).unwrap();
        assert_eq!((detail.pages, detail.duration_seconds), (None, None));
        browse
            .cache_meta(id, Some(MAX_PAGES), Some(MAX_DURATION_SECONDS))
            .unwrap();
        // An Item that exists with nothing to store is fine.
        browse.cache_meta(id, None, None).unwrap();
    }

    /// Stores what an enricher would have found for the only Item (10 bytes, as built above).
    fn enrich_with_media(index: &std::path::Path, id: u32) {
        let mut db = IndexDb::open(index).unwrap();
        let enrichment = Enrichment {
            item: ItemId(i64::from(id)),
            file: None,
            content: ContentStamp {
                size: 10,
                modified: Timestamp(NANOS),
                changed: None,
                hash: None,
            },
            is_placeholder: false,
            mime: Some("image/jpeg".into()),
            category: TypeCategory::Images,
            is_screenshot: false,
            origin_url: None,
            last_used: None,
            media: MediaMeta {
                width: Some(4000),
                height: Some(3000),
                taken_at: Some(Timestamp(NANOS)),
                camera_make: Some("Acme".into()),
                ..Default::default()
            },
        };
        assert_eq!(db.apply_enrichment(&[enrichment], Timestamp(2)).unwrap(), 1);
    }
}
