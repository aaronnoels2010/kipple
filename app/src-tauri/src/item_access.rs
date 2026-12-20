// SPDX-License-Identifier: GPL-3.0-or-later
//! "Item ID to a checked path" (ADR-0007): the one place that decides whether an Item the UI
//! named may be acted on. The UI sends an ID; Rust looks the Item up, then checks that its
//! Location is enabled and online, that the path still lies inside that Location and that it
//! still exists. Open and reveal (open.rs), previews and thumbnails (preview.rs) and the plan
//! builders (plans.rs) all go through here, so a refusal means the same thing everywhere. The
//! stricter checks (protected paths, link Items, what may be read) are `kipple_preview::vet`,
//! the one policy; this file feeds it the index's and the Locations' facts.

use std::collections::HashMap;
use std::path::Path;

use kipple_core::item::{Item, ItemId, ItemKind};
use kipple_core::location::{Location, LocationId};
use kipple_platform::ProtectedPaths;
use kipple_preview::{Purpose, Refusal, Subject, Target, vet};

use crate::ipc::Coded;
use crate::items::Browse;

/// What the strict checks need besides the index: the Locations and the protected paths.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub locations: &'a [Location],
    pub protected: &'a ProtectedPaths,
}

/// There's no exclusions setting yet (scans.rs); when it lands, it goes here, for everyone.
const EXCLUDED: bool = false;

/// [`vet`] for an Item at `path` of `location`.
fn vet_item(
    path: &Path,
    kind: ItemKind,
    location: &Location,
    protected: &ProtectedPaths,
    purpose: Purpose,
) -> Result<(), Refusal> {
    vet(
        &Subject {
            path,
            kind,
            location_root: &location.path,
            case_sensitive: location.caps.case_sensitive,
            enabled: location.enabled,
            online: location.online,
            excluded: EXCLUDED,
        },
        protected,
        purpose,
    )
}

/// What a previewer needs to know about `item`. An Item whose Location is gone is offline.
pub fn preview_target(item: Item, location: Option<Location>) -> Target {
    Target {
        path: item.identity.path,
        kind: item.kind,
        is_placeholder: item.is_placeholder,
        case_sensitive: location.as_ref().is_none_or(|l| l.caps.case_sensitive),
        location_enabled: location.as_ref().is_some_and(|l| l.enabled),
        location_online: location.as_ref().is_some_and(|l| l.online),
        location_root: location.map(|l| l.path).unwrap_or_default(),
        excluded: EXCLUDED,
    }
}

/// The code `items_open` and `items_reveal` answer with.
fn open_code(refusal: Refusal) -> Coded {
    Coded::new(match refusal {
        Refusal::Offline => "item_offline",
        Refusal::Outside => "item_outside_location",
        Refusal::Protected => "item_protected",
        Refusal::Link => "item_link",
        Refusal::NotFound => "item_missing",
        Refusal::Excluded => "item_excluded",
        _ => "item_unavailable",
    })
}

/// The strict check for open and reveal: [`check_in_location`] plus the protected paths and,
/// for `Purpose::Open`, no link Items. Codes as there, plus `item_protected`, `item_link`
/// and `item_excluded`.
pub fn check_item(
    scope: Scope,
    location: LocationId,
    path: &Path,
    kind: ItemKind,
    purpose: Purpose,
) -> Result<(), Coded> {
    let location = scope
        .locations
        .iter()
        .find(|l| l.id == location)
        .ok_or_else(|| Coded::new("item_not_found"))?;
    vet_item(path, kind, location, scope.protected, purpose).map_err(open_code)?;
    if std::fs::symlink_metadata(path).is_err() {
        return Err(Coded::new("item_missing"));
    }
    Ok(())
}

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

/// One ID's answer that keeps the indexed Item (`None`: not in the index) even when the check
/// refuses it, so a preview can still name it.
pub type LookedUp = (u32, Option<Item>, Result<(), Coded>);

/// [`checked_items`], keeping the refused Items.
pub fn looked_up_items(
    browse: &Browse,
    locations: &[Location],
    ids: &[u32],
) -> Result<Vec<LookedUp>, Coded> {
    let wanted: Vec<ItemId> = ids.iter().map(|&id| ItemId(i64::from(id))).collect();
    let mut found: HashMap<ItemId, Item> = browse
        .with(|db| db.items_by_ids(&wanted))?
        .into_iter()
        .filter_map(|item| Some((item.id?, item)))
        .collect();
    Ok(ids
        .iter()
        .map(|&id| match found.remove(&ItemId(i64::from(id))) {
            None => (id, None, Err(Coded::new("item_not_found"))),
            Some(item) => {
                let checked = check_in_location(locations, item.location, &item.identity.path);
                (id, Some(item), checked)
            }
        })
        .collect())
}

/// The indexed Items for `ids`, each after [`check_in_location`], in the order given. One index
/// query per 500 IDs, not one per ID; each ID has its own answer.
pub fn checked_items(
    browse: &Browse,
    locations: &[Location],
    ids: &[u32],
) -> Result<Vec<Checked>, Coded> {
    Ok(looked_up_items(browse, locations, ids)?
        .into_iter()
        .map(|(id, item, checked)| {
            let item = checked.and_then(|()| item.ok_or_else(|| Coded::new("item_not_found")));
            (id, item)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kipple_platform::Os;

    #[test]
    fn an_unknown_location_is_not_found() {
        let protected = ProtectedPaths::for_os(
            Os::Windows,
            Path::new("/h"),
            Path::new("C:\\"),
            &["/loc/own".into()],
        );
        let scope = Scope {
            locations: &[],
            protected: &protected,
        };
        let code = |r: Result<(), Coded>| r.unwrap_err().code;
        let (path, kind) = (Path::new("/loc/own/a.db"), ItemKind::File);
        assert_eq!(
            code(check_item(scope, LocationId(1), path, kind, Purpose::Open)),
            "item_not_found"
        );
    }

    #[test]
    fn every_refusal_has_a_code_the_open_dialog_knows() {
        for (refusal, code) in [
            (Refusal::Offline, "item_offline"),
            (Refusal::Outside, "item_outside_location"),
            (Refusal::Protected, "item_protected"),
            (Refusal::Link, "item_link"),
        ] {
            assert_eq!(open_code(refusal).code, code);
        }
    }
}
