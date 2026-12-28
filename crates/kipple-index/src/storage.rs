// SPDX-License-Identifier: GPL-3.0-or-later
//! What takes the space (the storage map): the Locations, or what is directly inside a folder,
//! each with the size of everything in it. Only enabled, online Locations count, as in
//! [`IndexDb::scanned_totals`]. An online-only file takes no space on this computer: it counts
//! as a file, with 0 bytes.

use std::collections::HashMap;
use std::path::PathBuf;

use kipple_core::category::TypeCategory;
use kipple_core::identity::VolumeId;
use kipple_core::item::{ItemId, ItemKind};
use kipple_core::location::LocationId;
use rusqlite::{OptionalExtension, Result, params};

use crate::index::{IndexDb, inside};
use crate::path_bytes;

/// The level of the map to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageAt {
    /// Every Location.
    All,
    /// What is directly in a Location.
    Location(LocationId),
    /// What is directly in this folder.
    Dir(ItemId),
}

/// A block of the map. A Location has neither an Item nor a name here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageEntry {
    pub location: LocationId,
    pub item: Option<ItemId>,
    pub name: String,
    pub kind: ItemKind,
    pub category: TypeCategory,
    pub bytes: u64,
    /// The files in it, at any depth (1 for a file).
    pub files: u64,
}

/// One of the biggest files, and the name of the folder it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigFile {
    pub folder: String,
    pub entry: StorageEntry,
}

/// How much one type takes at this level and below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageShare {
    pub category: TypeCategory,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageLevel {
    pub bytes: u64,
    pub files: u64,
    /// The biggest entries, biggest first. Empty ones are only in `rest`.
    pub entries: Vec<StorageEntry>,
    /// How many entries were left out, and their bytes together.
    pub rest: u64,
    pub rest_bytes: u64,
    /// Biggest first.
    pub categories: Vec<StorageShare>,
}

/// A volume with Locations on it: `path` is one of them, to ask the OS about its disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDisk {
    pub volume: VolumeId,
    pub path: PathBuf,
    pub locations: Vec<LocationId>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Sum {
    bytes: u64,
    files: u64,
}

impl Sum {
    fn add(&mut self, bytes: u64, files: u64) {
        self.bytes += bytes;
        self.files += files;
    }
}

const FILES: &str = "is_os_metadata = 0 AND kind IN ('file', 'bundle')";
const ON_DISK: &str = "CASE WHEN is_placeholder THEN 0 ELSE size END";
const SHOWN: &str = "enabled = 1 AND online = 1";

