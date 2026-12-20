// SPDX-License-Identifier: GPL-3.0-or-later
//! Port contract tests (ADR-0005): the same checks against the in-memory fakes and against the
//! real adapter of the OS the tests run on. CI runs them on macOS, Windows and Ubuntu.

use std::path::{Path, PathBuf};

use kipple_core::detect::InstalledApp;
use kipple_core::enrichment::{LastUsedSignal, LastUsedSource};
use kipple_core::identity::VolumeId;
use kipple_core::location::{StorageKind, TrashSupport, VolumeCaps};
use kipple_platform::fake::{
    FakeDownloadOrigins, FakeInstalledApps, FakeLastUsed, FakePermissions, FakePlaceholders,
    FakeScreenshots, FakeSyncRoots, FakeVolumes,
};
use kipple_platform::{
    DownloadOrigins, InstalledApps, LastUsed, NativeDownloadOrigins, NativeInstalledApps,
    NativeLastUsed, NativePermissions, NativePlaceholders, NativeScreenshots, NativeSyncRoots,
    NativeVolumes, PermissionStatus, Permissions, Placeholders, PortError, Screenshots,
    SyncProvider, SyncRoot, SyncRoots, VolumeInfo, Volumes, sync_root_of,
};

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .expect("a home folder")
        .into()
}

/// What every `Volumes` must do, for an existing folder `dir` with a file inside it.
fn volumes_contract(volumes: &dyn Volumes, dir: &Path, file: &Path) -> VolumeInfo {
    let volume = volumes
        .volume_of(dir)
        .unwrap_or_else(|e| panic!("volume_of({}): {e}", dir.display()));
    assert!(!volume.id.0.is_empty(), "an ID");
    // macOS firmlinks (`/Users`, `/private/var`) put paths outside their volume's mount point.
    assert!(
        volume.mount_point.is_dir()
            && (cfg!(target_os = "macos")
                || kipple_core::paths::is_within(
                    &volume.mount_point,
                    dir,
                    volume.caps.case_sensitive
                )),
        "{} is mounted at {}",
        dir.display(),
        volume.mount_point.display()
    );
    let again = volumes.volume_of(file).expect("the file's volume");
    assert_eq!(
        (again.id.clone(), again.mount_point.clone()),
        (volume.id.clone(), volume.mount_point.clone()),
        "same volume"
    );
    assert_eq!(
        volumes.volume_of(dir).unwrap().id,
        volume.id,
        "the ID is stable"
    );
    if volume.caps.storage == StorageKind::Network || volume.read_only {
        assert!(
            !volume.caps.can_trash(),
            "network and read-only volumes never claim a Trash (S9)"
        );
    }
    volume
}

fn temp_with_file() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    // Canonical: on macOS the temp folder is reached through the /var → /private/var symlink.
    let path = std::fs::canonicalize(dir.path()).unwrap();
    let file = path.join("a.txt");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::write(&file, "x").unwrap();
    (dir, path, file)
}

#[test]
fn native_volumes_meet_the_contract() {
    let (_keep, dir, file) = temp_with_file();
    let native = NativeVolumes::new(home());
    let temp = volumes_contract(&native, &dir, &file);
    eprintln!("temp: {temp:?}");
    let home = std::fs::canonicalize(home()).unwrap();
    let home_volume = native.volume_of(&home).expect("the home volume");
    eprintln!("home: {home_volume:?}");
    // The user's own (local, writable) home volume: a known Trash on Windows and Linux; macOS
    // stays "unknown" until the Trash port checks it (K-4.6).
    assert!(!home_volume.read_only && home_volume.caps.storage != StorageKind::Network);
    // Linux knows the home Trash; macOS and Windows stay "unknown" until the Trash port checks
    // the volume (K-4.6). Never "no" for the home volume.
    let expected = if cfg!(target_os = "linux") {
        TrashSupport::Yes
    } else {
        TrashSupport::Unknown
    };
    assert_eq!(home_volume.caps.trash, expected);
    if cfg!(any(target_os = "macos", windows)) {
        assert!(
            !home_volume.caps.case_sensitive,
            "macOS and Windows default to case-insensitive"
        );
    }
}

