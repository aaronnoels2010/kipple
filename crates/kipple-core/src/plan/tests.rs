// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};

use proptest::prelude::*;

use super::*;
use crate::identity::{ContentHash, ContentStamp, FileId, Identity, VolumeId};
use crate::item::ItemKind;
use crate::names::{NameProblem, NameRules};

fn source(path: &str) -> Source {
    Source {
        identity: Identity {
            volume: VolumeId("v1".into()),
            file: Some(FileId(u128::MAX - 1)),
            path: path.into(),
        },
        kind: ItemKind::File,
        content: ContentStamp {
            size: 10,
            modified: Timestamp(5),
            changed: Some(Timestamp(6)),
            hash: Some(ContentHash::Full([7; 32])),
        },
    }
}

fn every_operation() -> Vec<Operation> {
    vec![
        Operation::Move {
            from: source("/a/x.pdf"),
            to: "/b/x.pdf".into(),
        },
        Operation::Rename {
            from: source("/a/y.pdf"),
            new_name: "z.pdf".into(),
        },
        Operation::Trash {
            target: source("/a/old.dmg"),
        },
        Operation::CreateDir {
            path: "/a/Images".into(),
        },
        Operation::RemoveEmptyDir {
            path: "/a/empty".into(),
        },
    ]
}

fn every_issue() -> Vec<IssueKind> {
    vec![
        IssueKind::Conflict {
            with: ConflictWith::Existing,
        },
        IssueKind::Conflict {
            with: ConflictWith::Operation { index: 3 },
        },
        IssueKind::Protected {
            role: PathRole::Source,
        },
        IssueKind::InvalidName {
            role: PathRole::Destination,
            name: "CON".into(),
            problem: NameProblem::ReservedName("CON".into()),
            rules: NameRules::Windows,
        },
        IssueKind::Locked {
            app: Some("Word".into()),
        },
        IssueKind::Locked { app: None },
        IssueKind::Placeholder,
        IssueKind::OutsideLocations {
            role: PathRole::Destination,
            why: Outside::Offline,
        },
        IssueKind::NoTrashOnVolume,
        IssueKind::CrossVolumeNotSupported,
        IssueKind::SyncRootNotice {
            provider: "onedrive".into(),
        },
    ]
}

#[test]
fn every_operation_of_the_mvp_exists_with_a_stable_code() {
    let codes: Vec<_> = every_operation()
        .iter()
        .map(|op| op.kind().code())
        .collect();
    assert_eq!(
        codes,
        ["move", "rename", "trash", "create_dir", "remove_empty_dir"]
    );
    assert_eq!(OpKind::ALL.len(), 5);
    for kind in OpKind::ALL {
        assert_eq!(OpKind::from_code(kind.code()), Some(*kind));
    }
}

#[test]
fn operations_say_what_they_take_and_what_they_put() {
    let ops = every_operation();
    let sources: Vec<_> = ops
        .iter()
        .map(|o| o.source().map(|s| s.path().to_owned()))
        .collect();
    assert_eq!(
        sources,
        [
            Some("/a/x.pdf".into()),
            Some("/a/y.pdf".into()),
            Some("/a/old.dmg".into()),
            None,
            None
        ]
    );
    let destinations: Vec<_> = ops.iter().map(Operation::destination).collect();
    assert_eq!(
        destinations,
        [
            Some("/b/x.pdf".into()),
            Some("/a/z.pdf".into()),
            None,
            Some("/a/Images".into()),
            None
        ]
    );
    let vacated: Vec<_> = ops
        .iter()
        .map(|o| o.vacates().map(Path::to_owned))
        .collect();
    assert_eq!(
        vacated,
        [
            Some("/a/x.pdf".into()),
            Some("/a/y.pdf".into()),
            Some("/a/old.dmg".into()),
            None,
            Some("/a/empty".into())
        ]
    );
    // A rename of a path without a folder has no destination.
    let rootless = Operation::Rename {
        from: source("/"),
        new_name: "x".into(),
    };
    assert_eq!(rootless.destination(), None);
}

/// `Path::join` lets a name with a root or a drive replace the folder (`a:b` is drive `a:` on
/// Windows): the destination must stay in the source's folder, so the name rules see it.
#[test]
fn a_rename_lands_in_its_own_folder_whatever_the_name() {
    let folder = Path::new("/a/sub");
    for name in [
        "c:d",
        "/etc/passwd",
        "\\\\server\\share",
        "C:\\x",
        "plain.txt",
    ] {
        let op = Operation::Rename {
            from: source("/a/sub/old.txt"),
            new_name: name.into(),
        };
        let to = op.destination().unwrap();
        assert!(to.starts_with(folder), "{name:?} -> {to:?}");
        assert!(to.as_os_str().len() > folder.as_os_str().len(), "{name:?}");
    }
}

