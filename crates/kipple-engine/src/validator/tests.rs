// SPDX-License-Identifier: GPL-3.0-or-later

mod properties;

use std::path::{Path, PathBuf};

use kipple_core::identity::{ContentStamp, FileId, Identity, VolumeId};
use kipple_core::item::ItemKind;
use kipple_core::location::{
    Location, LocationId, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
};
use kipple_core::names::{NameProblem, NameRules};
use kipple_core::plan::{
    ConflictWith, Issue, IssueKind, Operation, Outside, PathRole, Plan, PlanId, PlanKind, Severity,
    Source,
};
use kipple_core::time::Timestamp;
use kipple_platform::fake::FakeVolumes;
use kipple_platform::{Os, ProtectedPaths, SyncProvider, SyncRoot, VolumeInfo};

use super::fake::FakeFacts;
use super::{Existing, validate};

/// A Unix-style absolute path, made absolute on Windows hosts too (`C:/Users/…`).
pub fn p(path: &str) -> PathBuf {
    if cfg!(windows) {
        format!("C:{path}").into()
    } else {
        path.into()
    }
}

pub fn file_id(path: &Path) -> FileId {
    // Stable per spelling, so a file keeps its ID across a rename in the pretend file system.
    FileId(path.to_string_lossy().bytes().fold(7u128, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(u128::from(b))
    }))
}

pub fn src_with(path: &Path, file: Option<FileId>) -> Source {
    Source {
        identity: Identity {
            volume: VolumeId("v".into()),
            file,
            path: path.to_path_buf(),
        },
        kind: ItemKind::File,
        content: ContentStamp {
            size: 1,
            modified: Timestamp(1),
            changed: Some(Timestamp(1)),
            hash: None,
        },
    }
}

pub fn src(path: &str) -> Source {
    let path = p(path);
    let id = file_id(&path);
    src_with(&path, Some(id))
}

pub fn mv(from: &str, to: &str) -> Operation {
    Operation::Move {
        from: src(from),
        to: p(to),
    }
}

pub fn rename(from: &str, new_name: &str) -> Operation {
    Operation::Rename {
        from: src(from),
        new_name: new_name.into(),
    }
}

pub fn trash(path: &str) -> Operation {
    Operation::Trash { target: src(path) }
}

fn caps(trash: TrashSupport, case_sensitive: bool, storage: StorageKind) -> VolumeCaps {
    VolumeCaps {
        trash,
        case_sensitive,
        stable_file_ids: true,
        storage,
    }
}

fn volume(id: &str, mount: &str, fs: &str, caps: VolumeCaps, read_only: bool) -> VolumeInfo {
    VolumeInfo {
        id: VolumeId(id.into()),
        mount_point: p(mount),
        fs_type: fs.into(),
        read_only,
        caps,
    }
}

fn location(id: i64, path: &str, vol: &str, caps: VolumeCaps) -> Location {
    Location {
        id: LocationId(id),
        path: p(path),
        kind: LocationKind::Custom,
        enabled: true,
        volume: VolumeId(vol.into()),
        online: true,
        last_seen_online: None,
        caps,
        in_sync_root: false,
    }
}

/// A Mac with: the APFS data volume (Trash, case-insensitive) holding the Downloads and Desktop
/// Locations; an exFAT stick and an SMB share (neither has a Trash); an ext4 disk
/// (case-sensitive, Trash); and an offline Location on a drive that isn't plugged in.
pub fn mac() -> FakeFacts {
    let apfs = caps(TrashSupport::Yes, false, StorageKind::Ssd);
    let usb = caps(TrashSupport::No, false, StorageKind::Removable);
    let nas = caps(TrashSupport::No, false, StorageKind::Network);
    let ext4 = caps(TrashSupport::Yes, true, StorageKind::Hdd);
    let protected = ProtectedPaths::for_os(
        Os::MacOs,
        &p("/Users/zoe"),
        &p("/"),
        &[p("/Users/zoe/KippleData")],
    );
    let mut facts = FakeFacts::new(Os::MacOs, protected);
    facts.volumes = FakeVolumes {
        volumes: vec![
            volume("data", "/", "apfs", apfs, false),
            volume("usb", "/Volumes/USB", "exfat", usb, false),
            volume("nas", "/Volumes/nas", "smbfs", nas, false),
            volume("ext", "/Volumes/ext", "ext4", ext4, false),
            volume(
                "ro",
                "/Volumes/ReadOnly",
                "apfs",
                caps(TrashSupport::Yes, false, StorageKind::Ssd),
                true,
            ),
        ],
    };
    let mut desktop = location(2, "/Users/zoe/Desktop", "data", apfs);
    desktop.kind = LocationKind::UserFolder(UserFolder::Desktop);
    let mut gone = location(6, "/Volumes/Old/Stuff", "old", usb);
    gone.online = false;
    facts.locations = vec![
        location(1, "/Users/zoe/Downloads", "data", apfs),
        desktop,
        location(3, "/Volumes/USB/Photos", "usb", usb),
        location(4, "/Volumes/nas/Share", "nas", nas),
        location(5, "/Volumes/ext/Data", "ext", ext4),
        location(7, "/Volumes/ReadOnly/Docs", "ro", apfs),
        gone,
    ];
    facts
}

