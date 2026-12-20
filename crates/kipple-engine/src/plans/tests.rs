// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};

use kipple_core::category::TypeCategory;
use kipple_core::identity::{ContentStamp, Identity, VolumeId};
use kipple_core::item::{ItemId, ItemKind};
use kipple_core::location::LocationId;

use super::*;

fn item(path: &str, kind: ItemKind) -> Item {
    Item {
        id: Some(ItemId(1)),
        location: LocationId(1),
        kind,
        identity: Identity {
            volume: VolumeId("v".into()),
            file: None,
            path: PathBuf::from(path),
        },
        content: ContentStamp {
            size: 1,
            modified: Timestamp(1),
            changed: None,
            hash: None,
        },
        created: None,
        category: TypeCategory::Other,
        is_hidden: false,
        is_placeholder: false,
        is_screenshot: false,
        is_os_metadata: false,
    }
}

fn paths(operations: &[Operation]) -> Vec<String> {
    operations
        .iter()
        .map(|op| op.source().unwrap().path().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_cleanup_trashes_every_item_once() {
    let items = [
        item("/loc/b.txt", ItemKind::File),
        item("/loc/a.txt", ItemKind::File),
        item("/loc/a.txt", ItemKind::File),
    ];
    let operations = trash_operations(&items);
    assert_eq!(paths(&operations), ["/loc/a.txt", "/loc/b.txt"]);
    assert!(
        operations
            .iter()
            .all(|op| matches!(op, Operation::Trash { .. }))
    );
}

#[test]
fn what_lies_inside_a_trashed_folder_goes_with_it() {
    let items = [
        item("/loc/dir/inner.txt", ItemKind::File),
        item("/loc/dir", ItemKind::Dir),
        item("/loc/dir2/x.txt", ItemKind::File),
        item("/loc/dirx", ItemKind::File),
    ];
    // `dirx` is not inside `dir`, though its name starts with it.
    assert_eq!(
        paths(&trash_operations(&items)),
        ["/loc/dir", "/loc/dir2/x.txt", "/loc/dirx"]
    );
}

#[test]
fn plan_ids_are_random_tokens_not_counters() {
    let a = random_id();
    let b = random_id();
    assert_ne!(a, b);
    assert_eq!(a.0.len(), 32);
    assert!(a.0.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn every_error_has_a_code() {
    assert_eq!(PlanError::Expired.code(), "plan_expired");
    assert_eq!(PlanError::NotFound.code(), "plan_not_found");
    assert_eq!(
        PlanError::Resolution(ResolutionError::TooMany).code(),
        "resolution_invalid"
    );
}

#[test]
fn a_move_keeps_each_name_in_the_new_folder_and_takes_a_folders_contents_along() {
    let items = [
        item("/loc/dir/inner.txt", ItemKind::File),
        item("/loc/dir", ItemKind::Dir),
        item("/loc/b.txt", ItemKind::File),
    ];
    let operations = move_operations(&items, Path::new("/dest"));
    let moves: Vec<_> = operations
        .iter()
        .map(|op| match op {
            Operation::Move { from, to } => (
                from.path().to_string_lossy().into_owned(),
                to.to_string_lossy().into_owned(),
            ),
            other => panic!("{other:?}"),
        })
        .collect();
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(
        moves,
        [
            ("/loc/b.txt".to_string(), format!("/dest{sep}b.txt")),
            ("/loc/dir".to_string(), format!("/dest{sep}dir")),
        ]
    );
}
