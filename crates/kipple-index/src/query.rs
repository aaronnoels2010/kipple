// SPDX-License-Identifier: GPL-3.0-or-later
//! What the browse screen asks of the index (K-2.9): Items across Locations, filtered, sorted,
//! searched by name, and paged with keyset cursors (ARCHITECTURE §6.1, §9).
//!
//! Every sort ends in the Item's ID, so each order is total and a cursor `(value, id)` names
//! one exact row: pages stay stable while a scan inserts rows, and each page costs the same
//! however far down it is.

use std::path::PathBuf;

use kipple_core::category::TypeCategory;
use kipple_core::item::{ItemId, ItemKind};
use kipple_core::location::LocationId;
use kipple_core::time::Timestamp;
use rusqlite::types::Value;
use rusqlite::{Result, Row, params_from_iter};

use crate::index::{IndexDb, code, name_contains};
use crate::path_bytes;

/// What the list is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    /// Case-insensitive.
    Name,
    Size,
    Modified,
    /// Never-used Items are the oldest: first ascending, last descending.
    LastUsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            descending: false,
        }
    }
}

impl SortKey {
    /// The index that holds this order.
    const fn index(self) -> &'static str {
        match self {
            Self::Name => "item_name",
            Self::Size => "item_size",
            Self::Modified => "item_modified",
            Self::LastUsed => "item_last_used",
        }
    }

    /// The same order as [`SortKey::expression`], written so that no index can provide it.
    const fn sorter(self) -> &'static str {
        match self {
            Self::Name => "(name || '') COLLATE NOCASE",
            Self::Size => "size + 0",
            Self::Modified => "modified_at + 0",
            Self::LastUsed => "COALESCE(last_used_at, 0) + 0",
        }
    }

    /// The SQL expression the order (and its index) is on.
    const fn expression(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Modified => "modified_at",
            // The same expression as the `item_last_used` index.
            Self::LastUsed => "COALESCE(last_used_at, 0)",
        }
    }
}

/// A state an Item can be in, for the status filter. A filter with several shows the Items in
/// any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Hidden,
    /// Online-only cloud file.
    Placeholder,
    /// Its Location's volume isn't connected.
    Offline,
}

/// Which Items to list. Empty lists and `None`s don't filter. OS metadata files (`._*`,
/// `.DS_Store`…) are never listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFilter {
    /// Only what is directly in this folder (nothing, if it isn't a folder in the index).
    pub folder: Option<ItemId>,
    pub locations: Vec<LocationId>,
    pub categories: Vec<TypeCategory>,
    /// Inclusive, in bytes.
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Inclusive.
    pub modified_from: Option<Timestamp>,
    pub modified_to: Option<Timestamp>,
    pub statuses: Vec<ItemStatus>,
}

/// Which Items follow a cursor: those with its sort value and a later ID, or past its value.
#[derive(Clone, Copy)]
enum Seek {
    Same,
    Beyond,
}

/// The sort value of the last row of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryKey {
    Text(String),
    Number(i64),
}

/// Where the next page starts: after this `(value, id)` in the sort order. Only valid with the
/// same sort it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryCursor {
    pub key: QueryKey,
    pub id: ItemId,
}

/// An Item as the browse list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowseItem {
    pub id: ItemId,
    pub location: LocationId,
    pub path: PathBuf,
    pub name: String,
    pub kind: ItemKind,
    pub size: u64,
    pub created: Option<Timestamp>,
    pub modified: Timestamp,
    pub last_used: Option<Timestamp>,
    pub category: TypeCategory,
    pub is_hidden: bool,
    pub is_placeholder: bool,
    pub is_screenshot: bool,
    /// Is its Location's volume connected?
    pub online: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowsePage {
    pub items: Vec<BrowseItem>,
    /// `None` on the last page.
    pub next: Option<QueryCursor>,
}

/// Everything known about one Item, for the details pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetail {
    pub item: BrowseItem,
    pub ext: Option<String>,
    pub mime: Option<String>,
    pub last_used_source: Option<String>,
    pub origin_url: Option<String>,
    /// Dimensions and EXIF as JSON (times in nanoseconds); `None` until enriched.
    pub meta_json: Option<String>,
}

/// How many Items of the sort order a filtered query looks through before asking the planner.
const WINDOW: usize = 8_000;