#[test]
fn fake_volumes_meet_the_contract() {
    let (_keep, dir, file) = temp_with_file();
    let caps = VolumeCaps {
        trash: TrashSupport::Yes,
        case_sensitive: true,
        stable_file_ids: true,
        storage: StorageKind::Ssd,
    };
    let root = dir.ancestors().last().unwrap().to_path_buf();
    let fake = FakeVolumes {
        volumes: vec![
            VolumeInfo {
                id: VolumeId("root".into()),
                mount_point: root,
                fs_type: "fakefs".into(),
                read_only: false,
                caps,
            },
            VolumeInfo {
                id: VolumeId("temp".into()),
                mount_point: dir.clone(),
                fs_type: "fakefs".into(),
                read_only: false,
                caps,
            },
        ],
    };
    assert_eq!(
        volumes_contract(&fake, &dir, &file).id,
        VolumeId("temp".into()),
        "the longest mount point wins"
    );
}

/// What every `Placeholders` must do: a normal local file is never a placeholder.
fn placeholders_contract(placeholders: &dyn Placeholders, local_file: &Path) {
    match placeholders.is_placeholder(local_file) {
        Ok(is) => assert!(!is, "a file just written locally has its content"),
        Err(PortError::Unsupported) => {}
        Err(e) => panic!("is_placeholder: {e}"),
    }
}

/// What every `SyncRoots` must do: real, absolute folders, each listed once.
fn sync_roots_contract(sync_roots: &dyn SyncRoots) -> Option<Vec<SyncRoot>> {
    match sync_roots.sync_roots() {
        Ok(roots) => {
            for root in &roots {
                assert!(root.path.is_absolute() && root.path.is_dir(), "{root:?}");
            }
            let mut paths: Vec<_> = roots.iter().map(|r| &r.path).collect();
            paths.dedup();
            assert_eq!(paths.len(), roots.len(), "no duplicates");
            Some(roots)
        }
        Err(PortError::Unsupported) => None,
        Err(e) => panic!("sync_roots: {e}"),
    }
}

#[test]
fn native_placeholders_and_sync_roots_meet_the_contract() {
    let (_keep, _dir, file) = temp_with_file();
    placeholders_contract(&NativePlaceholders, &file);
    let roots = sync_roots_contract(&NativeSyncRoots::new(home()));
    eprintln!("sync roots: {roots:?}");
    // Linux has neither; macOS and Windows always answer (possibly with none).
    assert_eq!(roots.is_none(), cfg!(target_os = "linux"));
    assert_eq!(
        matches!(
            NativePlaceholders.is_placeholder(&file),
            Err(PortError::Unsupported)
        ),
        cfg!(target_os = "linux")
    );
}

#[test]
fn fake_placeholders_and_sync_roots_meet_the_contract() {
    let (_keep, dir, file) = temp_with_file();
    let placeholders = FakePlaceholders {
        placeholders: Some(Default::default()),
    };
    placeholders_contract(&placeholders, &file);
    let fake = FakeSyncRoots {
        roots: Some(vec![SyncRoot {
            path: dir.clone(),
            provider: SyncProvider::OneDrive,
        }]),
    };
    assert_eq!(sync_roots_contract(&fake).unwrap().len(), 1);
}

#[test]
fn sync_root_of_finds_the_containing_root() {
    let roots = [
        SyncRoot {
            path: PathBuf::from("/Users/zoe/Library/CloudStorage/OneDrive-Personal"),
            provider: SyncProvider::OneDrive,
        },
        SyncRoot {
            path: PathBuf::from("/Users/zoe/Library/Mobile Documents/com~apple~CloudDocs"),
            provider: SyncProvider::ICloudDrive,
        },
    ];
    let inside = Path::new("/Users/zoe/Library/CloudStorage/OneDrive-Personal/Docs/a.pdf");
    if cfg!(windows) {
        return; // the table uses Unix paths, which aren't absolute on Windows
    }
    assert_eq!(
        sync_root_of(inside, &roots, false).map(|r| &r.provider),
        Some(&SyncProvider::OneDrive)
    );
    assert_eq!(
        sync_root_of(Path::new("/Users/zoe/Downloads/a.pdf"), &roots, false),
        None
    );
}

