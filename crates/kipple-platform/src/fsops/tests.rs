// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::disallowed_methods)] // fixtures in a temp dir

use std::fs;
use std::io::ErrorKind;

use super::*;
use crate::EntryKind;

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn a_move_goes_through_and_keeps_the_file_id() {
    let tmp = dir();
    let (from, to) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
    fs::write(&from, "one").unwrap();
    let before = NativeFileOps.stat(&from).unwrap().file_id;
    NativeFileOps.rename_no_replace(&from, &to).unwrap();
    assert!(!from.exists());
    assert_eq!(text(&to), "one");
    assert_eq!(NativeFileOps.stat(&to).unwrap().file_id, before);
}

#[test]
fn a_move_never_replaces_an_existing_file() {
    let tmp = dir();
    let (from, to) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
    fs::write(&from, "new").unwrap();
    fs::write(&to, "old").unwrap();
    let error = NativeFileOps.rename_no_replace(&from, &to).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!((text(&from), text(&to)), ("new".into(), "old".into()));
}

#[test]
fn a_folder_is_moved_and_never_replaces_a_folder() {
    let tmp = dir();
    let (from, to) = (tmp.path().join("a"), tmp.path().join("b"));
    fs::create_dir(&from).unwrap();
    fs::write(from.join("x"), "x").unwrap();
    NativeFileOps.rename_no_replace(&from, &to).unwrap();
    assert_eq!(text(&to.join("x")), "x");
    fs::create_dir(&from).unwrap();
    let error = NativeFileOps.rename_no_replace(&from, &to).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert!(from.is_dir() && to.join("x").exists());
}

#[test]
fn a_dangling_link_at_the_target_counts_as_existing() {
    let tmp = dir();
    let (from, to) = (tmp.path().join("a.txt"), tmp.path().join("link"));
    fs::write(&from, "new").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("nowhere", &to).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file("nowhere", &to).unwrap();
    let error = NativeFileOps.rename_no_replace(&from, &to).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert!(from.exists());
}

#[test]
fn a_missing_source_is_not_found() {
    let tmp = dir();
    let error = NativeFileOps
        .rename_no_replace(&tmp.path().join("nope"), &tmp.path().join("b"))
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[test]
fn the_fallback_for_file_systems_without_a_native_call_never_replaces_either() {
    let tmp = dir();
    let (a, b, c) = (
        tmp.path().join("a"),
        tmp.path().join("b"),
        tmp.path().join("c"),
    );
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();
    // A file: hard link then unlink.
    assert_eq!(
        rename_no_replace_fallback(&a, &b).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!((text(&a), text(&b)), ("a".into(), "b".into()));
    rename_no_replace_fallback(&a, &c).unwrap();
    assert!(!a.exists());
    assert_eq!(text(&c), "a");
    // A folder: the checked rename.
    let (d, e) = (tmp.path().join("d"), tmp.path().join("e"));
    fs::create_dir(&d).unwrap();
    fs::create_dir(&e).unwrap();
    assert_eq!(
        rename_no_replace_fallback(&d, &e).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    fs::remove_dir(&e).unwrap();
    rename_no_replace_fallback(&d, &e).unwrap();
    assert!(e.is_dir() && !d.exists());
}

#[test]
fn create_dir_fails_on_something_that_exists() {
    let tmp = dir();
    let new = tmp.path().join("new");
    NativeFileOps.create_dir(&new).unwrap();
    assert_eq!(
        NativeFileOps.create_dir(&new).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    // Its parent must exist: no implicit `create_dir_all`.
    assert!(
        NativeFileOps
            .create_dir(&tmp.path().join("x").join("y"))
            .is_err()
    );
}

#[test]
fn only_an_empty_folder_is_removed() {
    let tmp = dir();
    let folder = tmp.path().join("f");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("x"), "x").unwrap();
    assert!(NativeFileOps.remove_empty_dir(&folder).is_err());
    assert!(folder.join("x").exists());
    fs::remove_file(folder.join("x")).unwrap();
    NativeFileOps.remove_empty_dir(&folder).unwrap();
    assert!(!folder.exists());
}

#[test]
fn permanent_removal_takes_a_folder_with_all_in_it_and_never_follows_a_link() {
    let tmp = dir();
    let (file, folder, target) = (
        tmp.path().join("f"),
        tmp.path().join("d"),
        tmp.path().join("target"),
    );
    fs::write(&file, "x").unwrap();
    fs::create_dir_all(folder.join("inner")).unwrap();
    fs::write(folder.join("inner").join("y"), "y").unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), "k").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, folder.join("inner").join("link")).unwrap();
    NativeFileOps.remove_permanently(&file, &|_| false).unwrap();
    // Something deep inside must stay: nothing at all is removed.
    let keep = |p: &Path| p.ends_with("inner/y");
    let refused = NativeFileOps
        .remove_permanently(&folder, &keep)
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
    assert!(folder.join("inner").join("y").exists());
    NativeFileOps
        .remove_permanently(&folder, &|_| false)
        .unwrap();
    assert!(!file.exists() && !folder.exists());
    #[cfg(unix)]
    {
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        NativeFileOps.remove_permanently(&link, &|_| false).unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        // An empty folder that is itself another drive.
        let empty = tmp.path().join("drive");
        fs::create_dir(&empty).unwrap();
        let volume = volume_of(&fs::metadata(&empty).unwrap());
        assert!(check_tree(&empty, volume, &|_| false).is_ok());
        assert!(check_tree(&empty, volume + 1, &|_| false).is_err());
    }
    assert!(target.join("keep").exists());
}