const BROWSE_COLUMNS: &str = "id, location_id, path, name, kind, size, created_at, modified_at, \
     last_used_at, type_category, is_hidden, is_placeholder, is_screenshot, \
     COALESCE((SELECT online FROM location WHERE id = item.location_id), 0)";

fn read_browse(r: &Row) -> Result<BrowseItem> {
    Ok(BrowseItem {
        id: ItemId(r.get(0)?),
        location: LocationId(r.get(1)?),
        path: path_bytes::decode(&r.get::<_, Vec<u8>>(2)?),
        name: r.get(3)?,
        kind: code(r, 4, ItemKind::from_code)?,
        size: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
        created: r.get::<_, Option<i64>>(6)?.map(Timestamp),
        modified: Timestamp(r.get(7)?),
        last_used: r.get::<_, Option<i64>>(8)?.map(Timestamp),
        category: code(r, 9, TypeCategory::from_code)?,
        is_hidden: r.get(10)?,
        is_placeholder: r.get(11)?,
        is_screenshot: r.get(12)?,
        online: r.get(13)?,
    })
}

/// The `WHERE` terms of a query and the values they bind.
#[derive(Default)]
struct Terms {
    sql: Vec<String>,
    values: Vec<Value>,
}

impl Terms {
    /// Binds `value`; returns its placeholder.
    fn bind(&mut self, value: impl Into<Value>) -> String {
        self.values.push(value.into());
        format!("?{}", self.values.len())
    }

    fn add(&mut self, term: String) {
        self.sql.push(term);
    }

    fn list<T>(&mut self, column: &str, values: impl IntoIterator<Item = T>, to: fn(T) -> Value) {
        let marks: Vec<_> = values.into_iter().map(|v| self.bind(to(v))).collect();
        if !marks.is_empty() {
            self.add(format!("{column} IN ({})", marks.join(", ")));
        }
    }
}