#[test]
fn every_issue_kind_has_a_unique_code_a_severity_and_parameters() {
    let issues: Vec<_> = every_issue()
        .into_iter()
        .map(|k| Issue::new(Some(0), k))
        .collect();
    let mut codes: Vec<_> = issues.iter().map(Issue::code).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), 9, "nine Issue kinds (CONTEXT.md)");
    #[rustfmt::skip]
    let expected = [
        ("conflict", Severity::Blocking), ("conflict", Severity::Blocking),
        ("protected", Severity::Blocking), ("invalid_name", Severity::Blocking),
        ("locked", Severity::Blocking), ("locked", Severity::Blocking),
        ("placeholder", Severity::Warning), ("outside_locations", Severity::Blocking),
        ("no_trash_on_volume", Severity::Blocking), ("cross_volume_not_supported", Severity::Blocking),
        ("sync_root_notice", Severity::Info),
    ];
    for (issue, (code, severity)) in issues.iter().zip(expected) {
        assert_eq!((issue.code(), issue.severity()), (code, severity));
    }
}

#[test]
fn issue_parameters_are_codes_and_values_never_sentences() {
    use IssueParam::{Number, Text};
    let params = |kind| Issue::new(None, kind).params();
    assert_eq!(
        params(IssueKind::InvalidName {
            role: PathRole::Destination,
            name: "a:b".into(),
            problem: NameProblem::IllegalChar(':'),
            rules: NameRules::Windows,
        }),
        [
            ("role", Text("destination".into())),
            ("name", Text("a:b".into())),
            ("reason", Text("illegal_char".into())),
            ("rules", Text("windows".into())),
            ("char", Text(":".into())),
        ]
    );
    assert_eq!(
        params(IssueKind::InvalidName {
            role: PathRole::Destination,
            name: "x".into(),
            problem: NameProblem::TooLong(255),
            rules: NameRules::Linux,
        })
        .last(),
        Some(&("max", Number(255)))
    );
    assert_eq!(
        params(IssueKind::Conflict {
            with: ConflictWith::Operation { index: 4 }
        }),
        [("with", Text("operation".into())), ("index", Number(4))]
    );
    assert_eq!(
        params(IssueKind::Locked {
            app: Some("Word".into())
        }),
        [
            ("known", IssueParam::Bool(true)),
            ("app", Text("Word".into()))
        ]
    );
}

#[test]
fn a_plan_is_plain_json() {
    let plan = Plan::new(
        PlanId("p1".into()),
        PlanKind::Tidy,
        Timestamp(1),
        Timestamp(2),
        every_operation(),
    )
    .with_issues(
        every_issue()
            .into_iter()
            .map(|k| Issue::new(Some(1), k))
            .collect(),
        Timestamp(3),
    );
    let json = serde_json::to_string(&plan).unwrap();
    assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), plan);
    // The wire shape is part of what state.db stores: tagged by `op` and `kind`.
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["operations"][0]["op"], "move");
    assert_eq!(value["operations"][0]["to"], "/b/x.pdf");
    assert_eq!(
        value["operations"][0]["from"]["identity"]["file"],
        (u128::MAX - 1).to_string()
    );
    assert_eq!(value["issues"][0]["kind"], "conflict");
    assert_eq!(value["issues"][0]["operation"], 1);
    assert_eq!(value["kind"], "tidy");
}

#[test]
fn expiry_and_blocking_issues() {
    let plan = Plan::new(
        PlanId("p".into()),
        PlanKind::Manual,
        Timestamp(0),
        Timestamp(100),
        vec![],
    )
    .with_issues(
        vec![
            Issue::new(
                None,
                IssueKind::SyncRootNotice {
                    provider: "dropbox".into(),
                },
            ),
            Issue::new(Some(0), IssueKind::NoTrashOnVolume),
            Issue::new(Some(0), IssueKind::Placeholder),
        ],
        Timestamp(1),
    );
    assert!(!plan.is_expired(Timestamp(99)));
    assert!(plan.is_expired(Timestamp(100)));
    let blocking: Vec<_> = plan.blocking_issues().map(Issue::code).collect();
    assert_eq!(blocking, ["no_trash_on_volume"]);
    assert_eq!(plan.validated_at, Some(Timestamp(1)));
}

