// SPDX-License-Identifier: GPL-3.0-or-later
//! `marks.set | clear` (K-5.5): what the user pinned or never wants suggested again. A mark names
//! its target by identity (`volume_id + file_id`, the path as fallback), so it survives moves
//! and rescans (ARCHITECTURE §6.2). The frontend sends an Item ID, never a path (ADR-0007): the
//! engine looks up the Item and marks what it is.
//!
//! Setting a mark hides what it covers at once: the stored candidates it covers are deleted.
//! Clearing one only removes it; run the detectors again (`crate::detect::detect_all`) to bring
//! back what it was hiding.

use std::path::Path;

use kipple_core::detect::{DetectorId, GroupId};
use kipple_core::item::{ItemId, ItemKind};
use kipple_core::marks::{Mark, MarkId, MarkKind, MarkTarget};
use kipple_core::time::Timestamp;
use kipple_index::{IndexDb, StateDb, StateError};

/// What the frontend asks to mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkRequest {
    /// This file (or folder, as one thing).
    File(ItemId),
    /// The folder this Item is in (or the Item itself when it is a folder), and everything in it.
    Folder(ItemId),
    /// Everything this detector finds.
    Detector(DetectorId),
}

#[derive(Debug, thiserror::Error)]
pub enum MarkError {
    /// The Item isn't in the index (any more).
    #[error("item not found")]
    NotFound,
    #[error(transparent)]
    Index(#[from] kipple_index::Error),
    #[error(transparent)]
    State(#[from] StateError),
}

impl MarkError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "mark_item_not_found",
            Self::Index(_) => "mark_index_failed",
            Self::State(_) => "mark_state_failed",
        }
    }
}

/// Marks what `request` names and hides its stored candidates. Marking the same thing the same
/// way twice is one mark.
pub fn set_mark(
    index: &mut IndexDb,
    state: &mut StateDb,
    kind: MarkKind,
    request: MarkRequest,
    now: Timestamp,
) -> Result<MarkId, MarkError> {
    match request {
        MarkRequest::File(id) => {
            let item = index.item(id)?.ok_or(MarkError::NotFound)?;
            let mark = state.set_mark(kind, &MarkTarget::File(item.identity), now)?;
            index.delete_candidates_of_item(id)?;
            Ok(mark)
        }
        MarkRequest::Folder(id) => {
            let item = index.item(id)?.ok_or(MarkError::NotFound)?;
            let folder = if item.kind == ItemKind::Dir {
                item
            } else {
                let parent = item.identity.path.parent().map(Path::to_path_buf);
                let found = match parent {
                    Some(p) => index.item_at(item.location, &p)?,
                    None => None,
                };
                match found {
                    Some(folder) => folder,
                    // The Location's own folder isn't an Item: mark it by path.
                    None => {
                        let mut root = item.clone();
                        root.identity.file = None;
                        root.identity.path = item
                            .identity
                            .path
                            .parent()
                            .map(Path::to_path_buf)
                            .ok_or(MarkError::NotFound)?;
                        root
                    }
                }
            };
            let mark = state.set_mark(kind, &MarkTarget::Folder(folder.identity.clone()), now)?;
            index.delete_candidates_under(folder.location, &folder.identity.path)?;
            Ok(mark)
        }
        MarkRequest::Detector(detector) => {
            let mark = state.set_mark(kind, &MarkTarget::Detector(detector), now)?;
            index.delete_candidates_of_detector(detector)?;
            Ok(mark)
        }
    }
}

/// "Keep this copy" in the duplicate resolver (K-5.8): `item` becomes the copy group `group`
/// keeps, at once, and is pinned so the next detector run keeps it too (a pinned copy is the
/// original). A file pin on another member (the copy kept before, by an earlier choice) is
/// cleared. `false` when `item` isn't a member of the group: nothing changes then.
pub fn keep_copy(
    index: &mut IndexDb,
    state: &mut StateDb,
    group: GroupId,
    item: ItemId,
    now: Timestamp,
) -> Result<bool, MarkError> {
    let members = index.group_members(group)?;
    let Some((chosen, _)) = members.iter().find(|(m, _)| m.id == Some(item)) else {
        return Ok(false);
    };
    if !index.set_group_keep(group, item, now)? {
        return Ok(false);
    }
    for (member, _) in members.iter().filter(|(m, _)| m.id != Some(item)) {
        state.clear_target(MarkKind::Pinned, &MarkTarget::File(member.identity.clone()))?;
    }
    state.set_mark(
        MarkKind::Pinned,
        &MarkTarget::File(chosen.identity.clone()),
        now,
    )?;
    // Pinned: no detector suggests it any more.
    index.delete_candidates_of_item(item)?;
    Ok(true)
}

/// Removes a mark. Returns whether it was there.
pub fn clear_mark(state: &mut StateDb, id: MarkId) -> Result<bool, MarkError> {
    Ok(state.clear_mark(id)?)
}

/// Every mark, oldest first.
pub fn marks(state: &StateDb) -> Result<Vec<Mark>, MarkError> {
    Ok(state.marks()?)
}