/// A count or size in the index's signed columns: saturates instead of wrapping.
fn signed(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `indexed: false` writes every column with a leading `+`, which keeps SQLite from using an
/// index for that term. A name search wants to start from its few matches, not from the
/// filter's index (a Location holds nearly every Item).
fn filter_terms(filter: &ItemFilter, indexed: bool, terms: &mut Terms) {
    let col = |name: &str| {
        if indexed {
            name.to_owned()
        } else {
            format!("+{name}")
        }
    };
    terms.add("is_os_metadata = 0".into());
    if let Some(folder) = filter.folder {
        let id = terms.bind(folder.0);
        // Both columns: they lead the `item_children` index.
        for (column, of) in [("location_id", "location_id"), ("parent_path", "path")] {
            terms.add(format!(
                "{} = (SELECT f.{of} FROM item f WHERE f.id = {id} AND f.kind = 'dir')",
                col(column)
            ));
        }
    }
    terms.list(
        &col("location_id"),
        filter.locations.iter().map(|l| l.0),
        Value::Integer,
    );
    terms.list(
        &col("type_category"),
        filter.categories.iter().map(|c| c.code().to_owned()),
        Value::Text,
    );
    for (bound, column, op) in [
        (filter.min_size.map(signed), "size", ">="),
        (filter.max_size.map(signed), "size", "<="),
        (filter.modified_from.map(|t| t.0), "modified_at", ">="),
        (filter.modified_to.map(|t| t.0), "modified_at", "<="),
    ] {
        if let Some(bound) = bound {
            let n = terms.bind(bound);
            terms.add(format!("{} {op} {n}", col(column)));
        }
    }
    let statuses: Vec<_> = filter
        .statuses
        .iter()
        .map(|status| match status {
            ItemStatus::Hidden => format!("{} = 1", col("is_hidden")),
            ItemStatus::Placeholder => format!("{} = 1", col("is_placeholder")),
            ItemStatus::Offline => format!(
                "{} IN (SELECT id FROM location WHERE online = 0)",
                col("location_id")
            ),
        })
        .collect();
    match statuses.as_slice() {
        [] => {}
        [one] => terms.add(one.clone()),
        many => terms.add(format!("({})", many.join(" OR "))),
    }
}

/// Names that contain `text`.
fn text_term(text: &str, terms: &mut Terms) {
    let (term, value) = name_contains(text, &format!("?{}", terms.values.len() + 1));
    terms.bind(value);
    terms.add(term);
}

fn key_value(key: &QueryKey) -> Value {
    match key {
        QueryKey::Text(text) => Value::Text(text.clone()),
        QueryKey::Number(n) => Value::Integer(*n),
    }
}

impl IndexDb {
    /// One page of Items matching `filter`, in `sort` order, `limit` at a time.
    pub fn query_items(
        &self,
        filter: &ItemFilter,
        sort: Sort,
        after: Option<&QueryCursor>,
        limit: usize,
    ) -> Result<BrowsePage> {
        self.browse(filter, None, sort, after, limit)
    }

    /// Like [`IndexDb::query_items`], for Items whose name contains `text` (case- and
    /// accent-insensitive). Empty `text` matches nothing, like a search box with no query.
    pub fn search_items(
        &self,
        text: &str,
        filter: &ItemFilter,
        sort: Sort,
        after: Option<&QueryCursor>,
        limit: usize,
    ) -> Result<BrowsePage> {
        if text.is_empty() {
            return Ok(BrowsePage {
                items: Vec::new(),
                next: None,
            });
        }
        self.browse(filter, Some(text), sort, after, limit)
    }

    fn browse(
        &self,
        filter: &ItemFilter,
        text: Option<&str>,
        sort: Sort,
        after: Option<&QueryCursor>,
        limit: usize,
    ) -> Result<BrowsePage> {
        let limit = limit.max(1);
        // One more than asked: tells whether there is a next page.
        let want = limit.saturating_add(1);
        let mut items = match after {
            None => self.run(filter, text, sort, None, want)?,
            Some(cursor) => {
                // Items with the cursor's sort value and a later ID first, then those beyond
                // the value. One row-value comparison would do, but SQLite only seeks on its
                // first column: a value shared by many Items (never used, empty files) would
                // be walked through row by row.
                let mut rows = self.run(filter, text, sort, Some((cursor, Seek::Same)), want)?;
                if rows.len() < want {
                    let more = want - rows.len();
                    rows.extend(self.run(
                        filter,
                        text,
                        sort,
                        Some((cursor, Seek::Beyond)),
                        more,
                    )?);
                }
                rows
            }
        };
        let next = (items.len() > limit).then(|| {
            items.truncate(limit);
            let last = items.last().expect("a page has at least one row");
            QueryCursor {
                key: match sort.key {
                    SortKey::Name => QueryKey::Text(last.name.clone()),
                    SortKey::Size => QueryKey::Number(signed(last.size)),
                    SortKey::Modified => QueryKey::Number(last.modified.0),
                    SortKey::LastUsed => QueryKey::Number(last.last_used.map_or(0, |t| t.0)),
                },
                id: last.id,
            }
        });
        Ok(BrowsePage { items, next })
    }

    /// Up to `want` Items in order, starting where `seek` says.
    fn run(
        &self,
        filter: &ItemFilter,
        text: Option<&str>,
        sort: Sort,
        seek: Option<(&QueryCursor, Seek)>,
        want: usize,
    ) -> Result<Vec<BrowseItem>> {
        let mut terms = Terms::default();
        filter_terms(filter, text.is_none(), &mut terms);
        // Only the OS-metadata term: the sort index alone answers it.
        let filtered = text.is_some() || terms.sql.len() > 1;
        if let Some(text) = text {
            text_term(text, &mut terms);
        }
        let (expr, op, dir) = (
            sort.key.expression(),
            if sort.descending { "<" } else { ">" },
            if sort.descending { "DESC" } else { "ASC" },
        );
        let seek_kind = seek.map(|(_, kind)| kind);
        // The seek as SQL, over `column`: the sort expression, or a form no index holds.
        let seek = seek.map(|(cursor, kind)| {
            let value = terms.bind(key_value(&cursor.key));
            let id = matches!(kind, Seek::Same).then(|| terms.bind(cursor.id.0));
            move |column: &str| match &id {
                Some(id) => format!("{column} = {value} AND id {op} {id}"),
                None => format!("{column} {op} {value}"),
            }
        });
        // All of one value's Items are in ID order already; saying so keeps SQLite from sorting
        // them.
        let same = matches!(seek_kind, Some(Seek::Same));
        let order = if same {
            format!("ORDER BY id {dir}")
        } else {
            format!("ORDER BY {expr} {dir}, id {dir}")
        };
        let conditions = terms.sql.join(" AND ");
        // A name search is left to the planner: the matches cluster in name order, so a window
        // of it often holds none, and the failed window only adds to the time.
        // Items sharing a sort value (the same name, size or date) are few: the sort index
        // alone finds the rest of them. Only never-used Items share one value in bulk.
        // Not in one folder: they may be many elsewhere (every empty file), and few there.
        let few_ties = same && sort.key != SortKey::LastUsed && filter.folder.is_none();
        // One folder holds few of all Items: its own index finds them at once.
        let window = filter.folder.is_none() && !(text.is_some() && sort.key == SortKey::Name);
        if filtered && !few_ties && window {
            // Most filters match plenty of Items, so the first page lies close to the start of
            // the sort order: look through a window of it. The planner would rather start from
            // the filter's index and sort everything that matches (100+ ms at 1M Items).
            // Sorting by size or date, the filter's own range on that column bounds the window
            // too: it starts at the first Item in range, not at the smallest or oldest.
            let (low, high) = match sort.key {
                SortKey::Size => (filter.min_size.map(signed), filter.max_size.map(signed)),
                SortKey::Modified => (
                    filter.modified_from.map(|t| t.0),
                    filter.modified_to.map(|t| t.0),
                ),
                SortKey::Name | SortKey::LastUsed => (None, None),
            };
            let mut inner = vec![seek.as_ref().map_or_else(|| "1".into(), |seek| seek(expr))];
            for (bound, op) in [(low, ">="), (high, "<=")] {
                if let Some(bound) = bound {
                    // An integer written into the SQL: no parameter to keep in step.
                    inner.push(format!("{expr} {op} {bound}"));
                }
            }
            let sql = format!(
                "SELECT {BROWSE_COLUMNS} FROM (SELECT * FROM item INDEXED BY {} WHERE {} {order} \
                 LIMIT {WINDOW}) AS item WHERE {conditions} {order} LIMIT {want}",
                sort.key.index(),
                inner.join(" AND "),
            );
            let found = self.fetch(&sql, &terms.values)?;
            // Enough here proves these are the first matches. Fewer may just mean a rare
            // filter (or the end of the list): ask the planner then.
            if found.len() >= want {
                return Ok(found);
            }
        }
        // Few Items match (or the list is nearly done): the filter's own index finds them and
        // a sort orders them. The planner would otherwise walk the whole sort index looking
        // for the few, so the sort and the seek are written in a form no index holds.
        // A folder's own index is in name order already.
        let by_folder = filter.folder.is_some() && sort.key == SortKey::Name;
        let sorter = if filtered && !few_ties && !by_folder {
            sort.key.sorter()
        } else {
            expr
        };
        let seek = seek.map_or_else(String::new, |seek| format!(" AND {}", seek(sorter)));
        let order = if filtered && !same {
            format!("ORDER BY {sorter} {dir}, id {dir}")
        } else {
            order
        };
        let sql = format!(
            "SELECT {BROWSE_COLUMNS} FROM item WHERE {conditions}{seek} {order} LIMIT {want}"
        );
        self.fetch(&sql, &terms.values)
    }

    fn fetch(&self, sql: &str, values: &[Value]) -> Result<Vec<BrowseItem>> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        stmt.query_map(params_from_iter(values), read_browse)?
            .collect()
    }

    /// The list rows of these Items, in the order asked; unknown IDs are left out. For lists the
    /// index builds elsewhere (candidates, duplicate groups).
    pub fn browse_items(&self, ids: &[ItemId]) -> Result<Vec<BrowseItem>> {
        let sql = format!("SELECT {BROWSE_COLUMNS} FROM item WHERE id = ?1");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut found = Vec::with_capacity(ids.len());
        for id in ids {
            use rusqlite::OptionalExtension;
            if let Some(item) = stmt.query_row([id.0], read_browse).optional()? {
                found.push(item);
            }
        }
        Ok(found)
    }

    /// Everything the index knows about one Item.
    pub fn item_detail(&self, id: ItemId) -> Result<Option<ItemDetail>> {
        use rusqlite::OptionalExtension;
        let sql = format!(
            "SELECT {BROWSE_COLUMNS}, ext, mime, last_used_source, origin_url, meta_json \
             FROM item WHERE id = ?1"
        );
        // Cached: a batch of ten thousand lookups prepares the statement once.
        self.conn
            .prepare_cached(&sql)?
            .query_row([id.0], |r| {
                Ok(ItemDetail {
                    item: read_browse(r)?,
                    ext: r.get(14)?,
                    mime: r.get(15)?,
                    last_used_source: r.get(16)?,
                    origin_url: r.get(17)?,
                    meta_json: r.get(18)?,
                })
            })
            .optional()
    }
}