fn unsigned(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// Biggest first, then by a fixed order, so equal sizes don't swap places.
fn ranked<K: Ord>(sums: impl IntoIterator<Item = (K, Sum)>) -> Vec<(K, Sum)> {
    let mut list: Vec<_> = sums.into_iter().collect();
    list.sort_by(|(ka, a), (kb, b)| b.bytes.cmp(&a.bytes).then_with(|| ka.cmp(kb)));
    list
}

impl IndexDb {
    /// The level `at`, with at most `limit` entries. `None` when that Location or folder isn't
    /// in the index any more, or is switched off or offline.
    pub fn storage_level(&self, at: StorageAt, limit: usize) -> Result<Option<StorageLevel>> {
        if at == StorageAt::All {
            return self.storage_of_locations(limit).map(Some);
        }
        let Some((location, dir)) = self.storage_folder(at)? else {
            return Ok(None);
        };
        self.storage_inside(location, &dir, limit).map(Some)
    }

    /// The biggest files at any depth in `at`, biggest first, each with the name of the folder
    /// it is in. `None` as for [`IndexDb::storage_level`].
    pub fn storage_biggest(&self, at: StorageAt, limit: usize) -> Result<Option<Vec<BigFile>>> {
        let folder = match at {
            StorageAt::All => None,
            _ => match self.storage_folder(at)? {
                Some((id, dir)) => Some((id.0, inside(&path_bytes::decode(&dir)))),
                None => return Ok(None),
            },
        };
        // Everywhere: walk the sizes from the top and stop, instead of sorting every file. In one
        // folder there may be few files among many bigger ones: there its paths are the way in.
        let (hint, within) = match folder {
            Some(_) => ("", "location_id = ?2 AND path >= ?3 AND path < ?4"),
            None => (
                "INDEXED BY item_size",
                "location_id IN (SELECT id FROM location WHERE enabled = 1 AND online = 1)",
            ),
        };
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT id, location_id, name, kind, type_category, size, parent_path FROM item {hint} \
             WHERE {FILES} AND is_placeholder = 0 AND size > 0 AND {within} \
             ORDER BY size DESC, id LIMIT ?1"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut rows = match folder {
            Some((id, (from, to))) => stmt.query(params![limit, id, from, to])?,
            None => stmt.query([limit])?,
        };
        let mut files = Vec::new();
        while let Some(r) = rows.next()? {
            let parent = path_bytes::decode(&r.get::<_, Vec<u8>>(6)?);
            let kind: String = r.get(3)?;
            files.push(BigFile {
                folder: parent
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                entry: StorageEntry {
                    location: LocationId(r.get(1)?),
                    item: Some(ItemId(r.get(0)?)),
                    name: r.get(2)?,
                    kind: ItemKind::from_code(&kind).unwrap_or(ItemKind::File),
                    category: TypeCategory::from_code(&r.get::<_, String>(4)?)
                        .unwrap_or(TypeCategory::Other),
                    bytes: unsigned(r.get(5)?),
                    files: 1,
                },
            });
        }
        Ok(Some(files))
    }

    /// The Location and path of a level that is one folder; `None` when it isn't there.
    fn storage_folder(&self, at: StorageAt) -> Result<Option<(LocationId, Vec<u8>)>> {
        match at {
            StorageAt::All => Ok(None),
            StorageAt::Location(id) => {
                let sql = format!("SELECT path FROM location WHERE id = ?1 AND {SHOWN}");
                self.conn
                    .query_row(&sql, [id.0], |r| Ok((id, r.get(0)?)))
                    .optional()
            }
            StorageAt::Dir(id) => {
                let sql = format!(
                    "SELECT location_id, path FROM item WHERE id = ?1 AND kind = 'dir' \
                     AND location_id IN (SELECT id FROM location WHERE {SHOWN})"
                );
                self.conn
                    .query_row(&sql, [id.0], |r| Ok((LocationId(r.get(0)?), r.get(1)?)))
                    .optional()
            }
        }
    }

    fn storage_of_locations(&self, limit: usize) -> Result<StorageLevel> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT location_id, type_category, SUM({ON_DISK}), COUNT(*) FROM item \
             WHERE {FILES} AND location_id IN (SELECT id FROM location WHERE {SHOWN}) \
             GROUP BY location_id, type_category"
        ))?;
        let mut rows = stmt.query([])?;
        let mut locations: HashMap<i64, Sum> = HashMap::new();
        let mut categories = HashMap::new();
        while let Some(r) = rows.next()? {
            let (bytes, files) = (unsigned(r.get(2)?), unsigned(r.get(3)?));
            locations.entry(r.get(0)?).or_default().add(bytes, files);
            add_category(&mut categories, r.get_ref(1)?.as_str()?, bytes, files);
        }
        level(ranked(locations), categories, limit, |id, sum| {
            Ok(StorageEntry {
                location: LocationId(id),
                item: None,
                name: String::new(),
                kind: ItemKind::Dir,
                category: TypeCategory::Other,
                bytes: sum.bytes,
                files: sum.files,
            })
        })
    }

    fn storage_inside(
        &self,
        location: LocationId,
        dir: &[u8],
        limit: usize,
    ) -> Result<StorageLevel> {
        let (prefix, end) = inside(&path_bytes::decode(dir));
        // One character of an encoded path: 1 byte on Unix, 2 on Windows.
        let unit = path_bytes::encode(std::path::Path::new("x")).len();
        let separator = prefix[prefix.len() - unit..].to_vec();
        let mut children: HashMap<Vec<u8>, Sum> = HashMap::new();
        let mut categories = HashMap::new();
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT path, {ON_DISK}, type_category FROM item \
             WHERE location_id = ?1 AND path >= ?2 AND path < ?3 AND {FILES}"
        ))?;
        let mut rows = stmt.query(params![location.0, prefix, end])?;
        while let Some(r) = rows.next()? {
            let rest = &r.get_ref(0)?.as_blob()?[prefix.len()..];
            let name = rest
                .chunks(unit)
                .position(|c| c == separator)
                .map_or(rest, |n| &rest[..n * unit]);
            let bytes = unsigned(r.get(1)?);
            // Nearly every row falls in a child seen before: only a new one allocates.
            match children.get_mut(name) {
                Some(sum) => sum.add(bytes, 1),
                None => {
                    children.insert(name.to_vec(), Sum { bytes, files: 1 });
                }
            }
            add_category(&mut categories, r.get_ref(2)?.as_str()?, bytes, 1);
        }
        let mut child = self.conn.prepare_cached(
            "SELECT id, name, kind, type_category FROM item WHERE location_id = ?1 AND path = ?2",
        )?;
        level(ranked(children), categories, limit, |name, sum| {
            let path = [prefix.as_slice(), &name].concat();
            let row = child
                .query_row(params![location.0, path], |r| {
                    Ok((
                        ItemId(r.get(0)?),
                        r.get::<_, String>(1)?,
                        ItemKind::from_code(r.get_ref(2)?.as_str()?).unwrap_or(ItemKind::Dir),
                        TypeCategory::from_code(r.get_ref(3)?.as_str()?)
                            .unwrap_or(TypeCategory::Other),
                    ))
                })
                .optional()?;
            let (item, text, kind, category) = match row {
                Some((id, text, kind, category)) => (Some(id), text, kind, category),
                // A folder whose own row is gone while a scan rewrites it: shown, not opened.
                None => (
                    None,
                    path_bytes::decode(&name).to_string_lossy().into_owned(),
                    ItemKind::Dir,
                    TypeCategory::Other,
                ),
            };
            Ok(StorageEntry {
                location,
                item,
                name: text,
                kind,
                category,
                bytes: sum.bytes,
                files: sum.files,
            })
        })
    }

    /// The volumes the enabled, online Locations are on.
    pub fn storage_disks(&self) -> Result<Vec<StorageDisk>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT volume_id, path, id FROM location WHERE {SHOWN} ORDER BY id"
        ))?;
        let mut rows = stmt.query([])?;
        let mut disks: Vec<StorageDisk> = Vec::new();
        while let Some(r) = rows.next()? {
            let volume = VolumeId(r.get(0)?);
            let id = LocationId(r.get(2)?);
            match disks.iter_mut().find(|d| d.volume == volume) {
                Some(disk) => disk.locations.push(id),
                None => disks.push(StorageDisk {
                    volume,
                    path: path_bytes::decode(&r.get::<_, Vec<u8>>(1)?),
                    locations: vec![id],
                }),
            }
        }
        Ok(disks)
    }
}