/// Puts a file in the pretend file system.
pub fn exists(facts: &mut FakeFacts, path: &str) {
    let path = p(path);
    let file = Some(file_id(&path));
    facts.entries.insert(path, Existing { file });
}

pub fn issues(facts: &FakeFacts, ops: &[Operation]) -> Vec<Issue> {
    validate(ops, facts)
}

/// `(operation, code)` of every Issue, for compact assertions.
pub fn codes(found: &[Issue]) -> Vec<(Option<usize>, &'static str)> {
    found.iter().map(|i| (i.operation, i.code())).collect()
}

#[test]
fn a_plain_move_inside_a_location_has_no_issues() {
    let facts = mac();
    let found = issues(
        &facts,
        &[mv("/Users/zoe/Downloads/a.pdf", "/Users/zoe/Desktop/a.pdf")],
    );
    assert_eq!(found, []);
}

#[test]
fn sources_and_destinations_must_lie_in_online_locations_or_tokens() {
    let mut facts = mac();
    let outside = |role, why| IssueKind::OutsideLocations { role, why };
    let kind_of = |found: &[Issue]| found.iter().map(|i| i.kind.clone()).collect::<Vec<_>>();

    let found = issues(
        &facts,
        &[mv("/Users/zoe/Documents/a.pdf", "/Users/zoe/Desktop/a.pdf")],
    );
    assert_eq!(
        kind_of(&found),
        [outside(PathRole::Source, Outside::Unmanaged)]
    );

    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Downloads/a.pdf",
            "/Users/zoe/Documents/a.pdf",
        )],
    );
    assert_eq!(
        kind_of(&found),
        [outside(PathRole::Destination, Outside::Unmanaged)]
    );

    // An offline Location is known but not acted on.
    let found = issues(&facts, &[trash("/Volumes/Old/Stuff/a.pdf")]);
    assert!(kind_of(&found).contains(&outside(PathRole::Source, Outside::Offline)));

    // A switched-off Location counts as offline too.
    facts.locations[1].enabled = false;
    let found = issues(
        &facts,
        &[mv("/Users/zoe/Downloads/a.pdf", "/Users/zoe/Desktop/a.pdf")],
    );
    assert_eq!(
        kind_of(&found),
        [outside(PathRole::Destination, Outside::Offline)]
    );
    facts.locations[1].enabled = true;

    // A destination token (a folder picked in a native dialog) makes a destination fine, but
    // never a source.
    facts.destination_roots = vec![p("/Users/zoe/Documents")];
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Downloads/a.pdf",
            "/Users/zoe/Documents/a.pdf",
        )],
    );
    assert_eq!(found, []);
    let found = issues(&facts, &[trash("/Users/zoe/Documents/a.pdf")]);
    assert_eq!(
        kind_of(&found),
        [outside(PathRole::Source, Outside::Unmanaged)]
    );

    // `..` can't climb out of a Location or a token.
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Downloads/a.pdf",
            "/Users/zoe/Documents/../../../etc/x",
        )],
    );
    assert!(codes(&found).contains(&(Some(0), "outside_locations")));
}

#[test]
fn protected_paths_are_never_touched() {
    let facts = mac();
    let protected = |role| IssueKind::Protected { role };
    let kinds = |ops: &[Operation]| {
        issues(&facts, ops)
            .into_iter()
            .map(|i| i.kind)
            .collect::<Vec<_>>()
    };

    // Inside a repository's internals.
    assert_eq!(
        kinds(&[trash("/Users/zoe/Downloads/proj/.git/config")]),
        [protected(PathRole::Source)]
    );
    assert_eq!(
        kinds(&[mv(
            "/Users/zoe/Downloads/a.pdf",
            "/Users/zoe/Downloads/proj/.git/a.pdf"
        )]),
        [protected(PathRole::Destination)]
    );
    // Kipple's own data.
    assert!(
        kinds(&[trash("/Users/zoe/KippleData/state.db")]).contains(&protected(PathRole::Source))
    );
    // The root of a Location, and a folder that holds one.
    assert!(kinds(&[trash("/Users/zoe/Downloads")]).contains(&protected(PathRole::Source)));
    assert!(
        kinds(&[rename("/Users/zoe/Downloads", "Stuff")]).contains(&protected(PathRole::Source))
    );
    assert!(kinds(&[trash("/Users/zoe")]).contains(&protected(PathRole::Source)));
    assert!(
        kinds(&[Operation::RemoveEmptyDir {
            path: p("/Users/zoe/Desktop")
        }])
        .contains(&protected(PathRole::Source))
    );
}