#[cfg(test)]
mod tests {
    use kipple_core::identity::{ContentStamp, FileId, Identity, VolumeId};
    use kipple_core::item::Item;
    use kipple_core::location::{
        Location, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
    };

    use super::*;

    fn location(id: i64, online: bool) -> Location {
        Location {
            id: LocationId(id),
            path: format!("/r{id}").into(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
            enabled: true,
            volume: VolumeId(format!("vol-{id}")),
            online,
            last_seen_online: None,
            caps: VolumeCaps {
                trash: TrashSupport::Yes,
                case_sensitive: false,
                stable_file_ids: true,
                storage: StorageKind::Ssd,
            },
            in_sync_root: false,
        }
    }

    fn item(location: i64, name: &str, size: u64, modified: i64) -> Item {
        Item {
            id: None,
            location: LocationId(location),
            kind: ItemKind::File,
            category: TypeCategory::of(ItemKind::File, name, false),
            identity: Identity {
                volume: VolumeId(format!("vol-{location}")),
                file: Some(FileId(
                    u128::from(size) * 1000 + modified.unsigned_abs() as u128,
                )),
                path: PathBuf::from(format!("/r{location}/{name}")),
            },
            content: ContentStamp {
                size,
                modified: Timestamp(modified),
                changed: None,
                hash: None,
            },
            created: None,
            is_hidden: false,
            is_placeholder: false,
            is_screenshot: false,
            is_os_metadata: false,
        }
    }

    fn db_with(items: &[Item]) -> IndexDb {
        let mut db = IndexDb::open_in_memory().unwrap();
        db.put_location(&location(1, true)).unwrap();
        db.put_location(&location(2, false)).unwrap();
        db.upsert_items(items, Timestamp(1)).unwrap();
        db
    }

    fn names(page: &BrowsePage) -> Vec<&str> {
        page.items.iter().map(|i| i.name.as_str()).collect()
    }

    fn all(db: &IndexDb, filter: &ItemFilter, sort: Sort) -> Vec<String> {
        names(&db.query_items(filter, sort, None, 100).unwrap())
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn sort(key: SortKey, descending: bool) -> Sort {
        Sort { key, descending }
    }

    fn sample() -> IndexDb {
        db_with(&[
            item(1, "beta.pdf", 300, 20),
            item(1, "Alpha.jpg", 100, 30),
            item(1, "gamma.png", 200, 10),
            item(2, "delta.mp4", 400, 40),
        ])
    }

    #[test]
    fn sorts_by_name_case_insensitively_and_back() {
        let db = sample();
        let f = ItemFilter::default();
        assert_eq!(
            all(&db, &f, sort(SortKey::Name, false)),
            ["Alpha.jpg", "beta.pdf", "delta.mp4", "gamma.png"]
        );
        assert_eq!(
            all(&db, &f, sort(SortKey::Name, true)),
            ["gamma.png", "delta.mp4", "beta.pdf", "Alpha.jpg"]
        );
    }

    #[test]
    fn sorts_by_size_and_modified_date() {
        let db = sample();
        let f = ItemFilter::default();
        assert_eq!(
            all(&db, &f, sort(SortKey::Size, true)),
            ["delta.mp4", "beta.pdf", "gamma.png", "Alpha.jpg"]
        );
        assert_eq!(
            all(&db, &f, sort(SortKey::Modified, false)),
            ["gamma.png", "beta.pdf", "Alpha.jpg", "delta.mp4"]
        );
    }

    #[test]
    fn a_folder_lists_only_what_is_directly_in_it() {
        let folder = |location, name: &str| Item {
            kind: ItemKind::Dir,
            ..item(location, name, 0, 1)
        };
        let mut inside = item(1, "Films/b.mp4", 5, 2);
        inside.category = TypeCategory::Videos;
        let db = db_with(&[
            folder(1, "Films"),
            folder(1, "Films/Old"),
            inside,
            item(1, "Films/a.txt", 9, 3),
            item(1, "Films/Old/deep.txt", 1, 4),
            item(1, "beside.txt", 1, 5),
            folder(2, "Films"),
            item(2, "Films/other.txt", 1, 6),
        ]);
        let id = |path: &str| {
            let page = db.query_items(&ItemFilter::default(), Sort::default(), None, 100);
            page.unwrap()
                .items
                .into_iter()
                .find(|i| i.path == std::path::Path::new(path))
                .unwrap()
                .id
        };
        let list = |path: &str, sort| {
            let filter = ItemFilter {
                folder: Some(id(path)),
                ..Default::default()
            };
            all(&db, &filter, sort)
        };
        let paths = |path: &str| list(path, sort(SortKey::Size, true));
        assert_eq!(paths("/r1/Films").len(), 3);
        assert!(paths("/r1/Films")[0].ends_with("a.txt"));
        assert_eq!(paths("/r1/Films/Old").len(), 1);
        assert_eq!(paths("/r2/Films").len(), 1);
        assert!(
            paths("/r1/beside.txt").is_empty(),
            "a file has nothing in it"
        );

        // Page by page, the same rows.
        let filter = ItemFilter {
            folder: Some(id("/r1/Films")),
            ..Default::default()
        };
        let (mut seen, mut after) = (Vec::new(), None);
        loop {
            let page = db
                .query_items(&filter, Sort::default(), after.as_ref(), 1)
                .unwrap();
            seen.extend(names(&page).into_iter().map(str::to_owned));
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(seen, all(&db, &filter, Sort::default()));
    }

    #[test]
    fn filters_by_location_category_size_and_date() {
        let db = sample();
        let by = |f: ItemFilter| all(&db, &f, Sort::default());
        assert_eq!(
            by(ItemFilter {
                locations: vec![LocationId(2)],
                ..Default::default()
            }),
            ["delta.mp4"]
        );
        assert_eq!(
            by(ItemFilter {
                categories: vec![TypeCategory::Images, TypeCategory::Pdfs],
                ..Default::default()
            }),
            ["Alpha.jpg", "beta.pdf", "gamma.png"]
        );
        assert_eq!(
            by(ItemFilter {
                min_size: Some(200),
                max_size: Some(300),
                ..Default::default()
            }),
            ["beta.pdf", "gamma.png"]
        );
        assert_eq!(
            by(ItemFilter {
                modified_from: Some(Timestamp(20)),
                modified_to: Some(Timestamp(30)),
                ..Default::default()
            }),
            ["Alpha.jpg", "beta.pdf"]
        );
    }

    #[test]
    fn filters_by_status() {
        let mut hidden = item(1, ".secret", 1, 1);
        hidden.is_hidden = true;
        let mut cloud = item(1, "cloud.docx", 2, 2);
        cloud.is_placeholder = true;
        let db = db_with(&[
            hidden,
            cloud,
            item(1, "plain.txt", 3, 3),
            item(2, "usb.txt", 4, 4),
        ]);
        let by = |statuses: &[ItemStatus]| {
            all(
                &db,
                &ItemFilter {
                    statuses: statuses.to_vec(),
                    ..Default::default()
                },
                Sort::default(),
            )
        };
        assert_eq!(by(&[ItemStatus::Hidden]), [".secret"]);
        assert_eq!(by(&[ItemStatus::Placeholder]), ["cloud.docx"]);
        assert_eq!(by(&[ItemStatus::Offline]), ["usb.txt"]);
        assert_eq!(
            by(&[ItemStatus::Hidden, ItemStatus::Offline]),
            [".secret", "usb.txt"]
        );
    }

    #[test]
    fn never_lists_os_metadata() {
        let mut meta = item(1, "._junk", 1, 1);
        meta.is_os_metadata = true;
        let db = db_with(&[meta, item(1, "real.txt", 1, 1)]);
        assert_eq!(
            all(&db, &ItemFilter::default(), Sort::default()),
            ["real.txt"]
        );
    }

    #[test]
    fn pages_with_keyset_cursors_in_every_order() {
        // Equal sort values: the ID breaks the tie, so no row is skipped or repeated.
        let items: Vec<_> = (0..25_u32)
            .map(|i| {
                item(
                    1,
                    &format!("file {i:02}.txt"),
                    u64::from(i % 3),
                    i64::from(i % 4),
                )
            })
            .collect();
        let db = db_with(&items);
        for key in [
            SortKey::Name,
            SortKey::Size,
            SortKey::Modified,
            SortKey::LastUsed,
        ] {
            for descending in [false, true] {
                let order = sort(key, descending);
                let whole: Vec<_> = db
                    .query_items(&ItemFilter::default(), order, None, 100)
                    .unwrap()
                    .items
                    .iter()
                    .map(|i| i.id)
                    .collect();
                let mut paged = Vec::new();
                let mut cursor = None;
                loop {
                    let page = db
                        .query_items(&ItemFilter::default(), order, cursor.as_ref(), 7)
                        .unwrap();
                    paged.extend(page.items.iter().map(|i| i.id));
                    match page.next {
                        Some(next) => cursor = Some(next),
                        None => break,
                    }
                }
                assert_eq!(paged, whole, "{key:?} descending={descending}");
                assert_eq!(whole.len(), 25);
            }
        }
    }

    #[test]
    fn filtered_pages_chain_whether_the_window_or_the_planner_answers() {
        // Every third file is a PDF, so a page of 4 PDFs lies inside the window; the last
        // page has too few matches and goes to the planner. Both must agree with one big page.
        let items: Vec<_> = (0..40_u32)
            .map(|i| {
                let ext = if i % 3 == 0 { "pdf" } else { "txt" };
                item(
                    1,
                    &format!("f {i:02}.{ext}"),
                    u64::from(i % 5),
                    i64::from(i % 7),
                )
            })
            .collect();
        let db = db_with(&items);
        let pdfs = ItemFilter {
            categories: vec![TypeCategory::Pdfs],
            ..Default::default()
        };
        for key in [
            SortKey::Name,
            SortKey::Size,
            SortKey::Modified,
            SortKey::LastUsed,
        ] {
            for descending in [false, true] {
                let order = sort(key, descending);
                let whole = db.query_items(&pdfs, order, None, 100).unwrap();
                assert_eq!(whole.items.len(), 14);
                let mut paged = Vec::new();
                let mut cursor = None;
                loop {
                    let page = db.query_items(&pdfs, order, cursor.as_ref(), 4).unwrap();
                    paged.extend(page.items);
                    match page.next {
                        Some(next) => cursor = Some(next),
                        None => break,
                    }
                }
                assert_eq!(paged, whole.items, "{key:?} descending={descending}");
            }
        }
    }

    #[test]
    fn ranges_on_the_sorted_column_page_correctly() {
        let items: Vec<_> = (0..60_u32)
            .map(|i| item(1, &format!("f {i:02}.txt"), u64::from(i), i64::from(i)))
            .collect();
        let db = db_with(&items);
        let filter = ItemFilter {
            min_size: Some(10),
            max_size: Some(49),
            modified_from: Some(Timestamp(20)),
            modified_to: Some(Timestamp(55)),
            ..Default::default()
        };
        for key in [SortKey::Size, SortKey::Modified, SortKey::Name] {
            for descending in [false, true] {
                let order = sort(key, descending);
                let mut sizes = Vec::new();
                let mut cursor = None;
                loop {
                    let page = db.query_items(&filter, order, cursor.as_ref(), 6).unwrap();
                    sizes.extend(page.items.iter().map(|i| i.size));
                    match page.next {
                        Some(next) => cursor = Some(next),
                        None => break,
                    }
                }
                sizes.sort_unstable();
                assert_eq!(sizes, (20..=49).collect::<Vec<_>>(), "{key:?} {descending}");
            }
        }
    }

    #[test]
    fn the_last_page_has_no_cursor() {
        let db = sample();
        let page = db
            .query_items(&ItemFilter::default(), Sort::default(), None, 4)
            .unwrap();
        assert_eq!(page.items.len(), 4);
        assert_eq!(page.next, None);
    }

    #[test]
    fn sorts_by_last_used_with_never_used_at_the_old_end() {
        let db = sample();
        // Two Items were used; the others never.
        for (name, at) in [("beta.pdf", 500), ("gamma.png", 900)] {
            db.conn
                .execute(
                    "UPDATE item SET last_used_at = ?1 WHERE name = ?2",
                    rusqlite::params![at, name],
                )
                .unwrap();
        }
        let f = ItemFilter::default();
        let recent = all(&db, &f, sort(SortKey::LastUsed, true));
        assert_eq!(&recent[..2], ["gamma.png", "beta.pdf"]);
        let page = db
            .query_items(&f, sort(SortKey::LastUsed, true), None, 100)
            .unwrap();
        assert_eq!(page.items[0].last_used, Some(Timestamp(900)));
        assert_eq!(page.items[3].last_used, None);
        // Paging through the never-used ones with a cursor on a never-used row.
        let first = db
            .query_items(&f, sort(SortKey::LastUsed, true), None, 3)
            .unwrap();
        let rest = db
            .query_items(&f, sort(SortKey::LastUsed, true), first.next.as_ref(), 3)
            .unwrap();
        assert_eq!(rest.items.len(), 1);
    }

    #[test]
    fn searches_names_with_the_same_filters_and_sorts() {
        let db = db_with(&[
            item(1, "Holiday photo.jpg", 100, 1),
            item(1, "holiday notes.txt", 300, 2),
            item(2, "holiday usb.jpg", 200, 3),
            item(1, "invoice.pdf", 50, 4),
        ]);
        let found = |text: &str, filter: &ItemFilter, order: Sort| {
            names(&db.search_items(text, filter, order, None, 100).unwrap())
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let none = ItemFilter::default();
        assert_eq!(
            found("HOLIDAY", &none, Sort::default()),
            ["holiday notes.txt", "Holiday photo.jpg", "holiday usb.jpg"]
        );
        let images = ItemFilter {
            categories: vec![TypeCategory::Images],
            ..Default::default()
        };
        assert_eq!(
            found("holiday", &images, sort(SortKey::Size, true)),
            ["holiday usb.jpg", "Holiday photo.jpg"]
        );
        // Short queries (under three characters) scan instead of using trigrams.
        assert_eq!(found("fo", &none, Sort::default()), Vec::<String>::new());
        assert_eq!(found("in", &none, Sort::default()), ["invoice.pdf"]);
        assert_eq!(found("", &none, Sort::default()), Vec::<String>::new());
    }

    #[test]
    fn search_text_with_quotes_and_wildcards_is_literal() {
        let db = db_with(&[item(1, "50% off.txt", 1, 1), item(1, "a\"b.txt", 1, 1)]);
        let n = |text: &str| {
            db.search_items(text, &ItemFilter::default(), Sort::default(), None, 10)
                .unwrap()
                .items
                .len()
        };
        assert_eq!(n("50%"), 1);
        assert_eq!(n("%"), 1);
        assert_eq!(n("a\"b"), 1);
    }

    #[test]
    fn item_detail_has_the_enrichment_and_the_location_state() {
        let db = sample();
        let id = db
            .query_items(&ItemFilter::default(), Sort::default(), None, 1)
            .unwrap()
            .items[0]
            .id;
        let detail = db.item_detail(id).unwrap().unwrap();
        assert_eq!(detail.item.name, "Alpha.jpg");
        assert_eq!(detail.ext.as_deref(), Some("jpg"));
        assert!(detail.item.online);
        assert_eq!(db.item_detail(ItemId(9999)).unwrap(), None);
        let offline = db
            .query_items(
                &ItemFilter {
                    locations: vec![LocationId(2)],
                    ..Default::default()
                },
                Sort::default(),
                None,
                1,
            )
            .unwrap()
            .items[0]
            .id;
        assert!(!db.item_detail(offline).unwrap().unwrap().item.online);
    }

    #[test]
    fn browse_items_finds_list_rows_by_id_in_the_order_asked() {
        let db = sample();
        let all = db
            .query_items(&ItemFilter::default(), Sort::default(), None, 3)
            .unwrap()
            .items;
        let ids = [all[2].id, ItemId(9999), all[0].id];
        let found = db.browse_items(&ids).unwrap();
        assert_eq!(found, vec![all[2].clone(), all[0].clone()]);
    }
}