#[test]
fn codes_of_the_small_enums_round_trip() {
    fn check<T: Copy + PartialEq + std::fmt::Debug>(
        all: &[T],
        code: fn(T) -> &'static str,
        from: fn(&str) -> Option<T>,
    ) {
        let codes: std::collections::BTreeSet<_> = all.iter().map(|v| code(*v)).collect();
        assert_eq!(codes.len(), all.len(), "duplicate codes");
        for v in all {
            assert_eq!(from(code(*v)), Some(*v));
        }
        assert_eq!(from("nope"), None);
    }
    check(PlanKind::ALL, PlanKind::code, PlanKind::from_code);
    check(PlanStatus::ALL, PlanStatus::code, PlanStatus::from_code);
    check(
        ConflictResolution::ALL,
        ConflictResolution::code,
        ConflictResolution::from_code,
    );
    // Plan kinds are the `batch.source_kind` codes of ARCHITECTURE §6.2.
    let kinds: Vec<_> = PlanKind::ALL.iter().map(|k| k.code()).collect();
    assert_eq!(
        kinds,
        [
            "manual", "cleanup", "rename", "move", "tidy", "rule", "undo", "retry"
        ]
    );
}

#[cfg(unix)]
#[test]
fn a_plan_over_non_utf8_paths_survives_json() {
    use std::os::unix::ffi::OsStrExt;
    let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/mnt/usb/caf\xe9.txt"));
    let plan = Plan::new(
        PlanId("p".into()),
        PlanKind::Move,
        Timestamp(0),
        Timestamp(1),
        vec![Operation::Move {
            from: Source {
                identity: Identity {
                    path: odd.clone(),
                    ..source("/x").identity
                },
                ..source("/x")
            },
            to: odd,
        }],
    );
    let json = serde_json::to_string(&plan).unwrap();
    assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), plan);
}

fn arb_path() -> impl Strategy<Value = PathBuf> {
    "/[a-zA-Z0-9 é._-]{1,12}(/[a-zA-Z0-9 é._-]{1,12}){0,3}".prop_map(PathBuf::from)
}

fn arb_source() -> impl Strategy<Value = Source> {
    (
        arb_path(),
        any::<u128>(),
        prop::bool::ANY,
        0u64..u64::MAX,
        any::<i64>(),
        prop::option::of(any::<i64>()),
        prop::option::of(any::<[u8; 32]>()),
        prop::sample::select(ItemKind::ALL.to_vec()),
    )
        .prop_map(
            |(path, file, has_id, size, mtime, ctime, hash, kind)| Source {
                identity: Identity {
                    volume: VolumeId("vol".into()),
                    file: has_id.then_some(FileId(file)),
                    path,
                },
                kind,
                content: ContentStamp {
                    size,
                    modified: Timestamp(mtime),
                    changed: ctime.map(Timestamp),
                    hash: hash.map(ContentHash::Full),
                },
            },
        )
}

fn arb_operation() -> impl Strategy<Value = Operation> {
    prop_oneof![
        (arb_source(), arb_path()).prop_map(|(from, to)| Operation::Move { from, to }),
        (arb_source(), "[a-zA-Z0-9 é._-]{1,12}")
            .prop_map(|(from, new_name)| Operation::Rename { from, new_name }),
        arb_source().prop_map(|target| Operation::Trash { target }),
        arb_path().prop_map(|path| Operation::CreateDir { path }),
        arb_path().prop_map(|path| Operation::RemoveEmptyDir { path }),
    ]
}

proptest! {
    #[test]
    fn any_plan_round_trips_through_json(
        ops in prop::collection::vec(arb_operation(), 0..8),
        kind in prop::sample::select(PlanKind::ALL.to_vec()),
        times in (any::<i64>(), any::<i64>()),
    ) {
        let issues = every_issue().into_iter().map(|k| Issue::new(Some(0), k)).collect();
        let plan = Plan::new(PlanId("p".into()), kind, Timestamp(times.0), Timestamp(times.1), ops)
            .with_issues(issues, Timestamp(0));
        let json = serde_json::to_string(&plan).unwrap();
        prop_assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), plan);
    }

    #[test]
    fn a_file_id_of_any_size_survives_json(id in any::<u128>()) {
        let json = serde_json::to_string(&FileId(id)).unwrap();
        prop_assert_eq!(serde_json::from_str::<FileId>(&json).unwrap(), FileId(id));
    }
}
