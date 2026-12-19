// SPDX-License-Identifier: GPL-3.0-or-later
//! "Item ID to a checked path" (ADR-0007): the one place that decides whether an Item the UI
//! named may be acted on. The UI sends an ID; Rust looks the Item up, then checks that its
//! Location is enabled and online, that the path still lies inside that Location and that it
//! still exists. Open and reveal (open.rs) and the plan builders (plans.rs) all go through here,
//! so a refusal means the same thing everywhere.

use std::path::Path;

use kipple_core::item::{Item, ItemId};
use kipple_core::location::{Location, LocationId};

use crate::ipc::Coded;
use crate::items::Browse;

/// Checks that the file at `path`, indexed under `location`, may be acted on now. The codes are
/// `item_not_found` (no such Location), `item_offline`, `item_outside_location` and
/// `item_missing`.
pub fn check_in_location(
    locations: &[Location],
    location: LocationId,
    path: &Path,
) -> Result<(), Coded> {
    let location = locations
        .iter()
        .find(|l| l.id == location)
        .ok_or_else(|| Coded::new("item_not_found"))?;
    if !location.enabled || !location.online {
        return Err(Coded::new("item_offline"));
    }
    if !location.contains(path) {
        return Err(Coded::new("item_outside_location"));
    }
    if std::fs::symlink_metadata(path).is_err() {
        return Err(Coded::new("item_missing"));
    }
    Ok(())
}

/// The indexed Item for `id`, after [`check_in_location`].
pub fn checked_item(browse: &Browse, locations: &[Location], id: u32) -> Result<Item, Coded> {
    let item = browse
        .with(|db| db.item(ItemId(i64::from(id))))?
        .ok_or_else(|| Coded::new("item_not_found"))?;
    check_in_location(locations, item.location, &item.identity.path)?;
    Ok(item)
}