#[test]
fn a_destination_that_exists_is_a_conflict() {
    let mut facts = mac();
    exists(&mut facts, "/Users/zoe/Desktop/Report.pdf");
    let conflict = || IssueKind::Conflict {
        with: ConflictWith::Existing,
    };
    let kinds = |facts: &FakeFacts, ops: &[Operation]| {
        issues(facts, ops)
            .into_iter()
            .map(|i| i.kind)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        kinds(
            &facts,
            &[mv(
                "/Users/zoe/Downloads/a.pdf",
                "/Users/zoe/Desktop/Report.pdf"
            )]
        ),
        [conflict()]
    );
    // APFS ignores case, so `report.pdf` is the same name...
    assert_eq!(
        kinds(
            &facts,
            &[mv(
                "/Users/zoe/Downloads/a.pdf",
                "/Users/zoe/Desktop/report.pdf"
            )]
        ),
        [conflict()]
    );
    // ...and Unicode form.
    exists(&mut facts, "/Users/zoe/Desktop/caf\u{e9}.txt");
    assert_eq!(
        kinds(
            &facts,
            &[mv(
                "/Users/zoe/Downloads/a.txt",
                "/Users/zoe/Desktop/cafe\u{301}.txt"
            )]
        ),
        [conflict()]
    );
    // A rename onto an existing name, and a folder onto an existing entry.
    assert_eq!(
        kinds(&facts, &[rename("/Users/zoe/Desktop/x.pdf", "Report.pdf")]),
        [conflict()]
    );
    assert_eq!(
        kinds(
            &facts,
            &[Operation::CreateDir {
                path: p("/Users/zoe/Desktop/Report.pdf")
            }]
        ),
        [conflict()]
    );
    // Moving onto itself finds the file already there.
    exists(&mut facts, "/Users/zoe/Desktop/self.txt");
    assert_eq!(
        kinds(
            &facts,
            &[mv(
                "/Users/zoe/Desktop/self.txt",
                "/Users/zoe/Desktop/self.txt"
            )]
        ),
        [conflict()]
    );
}

#[test]
fn a_case_sensitive_volume_keeps_names_that_differ_in_case_apart() {
    let mut facts = mac();
    exists(&mut facts, "/Volumes/ext/Data/Report.pdf");
    exists(&mut facts, "/Volumes/ext/Data/caf\u{e9}.txt");
    let found = issues(
        &facts,
        &[mv(
            "/Volumes/ext/Data/a.pdf",
            "/Volumes/ext/Data/report.pdf",
        )],
    );
    assert_eq!(found, []);
    // ext4 doesn't normalise Unicode either, even though this host is a Mac.
    let found = issues(
        &facts,
        &[mv(
            "/Volumes/ext/Data/a.txt",
            "/Volumes/ext/Data/cafe\u{301}.txt",
        )],
    );
    assert_eq!(found, []);
    let found = issues(
        &facts,
        &[mv(
            "/Volumes/ext/Data/a.pdf",
            "/Volumes/ext/Data/Report.pdf",
        )],
    );
    assert_eq!(codes(&found), [(Some(0), "conflict")]);
}

#[test]
fn collisions_inside_the_plan() {
    let mut facts = mac();
    exists(&mut facts, "/Users/zoe/Desktop/taken.txt");
    let d = "/Users/zoe/Desktop";
    let conflict_with = |index| IssueKind::Conflict {
        with: ConflictWith::Operation { index },
    };
    let kinds = |ops: &[Operation]| {
        issues(&facts, ops)
            .into_iter()
            .map(|i| (i.operation, i.kind))
            .collect::<Vec<_>>()
    };

    // Two items to one name (any case).
    assert_eq!(
        kinds(&[
            mv("/Users/zoe/Downloads/a.pdf", &format!("{d}/x.pdf")),
            mv("/Users/zoe/Downloads/b.pdf", &format!("{d}/X.PDF")),
            mv("/Users/zoe/Downloads/c.pdf", &format!("{d}/x.pdf")),
        ]),
        [(Some(1), conflict_with(0)), (Some(2), conflict_with(0))]
    );
    // Two new folders of one name.
    assert_eq!(
        kinds(&[
            Operation::CreateDir {
                path: p(&format!("{d}/Images"))
            },
            Operation::CreateDir {
                path: p(&format!("{d}/images"))
            },
        ]),
        [(Some(1), conflict_with(0))]
    );
    // A name an earlier operation frees is free: the existing file goes to the Trash first.
    assert_eq!(
        kinds(&[
            trash(&format!("{d}/taken.txt")),
            mv("/Users/zoe/Downloads/a.txt", &format!("{d}/taken.txt")),
        ]),
        []
    );
    // In the other order, it is still there when the move runs.
    assert_eq!(
        kinds(&[
            mv("/Users/zoe/Downloads/a.txt", &format!("{d}/taken.txt")),
            trash(&format!("{d}/taken.txt")),
        ]),
        [(
            Some(0),
            IssueKind::Conflict {
                with: ConflictWith::Existing
            }
        )]
    );
    // A folder created by the plan is a place to move into, and a name that is taken after.
    assert_eq!(
        kinds(&[
            Operation::CreateDir {
                path: p(&format!("{d}/Docs"))
            },
            mv("/Users/zoe/Downloads/a.pdf", &format!("{d}/Docs/a.pdf")),
            mv("/Users/zoe/Downloads/b.pdf", &format!("{d}/Docs/a.pdf")),
        ]),
        [(Some(2), conflict_with(1))]
    );
    // An operation that can't run doesn't claim its name: the next one is not blamed on it.
    exists(&mut facts, "/Users/zoe/Desktop/blocker.txt");
    let found = issues(
        &facts,
        &[
            mv("/Users/zoe/Downloads/a.txt", &format!("{d}/blocker.txt")),
            mv("/Users/zoe/Downloads/b.txt", &format!("{d}/blocker.txt")),
        ],
    );
    assert!(found.iter().all(|i| i.kind
        == IssueKind::Conflict {
            with: ConflictWith::Existing
        }));
}

