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
//!   ([`TidyContext::utc_offset_secs`]); a year that isn't four digits (not reachable with a [`Timestamp`], which spans 1677 to 2262) counts as no date. The
//!   archive has no age limit: it files every loose file.
//! * **Skipped, with a reason code each** ([`SkipReason`]): not a file, hidden, online-only
//!   placeholder, OS metadata, protected path, in use, not directly in the root, another volume,
//!   not of the preset's type, no date, no usable folder name, and a destination that is taken.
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
    /// What the date folders add to UTC to get local time.
    pub utc_offset_secs: i32,
    /// Paths Kipple never changes: an item in or at one of them stays.
    pub protected: Vec<PathBuf>,
    /// Every entry up to three levels below `root` (a type folder, a year, a month, and the
    /// files in them). Without an entry the planner can't see a collision; the Validator still
    /// catches it.
    pub existing: Vec<Existing>,
    /// The folder name for each category, from the locale. [`Preset::SortByType`] needs it.
    pub category_folders: BTreeMap<TypeCategory, String>,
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
}

impl SkipReason {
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

/// Plans `preset` over `items`.
pub fn plan(preset: Preset, items: &[TidyItem], ctx: &TidyContext) -> TidyPlan {
    let key = |path: &Path| path_key(path, ctx.case_sensitive, ctx.normalises);
    let existing: HashMap<Key, &Existing> =
        ctx.existing.iter().map(|e| (key(&e.path), e)).collect();
    let root_key = key(&ctx.root);

    // By path, so the result doesn't depend on how the caller listed the items.
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| items[a].source.path().cmp(items[b].source.path()));

    let mut skipped = Vec::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let mut created_keys: HashSet<Key> = HashSet::new();
    let mut taken: HashSet<Key> = HashSet::new();
    let mut moves: Vec<(usize, Placed)> = Vec::new();
    for index in order {
        match place(preset, &items[index], ctx, &root_key, &existing, &taken) {
            Err(reason) => skipped.push(Skipped {
                item: index,
                reason,
            }),
            Ok(placed) => {
                for dir in &placed.new_dirs {
                    if created_keys.insert(key(dir)) {
                        created.push(dir.clone());
                    }
                }
                taken.insert(key(&placed.to));
                moves.push((index, placed));
            }
        }
    }
    skipped.sort_by_key(|s| s.item);

    // A parent before its child: fewer components first, then by path.
    created.sort_by(|a, b| (a.components().count(), a).cmp(&(b.components().count(), b)));
    let preview = tree::build(moves.iter().map(|(index, placed)| {
        tree::Placement {
            name: items[*index]
                .source
                .path()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            chain: &placed.chain,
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

struct Placed {
    to: PathBuf,
    /// Folders on the way that don't exist yet, outermost first.
    new_dirs: Vec<PathBuf>,
    /// The folders below the root the file ends up in, and whether each is new.
    chain: Vec<(String, bool)>,
}

fn place(
    preset: Preset,
    item: &TidyItem,
    ctx: &TidyContext,
    root_key: &[OsString],
    existing: &HashMap<Key, &Existing>,
    taken: &HashSet<Key>,
) -> Result<Placed, SkipReason> {
    let path = item.source.path();
    let key = |p: &Path| path_key(p, ctx.case_sensitive, ctx.normalises);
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
    if ctx
        .protected
        .iter()
        .any(|p| paths::is_within(p, path, ctx.case_sensitive))
    {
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
    if key(parent) != root_key {
        return Err(SkipReason::NotInRoot);
    }
    let folders = match preset {
        Preset::SortByType => {
            let folder = ctx
                .category_folders
                .get(&item.category)
                .ok_or(SkipReason::NoFolderName)?;
            vec![folder.nfc().collect::<String>()]
        }
        Preset::ArchiveByDate => year_month(item.source.content.modified, ctx.utc_offset_secs)?,
        Preset::PhotosByDateTaken => {
            if item.category != TypeCategory::Images {
                return Err(SkipReason::WrongType);
            }
            let taken = item.taken.ok_or(SkipReason::MissingDate)?;
            year_month(taken, ctx.utc_offset_secs)?
        }
    };

    // Walk down: a folder that exists is used as it is spelled there, a missing one is made.
    let mut dir = ctx.root.clone();
    let mut new_dirs = Vec::new();
    let mut chain = Vec::new();
    for folder in folders {
        if ctx.rules.check_name(folder.as_ref()).is_err() {
            return Err(SkipReason::NoFolderName);
        }
        let next = paths::child(&dir, folder.as_ref());
        match existing.get(&key(&next)) {
            Some(entry) if entry.is_dir => {
                let spelled = entry.path.file_name().unwrap_or_default();
                chain.push((spelled.to_string_lossy().into_owned(), false));
                dir = entry.path.clone();
            }
            Some(_) => return Err(SkipReason::DestinationTaken),
            None => {
                new_dirs.push(next.clone());
                chain.push((folder, true));
                dir = next;
            }
        }
    }
    let to = paths::child(&dir, name);
    if ctx.rules.check_path(&to).is_err() {
        return Err(SkipReason::NoFolderName);
    }
    let to_key = key(&to);
    if existing.contains_key(&to_key) || taken.contains(&to_key) {
        return Err(SkipReason::DestinationTaken);
    }
    Ok(Placed {
        to,
        new_dirs,
        chain,
    })
}

/// `["2026", "03"]` for `at` in local time; a year that isn't four digits is no date.
fn year_month(at: Timestamp, offset_secs: i32) -> Result<Vec<String>, SkipReason> {
    let year = date::format(at, offset_secs, "%Y");
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SkipReason::MissingDate);
    }
    Ok(vec![year, date::format(at, offset_secs, "%m")])
}

#[cfg(test)]
mod tests;
