// SPDX-License-Identifier: GPL-3.0-or-later
//! The rename engine (ARCHITECTURE §7.4): a pipeline of [`Step`]s turns every old name into a
//! new one, then checks the results against the naming rules of the volume they land on and
//! against each other and the folder's other entries.
//!
//! A pure function: the same items, steps and context always give the same rows. It reads no
//! file system, clock or time zone; the caller passes in names, dates, sibling names and volume
//! facts. Every outcome is a code (ADR-0004); the UI words them.
//!
//! The extension is the text after the last dot of a file's name (never a leading dot, never a
//! trailing one). Steps work on the stem unless they say otherwise, so the extension survives
//! until an [`Step::Extension`] step or a step with [`Scope::Extension`] or [`Scope::Name`]
//! changes it. Folders and bundles have no extension.

mod conflicts;
pub(crate) mod date;
mod steps;

use std::ffi::OsString;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::item::ItemKind;
use crate::names::{NameProblem, NameRules};
use crate::plan::{Operation, Source};
use crate::time::Timestamp;

pub use steps::check_steps;

/// The most steps one rename takes.
pub const MAX_STEPS: usize = 64;
/// The longest text (find, replacement, prefix, separator, date format, characters, pattern) a
/// step takes, in bytes.
pub const MAX_TEXT_BYTES: usize = 1024;

/// Which part of a name a step works on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The name without its extension.
    #[default]
    Stem,
    /// The extension, without the dot.
    Extension,
    /// The whole name, extension included.
    Name,
}

/// Where a step puts what it adds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    #[default]
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseStyle {
    Lower,
    Upper,
    /// The first letter of every word upper case, the rest lower case.
    Title,
    /// `my-file-name`
    Kebab,
    /// `my_file_name`
    Snake,
}

/// Where a date step reads its date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateSource {
    Created,
    Modified,
    /// When the photo was taken (EXIF).
    ExifDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormaliseMode {
    /// Unicode form C, the form Kipple writes names in.
    Nfc,
    /// `é` becomes `e`: accents and other combining marks are dropped.
    StripAccents,
}

/// One rename step. Pure data: a plan stores them and a preset saves them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// Every match of `find` becomes `with`. A regular expression may use `$1` and `${name}` in
    /// `with`; plain text takes `with` as it is.
    Replace {
        find: String,
        with: String,
        #[serde(default)]
        regex: bool,
        #[serde(default)]
        match_case: bool,
        #[serde(default)]
        scope: Scope,
    },
    /// The part becomes exactly `text`: what a single inline rename sends.
    Set {
        text: String,
        #[serde(default)]
        scope: Scope,
    },
    /// Deletes every one of these characters.
    Remove {
        chars: String,
        #[serde(default)]
        scope: Scope,
    },
    /// Text before the stem.
    Prefix {
        text: String,
    },
    /// Text after the stem, before the extension.
    Suffix {
        text: String,
    },
    /// A counter: `start`, then `+ by` for each next item of the batch (in the order given), at
    /// least `digits` wide (`007`).
    Sequence {
        start: u32,
        by: u32,
        digits: u8,
        #[serde(default)]
        position: Position,
        separator: String,
    },
    Case {
        style: CaseStyle,
        #[serde(default)]
        scope: Scope,
    },
    /// A date of the item, written with `format`: `%Y %y %m %d %H %M %S` and `%%`. Anything
    /// else in the format is kept as it is.
    Date {
        source: DateSource,
        format: String,
        #[serde(default)]
        position: Position,
        separator: String,
    },
    /// Strips whitespace at both ends of the stem and folds runs of it to one space.
    Trim,
    Normalise {
        mode: NormaliseMode,
    },
    /// The new extension, without the dot; empty removes it.
    Extension {
        to: String,
    },
}

/// Why a step can't run. Found before any name is made; nothing is renamed while one exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepProblem {
    /// A `Replace` that finds nothing to look for.
    EmptyFind,
    /// The pattern isn't a valid (or is a too large) regular expression.
    BadRegex,
    /// The date format has a `%` followed by something unknown, or ends with `%`.
    BadDateFormat,
    /// An extension with a dot or a path separator in it.
    BadExtension,
    /// More than [`MAX_STEPS`] steps (reported at the first one too many), or a text longer than
    /// [`MAX_TEXT_BYTES`].
    TooLarge,
}