#[test]
fn a_swap_conflicts_because_the_executor_runs_in_order() {
    let mut facts = mac();
    exists(&mut facts, "/Users/zoe/Desktop/a.txt");
    exists(&mut facts, "/Users/zoe/Desktop/b.txt");
    let d = "/Users/zoe/Desktop";
    let found = issues(
        &facts,
        &[
            mv(&format!("{d}/a.txt"), &format!("{d}/b.txt")),
            mv(&format!("{d}/b.txt"), &format!("{d}/a.txt")),
        ],
    );
    // a -> b: b is still there. b -> a: a is still there too, as the first move didn't run.
    assert_eq!(
        codes(&found),
        [(Some(0), "conflict"), (Some(1), "conflict")]
    );
}

/// (host OS, file system of the target, name, the problem expected under that rule set)
type NameCase = (
    Os,
    &'static str,
    &'static str,
    Option<(NameRules, NameProblem)>,
);

#[test]
fn names_are_checked_by_the_rules_of_the_target_not_the_host() {
    use NameProblem::*;
    use NameRules::{MacOs as Mac, Windows};
    let con = || ReservedName("CON".into());
    #[rustfmt::skip]
    let cases: Vec<NameCase> = vec![
        // A Mac writing to APFS: only `:` and `/` are off limits.
        (Os::MacOs, "apfs", "CON", None),
        (Os::MacOs, "apfs", "a:b", Some((Mac, IllegalChar(':')))),
        (Os::MacOs, "apfs", "trailing.", None),
        // A Mac writing to an exFAT stick or an SMB share: the Windows rules.
        (Os::MacOs, "exfat", "CON", Some((Windows, con()))),
        (Os::MacOs, "exfat", "con.txt", Some((Windows, con()))),
        (Os::MacOs, "exfat", "trailing.", Some((Windows, TrailingDot))),
        (Os::MacOs, "exfat", "trailing ", Some((Windows, TrailingSpace))),
        (Os::MacOs, "exfat", "what?", Some((Windows, IllegalChar('?')))),
        (Os::MacOs, "smbfs", "a|b", Some((Windows, IllegalChar('|')))),
        // Linux on ext4: nearly anything goes; on NTFS (ntfs-3g), the Windows rules.
        (Os::Linux, "ext4", "CON", None),
        (Os::Linux, "ext4", "a:b?", None),
        (Os::Linux, "ntfs3", "a:b", Some((Windows, IllegalChar(':')))),
        (Os::Linux, "vfat", "NUL", Some((Windows, ReservedName("NUL".into())))),
        // Windows is always Windows.
        (Os::Windows, "NTFS", "COM1", Some((Windows, ReservedName("COM1".into())))),
        (Os::Windows, "NTFS", "Zoë.txt", None),
    ];
    for (os, fs, name, expected) in cases {
        let mut facts = mac();
        facts.os = os;
        let mount = "/Volumes/target";
        let target = caps(TrashSupport::Yes, os == Os::Linux, StorageKind::Ssd);
        facts
            .volumes
            .volumes
            .push(volume("t", mount, fs, target, false));
        facts
            .locations
            .push(location(9, "/Volumes/target/Data", "t", target));
        let found = issues(&facts, &[rename("/Volumes/target/Data/old.txt", name)]);
        let got: Vec<_> = found
            .iter()
            .map(|i| match &i.kind {
                IssueKind::InvalidName {
                    rules,
                    problem,
                    role,
                    ..
                } => {
                    assert_eq!(*role, PathRole::Destination);
                    Some((*rules, problem.clone()))
                }
                other => panic!("{os:?} {fs} {name:?}: unexpected {other:?}"),
            })
            .collect();
        assert_eq!(
            got,
            expected.into_iter().map(Some).collect::<Vec<_>>(),
            "{os:?} {fs} {name:?}"
        );
    }
}

#[test]
fn a_rename_must_be_nfc_but_a_move_keeps_the_name_it_has() {
    let mut facts = mac();
    let nfd = "cafe\u{301}.txt";
    let found = issues(&facts, &[rename("/Users/zoe/Desktop/a.txt", nfd)]);
    assert_eq!(codes(&found), [(Some(0), "invalid_name")]);
    assert!(matches!(
        &found[0].kind,
        IssueKind::InvalidName {
            problem: NameProblem::NotNormalised,
            ..
        }
    ));
    // Moving an item that already has an NFD name (macOS hands those out) is fine.
    exists(&mut facts, "/Users/zoe/Downloads/dummy");
    let found = issues(
        &facts,
        &[mv(
            &format!("/Users/zoe/Downloads/{nfd}"),
            &format!("/Users/zoe/Desktop/{nfd}"),
        )],
    );
    assert_eq!(found, []);
}

