// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

use crate::time::DAY_NS as DAY;
const NOW: Timestamp = Timestamp(1_000 * DAY);

fn row(name: &str) -> Row {
    let ext = crate::category::extension_of(name);
    Row {
        id: ItemId(1),
        location: LocationId(1),
        kind: ItemKind::File,
        path: PathBuf::from("/Users/zoe/Downloads").join(name),
        name: name.into(),
        category: TypeCategory::of(ItemKind::File, name, false),
        ext,
        size: 10,
        created: None,
        modified: Timestamp(NOW.0 - 400 * DAY),
        last_used: None,
        is_hidden: false,
        is_placeholder: false,
        volume: VolumeId("v".into()),
        file: None,
    }
}

fn app(id: &str, name: &str) -> AppKeys {
    AppKeys::of(&InstalledApp {
        id: id.into(),
        name: name.into(),
        version: None,
    })
}

const T: Thresholds = Thresholds {
    installer_age_days: 30,
    download_idle_hours: 24,
    empty_age_days: 7,
    large_bytes: 1000,
    large_age_days: 365,
    screenshot_age_days: 30,
    duplicate_min_bytes: 1024,
};

#[test]
fn codes_round_trip_and_are_unique() {
    for d in DetectorId::ALL {
        assert_eq!(DetectorId::from_code(d.code()), Some(d));
    }
    let mut codes: Vec<_> = DetectorId::ALL.iter().map(|d| d.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), DetectorId::ALL.len());
    for c in Confidence::ALL {
        assert_eq!(Confidence::from_code(c.code()), Some(c));
    }
    for r in KeepRule::ALL {
        assert_eq!(KeepRule::from_code(r.code()), Some(r));
    }
}

