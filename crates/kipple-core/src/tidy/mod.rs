// SPDX-License-Identifier: GPL-3.0-or-later
//! The tidy planners (ARCHITECTURE §7, K-7.2): three one-click presets that sort the loose files
//! of one Location into folders. A pure function, like the rename engine: the same items and
//! context always give the same operations. It reads no file system, clock or time zone; the
//! caller passes in the items, what already exists below the Location's root and the folder
//! names.
//!
//! # Decisions
//!
//! * **What is tidied:** only files that lie directly in the Location's root. Folders, bundles
//!   and links are never moved. Everything a preset puts away lies in a sub-folder, so running
//!   a preset on its own result plans nothing (idempotence), and a folder the user keeps in
//!   order is never touched.
//! * **Folder names are user-visible text on disk**, so core holds none. The type folders come
//!   from [`TidyContext::category_folders`] (the app fills it from the locale: one name per
//!   [`TypeCategory`]). A category without a usable name is skipped, not put in a folder named
//!   after its code. The date folders are numbers (`2026/03`): the same in every language, and
//!   sorted right by every file manager.
//! * **Dates:** the archive uses the date the file was last *modified* (a download keeps the
//!   server's or the download's time; "created" is the copy time on many volumes). Photos use
//!   the date taken (EXIF). A photo with no date taken is skipped, never filed by its modified
//!   date: a wrong month is worse than a photo left where it is. Dates are local time
//!   ([`TidyContext::utc_offset_secs`]); a year is always four digits: a [`Timestamp`] spans 1677 to 2262. The
//!   archive has no age limit: it files every loose file.
//! * **Skipped, with a reason code each** ([`SkipReason`]): not a file, hidden, online-only
//!   placeholder, OS metadata, protected path (the item, or the folder it would go to), in use, not directly in the root, another volume,
//!   not of the preset's type, no date, no usable folder name, a destination that is taken, a
//!   folder on the way that is a link or a mount point, and a path that is too long.
//! * **Name conflicts are never solved by renaming.** If the destination (or a folder on the way)
//!   is already there as something else, the item stays and is reported. Nothing is
//!   overwritten.
//! * **Order:** every `CreateDir` first (a parent before its child), then the `Move`s, both in
//!   path order, so the list doesn't depend on the order the items came in.
//! * **Same volume:** every destination is below the root, so a move stays on one volume; an
//!   item of another volume (a mount point below the root) is skipped.

mod tree;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::category::TypeCategory;
use crate::identity::VolumeId;
use crate::item::ItemKind;
use crate::names::{NameRules, path_key};
use crate::paths;
use crate::plan::{Operation, Source};
use crate::rename::date;
use crate::time::Timestamp;

pub use tree::{FolderNode, TidyTree};

/// The three MVP presets. The code is what the plan store and the UI use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// "Sort Desktop by type": `<root>/<type folder>/<file>`.
    SortByType,
    /// "Archive Downloads by year/month": `<root>/<year>/<month>/<file>` by modified date.
    ArchiveByDate,
    /// "Photos by date taken": `<root>/<year>/<month>/<photo>` by EXIF date; images only.
    PhotosByDateTaken,
}

impl Preset {
    pub const ALL: [Preset; 3] = [
        Self::SortByType,
        Self::ArchiveByDate,
        Self::PhotosByDateTaken,
    ];

    /// The stable code. Never change an existing one.
    pub const fn code(self) -> &'static str {
        match self {
            Self::SortByType => "sort_by_type",
            Self::ArchiveByDate => "archive_by_date",
            Self::PhotosByDateTaken => "photos_by_date_taken",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.code() == code)
    }
}

/// One candidate, as the index knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TidyItem {
    pub source: Source,
    pub category: TypeCategory,
    pub is_hidden: bool,
    pub is_placeholder: bool,
    pub is_os_metadata: bool,
    /// Another program holds it open (the caller asks the OS; core can't).
    pub in_use: bool,
    /// When the photo was taken (EXIF).
    pub taken: Option<Timestamp>,
}