#[test]
fn a_name_or_path_that_is_too_long() {
    let facts = mac();
    let long = "a".repeat(256);
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Downloads/a.txt",
            &format!("/Users/zoe/Desktop/{long}"),
        )],
    );
    assert_eq!(codes(&found), [(Some(0), "invalid_name")]);
    assert!(matches!(
        &found[0].kind,
        IssueKind::InvalidName {
            problem: NameProblem::TooLong(255),
            ..
        }
    ));
    // Each name is fine, the whole path isn't: the stick's Windows rules allow 259 characters.
    let deep = format!(
        "/Volumes/USB/Photos/{}/{}/{}",
        "d".repeat(100),
        "e".repeat(100),
        "f".repeat(50)
    );
    let found = issues(
        &facts,
        &[mv("/Volumes/USB/Photos/a.txt", &format!("{deep}/file.txt"))],
    );
    assert!(
        found.iter().any(|i| matches!(
            &i.kind,
            IssueKind::InvalidName {
                problem: NameProblem::PathTooLong(259),
                ..
            }
        )),
        "{found:?}"
    );
}

#[test]
fn case_only_renames_are_not_collisions() {
    let mut facts = mac();
    exists(&mut facts, "/Users/zoe/Desktop/Foo.txt");
    // APFS: the "existing" `foo.txt` is the file itself.
    let found = issues(&facts, &[rename("/Users/zoe/Desktop/Foo.txt", "foo.txt")]);
    assert_eq!(found, []);
    // The same through a move.
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Desktop/Foo.txt",
            "/Users/zoe/Desktop/FOO.TXT",
        )],
    );
    assert_eq!(found, []);
    // A Unicode-form-only change is the same file as well.
    exists(&mut facts, "/Users/zoe/Desktop/caf\u{e9}.txt");
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Desktop/caf\u{e9}.txt",
            "/Users/zoe/Desktop/cafe\u{301}.txt",
        )],
    );
    assert_eq!(found, []);
    // But a different file under the new case is a real collision.
    exists(&mut facts, "/Users/zoe/Desktop/bar.txt");
    exists(&mut facts, "/Users/zoe/Desktop/Bar.txt");
    let other = Operation::Rename {
        from: src_with(&p("/Users/zoe/Desktop/Bar.txt"), Some(FileId(1))),
        new_name: "bar.txt".into(),
    };
    let found = issues(&facts, &[other]);
    assert_eq!(codes(&found), [(Some(0), "conflict")]);
    // And an exact no-op is not a case-only change.
    let found = issues(&facts, &[rename("/Users/zoe/Desktop/Foo.txt", "Foo.txt")]);
    assert_eq!(codes(&found), [(Some(0), "conflict")]);
}

#[test]
fn a_case_only_rename_on_a_case_sensitive_volume_is_an_ordinary_rename() {
    let mut facts = mac();
    exists(&mut facts, "/Volumes/ext/Data/Foo.txt");
    assert_eq!(
        issues(&facts, &[rename("/Volumes/ext/Data/Foo.txt", "foo.txt")]),
        []
    );
    exists(&mut facts, "/Volumes/ext/Data/foo.txt");
    let found = issues(&facts, &[rename("/Volumes/ext/Data/Foo.txt", "foo.txt")]);
    assert_eq!(codes(&found), [(Some(0), "conflict")]);
}

#[test]
fn a_chain_of_case_renames_follows_the_names() {
    let mut facts = mac();
    exists(&mut facts, "/Users/zoe/Desktop/a.txt");
    // a -> A, then something else takes `a`: A is the first file's now, so `a` collides.
    let found = issues(
        &facts,
        &[
            rename("/Users/zoe/Desktop/a.txt", "A.txt"),
            mv("/Users/zoe/Downloads/n.txt", "/Users/zoe/Desktop/a.txt"),
        ],
    );
    assert_eq!(codes(&found), [(Some(1), "conflict")]);
}

#[test]
fn trash_needs_a_volume_that_has_one() {
    let facts = mac();
    #[rustfmt::skip]
    let cases = [
        ("/Users/zoe/Desktop/a.txt", false, "APFS has a Trash"),
        ("/Volumes/ext/Data/a.txt", false, "so does ext4"),
        ("/Volumes/USB/Photos/a.txt", true, "an exFAT stick has none"),
        ("/Volumes/nas/Share/a.txt", true, "a network share has none"),
        ("/Volumes/ReadOnly/Docs/a.txt", true, "a read-only volume can't take a file"),
    ];
    for (path, blocked, why) in cases {
        let found = issues(&facts, &[trash(path)]);
        let expected: Vec<_> = if blocked {
            vec![(Some(0), "no_trash_on_volume")]
        } else {
            vec![]
        };
        assert_eq!(codes(&found), expected, "{why}");
        if blocked {
            assert_eq!(found[0].severity(), Severity::Blocking);
        }
    }
}