fn add_category(sums: &mut HashMap<String, Sum>, code: &str, bytes: u64, files: u64) {
    match sums.get_mut(code) {
        Some(sum) => sum.add(bytes, files),
        None => {
            sums.insert(code.to_owned(), Sum { bytes, files });
        }
    }
}

fn level<K>(
    ranked_entries: Vec<(K, Sum)>,
    categories: HashMap<String, Sum>,
    limit: usize,
    mut entry: impl FnMut(K, Sum) -> Result<StorageEntry>,
) -> Result<StorageLevel> {
    let mut result = StorageLevel {
        bytes: 0,
        files: 0,
        entries: Vec::new(),
        rest: 0,
        rest_bytes: 0,
        categories: ranked(categories)
            .into_iter()
            .filter(|(_, sum)| sum.bytes > 0)
            .map(|(code, sum)| StorageShare {
                category: TypeCategory::from_code(&code).unwrap_or(TypeCategory::Other),
                bytes: sum.bytes,
                files: sum.files,
            })
            .collect(),
    };
    for (key, sum) in ranked_entries {
        result.bytes += sum.bytes;
        result.files += sum.files;
        if sum.bytes > 0 && result.entries.len() < limit {
            result.entries.push(entry(key, sum)?);
        } else {
            result.rest += 1;
            result.rest_bytes += sum.bytes;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use kipple_core::identity::{ContentStamp, Identity};
    use kipple_core::item::Item;
    use kipple_core::location::{
        Location, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
    };
    use kipple_core::time::Timestamp;

    use super::*;

    fn location(id: i64, path: &str, volume: &str) -> Location {
        Location {
            id: LocationId(id),
            path: path.into(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
            enabled: true,
            volume: VolumeId(volume.into()),
            online: true,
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

    fn item(location: i64, root: &str, rel: &str, kind: ItemKind, size: u64) -> Item {
        let path = rel
            .split('/')
            .fold(Path::new(root).to_path_buf(), |p, part| p.join(part));
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        Item {
            id: None,
            location: LocationId(location),
            kind,
            identity: Identity {
                volume: VolumeId("v".into()),
                file: None,
                path,
            },
            content: ContentStamp {
                size,
                modified: Timestamp(1),
                changed: None,
                hash: None,
            },
            created: None,
            category: TypeCategory::of(kind, &name, false),
            is_hidden: false,
            is_placeholder: false,
            is_screenshot: false,
            is_os_metadata: false,
        }
    }

    fn db() -> IndexDb {
        let mut db = IndexDb::open_in_memory().unwrap();
        db.put_location(&location(1, "/a", "v1")).unwrap();
        db.put_location(&location(2, "/b", "v1")).unwrap();
        let mut cloud = item(1, "/a", "movies/cloud.mp4", ItemKind::File, 9_000);
        cloud.is_placeholder = true;
        let mut junk = item(1, "/a", "movies/.DS_Store", ItemKind::File, 500);
        junk.is_os_metadata = true;
        db.upsert_items(
            &[
                item(1, "/a", "movies", ItemKind::Dir, 4_096),
                item(1, "/a", "movies/trip.mp4", ItemKind::File, 700),
                item(1, "/a", "movies/2020", ItemKind::Dir, 4_096),
                item(1, "/a", "movies/2020/old.mp4", ItemKind::File, 200),
                item(1, "/a", "movies.zip", ItemKind::File, 50),
                item(1, "/a", "zoë.pdf", ItemKind::File, 300),
                item(1, "/a", "empty.txt", ItemKind::File, 0),
                cloud,
                junk,
                item(2, "/b", "b.pdf", ItemKind::File, 5_000),
            ],
            Timestamp(1),
        )
        .unwrap();
        db
    }

    fn seen(level: &StorageLevel) -> Vec<(&str, u64, u64)> {
        level
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.bytes, e.files))
            .collect()
    }

    #[test]
    fn a_location_shows_what_is_directly_in_it_with_everything_inside_added_up() {
        let db = db();
        let level = db
            .storage_level(StorageAt::Location(LocationId(1)), 10)
            .unwrap()
            .unwrap();
        // The online-only film is a file without bytes; `.DS_Store` isn't counted at all.
        assert_eq!(
            seen(&level),
            [
                ("movies", 900, 3),
                ("zoë.pdf", 300, 1),
                ("movies.zip", 50, 1)
            ]
        );
        assert_eq!((level.bytes, level.files), (1_250, 6));
        assert_eq!((level.rest, level.rest_bytes), (1, 0), "the empty file");
        assert_eq!(level.entries[0].kind, ItemKind::Dir);
        let videos = level.categories[0];
        assert_eq!(
            (videos.category, videos.bytes, videos.files),
            (TypeCategory::Videos, 900, 3)
        );
    }

    #[test]
    fn a_folder_opens_by_its_item() {
        let db = db();
        let top = db
            .storage_level(StorageAt::Location(LocationId(1)), 10)
            .unwrap()
            .unwrap();
        let movies = top.entries[0].item.unwrap();
        let level = db
            .storage_level(StorageAt::Dir(movies), 10)
            .unwrap()
            .unwrap();
        assert_eq!(seen(&level), [("trip.mp4", 700, 1), ("2020", 200, 1)]);
        // A file isn't a level.
        let file = StorageAt::Dir(level.entries[0].item.unwrap());
        assert_eq!(db.storage_level(file, 10).unwrap(), None);
    }

    #[test]
    fn the_biggest_files_come_from_any_depth() {
        let db = db();
        let names = |at, limit| -> Vec<(String, String)> {
            let files = db.storage_biggest(at, limit).unwrap().unwrap();
            files
                .into_iter()
                .map(|f| (f.entry.name, f.folder))
                .collect()
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            names(StorageAt::All, 3),
            [
                pair("b.pdf", "b"),
                pair("trip.mp4", "movies"),
                pair("zoë.pdf", "a")
            ]
        );
        // Not the online-only film, not the `.DS_Store`, not the empty file, not a neighbour.
        let top = db.storage_level(StorageAt::Location(LocationId(1)), 10);
        let movies = top.unwrap().unwrap().entries[0].item.unwrap();
        assert_eq!(
            names(StorageAt::Dir(movies), 10),
            [pair("trip.mp4", "movies"), pair("old.mp4", "2020")]
        );
        assert_eq!(names(StorageAt::Location(LocationId(1)), 10).len(), 4);
        let gone = StorageAt::Location(LocationId(9));
        assert_eq!(db.storage_biggest(gone, 10).unwrap(), None);
    }

    #[test]
    fn what_passes_the_limit_is_summed_in_the_rest() {
        let level = db()
            .storage_level(StorageAt::Location(LocationId(1)), 1)
            .unwrap()
            .unwrap();
        assert_eq!(seen(&level), [("movies", 900, 3)]);
        assert_eq!((level.rest, level.rest_bytes), (3, 350));
        assert_eq!(level.bytes, 1_250);
    }

    #[test]
    fn every_location_that_is_on_and_connected_is_a_block() {
        let mut db = db();
        let blocks = |db: &IndexDb| -> Vec<(i64, u64)> {
            let level = db.storage_level(StorageAt::All, 10).unwrap().unwrap();
            level
                .entries
                .iter()
                .map(|e| (e.location.0, e.bytes))
                .collect()
        };
        assert_eq!(blocks(&db), [(2, 5_000), (1, 1_250)]);
        assert_eq!(db.storage_disks().unwrap()[0].locations.len(), 2);

        db.put_location(&Location {
            enabled: false,
            ..location(2, "/b", "v1")
        })
        .unwrap();
        assert_eq!(blocks(&db), [(1, 1_250)]);
        let off = StorageAt::Location(LocationId(2));
        assert_eq!(db.storage_level(off, 10).unwrap(), None);
        assert_eq!(
            db.storage_disks().unwrap(),
            [StorageDisk {
                volume: VolumeId("v1".into()),
                path: "/a".into(),
                locations: vec![LocationId(1)],
            }]
        );
    }
}