#[test]
fn unsupported_fakes_say_so() {
    assert!(matches!(
        FakePlaceholders::default().is_placeholder(Path::new("/x")),
        Err(PortError::Unsupported)
    ));
    assert!(matches!(
        FakeSyncRoots::default().sync_roots(),
        Err(PortError::Unsupported)
    ));
    assert!(matches!(
        FakeDownloadOrigins::default().origin_of(Path::new("/x")),
        Err(PortError::Unsupported)
    ));
    assert!(matches!(
        FakeScreenshots::default().is_screenshot(Path::new("/x")),
        Err(PortError::Unsupported)
    ));
    assert!(matches!(
        FakeLastUsed::default().last_used_under(Path::new("/x")),
        Err(PortError::Unsupported)
    ));
}

/// What every `LastUsed` must do for a folder `dir` that holds a file only just written: that
/// file has no signal, whatever the OS keeps, and every answer lies under the folder asked.
fn last_used_contract(last_used: &dyn LastUsed, dir: &Path, local_file: &Path) {
    match last_used.last_used_under(dir) {
        Ok(found) => {
            assert!(
                found.iter().all(|(path, _)| path.starts_with(dir)),
                "only files under the folder asked"
            );
            assert!(
                found.iter().all(|(path, _)| path != local_file),
                "a file never opened has no signal"
            );
        }
        Err(PortError::Unsupported) => {}
        Err(e) => panic!("last_used_under: {e}"),
    }
    // A folder nobody knows is no failure either.
    match last_used.last_used_under(&dir.join("missing")) {
        Ok(found) => assert!(found.is_empty()),
        Err(PortError::Unsupported) => {}
        Err(e) => panic!("last_used_under(missing): {e}"),
    }
}

#[test]
fn native_last_used_meets_the_contract() {
    let (_keep, dir, file) = temp_with_file();
    last_used_contract(&NativeLastUsed::new(home()), &dir, &file);
}

#[test]
fn fake_last_used_meets_the_contract_and_answers_by_folder() {
    let (_keep, dir, file) = temp_with_file();
    let signal = |secs, source| LastUsedSignal {
        at: kipple_core::time::Timestamp::from_secs(secs),
        source,
    };
    let opened = dir.join("opened.pdf");
    let elsewhere = PathBuf::from("/somewhere/else.pdf");
    let fake = FakeLastUsed {
        signals: Some(vec![
            (opened.clone(), signal(5, LastUsedSource::Xbel)),
            (opened.clone(), signal(9, LastUsedSource::KdeRecent)),
            (elsewhere, signal(7, LastUsedSource::Xbel)),
        ]),
    };
    last_used_contract(&fake, &dir, &file);
    let found = fake.last_used_under(&dir).unwrap();
    assert_eq!(
        found.len(),
        2,
        "both signals of the file, none of the other"
    );
    assert!(found.iter().all(|(path, _)| *path == opened));
}

/// What every `DownloadOrigins` must do: a file written locally was downloaded from nowhere.
fn download_origins_contract(origins: &dyn DownloadOrigins, local_file: &Path) {
    match origins.origin_of(local_file) {
        Ok(origin) => assert_eq!(origin, None, "a file just written locally has no origin"),
        Err(PortError::Unsupported) => {}
        Err(e) => panic!("origin_of: {e}"),
    }
}

/// What every `Screenshots` must do: a text file just written in a temp folder isn't one.
fn screenshots_contract(screenshots: &dyn Screenshots, local_file: &Path) {
    match screenshots.is_screenshot(local_file) {
        Ok(is) => assert!(!is, "a text file in a temp folder is no screenshot"),
        Err(PortError::Unsupported) => {}
        Err(e) => panic!("is_screenshot: {e}"),
    }
}

#[test]
fn native_download_origins_and_screenshots_meet_the_contract() {
    let (_keep, dir, file) = temp_with_file();
    download_origins_contract(&NativeDownloadOrigins, &file);
    screenshots_contract(&NativeScreenshots::new(home()), &file);
    assert!(
        NativeDownloadOrigins
            .origin_of(&dir.join("missing.txt"))
            .is_err(),
        "a missing file is an error, not a file without an origin"
    );
}