#[test]
fn an_unknown_trash_counts_as_none() {
    let mut facts = mac();
    facts.volumes.volumes[0].caps.trash = TrashSupport::Unknown;
    let found = issues(&facts, &[trash("/Users/zoe/Desktop/a.txt")]);
    assert_eq!(codes(&found), [(Some(0), "no_trash_on_volume")]);
}

#[test]
fn a_volume_nobody_can_name_is_treated_as_the_worst_case() {
    let mut facts = mac();
    facts.volumes.volumes.clear();
    // No Trash, and a move can't be shown to stay on one volume.
    assert_eq!(
        codes(&issues(&facts, &[trash("/Users/zoe/Desktop/a.txt")])),
        [(Some(0), "no_trash_on_volume")]
    );
    assert_eq!(
        codes(&issues(
            &facts,
            &[mv("/Users/zoe/Downloads/a.txt", "/Users/zoe/Desktop/a.txt")]
        )),
        [(Some(0), "cross_volume_not_supported")]
    );
    // The strictest names apply.
    let found = issues(&facts, &[rename("/Users/zoe/Desktop/a.txt", "CON")]);
    assert!(matches!(
        &found[0].kind,
        IssueKind::InvalidName {
            rules: NameRules::Windows,
            ..
        }
    ));
}

#[test]
fn moves_between_volumes_are_refused() {
    let facts = mac();
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Downloads/a.txt",
            "/Volumes/USB/Photos/a.txt",
        )],
    );
    assert_eq!(codes(&found), [(Some(0), "cross_volume_not_supported")]);
    assert_eq!(found[0].severity(), Severity::Blocking);
    // Within one volume, between Locations, is fine.
    let found = issues(
        &facts,
        &[mv("/Users/zoe/Downloads/a.txt", "/Users/zoe/Desktop/a.txt")],
    );
    assert_eq!(found, []);
    // A destination folder the plan creates is on its parent's volume.
    let found = issues(
        &facts,
        &[
            Operation::CreateDir {
                path: p("/Volumes/USB/Photos/New"),
            },
            mv(
                "/Users/zoe/Downloads/a.txt",
                "/Volumes/USB/Photos/New/a.txt",
            ),
        ],
    );
    assert_eq!(codes(&found), [(Some(1), "cross_volume_not_supported")]);
}

#[test]
fn placeholders_are_flagged_not_read() {
    let mut facts = mac();
    facts
        .placeholders
        .insert(p("/Users/zoe/Downloads/cloud.pdf"));
    for op in [
        mv(
            "/Users/zoe/Downloads/cloud.pdf",
            "/Users/zoe/Desktop/cloud.pdf",
        ),
        trash("/Users/zoe/Downloads/cloud.pdf"),
        rename("/Users/zoe/Downloads/cloud.pdf", "c.pdf"),
    ] {
        let found = issues(&facts, &[op]);
        assert_eq!(codes(&found), [(Some(0), "placeholder")]);
        assert_eq!(
            found[0].severity(),
            Severity::Warning,
            "the operation may still run"
        );
    }
}

#[test]
fn a_locked_file_is_reported_with_its_program() {
    let mut facts = mac();
    facts
        .locks
        .insert(p("/Users/zoe/Downloads/a.docx"), Some("Word".into()));
    facts.locks.insert(p("/Users/zoe/Downloads/b.docx"), None);
    let found = issues(
        &facts,
        &[
            trash("/Users/zoe/Downloads/a.docx"),
            trash("/Users/zoe/Downloads/b.docx"),
        ],
    );
    assert_eq!(
        found.iter().map(|i| i.kind.clone()).collect::<Vec<_>>(),
        [
            IssueKind::Locked {
                app: Some("Word".into())
            },
            IssueKind::Locked { app: None }
        ]
    );
}

#[test]
fn a_sync_root_gets_one_notice_per_provider() {
    let mut facts = mac();
    facts.sync_roots = vec![
        SyncRoot {
            path: p("/Users/zoe/Desktop"),
            provider: SyncProvider::ICloudDrive,
        },
        SyncRoot {
            path: p("/Users/zoe/Downloads"),
            provider: SyncProvider::Dropbox,
        },
    ];
    let found = issues(
        &facts,
        &[
            mv("/Users/zoe/Downloads/a.txt", "/Users/zoe/Desktop/a.txt"),
            mv("/Users/zoe/Downloads/b.txt", "/Users/zoe/Desktop/b.txt"),
        ],
    );
    let notices: Vec<_> = found
        .iter()
        .map(|i| (i.operation, i.kind.clone()))
        .collect();
    assert_eq!(
        notices,
        [
            (
                None,
                IssueKind::SyncRootNotice {
                    provider: "dropbox".into()
                }
            ),
            (
                None,
                IssueKind::SyncRootNotice {
                    provider: "icloud_drive".into()
                }
            ),
        ]
    );
    assert!(found.iter().all(|i| i.severity() == Severity::Info));
    // Nothing synced, no notice.
    facts.sync_roots.clear();
    assert_eq!(
        issues(
            &facts,
            &[mv("/Users/zoe/Downloads/a.txt", "/Users/zoe/Desktop/a.txt")]
        ),
        []
    );
}

