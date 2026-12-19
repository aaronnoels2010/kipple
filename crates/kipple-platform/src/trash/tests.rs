// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::disallowed_methods)] // fixtures in a temp dir

use std::fs;

use kipple_core::location::{StorageKind, TrashSupport, VolumeCaps};

use super::*;
use crate::fake::FakeVolumes;
use crate::fsops::{FileOps, NativeFileOps};

fn caps(trash: TrashSupport, storage: StorageKind) -> VolumeCaps {
    VolumeCaps {
        trash,
        case_sensitive: true,
        stable_file_ids: true,
        storage,
    }
}

struct Rig {
    tmp: tempfile::TempDir,
    trash: FakeTrash,
}

impl Rig {
    /// A volume mounted at the temp folder, with the given capabilities.
    fn new(os: Os, trash: TrashSupport, storage: StorageKind, read_only: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let mut volumes =
            FakeVolumes::single("vol", tmp.path().to_path_buf(), caps(trash, storage));
        volumes.volumes[0].read_only = read_only;
        let trash = FakeTrash::in_dir(tmp.path().join(".fake-trash"), Arc::new(volumes), os);
        Self { tmp, trash }
    }

    fn local() -> Self {
        Self::new(Os::current(), TrashSupport::Yes, StorageKind::Ssd, false)
    }

    fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.tmp.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn windows_network_paths_are_told_from_the_text() {
    for network in [
        r"\\nas\share\a.txt",
        r"\\NAS\share",
        r"\\?\UNC\nas\share\a.txt",
        r"\\?\unc\nas\share\a.txt",
        r"\\.\PhysicalDrive0",
        r"\\?\Volume{1234}\a.txt",
        "//nas/share/a.txt",
    ] {
        assert!(is_windows_network_path(Path::new(network)), "{network}");
    }
    for local in [
        r"C:\Users\zoe\a.txt",
        r"\\?\C:\Users\zoe\a.txt",
        r"\\?\d:\x",
        r"D:\",
        "/home/zoe/a.txt",
        "relative\\a.txt",
        "",
    ] {
        assert!(!is_windows_network_path(Path::new(local)), "{local}");
    }
}

#[test]
fn trash_is_never_called_on_a_windows_network_path() {
    // S9: on a Windows share the recycle call deletes for good and reports success. Whatever the
    // volumes port says, a UNC path never reaches the backend.
    let rig = Rig::new(Os::Windows, TrashSupport::Yes, StorageKind::Ssd, false);
    for path in [r"\\nas\share\a.txt", r"\\?\UNC\nas\share\a.txt", r"\\.\X"] {
        assert!(matches!(
            rig.trash.trash(Path::new(path)),
            Err(TrashError::NoTrash)
        ));
    }
    assert!(rig.trash.backend().trashed().is_empty());
}

#[test]
fn trash_is_never_called_on_a_network_volume() {
    // A mapped drive letter (`S:`) is a network volume without a UNC path.
    let rig = Rig::new(Os::Windows, TrashSupport::Yes, StorageKind::Network, false);
    let path = rig.file("a.txt", "x");
    assert!(matches!(rig.trash.trash(&path), Err(TrashError::NoTrash)));
    assert!(path.exists(), "nothing was touched");
    assert!(rig.trash.backend().trashed().is_empty());
}

#[test]
fn trash_is_never_called_where_the_volume_says_no_trash_or_cannot_say() {
    for (support, storage, read_only) in [
        (TrashSupport::No, StorageKind::Ssd, false),
        // Unknown counts as no: guessing "yes" is unsafe (S9).
        (TrashSupport::Unknown, StorageKind::Ssd, false),
        (TrashSupport::Yes, StorageKind::Ssd, true),
        (TrashSupport::Yes, StorageKind::Network, false),
        (TrashSupport::No, StorageKind::Removable, false),
    ] {
        let rig = Rig::new(Os::current(), support, storage, read_only);
        let path = rig.file("a.txt", "x");
        assert!(
            matches!(rig.trash.trash(&path), Err(TrashError::NoTrash)),
            "{support:?} {storage:?} read_only={read_only}"
        );
        assert!(path.exists());
        assert!(rig.trash.backend().trashed().is_empty());
    }
}

#[test]
fn a_path_whose_volume_cannot_be_told_is_not_trashed() {
    let rig = Rig::local();
    let elsewhere = std::env::temp_dir().join("kipple-not-on-the-fake-volume.txt");
    assert!(matches!(
        rig.trash.trash(&elsewhere),
        Err(TrashError::NoTrash) | Err(TrashError::NotFound)
    ));
    assert!(rig.trash.backend().trashed().is_empty());
}

#[test]
fn supports_follows_the_volume() {
    let rig = Rig::local();
    let volume = |trash, storage, read_only| {
        let mut v = FakeVolumes::single("v", rig.tmp.path().to_path_buf(), caps(trash, storage))
            .volumes
            .remove(0);
        v.read_only = read_only;
        v
    };
    assert!(
        rig.trash
            .supports(&volume(TrashSupport::Yes, StorageKind::Ssd, false))
    );
    assert!(
        !rig.trash
            .supports(&volume(TrashSupport::No, StorageKind::Ssd, false))
    );
    assert!(
        !rig.trash
            .supports(&volume(TrashSupport::Unknown, StorageKind::Ssd, false))
    );
    assert!(
        !rig.trash
            .supports(&volume(TrashSupport::Yes, StorageKind::Ssd, true))
    );
    assert!(
        !rig.trash
            .supports(&volume(TrashSupport::Yes, StorageKind::Network, false))
    );
}

#[test]
fn trashing_a_missing_file_is_not_found() {
    let rig = Rig::local();
    let gone = rig.tmp.path().join("gone.txt");
    assert!(matches!(rig.trash.trash(&gone), Err(TrashError::NotFound)));
}

#[test]
fn a_trashed_file_is_where_the_location_says_and_is_the_same_file() {
    let rig = Rig::local();
    let path = rig.file("report.txt", "first");
    let before = NativeFileOps.stat(&path).unwrap().file_id;
    let location = rig.trash.trash(&path).unwrap().expect("a location");
    assert!(!path.exists());
    let TrashLocation::Path { path: in_trash } = &location else {
        panic!("{location:?}")
    };
    assert_eq!(text(in_trash), "first");
    assert_eq!(NativeFileOps.stat(in_trash).unwrap().file_id, before);
}

#[test]
fn the_same_name_trashed_twice_gets_two_locations() {
    let rig = Rig::local();
    let first = rig.trash.trash(&rig.file("report.txt", "1")).unwrap();
    let second = rig.trash.trash(&rig.file("report.txt", "2")).unwrap();
    assert_ne!(first, second);
}

#[test]
fn a_restore_puts_the_file_back() {
    let rig = Rig::local();
    let path = rig.file("report.txt", "first");
    let location = rig.trash.trash(&path).unwrap().unwrap();
    rig.trash.restore(&location, &path).unwrap();
    assert_eq!(text(&path), "first");
}

#[test]
fn a_restore_never_replaces_what_is_at_the_target() {
    let rig = Rig::local();
    let path = rig.file("report.txt", "first");
    let location = rig.trash.trash(&path).unwrap().unwrap();
    rig.file("report.txt", "second");
    assert!(matches!(
        rig.trash.restore(&location, &path),
        Err(TrashError::Exists)
    ));
    assert_eq!(text(&path), "second");
    // Still in the Trash: it can go to another name.
    let other = rig.tmp.path().join("report (restored).txt");
    rig.trash.restore(&location, &other).unwrap();
    assert_eq!(text(&other), "first");
}

#[test]
fn a_restore_after_the_trash_was_emptied_is_a_clean_gone() {
    let rig = Rig::local();
    let path = rig.file("report.txt", "first");
    let location = rig.trash.trash(&path).unwrap().unwrap();
    let TrashLocation::Path { path: in_trash } = &location else {
        unreachable!()
    };
    fs::remove_file(in_trash).unwrap();
    assert!(matches!(
        rig.trash.restore(&location, &path),
        Err(TrashError::GoneFromTrash)
    ));
}

#[test]
fn a_folder_goes_to_the_trash_and_comes_back_whole() {
    let rig = Rig::local();
    let folder = rig.tmp.path().join("Holiday");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.jpg"), "a").unwrap();
    let location = rig.trash.trash(&folder).unwrap().unwrap();
    assert!(!folder.exists());
    rig.trash.restore(&location, &folder).unwrap();
    assert_eq!(text(&folder.join("a.jpg")), "a");
}

#[test]
fn a_trash_that_cannot_say_where_reports_no_location() {
    let rig = Rig::local();
    rig.trash.backend().forget_next_location();
    let path = rig.file("report.txt", "x");
    assert_eq!(rig.trash.trash(&path).unwrap(), None);
    assert!(!path.exists(), "it did go to the Trash");
}

#[test]
fn usage_counts_what_is_in_the_trash() {
    let rig = Rig::local();
    assert_eq!(
        rig.trash.usage().unwrap(),
        TrashUsage::Available { bytes: 0, items: 0 }
    );
    rig.trash.trash(&rig.file("a", "12345")).unwrap();
    rig.trash.trash(&rig.file("b", "123")).unwrap();
    assert_eq!(
        rig.trash.usage().unwrap(),
        TrashUsage::Available { bytes: 8, items: 2 }
    );
}

#[test]
fn a_location_round_trips_through_json() {
    for location in [
        TrashLocation::Path {
            path: PathBuf::from("/Users/zoe/.Trash/report.txt 16-17-29-376.txt"),
        },
        TrashLocation::Id {
            id: r"C:\$Recycle.Bin\S-1-5\$RABC.txt".into(),
        },
    ] {
        let json = serde_json::to_string(&location).unwrap();
        assert_eq!(
            serde_json::from_str::<TrashLocation>(&json).unwrap(),
            location
        );
    }
    let path = TrashLocation::Path { path: "/a".into() };
    assert_eq!(
        serde_json::to_string(&path).unwrap(),
        r#"{"type":"path","path":"/a"}"#
    );
}

#[test]
fn io_errors_map_to_trash_errors() {
    use std::io::{Error, ErrorKind};
    assert!(matches!(
        Error::from(ErrorKind::NotFound).into(),
        TrashError::NotFound
    ));
    assert!(matches!(
        Error::from(ErrorKind::AlreadyExists).into(),
        TrashError::Exists
    ));
    assert!(matches!(
        Error::from(ErrorKind::PermissionDenied).into(),
        TrashError::PermissionDenied
    ));
    assert!(matches!(Error::other("x").into(), TrashError::Io(_)));
}

#[test]
fn a_multibyte_character_at_the_prefix_length_does_not_panic() {
    // `\\?\UNC\` is 8 bytes; "ééééé" puts a character boundary off it.
    for text in ["ééééé", "é:\\x", "\\é", "ab\u{1F600}cd"] {
        assert!(!is_windows_network_path(Path::new(text)), "{text}");
    }
}