#[test]
fn reasons_are_codes_and_parameters() {
    let r = Reason::new(ReasonCode::InstallerOtherOs)
        .int("age_days", 214)
        .code_param("target", "windows");
    assert_eq!(
        r.params_json().as_deref(),
        Some(r#"{"age_days":214,"target":"windows"}"#)
    );
    assert_eq!(Reason::new(ReasonCode::EmptyFile).params_json(), None);
}

#[test]
fn age_uses_the_newer_of_last_used_and_modified() {
    let mut r = row("a.txt");
    assert_eq!(r.age_days(NOW), 400);
    r.last_used = Some(Timestamp(NOW.0 - 10 * DAY));
    assert_eq!(r.age_days(NOW), 10);
    r.last_used = Some(Timestamp(NOW.0 - 900 * DAY));
    assert_eq!(r.age_days(NOW), 400, "an older signal never makes it older");
    r.modified = Timestamp(NOW.0 + DAY);
    assert_eq!(r.age_days(NOW), 0, "the future is not negative");
}

#[test]
fn installer_names_match_apps_by_whole_words_ignoring_versions_and_noise() {
    use InstallerMatch::{Full, None as No, Partial};
    #[rustfmt::skip]
    let cases = [
        // (installer, app id, app name, match)
        ("Slack-4.36.140.dmg", "com.tinyspeck.slackmacgap", "Slack", Full),
        ("GoogleChrome.dmg", "com.google.Chrome", "Google Chrome", Full),
        ("firefox_120.0_amd64.deb", "firefox", "Firefox Web Browser", Full),
        ("Docker.dmg", "com.docker.docker", "Docker", Full),
        ("Zoom.us-5.17.pkg", "us.zoom.xos", "zoom.us", Full),
        // Only a word in common: maybe, not surely.
        ("Firefox Setup 120.0.exe", "Mozilla Firefox 120.0 (x64 en-US)", "Mozilla Firefox", Partial),
        ("zoom.pkg", "us.zoom.xos", "zoom.us", Partial),
        ("Adobe.dmg", "com.adobe.Reader", "Adobe Acrobat Reader", Partial),
        ("Slack Beta.dmg", "x", "Slack", Partial),
        // Letters inside a word are no match.
        ("Adobe.dmg", "com.adobe.Photoshop", "Adobeshop", No),
        ("Chrome.dmg", "x", "Chromebook Tools", No),
        ("setup.exe", "x", "Setup Thing", No),
        ("go1.22.dmg", "org.golang.go", "Go", No),
        ("Slack-4.36.dmg", "com.zoom", "Zoom", No),
        ("vlc-3.0.20-arm64.dmg", "org.videolan.vlc", "VLC", No),
    ];
    for (installer, id, name, expected) in cases {
        assert_eq!(
            installer_matches_app(installer, &app(id, name)),
            expected,
            "{installer} vs {name}"
        );
    }
}

#[test]
fn installer_extensions_are_the_installers_category() {
    for ext in [
        "dmg",
        "pkg",
        "mpkg",
        "exe",
        "msi",
        "msix",
        "msixbundle",
        "appx",
        "deb",
        "rpm",
        "appimage",
        "snap",
        "flatpakref",
        "apk",
    ] {
        assert_eq!(
            TypeCategory::from_extension(ext),
            TypeCategory::Installers,
            "{ext}"
        );
        assert!(TargetOs::of_installer_extension(ext).is_some(), "{ext}");
    }
    assert_eq!(TargetOs::of_installer_extension("zip"), None);
}

#[test]
fn a_partly_matching_installer_is_only_medium() {
    let apps = [app("com.adobe.Reader", "Adobe Acrobat Reader")];
    let v = installer_old(&row("Adobe.dmg"), &T, NOW, TargetOs::MacOs, &apps).unwrap();
    assert_eq!(v.confidence, Confidence::Medium);
    assert_eq!(v.reason.code, ReasonCode::InstallerAppInstalled);
}

#[test]
fn an_installer_is_old_when_its_app_is_installed_or_it_is_for_another_os() {
    let apps = [app("com.tinyspeck.slackmacgap", "Slack")];
    let slack = row("Slack-4.36.dmg");
    let v = installer_old(&slack, &T, NOW, TargetOs::MacOs, &apps).expect("installed");
    assert_eq!(v.confidence, Confidence::High);
    assert_eq!(v.reason.code, ReasonCode::InstallerAppInstalled);
    assert_eq!(v.reason.params, [("age_days", Param::Int(400))]);

    // Not installed, for this OS: kept (the user may want it).
    assert_eq!(
        installer_old(&row("Blender-4.1.dmg"), &T, NOW, TargetOs::MacOs, &apps),
        None
    );

    let exe = row("Blender-4.1.exe");
    let v = installer_old(&exe, &T, NOW, TargetOs::MacOs, &apps).expect("another OS");
    assert_eq!(v.confidence, Confidence::Medium);
    assert_eq!(v.reason.code, ReasonCode::InstallerOtherOs);
    assert_eq!(v.reason.params[1], ("target", Param::Code("windows")));
    // The same file on Windows is for this OS.
    assert_eq!(installer_old(&exe, &T, NOW, TargetOs::Windows, &apps), None);
}

#[test]
fn an_installer_must_be_old_enough_and_a_file_of_the_installers_category() {
    let apps = [app("x", "Slack")];
    let mut fresh = row("Slack-4.36.dmg");
    fresh.modified = Timestamp(NOW.0 - 5 * DAY);
    assert_eq!(installer_old(&fresh, &T, NOW, TargetOs::MacOs, &apps), None);
    // Used lately: not old, whatever the modified time says.
    let mut used = row("Slack-4.36.dmg");
    used.last_used = Some(Timestamp(NOW.0 - DAY));
    assert_eq!(installer_old(&used, &T, NOW, TargetOs::MacOs, &apps), None);
    assert_eq!(
        installer_old(&row("Slack.zip"), &T, NOW, TargetOs::MacOs, &apps),
        None
    );
}

#[test]
fn archive_stems() {
    #[rustfmt::skip]
    let cases = [
        ("foo.zip", Some("foo")), ("Foo.ZIP", Some("Foo")), ("foo.tar.gz", Some("foo")),
        ("foo.TAR.GZ", Some("foo")), ("a.b.zip", Some("a.b")), ("foo.tgz", Some("foo")),
        ("foo.txt", None), (".zip", None), ("zip", None), (".tar.gz", None),
        // A disk image is mounted, not extracted beside itself.
        ("disk.iso", None),
    ];
    for (name, stem) in cases {
        assert_eq!(archive_stem(name), stem, "{name}");
    }
}

#[test]
fn an_archive_beside_its_extracted_folder() {
    let zip = row("foo.zip");
    let v = archive_extracted(&zip, ExtractedFolder::Complete).unwrap();
    assert_eq!(v.confidence, Confidence::High);
    assert_eq!(
        archive_extracted(&zip, ExtractedFolder::Unchecked).map(|v| v.confidence),
        Some(Confidence::Low)
    );
    // A partial extraction: the archive holds what the folder lacks.
    assert_eq!(archive_extracted(&zip, ExtractedFolder::Partial), None);
    assert_eq!(archive_extracted(&zip, ExtractedFolder::Missing), None);
    assert_eq!(
        archive_extracted(&row("foo.pdf"), ExtractedFolder::Complete),
        None
    );
}

#[test]
fn a_download_is_incomplete_when_it_stopped_changing() {
    let mut r = row("movie.mp4.crdownload");
    r.modified = Timestamp(NOW.0 - 2 * DAY);
    assert_eq!(
        download_incomplete(&r, &T, NOW).unwrap().confidence,
        Confidence::High
    );
    r.modified = Timestamp(NOW.0 - 3_600 * 1_000_000_000);
    assert_eq!(
        download_incomplete(&r, &T, NOW),
        None,
        "still changing an hour ago"
    );
    let mut tmp = row("x.tmp");
    tmp.modified = Timestamp(NOW.0 - 2 * DAY);
    assert_eq!(
        download_incomplete(&tmp, &T, NOW).unwrap().confidence,
        Confidence::Medium
    );
    assert_eq!(download_incomplete(&row("x.txt"), &T, NOW), None);
}

#[test]
fn empty_files_and_folders() {
    let mut f = row("notes.txt");
    f.size = 0;
    assert_eq!(
        empty_file(&f, &T, NOW).unwrap().confidence,
        Confidence::Medium
    );
    f.name = "__init__.py".into();
    assert_eq!(empty_file(&f, &T, NOW).unwrap().confidence, Confidence::Low);
    f.size = 1;
    assert_eq!(empty_file(&f, &T, NOW), None);
    let mut fresh = row("new.txt");
    fresh.size = 0;
    fresh.modified = Timestamp(NOW.0 - DAY);
    assert_eq!(empty_file(&fresh, &T, NOW), None, "made yesterday");

    let mut d = row("old folder");
    d.kind = ItemKind::Dir;
    assert!(empty_dir(&d, &T, NOW).is_some());
    d.is_placeholder = true;
    assert_eq!(
        empty_dir(&d, &T, NOW),
        None,
        "an online-only folder isn't listed, so it looks empty"
    );
}

#[test]
fn large_old_needs_both_and_says_how_sure_the_age_is() {
    let mut r = row("vm.img");
    r.size = 5000;
    assert_eq!(large_old(&r, &T, NOW).unwrap().confidence, Confidence::Low);
    r.last_used = Some(Timestamp(NOW.0 - 500 * DAY));
    assert_eq!(
        large_old(&r, &T, NOW).unwrap().confidence,
        Confidence::Medium
    );
    r.last_used = Some(Timestamp(NOW.0 - 10 * DAY));
    assert_eq!(large_old(&r, &T, NOW), None, "used lately");
    r.last_used = None;
    r.size = 999;
    assert_eq!(large_old(&r, &T, NOW), None, "not large");
    r.size = 5000;
    r.is_placeholder = true;
    assert_eq!(large_old(&r, &T, NOW), None, "online-only: nothing to free");
}

#[test]
fn old_screenshots() {
    let mut r = row("Screenshot 2025.png");
    r.category = TypeCategory::Screenshots;
    assert_eq!(
        screenshot_old(&r, &T, NOW).unwrap().reason.code,
        ReasonCode::ScreenshotOld
    );
    r.modified = Timestamp(NOW.0 - 3 * DAY);
    assert_eq!(screenshot_old(&r, &T, NOW), None);
    assert_eq!(screenshot_old(&row("photo.jpg"), &T, NOW), None);
}

#[test]
fn placeholders_reclaim_nothing_locally() {
    let mut r = row("a.zip");
    r.size = 99;
    assert_eq!(r.reclaim_bytes(), 99);
    r.is_placeholder = true;
    assert_eq!(r.reclaim_bytes(), 0);
}

fn copy(item: i64, path: &str, born: i64, in_documents: bool) -> DupCopy {
    DupCopy {
        item: ItemId(item),
        path: path.into(),
        born: Timestamp(born),
        in_documents,
    }
}

#[test]
fn the_keep_rules_pick_a_copy_and_break_ties_the_same_way() {
    let copies = [
        copy(1, "/Users/z/Downloads/a/b/cv.pdf", 10, false),
        copy(2, "/Users/z/Documents/cv.pdf", 30, true),
        copy(3, "/Users/z/Desktop/cv.pdf", 20, false),
    ];
    assert_eq!(
        suggest_keep(&copies, KeepRule::InDocuments),
        Some(ItemId(2))
    );
    assert_eq!(suggest_keep(&copies, KeepRule::Oldest), Some(ItemId(1)));
    // Fewest components: Documents and Desktop tie on depth; the older one wins.
    assert_eq!(
        suggest_keep(&copies, KeepRule::ShortestPath),
        Some(ItemId(3))
    );
    let none_in_documents = [copies[0].clone(), copies[2].clone()];
    assert_eq!(
        suggest_keep(&none_in_documents, KeepRule::InDocuments),
        Some(ItemId(1))
    );
    assert_eq!(suggest_keep(&[], KeepRule::Oldest), None);
}
