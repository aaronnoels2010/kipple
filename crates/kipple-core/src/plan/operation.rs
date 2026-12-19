// SPDX-License-Identifier: GPL-3.0-or-later
//! Operations: one step of a Plan (CONTEXT.md). The MVP set; `Extract`, `Compress`, `Tag` and
//! `Hold` come in v1.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::identity::{ContentStamp, Identity};
use crate::item::ItemKind;

/// An existing file, folder or link an Operation acts on, as it was when the plan was made. The
/// Validator and the Executor re-check it at apply time: still the same file
/// (`identity.same_file`) and, where it matters, content that hasn't changed
/// (`!content.may_differ`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Source {
    pub identity: Identity,
    pub kind: ItemKind,
    pub content: ContentStamp,
}

impl Source {
    pub fn path(&self) -> &Path {
        &self.identity.path
    }
}

/// `name` in the folder `dir`, appended as text. `Path::join` would let a name with a root or a
/// drive (`/x`, or `a:b` on Windows) replace `dir`; this way the destination stays in the folder
/// and the name rules refuse the name.
fn child(dir: &Path, name: &str) -> PathBuf {
    let mut path = dir.as_os_str().to_owned();
    let ends_in_separator = path
        .as_encoded_bytes()
        .last()
        .is_some_and(|&b| std::path::is_separator(char::from(b)));
    if !ends_in_separator {
        path.push(std::path::MAIN_SEPARATOR_STR);
    }
    path.push(name);
    path.into()
}

/// An absolute path in every variant: the plan store turns item IDs and destination tokens into
/// paths before building a plan (ADR-0007).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Operation {
    /// To a full target path (folder and name). Within one volume only (MVP).
    Move {
        from: Source,
        #[serde(with = "crate::path_serde")]
        to: PathBuf,
    },
    /// Within its folder. A change of letter case alone is two journaled steps on a
    /// case-insensitive volume (see [`crate::names::is_case_only_change`]).
    Rename { from: Source, new_name: String },
    /// To the Trash or Recycle Bin, never a permanent delete. "Replace" in a conflict is a
    /// `Trash` of the existing file, as its own operation.
    Trash { target: Source },
    /// A folder that doesn't exist yet. It is a conflict if something is there already, so a
    /// planner never emits it for a folder it hasn't checked for, and Undo can safely remove it.
    CreateDir {
        #[serde(with = "crate::path_serde")]
        path: PathBuf,
    },
    /// A folder that is empty when the Executor gets to it. It fails (and is skipped) if not.
    RemoveEmptyDir {
        #[serde(with = "crate::path_serde")]
        path: PathBuf,
    },
}

/// Which kind of Operation: the stable codes of `journal_entry.op_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Move,
    Rename,
    Trash,
    CreateDir,
    RemoveEmptyDir,
}

impl OpKind {
    pub const ALL: &'static [OpKind] = &[
        Self::Move,
        Self::Rename,
        Self::Trash,
        Self::CreateDir,
        Self::RemoveEmptyDir,
    ];

    /// The stable code stored in `state.db`. Never change an existing one.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Rename => "rename",
            Self::Trash => "trash",
            Self::CreateDir => "create_dir",
            Self::RemoveEmptyDir => "remove_empty_dir",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}

impl Operation {
    pub fn kind(&self) -> OpKind {
        match self {
            Self::Move { .. } => OpKind::Move,
            Self::Rename { .. } => OpKind::Rename,
            Self::Trash { .. } => OpKind::Trash,
            Self::CreateDir { .. } => OpKind::CreateDir,
            Self::RemoveEmptyDir { .. } => OpKind::RemoveEmptyDir,
        }
    }

    /// The file this operation takes from where it is: what must exist, and be the same file.
    pub fn source(&self) -> Option<&Source> {
        match self {
            Self::Move { from, .. } | Self::Rename { from, .. } => Some(from),
            Self::Trash { target } => Some(target),
            Self::CreateDir { .. } | Self::RemoveEmptyDir { .. } => None,
        }
    }

    /// The path this operation puts something at (nothing may be there yet). `None` for the
    /// ones that only take something away, and for a rename of a path that has no folder.
    pub fn destination(&self) -> Option<PathBuf> {
        match self {
            Self::Move { to, .. } => Some(to.clone()),
            Self::Rename { from, new_name } => from.path().parent().map(|dir| child(dir, new_name)),
            Self::CreateDir { path } => Some(path.clone()),
            Self::Trash { .. } | Self::RemoveEmptyDir { .. } => None,
        }
    }

    /// The path this operation removes something from.
    pub fn vacates(&self) -> Option<&Path> {
        match self {
            Self::Move { from, .. } | Self::Rename { from, .. } => Some(from.path()),
            Self::Trash { target } => Some(target.path()),
            Self::RemoveEmptyDir { path } => Some(path),
            Self::CreateDir { .. } => None,
        }
    }
}