#[test]
fn stat_reports_kind_size_times_and_identity() {
    let tmp = dir();
    let file = tmp.path().join("a.txt");
    fs::write(&file, "four").unwrap();
    let entry = NativeFileOps.stat(&file).unwrap();
    assert_eq!(entry.kind, EntryKind::File);
    assert_eq!(entry.size, 4);
    assert!(entry.file_id.is_some());
    assert!(entry.changed.is_some());
    assert_eq!(entry.name, "a.txt");
    assert_eq!(NativeFileOps.stat(tmp.path()).unwrap().kind, EntryKind::Dir);
    assert_eq!(
        NativeFileOps
            .stat(&tmp.path().join("gone"))
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
}

#[cfg(unix)]
#[test]
fn stat_reports_a_link_and_does_not_follow_it() {
    let tmp = dir();
    let (target, link) = (tmp.path().join("t"), tmp.path().join("l"));
    fs::write(&target, "x").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(NativeFileOps.stat(&link).unwrap().kind, EntryKind::Symlink);
}

#[test]
fn a_rename_changes_the_ctime_but_not_the_file_id() {
    // K-2.1: the executor compares undo against the stamp taken after each operation.
    let tmp = dir();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    fs::write(&a, "x").unwrap();
    let before = NativeFileOps.stat(&a).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    NativeFileOps.rename_no_replace(&a, &b).unwrap();
    let after = NativeFileOps.stat(&b).unwrap();
    assert_eq!(before.file_id, after.file_id);
    assert_eq!(before.modified, after.modified);
    assert_eq!(before.size, after.size);
}

#[test]
fn a_folder_can_be_synced_and_a_missing_one_says_so() {
    let tmp = dir();
    NativeFileOps.sync_dir(tmp.path()).unwrap();
    if cfg!(unix) {
        let gone = tmp.path().join("gone");
        assert_eq!(
            NativeFileOps.sync_dir(&gone).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }
}

#[test]
fn dots_are_resolved_in_the_text_like_win32_does() {
    use std::path::{Path, PathBuf};
    let clean = |p: &str| super::without_dots(Path::new(p));
    assert_eq!(
        clean("/r/real/../real/f.txt"),
        PathBuf::from("/r/real/f.txt")
    );
    assert_eq!(clean("/r/./a/./b"), PathBuf::from("/r/a/b"));
    assert_eq!(clean("/../a"), PathBuf::from("/a"));
    assert_eq!(clean("/a/b/../../.."), PathBuf::from("/"));
    assert_eq!(clean("a/../../b"), PathBuf::from("../b"));
}