#[test]
fn fake_download_origins_and_screenshots_meet_the_contract() {
    let (_keep, dir, file) = temp_with_file();
    let downloaded = dir.join("setup.exe");
    let origins = FakeDownloadOrigins {
        origins: Some([(downloaded.clone(), "https://example.com/setup.exe".into())].into()),
    };
    download_origins_contract(&origins, &file);
    assert_eq!(
        origins.origin_of(&downloaded).unwrap().as_deref(),
        Some("https://example.com/setup.exe")
    );
    let shot = dir.join("shot.png");
    let screenshots = FakeScreenshots {
        screenshots: Some([shot.clone()].into()),
    };
    screenshots_contract(&screenshots, &file);
    assert!(screenshots.is_screenshot(&shot).unwrap());
}

/// Sets the extended attribute `name` of `path` (a test fixture; Kipple never writes them).
#[cfg(unix)]
fn set_xattr(path: &Path, name: &str, value: &[u8]) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let name = CString::new(name).unwrap();
    // SAFETY: NUL-terminated path and name; `value` is valid for `value.len()` bytes.
    #[cfg(target_os = "macos")]
    let status = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    // SAFETY: as above.
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
fn bplist(value: plist::Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    value.to_writer_binary(&mut bytes).unwrap();
    bytes
}