#[test]
fn create_and_remove_dir() {
    let mut facts = mac();
    let d = "/Users/zoe/Desktop";
    assert_eq!(
        issues(
            &facts,
            &[Operation::CreateDir {
                path: p(&format!("{d}/Images"))
            }]
        ),
        []
    );
    assert_eq!(
        issues(
            &facts,
            &[Operation::RemoveEmptyDir {
                path: p(&format!("{d}/Old"))
            }]
        ),
        []
    );
    exists(&mut facts, "/Users/zoe/Desktop/Images");
    assert_eq!(
        codes(&issues(
            &facts,
            &[Operation::CreateDir {
                path: p(&format!("{d}/Images"))
            }]
        )),
        [(Some(0), "conflict")]
    );
    // Names are checked for a new folder too.
    let found = issues(
        &facts,
        &[Operation::CreateDir {
            path: p(&format!("{d}/a:b")),
        }],
    );
    assert_eq!(codes(&found), [(Some(0), "invalid_name")]);
    // Protected and outside places refuse both.
    assert_eq!(
        codes(&issues(
            &facts,
            &[Operation::CreateDir {
                path: p("/Users/zoe/KippleData/x")
            }]
        )),
        [(Some(0), "outside_locations"), (Some(0), "protected")]
    );
    assert_eq!(
        codes(&issues(
            &facts,
            &[Operation::RemoveEmptyDir {
                path: p("/Users/zoe/Documents/x")
            }]
        )),
        [(Some(0), "outside_locations")]
    );
    // A folder that the plan empties and removes frees its name.
    exists(&mut facts, "/Users/zoe/Desktop/Old");
    let found = issues(
        &facts,
        &[
            Operation::RemoveEmptyDir {
                path: p(&format!("{d}/Old")),
            },
            Operation::CreateDir {
                path: p(&format!("{d}/Old")),
            },
        ],
    );
    assert_eq!(found, []);
}

#[test]
fn issues_of_one_operation_come_in_a_fixed_order_with_the_plan_wide_notices_last() {
    let mut facts = mac();
    facts.placeholders.insert(p("/Users/zoe/Downloads/a.txt"));
    facts.sync_roots = vec![SyncRoot {
        path: p("/Users/zoe/Downloads"),
        provider: SyncProvider::OneDrive,
    }];
    exists(&mut facts, "/Users/zoe/Downloads/CON");
    let found = issues(
        &facts,
        &[
            rename("/Users/zoe/Downloads/a.txt", "con"),
            trash("/Volumes/USB/Photos/x"),
        ],
    );
    assert_eq!(
        codes(&found),
        [
            (Some(0), "placeholder"),
            (Some(0), "conflict"),
            (Some(1), "no_trash_on_volume"),
            (None, "sync_root_notice")
        ]
    );
}

#[test]
fn revalidating_replaces_the_issues_and_stamps_the_time() {
    let facts = mac();
    let plan = Plan::new(
        PlanId("p".into()),
        PlanKind::Manual,
        Timestamp(0),
        Timestamp(10),
        vec![trash("/Volumes/USB/Photos/x.txt")],
    )
    .with_issues(
        vec![Issue::new(Some(0), IssueKind::Placeholder)],
        Timestamp(1),
    );
    let plan = super::revalidate(plan, &facts, Timestamp(5));
    assert_eq!(codes(&plan.issues), [(Some(0), "no_trash_on_volume")]);
    assert_eq!(plan.validated_at, Some(Timestamp(5)));
}

#[test]
fn an_empty_plan_has_no_issues() {
    assert_eq!(issues(&mac(), &[]), []);
}

// -- review fixes ----------------------------------------------------------------------------

/// A Windows machine: NTFS data volume, one Location, `C:\Windows`-style protection.
fn windows() -> FakeFacts {
    let ntfs = caps(TrashSupport::Yes, false, StorageKind::Ssd);
    let protected = ProtectedPaths::for_os(Os::Windows, &p("/Users/zoe"), &p("/"), &[]);
    let mut facts = FakeFacts::new(Os::Windows, protected);
    facts.volumes = FakeVolumes {
        volumes: vec![volume("c", "/", "NTFS", ntfs, false)],
    };
    facts.locations = vec![location(1, "/", "c", ntfs)];
    facts
}

fn kinds(found: &[Issue]) -> Vec<IssueKind> {
    found.iter().map(|i| i.kind.clone()).collect()
}

#[test]
fn a_source_with_a_windows_trick_in_its_name_cannot_slip_past_protection() {
    let facts = windows();
    for path in [
        "/Windows./x.dll",
        "/Windows /x.dll",
        "/Windows/x.dll:stream",
        "/Windows./System32",
    ] {
        let found = issues(&facts, &[trash(path)]);
        assert!(
            found.iter().any(|i| matches!(
                i.kind,
                IssueKind::Protected {
                    role: PathRole::Source
                }
            )),
            "{path}: {found:?}"
        );
    }
    // The trick is also named: a trailing dot is no name this volume holds.
    let found = issues(&facts, &[trash("/Users/zoe/Windows.")]);
    assert!(kinds(&found).iter().any(|k| matches!(
        k,
        IssueKind::InvalidName {
            role: PathRole::Source,
            problem: NameProblem::TrailingDot,
            ..
        }
    )));
    // An ordinary file is still fine.
    assert_eq!(issues(&facts, &[trash("/Users/zoe/notes.txt")]), []);
}

