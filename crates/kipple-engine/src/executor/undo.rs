// SPDX-License-Identifier: GPL-3.0-or-later
//! What the journal keeps so a step can be undone (`journal_entry.undo_json`). Written by the
//! Executor, read by Undo (K-4.8) and Recovery (K-4.7).

use kipple_core::identity::{ContentStamp, Identity};
use kipple_core::item::ItemKind;
use kipple_platform::TrashLocation;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "undo", rename_all = "snake_case")]
pub enum UndoInfo {
    /// A Move or Rename. To undo it, move the file back from where `after` says it now is: the
    /// same file (identity), and unchanged since (`stamp`, taken *after* the operation, because
    /// a rename changes the ctime: K-2.1). `None` where the Executor couldn't look afterwards.
    Moved {
        kind: ItemKind,
        after: Option<Identity>,
        stamp: Option<ContentStamp>,
    },
    /// A Trash. To undo it, restore from `location`. The file's identity and content before are
    /// in the entry's `identity_json` and `content_json`; `stamp` is the same, for convenience.
    Trashed {
        location: TrashLocation,
        kind: ItemKind,
        stamp: ContentStamp,
    },
    /// A folder the batch created. To undo it, remove it if it is still empty.
    Created { identity: Option<Identity> },
    /// A folder the batch removed (it was empty). To undo it, make it again at the entry's
    /// `src_path`.
    RemovedDir,
    /// Deleted for good, with the user's consent, because the volume has no Trash. Nothing to
    /// undo.
    PermanentlyDeleted,
}

impl UndoInfo {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("undo info is plain data")
    }
}