impl StepProblem {
    pub const fn code(self) -> &'static str {
        match self {
            Self::EmptyFind => "empty_find",
            Self::BadRegex => "bad_regex",
            Self::BadDateFormat => "bad_date_format",
            Self::BadExtension => "bad_extension",
            Self::TooLarge => "step_too_large",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StepError {
    /// Position in the step list.
    pub index: usize,
    pub problem: StepProblem,
}

/// One thing to rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameItem {
    /// The current name, as the folder lists it.
    pub name: String,
    pub kind: ItemKind,
    /// Index into [`RenameContext::folders`]: the folder it is in.
    pub folder: usize,
    pub created: Option<Timestamp>,
    pub modified: Option<Timestamp>,
    /// When the photo was taken (EXIF).
    pub taken: Option<Timestamp>,
}

/// A folder holding items of the batch, and what the volume under it demands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderContext {
    pub path: PathBuf,
    pub rules: NameRules,
    pub case_sensitive: bool,
    /// The volume treats names that differ only in Unicode form as one (APFS, HFS+).
    pub normalises: bool,
    /// Every name in the folder, the batch's own items included.
    pub siblings: Vec<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameContext {
    pub folders: Vec<FolderContext>,
    /// What the date steps add to UTC to get local time.
    pub utc_offset_secs: i32,
}

/// Why a row can't be applied. A row with any issue is skipped.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RenameIssue {
    /// The new name breaks the naming rules of its volume.
    InvalidName { problem: NameProblem },
    /// Another item of the batch ends up with this name (or already has it and stays).
    DuplicateInBatch,
    /// Something that isn't part of the batch already has this name in the folder.
    ExistsInFolder,
    /// A date step needs a date this item doesn't have.
    MissingDate,
    /// The item's new name is another item's old name, and that one's new name leads back: a
    /// swap or a loop that needs a temporary name, which a batch doesn't make.
    Cycle,
}

impl RenameIssue {
    /// A stable code; for an invalid name, the name problem's own code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidName { problem } => problem.code(),
            Self::DuplicateInBatch => "duplicate_in_batch",
            Self::ExistsInFolder => "exists_in_folder",
            Self::MissingDate => "missing_date",
            Self::Cycle => "rename_cycle",
        }
    }
}

/// What happens to one item, in the order the items came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameRow {
    pub old_name: String,
    /// What the steps made of it (NFC), also when an issue stops it.
    pub new_name: String,
    pub issues: Vec<RenameIssue>,
    /// Only letter case or Unicode form differs, on a volume that ignores that: the Executor
    /// does it in two steps.
    pub case_only: bool,
    /// The place of this row among the rows that apply: an item whose new name is another item's
    /// old name comes after that item. Meaningless for a row that doesn't apply.
    pub order: usize,
}

impl RenameRow {
    pub fn changed(&self) -> bool {
        self.new_name != self.old_name
    }

    /// Whether applying the batch renames this item.
    pub fn applies(&self) -> bool {
        self.changed() && self.issues.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameOutcome {
    /// One row per item, in the order of the items. Without a step problem.
    pub rows: Vec<RenameRow>,
    /// Steps that can't run. Then no row changes.
    pub step_errors: Vec<StepError>,
}

/// Runs `steps` over `items`.
pub fn rename(items: &[RenameItem], steps: &[Step], context: &RenameContext) -> RenameOutcome {
    let compiled = match steps::compile(steps) {
        Ok(compiled) => compiled,
        Err(step_errors) => {
            return RenameOutcome {
                rows: items
                    .iter()
                    .map(|item| RenameRow {
                        old_name: item.name.clone(),
                        new_name: item.name.clone(),
                        issues: Vec::new(),
                        case_only: false,
                        order: 0,
                    })
                    .collect(),
                step_errors,
            };
        }
    };
    let mut drafts: Vec<conflicts::Draft> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let made = steps::apply(&compiled, item, index, context.utc_offset_secs);
            let folder = &context.folders[item.folder];
            let mut issues = made.issues;
            if made.name != item.name
                && let Err(problem) = steps::check_name(&made.name, folder)
            {
                issues.push(RenameIssue::InvalidName { problem });
            }
            conflicts::Draft {
                folder: item.folder,
                old_name: item.name.clone(),
                new_name: made.name,
                issues,
            }
        })
        .collect();
    let placed = conflicts::settle(&mut drafts, context);
    let rows = drafts
        .into_iter()
        .zip(placed)
        .map(|(draft, (order, case_only))| RenameRow {
            old_name: draft.old_name,
            new_name: draft.new_name,
            issues: draft.issues,
            case_only,
            order,
        })
        .collect();
    RenameOutcome {
        rows,
        step_errors: Vec::new(),
    }
}

/// The Rename operations of the rows that apply, in the order they must run. `sources[i]` is the
/// item row `i` came from, as it is in the index now. The plan store builds a Rename plan out of
/// them (K-4.4).
pub fn operations(sources: &[Source], rows: &[RenameRow]) -> Vec<Operation> {
    debug_assert_eq!(sources.len(), rows.len());
    let mut applied: Vec<(&Source, &RenameRow)> = sources
        .iter()
        .zip(rows)
        .filter(|(_, row)| row.applies())
        .collect();
    applied.sort_by_key(|(_, row)| row.order);
    applied
        .into_iter()
        .map(|(source, row)| Operation::Rename {
            from: source.clone(),
            new_name: row.new_name.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests;
