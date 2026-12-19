// SPDX-License-Identifier: GPL-3.0-or-later
//! K-4.6 on real macOS volumes: APFS, Mac OS Extended, ExFAT and FAT32 disk images, the way
//! spike S1 ran them. Each is attached like an external drive, so its Trash is
//! `<volume>/.Trashes/<uid>`. Covers `supports`, trash, the no-overwrite restore (ExFAT goes
//! through the `NSFileManager` fallback) and a read-only image.
//!
//! Ignored by default: it needs `hdiutil` and takes a few seconds per image. CI runs it in the
//! `trash-images` job: `cargo test -p kipple-platform --test trash_images -- --ignored`.

#![cfg(target_os = "macos")]
#![allow(clippy::disallowed_methods)] // fixtures on throwaway images

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kipple_platform::{
    FileOps, NativeFileOps, NativeTrash, NativeVolumes, Trash, TrashError, TrashLocation, Volumes,
};

/// An attached disk image, detached on drop.
struct Image {
    mount: PathBuf,
    _dir: tempfile::TempDir,
}

fn hdiutil(args: &[&str]) {
    let status = Command::new("/usr/bin/hdiutil")
        .args(args)
        .status()
        .expect("hdiutil");
    assert!(status.success(), "hdiutil {args:?}");
}

impl Image {
    fn attach(fs: &str, read_only: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = kipple_platform::canonical(dir.path()).unwrap();
        let (dmg, mount) = (root.join("test.dmg"), root.join("mnt"));
        std::fs::create_dir(&mount).unwrap();
        let (dmg_s, mount_s) = (dmg.to_str().unwrap(), mount.to_str().unwrap());
        hdiutil(&[
            "create", "-quiet", "-size", "64m", "-fs", fs, "-volname", "KIPPLE", "-ov", dmg_s,
        ]);
        let mut attach = vec!["attach", "-quiet", "-nobrowse", "-mountpoint", mount_s];
        if read_only {
            attach.push("-readonly");
        }
        attach.push(dmg_s);
        hdiutil(&attach);
        Self { mount, _dir: dir }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet", "-force"])
            .arg(&self.mount)
            .status();
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap())
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

/// What must hold on every writable file system.
fn writable_volume_contract(fs_name: &str) {
    let image = Image::attach(fs_name, false);
    let trash = NativeTrash::new(home());
    let volume = NativeVolumes::new(home()).volume_of(&image.mount).unwrap();
    assert!(
        trash.supports(&volume),
        "{fs_name}: an external drive has a Trash: {volume:?}"
    );

    let path = image.mount.join("report.txt");
    fs::write(&path, "first").unwrap();
    let before = NativeFileOps.stat(&path).unwrap().file_id;
    let first = trash.trash(&path).expect("trashed").expect("a location");
    let TrashLocation::Path { path: in_trash } = &first else {
        panic!("{first:?}")
    };
    // S1 a, b: on the drive's own Trash, and still the same file.
    assert!(
        in_trash.starts_with(&image.mount),
        "{fs_name}: {in_trash:?}"
    );
    assert!(in_trash.to_string_lossy().contains(".Trashes"), "{fs_name}");
    assert_eq!(
        NativeFileOps.stat(in_trash).unwrap().file_id,
        before,
        "{fs_name}"
    );
    assert!(!path.exists());

    // S1 c: the same name again gets another name in the Trash.
    fs::write(&path, "second").unwrap();
    let second = trash.trash(&path).unwrap().expect("a location");
    assert_ne!(first, second, "{fs_name}");

    // S1 d, e: restore, and refuse to replace.
    trash.restore(&second, &path).expect("restore");
    assert_eq!(text(&path), "second", "{fs_name}");
    assert!(
        matches!(trash.restore(&first, &path), Err(TrashError::Exists)),
        "{fs_name}: a restore never replaces"
    );
    assert_eq!(text(&path), "second", "{fs_name}");
    let alternative = image.mount.join("report (restored).txt");
    trash
        .restore(&first, &alternative)
        .expect("restore to a free name");
    assert_eq!(text(&alternative), "first", "{fs_name}");

    // S1 f: a folder comes back whole (FAT and ExFAT add `._` files, so count by name).
    let folder = image.mount.join("Holiday photos");
    fs::create_dir(&folder).unwrap();
    for n in 1..=3 {
        fs::write(folder.join(format!("IMG_{n}.jpg")), "x").unwrap();
    }
    let location = trash.trash(&folder).unwrap().expect("a location");
    trash.restore(&location, &folder).unwrap();
    for n in 1..=3 {
        assert!(folder.join(format!("IMG_{n}.jpg")).exists(), "{fs_name}");
    }

    // S1 h: after the Trash was emptied, a clean "gone".
    let doomed = image.mount.join("gone.txt");
    fs::write(&doomed, "bye").unwrap();
    let location = trash.trash(&doomed).unwrap().expect("a location");
    let TrashLocation::Path { path: item } = &location else {
        unreachable!()
    };
    fs::remove_file(item).unwrap();
    assert!(
        matches!(
            trash.restore(&location, &doomed),
            Err(TrashError::GoneFromTrash)
        ),
        "{fs_name}"
    );
}

#[test]
#[ignore = "needs hdiutil; runs in the CI trash-images job"]
fn apfs_image() {
    writable_volume_contract("APFS");
}

#[test]
#[ignore = "needs hdiutil; runs in the CI trash-images job"]
fn mac_os_extended_image() {
    writable_volume_contract("HFS+J");
}

#[test]
#[ignore = "needs hdiutil; runs in the CI trash-images job"]
fn exfat_image_restores_through_the_nsfilemanager_fallback() {
    writable_volume_contract("ExFAT");
}

#[test]
#[ignore = "needs hdiutil; runs in the CI trash-images job"]
fn fat32_image() {
    writable_volume_contract("MS-DOS FAT32");
}

#[test]
#[ignore = "needs hdiutil; runs in the CI trash-images job"]
fn a_read_only_image_has_no_trash_and_is_never_trashed_on() {
    let image = Image::attach("APFS", true);
    let trash = NativeTrash::new(home());
    let volume = NativeVolumes::new(home()).volume_of(&image.mount).unwrap();
    assert!(volume.read_only);
    assert!(!trash.supports(&volume), "S9: read-only means no Trash");
    assert!(matches!(
        trash.trash(&image.mount.join("anything")),
        Err(TrashError::NotFound | TrashError::NoTrash)
    ));
}

/// The no-overwrite move itself, per file system (ADR-0002 §9): ExFAT is where `RENAME_EXCL`
/// answers `ENOTSUP`.
#[test]
#[ignore = "needs hdiutil; runs in the CI trash-images job"]
fn the_no_overwrite_move_holds_on_every_file_system() {
    for fs_name in ["APFS", "HFS+J", "ExFAT", "MS-DOS FAT32"] {
        let image = Image::attach(fs_name, false);
        let (a, b) = (image.mount.join("a.txt"), image.mount.join("b.txt"));
        fs::write(&a, "new").unwrap();
        NativeFileOps.rename_no_replace(&a, &b).expect(fs_name);
        assert_eq!(text(&b), "new", "{fs_name}");
        fs::write(&a, "other").unwrap();
        let error = NativeFileOps.rename_no_replace(&a, &b).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists, "{fs_name}");
        assert_eq!(
            (text(&a), text(&b)),
            ("other".into(), "new".into()),
            "{fs_name}"
        );
    }
}