/// Something that exists below the root now: an entry the index or a folder listing knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Existing {
    pub path: PathBuf,
    pub is_dir: bool,
    /// A symbolic link, junction or alias (from `lstat`, not `stat`): a folder that is one leads
    /// somewhere else, so nothing is put into it.
    pub is_link: bool,
    /// The volume it is on, when it isn't the Location's (a mount point below the root).
    pub volume: Option<VolumeId>,
}

impl Existing {
    /// A plain file or folder on the Location's volume.
    pub fn plain(path: PathBuf, is_dir: bool) -> Self {
        Self {
            path,
            is_dir,
            is_link: false,
            volume: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TidyContext {
    /// The Location's root folder. Everything lands below it.
    pub root: PathBuf,
    pub volume: VolumeId,
    pub rules: NameRules,
    pub case_sensitive: bool,
    /// The volume treats names that differ only in Unicode form as one (APFS, HFS+).
    pub normalises: bool,
    /// What the date folders add to UTC to get local time. One offset for all dates, so a date
    /// across a daylight-saving change can be an hour off (the rename engine has the same
    /// limit).
    pub utc_offset_secs: i32,
    /// Every entry up to three levels below `root` (a type folder, a year, a month, and the
    /// files in them). Without an entry the planner can't see a collision; the Validator still
    /// catches it.
    pub existing: Vec<Existing>,
    /// The folder name for each category, from the locale. [`Preset::SortByType`] needs it.
    pub category_folders: BTreeMap<TypeCategory, String>,
}

impl TidyContext {
    /// What two paths must have in common to be one entry on this volume.
    fn key(&self, path: &Path) -> Key {
        path_key(path, self.case_sensitive, self.normalises)
    }
}

/// Why an item stays where it is. The code is what the UI words (ADR-0004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    NotAFile,
    Hidden,
    Placeholder,
    OsMetadata,
    Protected,
    InUse,
    /// Not directly in the root: it is in a folder already.
    NotInRoot,
    OtherVolume,
    /// Not what the preset sorts (the photo preset skips everything but photos).
    WrongType,
    /// No usable date: none known, or a year no calendar folder can have.
    MissingDate,
    /// The category has no folder name, or the name or path isn't valid on the volume.
    NoFolderName,
    /// Something else is already at the destination (or in a folder's place): never overwritten.
    DestinationTaken,
    /// A folder on the way is a link or another volume's mount point: nothing goes there.
    DestinationRedirected,
    /// The destination path is longer than the volume allows.
    PathTooLong,
}

impl SkipReason {
    /// In the order a UI lists them.
    pub const ALL: [SkipReason; 14] = [
        Self::NotAFile,
        Self::Hidden,
        Self::Placeholder,
        Self::OsMetadata,
        Self::Protected,
        Self::InUse,
        Self::NotInRoot,
        Self::OtherVolume,
        Self::WrongType,
        Self::MissingDate,
        Self::NoFolderName,
        Self::DestinationTaken,
        Self::DestinationRedirected,
        Self::PathTooLong,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::NotAFile => "not_a_file",
            Self::Hidden => "hidden",
            Self::Placeholder => "placeholder",
            Self::OsMetadata => "os_metadata",
            Self::Protected => "protected",
            Self::InUse => "in_use",
            Self::NotInRoot => "not_in_root",
            Self::OtherVolume => "other_volume",
            Self::WrongType => "wrong_type",
            Self::MissingDate => "missing_date",
            Self::NoFolderName => "no_folder_name",
            Self::DestinationTaken => "destination_taken",
            Self::DestinationRedirected => "destination_redirected",
            Self::PathTooLong => "path_too_long",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// Position in the `items` slice.
    pub item: usize,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TidyPlan {
    /// `CreateDir`s, then `Move`s: ready for the plan store (K-4.4).
    pub operations: Vec<Operation>,
    /// The result as a folder tree, for the preview.
    pub preview: TidyTree,
    /// In item order.
    pub skipped: Vec<Skipped>,
}

type Key = Vec<OsString>;

/// Plans `preset` over `items`. `is_protected` says whether Kipple never changes a path (system
/// folders, app internals): such an item stays, and nothing is put into such a folder.
pub fn plan(
    preset: Preset,
    items: &[TidyItem],
    ctx: &TidyContext,
    is_protected: &dyn Fn(&Path) -> bool,
) -> TidyPlan {
    let existing: HashMap<Key, &Existing> =
        ctx.existing.iter().map(|e| (ctx.key(&e.path), e)).collect();
    let root_key = ctx.key(&ctx.root);
    // Checked once per category, not once per item.
    let type_folders: BTreeMap<TypeCategory, Result<String, SkipReason>> = ctx
        .category_folders
        .iter()
        .map(|(category, name)| (*category, folder_name(name, ctx)))
        .collect();
    let mut walk = Walk {
        preset,
        ctx,
        is_protected,
        root_key: &root_key,
        existing: &existing,
        type_folders: &type_folders,
        planned: HashMap::new(),
        taken: HashSet::new(),
    };

    // By path, so the result doesn't depend on how the caller listed the items.
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| items[a].source.path().cmp(items[b].source.path()));

    let mut skipped = Vec::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let mut moves: Vec<(usize, Placed)> = Vec::new();
    for index in order {
        match walk.place(&items[index]) {
            Err(reason) => skipped.push(Skipped {
                item: index,
                reason,
            }),
            Ok(placed) => {
                for dir in placed.chain.iter().filter(|d| d.origin == Origin::New) {
                    walk.planned.insert(ctx.key(&dir.path), dir.path.clone());
                    created.push(dir.path.clone());
                }
                walk.taken.insert(ctx.key(&placed.to));
                moves.push((index, placed));
            }
        }
    }
    skipped.sort_by_key(|s| s.item);

    // A parent before its child: fewer components first, then by path.
    created.sort_by(|a, b| (a.components().count(), a).cmp(&(b.components().count(), b)));
    let preview = tree::build(moves.iter().map(|(_, placed)| {
        tree::Placement {
            name: placed.name.clone(),
            chain: placed
                .chain
                .iter()
                .map(|d| (d.name.clone(), d.origin != Origin::Existing))
                .collect(),
        }
    }));
    let operations = created
        .into_iter()
        .map(|path| Operation::CreateDir { path })
        .chain(moves.into_iter().map(|(index, placed)| Operation::Move {
            from: items[index].source.clone(),
            to: placed.to,
        }))
        .collect();
    TidyPlan {
        operations,
        preview,
        skipped,
    }
}

/// A folder name as it will be written (NFC), or why it can't be.
fn folder_name(name: &str, ctx: &TidyContext) -> Result<String, SkipReason> {
    let name: String = name.nfc().collect();
    ctx.rules
        .check_name(name.as_ref())
        .map(|()| name)
        .map_err(|_| SkipReason::NoFolderName)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// Already on disk.
    Existing,
    /// An earlier item of this plan makes it.
    Planned,
    /// This item makes it.
    New,
}

struct Dir {
    name: String,
    path: PathBuf,
    origin: Origin,
}

struct Placed {
    /// The file's name, as it is now and as it stays.
    name: String,
    to: PathBuf,
    /// The folders below the root the file ends up in, outermost first.
    chain: Vec<Dir>,
}

/// What `plan` knows while it places items one by one.
struct Walk<'a> {
    preset: Preset,
    ctx: &'a TidyContext,
    is_protected: &'a dyn Fn(&Path) -> bool,
    root_key: &'a [OsString],
    existing: &'a HashMap<Key, &'a Existing>,
    type_folders: &'a BTreeMap<TypeCategory, Result<String, SkipReason>>,
    /// Folders an earlier item makes, by key: the spelling of the first one wins, so a
    /// case-blind volume gets one folder, not two spellings of it.
    planned: HashMap<Key, PathBuf>,
    taken: HashSet<Key>,
}

impl Walk<'_> {
    fn place(&self, item: &TidyItem) -> Result<Placed, SkipReason> {
        let ctx = self.ctx;
        let path = item.source.path();
        if item.source.kind != ItemKind::File {
            return Err(SkipReason::NotAFile);
        }
        if item.is_hidden {
            return Err(SkipReason::Hidden);
        }
        if item.is_placeholder {
            return Err(SkipReason::Placeholder);
        }
        if item.is_os_metadata {
            return Err(SkipReason::OsMetadata);
        }
        if (self.is_protected)(path) {
            return Err(SkipReason::Protected);
        }
        if item.in_use {
            return Err(SkipReason::InUse);
        }
        if item.source.identity.volume != ctx.volume {
            return Err(SkipReason::OtherVolume);
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(SkipReason::NotInRoot);
        };
        if ctx.key(parent) != self.root_key {
            return Err(SkipReason::NotInRoot);
        }
        let folders = match self.preset {
            Preset::SortByType => {
                let folder = self
                    .type_folders
                    .get(&item.category)
                    .ok_or(SkipReason::NoFolderName)?;
                vec![folder.clone()?]
            }
            Preset::ArchiveByDate => year_month(item.source.content.modified, ctx.utc_offset_secs),
            Preset::PhotosByDateTaken => {
                if item.category != TypeCategory::Images {
                    return Err(SkipReason::WrongType);
                }
                let taken = item.taken.ok_or(SkipReason::MissingDate)?;
                year_month(taken, ctx.utc_offset_secs)
            }
        };

        // Walk down: a folder that exists is used as it is spelled there, one an earlier item
        // makes as that item spelled it, and a missing one is made.
        let mut dir = ctx.root.clone();
        let mut chain = Vec::with_capacity(folders.len());
        for folder in folders {
            let next = paths::child(&dir, folder.as_ref());
            let next_key = ctx.key(&next);
            let (path, origin) = match self.existing.get(&next_key) {
                Some(entry) if entry.is_dir => {
                    if entry.is_link || entry.volume.as_ref().is_some_and(|v| *v != ctx.volume) {
                        return Err(SkipReason::DestinationRedirected);
                    }
                    (entry.path.clone(), Origin::Existing)
                }
                Some(_) => return Err(SkipReason::DestinationTaken),
                None => match self.planned.get(&next_key) {
                    Some(path) => (path.clone(), Origin::Planned),
                    None => (next, Origin::New),
                },
            };
            if (self.is_protected)(&path) {
                return Err(SkipReason::Protected);
            }
            chain.push(Dir {
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path: path.clone(),
                origin,
            });
            dir = path;
        }
        let to = paths::child(&dir, name);
        if ctx.rules.check_path(&to).is_err() {
            return Err(SkipReason::PathTooLong);
        }
        let to_key = ctx.key(&to);
        if self.existing.contains_key(&to_key) || self.taken.contains(&to_key) {
            return Err(SkipReason::DestinationTaken);
        }
        if (self.is_protected)(&to) {
            return Err(SkipReason::Protected);
        }
        Ok(Placed {
            name: name.to_string_lossy().into_owned(),
            to,
            chain,
        })
    }
}

/// `["2026", "03"]` for `at` in local time (a year is always four digits: a [`Timestamp`] spans
/// 1677 to 2262).
fn year_month(at: Timestamp, offset_secs: i32) -> Vec<String> {
    vec![
        date::format(at, offset_secs, "%Y"),
        date::format(at, offset_secs, "%m"),
    ]
}

#[cfg(test)]
mod tests;