#[test]
fn a_link_inside_a_location_that_leads_into_a_protected_place_is_refused() {
    let mut facts = mac();
    facts.links.insert(
        p("/Users/zoe/Downloads/shortcut"),
        p("/Users/zoe/Downloads/proj/.git"),
    );
    let found = issues(&facts, &[trash("/Users/zoe/Downloads/shortcut/config")]);
    assert!(
        kinds(&found).contains(&IssueKind::Protected {
            role: PathRole::Source
        }),
        "{found:?}"
    );
    // And one leading out of every Location is outside.
    facts
        .links
        .insert(p("/Users/zoe/Desktop/out"), p("/Users/zoe/Documents"));
    let found = issues(&facts, &[trash("/Users/zoe/Desktop/out/a.txt")]);
    assert!(codes(&found).contains(&(Some(0), "outside_locations")));
    let found = issues(
        &facts,
        &[mv(
            "/Users/zoe/Downloads/a.txt",
            "/Users/zoe/Desktop/out/a.txt",
        )],
    );
    assert!(kinds(&found).contains(&IssueKind::OutsideLocations {
        role: PathRole::Destination,
        why: Outside::Unmanaged
    }));
    // The final name is the link itself: moving the link is fine, it is not followed.
    let found = issues(
        &facts,
        &[mv("/Users/zoe/Desktop/out", "/Users/zoe/Downloads/out")],
    );
    assert_eq!(found, []);
}

#[test]
fn a_path_that_cannot_be_resolved_is_refused() {
    let mut facts = mac();
    facts.unresolvable.insert(p("/Users/zoe/Downloads"));
    let unresolved = |role| IssueKind::OutsideLocations {
        role,
        why: Outside::Unresolvable,
    };
    let found = issues(&facts, &[trash("/Users/zoe/Downloads/a.txt")]);
    assert_eq!(kinds(&found), [unresolved(PathRole::Source)]);
    let found = issues(
        &facts,
        &[mv("/Users/zoe/Desktop/a.txt", "/Users/zoe/Downloads/a.txt")],
    );
    assert_eq!(kinds(&found), [unresolved(PathRole::Destination)]);
}

#[test]
fn windows_short_names_count_as_unresolved_unless_resolved_away() {
    let mut facts = windows();
    let found = issues(&facts, &[trash("/PROGRA~1/app/x.dll")]);
    assert!(kinds(&found).contains(&IssueKind::OutsideLocations {
        role: PathRole::Source,
        why: Outside::Unresolvable
    }));
    // Resolved to the long name, it is judged as that: protected.
    facts.links.insert(p("/PROGRA~1"), p("/Program Files"));
    let found = issues(&facts, &[trash("/PROGRA~1/app/x.dll")]);
    assert!(
        kinds(&found).contains(&IssueKind::Protected {
            role: PathRole::Source
        }),
        "{found:?}"
    );
    // A tilde on a Mac is just a character.
    assert_eq!(
        issues(
            &mac(),
            &[mv(
                "/Users/zoe/Downloads/PROGRA~1",
                "/Users/zoe/Desktop/PROGRA~1"
            )]
        ),
        []
    );
}

#[test]
fn a_volume_nobody_can_name_compares_containment_with_case() {
    let mut facts = mac();
    facts.volumes.volumes.clear();
    // Known case-insensitive Location, unknown volume: `/USERS/ZOE/...` is not "inside".
    let found = issues(&facts, &[rename("/USERS/ZOE/DESKTOP/a.txt", "b.txt")]);
    assert!(
        codes(&found).contains(&(Some(0), "outside_locations")),
        "{found:?}"
    );
    // The exact spelling is inside.
    let found = issues(&facts, &[rename("/Users/zoe/Desktop/a.txt", "b.txt")]);
    assert!(!codes(&found).contains(&(Some(0), "outside_locations")));
    // Collisions still fold case there (the cautious side).
    let found = issues(
        &facts,
        &[
            rename("/Users/zoe/Desktop/a", "X"),
            rename("/Users/zoe/Desktop/b", "x"),
        ],
    );
    assert!(kinds(&found).contains(&IssueKind::Conflict {
        with: ConflictWith::Operation { index: 0 }
    }));
}

#[test]
fn volume_facts_are_asked_once_per_folder() {
    let facts = mac();
    let ops: Vec<_> = (0..200)
        .map(|i| {
            mv(
                &format!("/Users/zoe/Downloads/f{i}.txt"),
                &format!("/Users/zoe/Desktop/f{i}.txt"),
            )
        })
        .collect();
    assert_eq!(issues(&facts, &ops), []);
    assert!(
        facts.volume_lookups.get() <= 4,
        "{} lookups",
        facts.volume_lookups.get()
    );
}
