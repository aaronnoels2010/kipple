// SPDX-License-Identifier: GPL-3.0-or-later
//! The Trash port contract (K-4.6), against the real adapter of the OS the tests run on. CI runs
//! it on macOS, Windows and Ubuntu. It really trashes and restores a few temp files: nothing is
//! left in the Trash afterwards.

#![allow(clippy::disallowed_methods)] // fixtures in a temp dir

use std::fs;
use std::path::{Path, PathBuf};

use kipple_platform::{
    FileOps, NativeFileOps, NativeTrash, NativeVolumes, Trash, TrashError, TrashUsage, Volumes,
};

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .expect("a home folder")
        .into()
}

/// A folder to work in, on the volume the system temp folder is on, with canonical paths.
fn work_dir() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let path = kipple_platform::canonical(tmp.path()).unwrap();
    (tmp, path)
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn the_temp_volume_has_a_trash() {
    let (_keep, dir) = work_dir();
    let volume = NativeVolumes::new(home()).volume_of(&dir).unwrap();
    let trash = NativeTrash::new(home());
    assert!(
        trash.supports(&volume),
        "S9: a local, writable system volume has a Trash: {volume:?}"
    );
}

#[test]
fn a_file_goes_to_the_trash_and_comes_back_without_replacing_anything() {
    let (_keep, dir) = work_dir();
    let trash = NativeTrash::new(home());
    let path = dir.join("kipple-trash-contract.txt");
    fs::write(&path, "first").unwrap();
    let before = NativeFileOps.stat(&path).unwrap().file_id;

    let location = trash
        .trash(&path)
        .expect("trashed")
        .expect("the adapter says where it went");
    assert!(!path.exists(), "gone from its place");
    // Where it can be looked at, the item is the same file (S1, scenario b).
    if cfg!(target_os = "macos") {
        let kipple_platform::TrashLocation::Path { path: in_trash } = &location else {
            panic!("{location:?}")
        };
        assert_eq!(NativeFileOps.stat(in_trash).unwrap().file_id, before);
    }

    // Something took its place meanwhile: the restore refuses and leaves it alone.
    fs::write(&path, "second").unwrap();
    assert!(
        matches!(trash.restore(&location, &path), Err(TrashError::Exists)),
        "a restore never replaces"
    );
    assert_eq!(text(&path), "second");

    fs::remove_file(&path).unwrap();
    trash.restore(&location, &path).expect("restored");
    assert_eq!(text(&path), "first");
}

#[test]
fn a_folder_goes_to_the_trash_and_comes_back_whole() {
    let (_keep, dir) = work_dir();
    let trash = NativeTrash::new(home());
    let folder = dir.join("kipple-trash-folder");
    fs::create_dir(&folder).unwrap();
    for n in 1..=3 {
        fs::write(folder.join(format!("{n}.txt")), n.to_string()).unwrap();
    }
    let location = trash.trash(&folder).unwrap().expect("a location");
    assert!(!folder.exists());
    trash.restore(&location, &folder).unwrap();
    assert_eq!(text(&folder.join("2.txt")), "2");
}

#[test]
fn the_same_name_trashed_twice_is_two_items() {
    let (_keep, dir) = work_dir();
    let trash = NativeTrash::new(home());
    let path = dir.join("kipple-trash-twice.txt");
    fs::write(&path, "one").unwrap();
    let first = trash.trash(&path).unwrap().expect("location");
    fs::write(&path, "two").unwrap();
    let second = trash.trash(&path).unwrap().expect("location");
    assert_ne!(first, second);
    // Windows restores to the original place only, so one after the other.
    trash.restore(&second, &path).unwrap();
    assert_eq!(text(&path), "two");
    fs::remove_file(&path).unwrap();
    trash.restore(&first, &path).unwrap();
    assert_eq!(text(&path), "one");
}

#[test]
fn trashing_something_that_is_not_there_is_not_found() {
    let (_keep, dir) = work_dir();
    let trash = NativeTrash::new(home());
    assert!(matches!(
        trash.trash(&dir.join("never-existed.txt")),
        Err(TrashError::NotFound)
    ));
}

#[test]
fn usage_is_reported_or_unavailable() {
    let (_keep, dir) = work_dir();
    let trash = NativeTrash::new(home());
    let path = dir.join("kipple-trash-usage.txt");
    fs::write(&path, "12345678").unwrap();
    let location = trash.trash(&path).unwrap().expect("location");
    // macOS without Full Disk Access can't list ~/.Trash: Unavailable is the honest answer.
    match trash.usage().expect("usage") {
        TrashUsage::Available { bytes, items } => {
            assert!(items >= 1 && bytes >= 8, "{items} items, {bytes} bytes");
        }
        TrashUsage::Unavailable => {
            assert_eq!(
                std::env::consts::OS,
                "macos",
                "only macOS hides its Trash size"
            )
        }
    }
    trash.restore(&location, &path).unwrap();
}

/// A name that isn't Unicode must reach the system as it is: a lossy string would trash (or
/// miss) some other file.
#[cfg(unix)]
#[test]
fn a_name_that_is_not_unicode_is_trashed_and_restored_as_it_is() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let (_keep, dir) = work_dir();
    // macOS file systems insist on valid UTF-8 names; Linux ones don't.
    if cfg!(target_os = "macos") {
        return;
    }
    let trash = NativeTrash::new(home());
    let path = dir.join(OsString::from_vec(b"kipple-\xff\xfe.txt".to_vec()));
    fs::write(&path, "odd").unwrap();
    let location = trash.trash(&path).expect("trashed");
    assert!(!path.exists());
    if let Some(location) = location {
        trash.restore(&location, &path).expect("restored");
        assert_eq!(text(&path), "odd");
    }
}
