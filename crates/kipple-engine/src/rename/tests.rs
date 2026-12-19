// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kipple_core::item::ItemKind;
use kipple_core::location::{StorageKind, TrashSupport, VolumeCaps};
use kipple_core::rename::{RenameIssue, Step};
use kipple_core::time::Timestamp;
use kipple_platform::fake::FakeVolumes;
use kipple_platform::{DirEntry, Directories, EntryKind, Os, PortError, PortResult};

use super::*;

/// Folders and what is in them.
#[derive(Default)]
struct FakeDirs(BTreeMap<PathBuf, Vec<&'static str>>);

impl Directories for FakeDirs {
    fn list(&self, dir: &Path) -> PortResult<Vec<DirEntry>> {
        let names = self.0.get(dir).ok_or(PortError::Unsupported)?;
        Ok(names
            .iter()
            .map(|n| DirEntry {
                name: OsString::from(n),
                kind: EntryKind::File,
                size: 1,
                modified: Timestamp(0),
                changed: None,
                created: None,
                file_id: None,
                hidden: false,
                placeholder: false,
                mount_point: false,
            })
            .collect())
    }
}

fn volumes(case_sensitive: bool) -> FakeVolumes {
    FakeVolumes::single(
        "v",
        "/".into(),
        VolumeCaps {
            trash: TrashSupport::Yes,
            case_sensitive,
            stable_file_ids: true,
            storage: StorageKind::Ssd,
        },
    )
}

fn item(path: &str) -> PreviewItem {
    PreviewItem {
        path: path.into(),
        kind: ItemKind::File,
        created: None,
        modified: None,
        taken: None,
    }
}

fn prefix(text: &str) -> Step {
    Step::Prefix { text: text.into() }
}

#[test]
fn folders_are_listed_once_each_and_names_checked_against_them() {
    let dirs = FakeDirs(BTreeMap::from([
        ("/d".into(), vec!["a.txt", "x_a.txt"]),
        ("/e".into(), vec!["a.txt"]),
    ]));
    let volumes = volumes(true);
    let ports = Ports {
        volumes: &volumes,
        directories: &dirs,
        os: Os::Linux,
    };
    let outcome = preview(
        &[item("/d/a.txt"), item("/e/a.txt")],
        &[prefix("x_")],
        ports,
        0,
    )
    .unwrap();
    // `/d` already has an `x_a.txt` that isn't part of the batch; `/e` is free.
    assert_eq!(outcome.rows[0].issues, [RenameIssue::ExistsInFolder]);
    assert!(outcome.rows[1].applies());
    assert_eq!(outcome.rows[1].new_name, "x_a.txt");
}

#[test]
fn the_volume_decides_whether_case_counts() {
    let dirs = FakeDirs(BTreeMap::from([("/d".into(), vec!["a.txt", "X_A.TXT"])]));
    let upper = Step::Case {
        style: kipple_core::rename::CaseStyle::Upper,
        scope: kipple_core::rename::Scope::Name,
    };
    let sensitive = volumes(true);
    let insensitive = volumes(false);
    let run = |v: &FakeVolumes, os| {
        preview(
            &[item("/d/a.txt")],
            &[prefix("x_"), upper.clone()],
            Ports {
                volumes: v,
                directories: &dirs,
                os,
            },
            0,
        )
        .unwrap()
    };
    assert_eq!(
        run(&sensitive, Os::Linux).rows[0].issues,
        [RenameIssue::ExistsInFolder]
    );
    assert_eq!(
        run(&insensitive, Os::MacOs).rows[0].issues,
        [RenameIssue::ExistsInFolder]
    );
}

#[test]
fn an_unreadable_folder_is_an_error_not_a_guess() {
    let dirs = FakeDirs::default();
    let volumes = volumes(true);
    let ports = Ports {
        volumes: &volumes,
        directories: &dirs,
        os: Os::Linux,
    };
    assert!(matches!(
        preview(&[item("/nowhere/a.txt")], &[prefix("x")], ports, 0),
        Err(Error::FolderUnreadable(_))
    ));
    assert!(matches!(
        preview(&[item("/")], &[prefix("x")], ports, 0),
        Err(Error::NoFolder)
    ));
}

#[test]
fn ten_thousand_items_preview_quickly() {
    let names: Vec<String> = (0..10_000).map(|i| format!("IMG_{i:05}.JPG")).collect();
    let listing: Vec<&'static str> = names
        .iter()
        .map(|n| &*Box::leak(n.clone().into_boxed_str()))
        .collect();
    let dirs = FakeDirs(BTreeMap::from([("/d".into(), listing)]));
    let volumes = volumes(true);
    let ports = Ports {
        volumes: &volumes,
        directories: &dirs,
        os: Os::Linux,
    };
    let items: Vec<_> = names.iter().map(|n| item(&format!("/d/{n}"))).collect();
    let steps = [
        Step::Replace {
            find: r"IMG_(\d+)".into(),
            with: "Holiday ${1}".into(),
            regex: true,
            match_case: true,
            scope: kipple_core::rename::Scope::Stem,
        },
        Step::Case {
            style: kipple_core::rename::CaseStyle::Kebab,
            scope: kipple_core::rename::Scope::Stem,
        },
        Step::Case {
            style: kipple_core::rename::CaseStyle::Lower,
            scope: kipple_core::rename::Scope::Extension,
        },
    ];
    let start = Instant::now();
    let outcome = preview(&items, &steps, ports, 0).unwrap();
    let took = start.elapsed();
    assert!(outcome.rows.iter().all(|r| r.applies()));
    assert_eq!(outcome.rows[42].new_name, "holiday-00042.jpg");
    // Debug build, a loaded CI machine: a wide margin around the ~50 ms the UI budget allows.
    assert!(took.as_millis() < 2_000, "took {took:?}");
}

/// A name that isn't Unicode is compared by its lossy text, on both sides, so the preview can
/// only be too careful: a new name that spells the lossy text is refused. (A real clash needs
/// the user to type U+FFFD; the Validator checks the real entry again when the plan is made.)
#[cfg(unix)]
#[test]
fn a_non_unicode_sibling_is_compared_by_its_lossy_name() {
    use std::os::unix::ffi::OsStringExt;
    struct Dirs;
    impl Directories for Dirs {
        fn list(&self, _dir: &Path) -> PortResult<Vec<DirEntry>> {
            let entry = |name: OsString| DirEntry {
                name,
                kind: EntryKind::File,
                size: 1,
                modified: Timestamp(0),
                changed: None,
                created: None,
                file_id: None,
                hidden: false,
                placeholder: false,
                mount_point: false,
            };
            Ok(vec![
                entry("a.txt".into()),
                entry(OsString::from_vec(b"b\xff.txt".to_vec())),
            ])
        }
    }
    let volumes = volumes(true);
    let ports = Ports {
        volumes: &volumes,
        directories: &Dirs,
        os: Os::Linux,
    };
    let to_lossy = Step::Replace {
        find: "a".into(),
        with: "b\u{fffd}".into(),
        regex: false,
        match_case: true,
        scope: kipple_core::rename::Scope::Stem,
    };
    let outcome = preview(&[item("/d/a.txt")], &[to_lossy], ports, 0).unwrap();
    assert_eq!(outcome.rows[0].issues, [RenameIssue::ExistsInFolder]);
}
