// SPDX-License-Identifier: GPL-3.0-or-later
//! "Item ID to a checked path" (ADR-0007): the one place that decides whether an Item the UI
//! named may be acted on. The UI sends an ID; Rust looks the Item up, then checks that its
//! Location is enabled and online, that the path still lies inside that Location and that it
//! still exists. Open and reveal (open.rs) and the plan builders (plans.rs) all go through here,
//! so a refusal means the same thing everywhere.

use std::collections::HashMap;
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

/// One ID's answer.
pub type Checked = (u32, Result<Item, Coded>);

/// The indexed Items for `ids`, each after [`check_in_location`], in the order given. One index
/// query per 500 IDs, not one per ID; each ID has its own answer.
pub fn checked_items(
    browse: &Browse,
    locations: &[Location],
    ids: &[u32],
) -> Result<Vec<Checked>, Coded> {
    let wanted: Vec<ItemId> = ids.iter().map(|&id| ItemId(i64::from(id))).collect();
    let mut found: HashMap<ItemId, Item> = browse
        .with(|db| db.items_by_ids(&wanted))?
        .into_iter()
        .filter_map(|item| Some((item.id?, item)))
        .collect();
    Ok(ids
        .iter()
        .map(|&id| {
            let checked = found
                .remove(&ItemId(i64::from(id)))
                .ok_or_else(|| Coded::new("item_not_found"))
                .and_then(|item| {
                    check_in_location(locations, item.location, &item.identity.path)?;
                    Ok(item)
                });
            (id, checked)
        })
        .collect())
}