#[cfg(target_os = "macos")]
#[test]
fn macos_reads_where_a_file_was_downloaded_from() {
    let (_keep, dir, file) = temp_with_file();
    // What Safari and Chrome write: the download URL, then the page that linked to it.
    let where_froms = plist::Value::Array(vec![
        "https://example.com/files/report.pdf".into(),
        "https://example.com/downloads".into(),
    ]);
    set_xattr(
        &file,
        "com.apple.metadata:kMDItemWhereFroms",
        &bplist(where_froms),
    )
    .unwrap();
    assert_eq!(
        NativeDownloadOrigins.origin_of(&file).unwrap().as_deref(),
        Some("https://example.com/files/report.pdf")
    );

    let link = dir.join("link.txt");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert_eq!(
        NativeDownloadOrigins.origin_of(&link).unwrap(),
        None,
        "a link has no origin of its own: it isn't followed"
    );

    let garbage = dir.join("garbage.txt");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::write(&garbage, "x").unwrap();
    set_xattr(
        &garbage,
        "com.apple.metadata:kMDItemWhereFroms",
        b"not a plist",
    )
    .unwrap();
    assert_eq!(
        NativeDownloadOrigins.origin_of(&garbage).unwrap(),
        None,
        "an unreadable record is no record"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_screenshots_are_what_the_screenshot_tool_tagged() {
    let (_keep, dir, file) = temp_with_file();
    let shot = dir.join("Schermafbeelding 2026-10-21 om 10.20.30.png");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::write(&shot, "png").unwrap();
    let screenshots = NativeScreenshots::new(home());
    assert!(
        !screenshots.is_screenshot(&shot).unwrap(),
        "the name alone doesn't make it one"
    );
    // What `screencapture` and the Screenshot app write on every capture.
    let tagged = bplist(plist::Value::Boolean(true));
    assert!(tagged.starts_with(b"bplist00\x09"));
    set_xattr(&shot, "com.apple.metadata:kMDItemIsScreenCapture", &tagged).unwrap();
    assert!(screenshots.is_screenshot(&shot).unwrap());
    set_xattr(
        &file,
        "com.apple.metadata:kMDItemIsScreenCapture",
        &bplist(plist::Value::Boolean(false)),
    )
    .unwrap();
    assert!(!screenshots.is_screenshot(&file).unwrap());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_reads_the_origin_browsers_record() {
    let (_keep, dir, file) = temp_with_file();
    let url = "https://example.com/files/report.pdf";
    match set_xattr(&file, "user.xdg.origin.url", url.as_bytes()) {
        Ok(()) => {}
        // Some filesystems keep no user attributes: then there's nothing to read either.
        Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => {
            eprintln!("skipped: {} keeps no user xattrs", dir.display());
            return;
        }
        Err(e) => panic!("setxattr: {e}"),
    }
    assert_eq!(
        NativeDownloadOrigins.origin_of(&file).unwrap().as_deref(),
        Some(url)
    );
    let link = dir.join("link.txt");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert_eq!(
        NativeDownloadOrigins.origin_of(&link).unwrap(),
        None,
        "a link has no origin of its own: it isn't followed"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_screenshots_by_name_wherever_they_are() {
    let (_keep, dir, _file) = temp_with_file();
    let screenshots = NativeScreenshots::new(home());
    for name in [
        "Screenshot From 2026-10-21 10-20-30.png",
        "Schermafdruk van 2026-10-21 10-20-30.png",
        "Screenshot_20261021_102030.png",
    ] {
        assert!(
            screenshots.is_screenshot(&dir.join(name)).unwrap(),
            "{name}"
        );
    }
    assert!(!screenshots.is_screenshot(&dir.join("holiday.png")).unwrap());
    let pictures = home().join("Pictures/Screenshots/holiday.png");
    assert!(
        screenshots.is_screenshot(&pictures).unwrap(),
        "whatever it is called in ~/Pictures/Screenshots"
    );
}

#[cfg(windows)]
#[test]
fn windows_reads_the_zone_identifier_stream() {
    let (_keep, _dir, file) = temp_with_file();
    let mut stream = file.clone().into_os_string();
    stream.push(":Zone.Identifier");
    // What Edge and Chrome write next to a download.
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::write(
        &stream,
        "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.com/downloads\r\nHostUrl=https://example.com/files/report.pdf\r\n",
    )
    .unwrap();
    assert_eq!(
        NativeDownloadOrigins.origin_of(&file).unwrap().as_deref(),
        Some("https://example.com/files/report.pdf")
    );
}

#[cfg(windows)]
#[test]
fn windows_reads_origins_of_files_deeper_than_260_characters() {
    let dir = tempfile::tempdir().unwrap();
    let mut deep = kipple_platform::canonical(dir.path()).unwrap();
    while deep.as_os_str().len() < 300 {
        deep.push("a-folder-with-a-long-name");
    }
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::create_dir_all(&deep).unwrap();
    let file = deep.join("x.txt");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::write(&file, "x").unwrap();
    assert_eq!(NativeDownloadOrigins.origin_of(&file).unwrap(), None);
}

#[cfg(windows)]
#[test]
fn windows_screenshots_are_what_is_in_the_screenshots_folder() {
    let screenshots = NativeScreenshots::new(home());
    // Where the known folder is unless it was moved (CI machines don't move it).
    let folder = kipple_platform::canonical(&home())
        .unwrap()
        .join(r"Pictures\Screenshots");
    assert!(
        screenshots
            .is_screenshot(&folder.join("Screenshot 2026-10-21 102030.png"))
            .unwrap()
    );
    // Windows compares names case-insensitively.
    let shouting = PathBuf::from(folder.to_string_lossy().to_uppercase()).join("x.png");
    assert!(screenshots.is_screenshot(&shouting).unwrap());
    assert!(
        !screenshots
            .is_screenshot(&home().join("Screenshot 2026-10-21 102030.png"))
            .unwrap()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_spotlight_answers_for_a_folder_with_sane_dates() {
    // Applications Spotlight knows are the likeliest to have been used. A CI machine may have
    // used none, or have Spotlight off: then there's nothing to check, and no error either.
    let found = NativeLastUsed::new(home())
        .last_used_under(Path::new("/Applications"))
        .unwrap();
    let now = kipple_core::time::Timestamp::from_system_time(std::time::SystemTime::now());
    let since_2000 = kipple_core::time::Timestamp::from_secs(946_684_800);
    for (path, signal) in &found {
        assert!(path.starts_with("/Applications"), "{}", path.display());
        assert_eq!(signal.source, LastUsedSource::Spotlight);
        assert!(signal.at > since_2000, "{}", path.display());
        assert!(
            signal.at.0 <= now.0 + 86_400_000_000_000,
            "{}",
            path.display()
        );
    }
    eprintln!("spotlight: {} signals under /Applications", found.len());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_reads_xbel_and_kde_lists() {
    let (_keep, dir, _file) = temp_with_file();
    let data = dir.join("data");
    let docs = dir.join("docs");
    #[allow(clippy::disallowed_methods)] // test fixture
    {
        std::fs::create_dir_all(data.join("RecentDocuments")).unwrap();
        std::fs::create_dir_all(&docs).unwrap();
        let uri = |name: &str| format!("file://{}/{}", docs.display(), name.replace(' ', "%20"));
        std::fs::write(
            data.join("recently-used.xbel"),
            format!(
                r#"<?xml version="1.0"?><xbel version="1.0">
<bookmark href="{}" modified="2026-10-02T09:00:00Z" visited="2026-10-21T10:20:30Z"/>
<bookmark href="file:///elsewhere/other.pdf" visited="2026-10-21T10:20:30Z"/>
</xbel>"#,
                uri("my report.pdf")
            ),
        )
        .unwrap();
        std::fs::write(
            data.join("RecentDocuments/report.desktop"),
            format!("[Desktop Entry]\nName=report\nURL={}\n", uri("kde.txt")),
        )
        .unwrap();
        std::fs::write(data.join("RecentDocuments/notes.txt"), "not a shortcut").unwrap();
    }
    let found = NativeLastUsed::in_data_dir(&data)
        .last_used_under(&docs)
        .unwrap();
    let by_source = |source| {
        found
            .iter()
            .filter(|(_, s)| s.source == source)
            .collect::<Vec<_>>()
    };
    let xbel = by_source(LastUsedSource::Xbel);
    assert_eq!(xbel.len(), 1, "{found:?}");
    assert_eq!(xbel[0].0, docs.join("my report.pdf"));
    assert_eq!(
        xbel[0].1.at,
        kipple_core::time::Timestamp::from_rfc3339("2026-10-21T10:20:30Z").unwrap()
    );
    let kde = by_source(LastUsedSource::KdeRecent);
    assert_eq!(kde.len(), 1, "{found:?}");
    assert_eq!(kde[0].0, docs.join("kde.txt"));
    // The shortcut's own file time: just written.
    let now = kipple_core::time::Timestamp::from_system_time(std::time::SystemTime::now());
    assert!((now.0 - kde[0].1.at.0).abs() < 600_000_000_000);
    // Without the lists, nothing: no error.
    let none = NativeLastUsed::in_data_dir(&dir.join("no-such-dir"));
    assert!(none.last_used_under(&docs).unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn windows_reads_the_target_of_a_recent_shortcut() {
    let (_keep, dir, file) = temp_with_file();
    let recent = dir.join("Recent");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::create_dir_all(&recent).unwrap();
    // A shortcut made the way Windows makes them.
    let lnk = recent.join("a.txt.lnk");
    let script = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath = '{}'; $s.Save()",
        // Single-quoted in PowerShell: an apostrophe in the path is doubled.
        lnk.display().to_string().replace('\'', "''"),
        // The plain `C:\…` form, as Explorer writes it: canonicalize gives `\\?\C:\…`, for which
        // the Shell may save no LinkInfo block (the part the reader takes the path from).
        file.display()
            .to_string()
            .trim_start_matches(r"\\?\")
            .replace('\'', "''")
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .expect("powershell");
    assert!(status.success() && lnk.exists());
    // Junk named like a shortcut, and a file that isn't one.
    #[allow(clippy::disallowed_methods)] // test fixture
    {
        std::fs::write(recent.join("broken.lnk"), b"not a shortcut").unwrap();
        std::fs::write(recent.join("notes.txt"), "x").unwrap();
    }
    let last_used = NativeLastUsed::in_recent_dir(recent);
    let found = last_used.last_used_under(&dir).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1.source, LastUsedSource::RecentItems);
    // Kipple's canonical form, as every port hands paths out: without `\\?\`.
    let expected = kipple_platform::canonical(&file).unwrap();
    assert!(
        found[0]
            .0
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy()),
        "{:?} is {}",
        found[0].0,
        expected.display()
    );
    assert!(
        last_used
            .last_used_under(&dir.join("sub"))
            .unwrap()
            .is_empty()
    );
}

/// What every `InstalledApps` must do: one entry per ID, each with an ID and a name.
fn installed_apps_contract(port: &dyn InstalledApps) -> Vec<InstalledApp> {
    let apps = port.installed_apps().expect("the list");
    let mut ids: Vec<_> = apps.iter().map(|a| a.id.as_str()).collect();
    ids.sort_unstable();
    let before = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), before, "one entry per app ID");
    for app in &apps {
        assert!(!app.id.is_empty() && !app.name.trim().is_empty(), "{app:?}");
    }
    apps
}

#[test]
fn fake_installed_apps_meet_the_contract() {
    let app = InstalledApp {
        id: "com.example.app".into(),
        name: "Example".into(),
        version: Some("1.0".into()),
    };
    let fake = FakeInstalledApps {
        apps: Some(vec![app.clone()]),
    };
    assert_eq!(installed_apps_contract(&fake), [app]);
    let none = FakeInstalledApps::default();
    assert!(matches!(none.installed_apps(), Err(PortError::Unsupported)));
}

/// The real OS list: a machine has apps, whatever else it has.
#[test]
fn native_installed_apps_meet_the_contract() {
    let apps = installed_apps_contract(&NativeInstalledApps::new(home()));
    assert!(!apps.is_empty(), "this machine has installed apps");
}

#[cfg(target_os = "macos")]
#[test]
fn macos_reads_bundle_ids_from_app_folders() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("Vendor/Slack.app/Contents");
    #[allow(clippy::disallowed_methods)] // test fixture
    {
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(
            app.join("Info.plist"),
            r#"<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.tinyspeck.slackmacgap</string><key>CFBundleName</key><string>Slack</string></dict></plist>"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("Broken.app/Contents")).unwrap();
    }
    let native = NativeInstalledApps::with_roots(vec![dir.path().to_path_buf(), "/nowhere".into()]);
    let apps = installed_apps_contract(&native);
    assert_eq!(apps.len(), 1, "an app without an Info.plist is skipped");
    assert_eq!(
        (apps[0].id.as_str(), apps[0].name.as_str()),
        ("com.tinyspeck.slackmacgap", "Slack")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_reads_dpkg_flatpak_and_desktop_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    #[allow(clippy::disallowed_methods)] // test fixture
    {
        std::fs::write(
            root.join("status"),
            "Package: vlc\nStatus: install ok installed\nVersion: 3.0\n\nPackage: gone\nStatus: deinstall ok config-files\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("flatpak/org.gimp.GIMP")).unwrap();
        std::fs::create_dir_all(root.join("apps")).unwrap();
        std::fs::write(
            root.join("apps/org.mozilla.firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\n",
        )
        .unwrap();
    }
    let native = NativeInstalledApps::with_sources(
        root.join("status"),
        vec![root.join("flatpak")],
        vec![root.join("apps"), root.join("missing")],
    );
    let apps = installed_apps_contract(&native);
    let mut ids: Vec<_> = apps.iter().map(|a| a.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["org.gimp.GIMP", "org.mozilla.firefox", "vlc"]);
}

/// What every `Permissions` must do: answer without asking the user, `Unsupported` where the OS
/// has nothing to grant, and only report the features of its own OS.
fn permissions_contract(permissions: &dyn Permissions) -> Option<PermissionStatus> {
    match permissions.status() {
        Ok(status) => Some(status),
        Err(PortError::Unsupported) => None,
        Err(e) => panic!("permissions: {e}"),
    }
}

#[test]
fn native_permissions_meet_the_contract() {
    let status = permissions_contract(&NativePermissions::new(home()));
    assert_eq!(status.is_none(), cfg!(target_os = "linux"));
    if let Some(status) = status {
        assert_eq!(
            status.full_disk_access.is_some() || cfg!(target_os = "macos"),
            cfg!(target_os = "macos"),
            "Full Disk Access is a macOS feature"
        );
        assert!(
            status.controlled_folder_access.is_none() || cfg!(windows),
            "Controlled Folder Access is a Windows feature"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_full_disk_access_is_whether_the_trash_can_be_listed() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let status = |home: &Path| NativePermissions::new(home.to_path_buf()).status().unwrap();
    assert_eq!(
        status(home.path()).full_disk_access,
        None,
        "no Trash: unknown"
    );
    let trash = home.path().join(".Trash");
    #[allow(clippy::disallowed_methods)] // test fixture
    std::fs::create_dir(&trash).unwrap();
    assert_eq!(status(home.path()).full_disk_access, Some(true));
    #[allow(clippy::disallowed_methods)] // test fixture: a Trash Kipple may not list, like TCC's
    std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o000)).unwrap();
    let denied = status(home.path()).full_disk_access;
    #[allow(clippy::disallowed_methods)] // test fixture: so the temp folder can be removed
    std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(denied, Some(false));
}

#[test]
fn fake_permissions_meet_the_contract() {
    let granted = PermissionStatus {
        full_disk_access: Some(true),
        controlled_folder_access: None,
    };
    let fake = FakePermissions {
        status: Some(granted),
    };
    assert_eq!(permissions_contract(&fake), Some(granted));
    assert_eq!(permissions_contract(&FakePermissions::default()), None);
}
