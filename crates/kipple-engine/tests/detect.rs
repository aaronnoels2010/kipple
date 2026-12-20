// SPDX-License-Identifier: GPL-3.0-or-later
//! The detectors against real temp trees (K-5.1, K-5.3, K-5.4): each finds what its rule says, a
//! run replaces the detector's candidates, offline Locations keep theirs hidden, an empty mount
//! point or Location root is never an empty folder, and marks hide what they cover.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

#[path = "index_world/mod.rs"]
mod common;

use std::fs;

use common::*;
use kipple_core::detect::{DetectorId, InstalledApp, Thresholds};
use kipple_core::identity::VolumeId;
use kipple_core::location::LocationKind;
use kipple_core::marks::MarkKind;
use kipple_engine::detect::{DetectConfig, DetectError, DetectPorts, detect, detect_all};
use kipple_engine::marks::{MarkRequest, clear_mark, set_mark};
use kipple_platform::fake::FakeInstalledApps;
use kipple_platform::{NativeDirectories, Os};

fn config() -> DetectConfig {
    let mut config = DetectConfig::new(Os::MacOs);
    config.thresholds = Thresholds {
        large_bytes: 1000,
        ..Thresholds::default()
    };
    config
}

fn apps(names: &[&str]) -> FakeInstalledApps {
    FakeInstalledApps {
        apps: Some(
            names
                .iter()
                .map(|n| InstalledApp {
                    id: format!("com.example.{}", n.to_lowercase()),
                    name: (*n).into(),
                    version: None,
                })
                .collect(),
        ),
    }
}

fn run(w: &mut World, installed: &FakeInstalledApps) -> Result<(), DetectError> {
    run_with(w, installed, &DetectorId::ALL, &())
}

fn run_with(
    w: &mut World,
    installed: &FakeInstalledApps,
    detectors: &[DetectorId],
    control: &dyn kipple_engine::scan::Control,
) -> Result<(), DetectError> {
    let ports = DetectPorts {
        volumes: &w.volumes,
        directories: &NativeDirectories,
        installed,
    };
    detect(
        &mut w.index,
        &mut w.state,
        &ports,
        &config(),
        detectors,
        control,
        now(),
    )
    .map(drop)
}

#[test]
fn installers_are_old_when_their_app_is_installed_or_they_are_for_another_os() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("Slack-4.36.dmg"), "x");
    file(&d.join("Blender-4.1.dmg"), "x");
    file(&d.join("Blender-4.1.exe"), "x");
    file(&d.join("Zoom.pkg"), "x");
    file(&d.join("notes.txt"), "x");
    for name in ["Slack-4.36.dmg", "Blender-4.1.dmg", "Blender-4.1.exe"] {
        age(&d.join(name), 90);
    }
    // Zoom is installed but the file is new.
    w.scan();
    run(&mut w, &apps(&["Slack", "Zoom"])).unwrap();
    assert_eq!(
        w.found(Some(DetectorId::InstallerOld)),
        ["Downloads/Blender-4.1.exe", "Downloads/Slack-4.36.dmg"]
    );
    let page = w
        .index
        .candidates(Some(DetectorId::InstallerOld), None, 10)
        .unwrap();
    let mut by_reason: Vec<_> = page
        .candidates
        .iter()
        .map(|c| c.reason_code.as_str())
        .collect();
    by_reason.sort_unstable();
    assert_eq!(by_reason, ["installer_app_installed", "installer_other_os"]);
}

#[test]
fn without_an_installed_apps_list_only_other_os_installers_are_found() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("Slack.dmg"), "x");
    file(&d.join("Setup.exe"), "x");
    age(&d.join("Slack.dmg"), 90);
    age(&d.join("Setup.exe"), 90);
    w.scan();
    run(&mut w, &FakeInstalledApps::default()).unwrap();
    assert_eq!(w.found(None), ["Downloads/Setup.exe"]);
}

#[test]
fn archives_beside_their_extracted_folder() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("project.tar.gz"), "tgz");
    file(&d.join("project/readme.txt"), "x");
    file(&d.join("lonely.zip"), "zip");
    file(&d.join("emptyfolder.tar.gz"), "zip");
    fs::create_dir_all(d.join("emptyfolder")).unwrap();
    file(&d.join("Bundle.tar.gz"), "zip");
    file(&d.join("bundle/inner"), "x");
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(
        w.found(Some(DetectorId::ArchiveExtracted)),
        ["Downloads/Bundle.tar.gz", "Downloads/project.tar.gz"]
    );
    // Not listed (not a zip): low confidence only.
    let page = w
        .index
        .candidates(Some(DetectorId::ArchiveExtracted), None, 10)
        .unwrap();
    assert!(page.candidates.iter().all(|c| c.confidence.code() == "low"));
}

#[test]
fn a_zip_is_compared_with_its_folder_by_names_and_sizes() {
    let mut w = world();
    let d = w.downloads();
    // Fully extracted, flat: high.
    file(
        &d.join("flat.zip"),
        zip::zip(&[("a.jpg", b"aaa"), ("sub/b.txt", b"bb")]),
    );
    file(&d.join("flat/a.jpg"), "aaa");
    file(&d.join("flat/sub/b.txt"), "bb");
    // The archive has its own top folder: the extracted folder is that one. Mac metadata the
    // zip tool added isn't expected on disk.
    file(
        &d.join("nested.zip"),
        zip::zip(&[
            ("nested/", b""),
            ("nested/c.txt", b"ccc"),
            ("__MACOSX/nested/._c.txt", b"x"),
        ]),
    );
    file(&d.join("nested/c.txt"), "ccc");
    // A partial extraction: the archive still holds what the folder lacks.
    file(
        &d.join("photos.zip"),
        zip::zip(&[("1.jpg", b"one"), ("2.jpg", b"two")]),
    );
    file(&d.join("photos/1.jpg"), "one");
    // Same names, another size: changed since, not the archive's content.
    file(&d.join("sized.zip"), zip::zip(&[("x.txt", b"xxx")]));
    file(&d.join("sized/x.txt"), "x");
    // Not a zip inside: can't be compared, low.
    file(&d.join("fake.zip"), "not a zip");
    file(&d.join("fake/x"), "x");
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    let page = w
        .index
        .candidates(Some(DetectorId::ArchiveExtracted), None, 10)
        .unwrap();
    let mut got: Vec<(String, &str)> = page
        .candidates
        .iter()
        .map(|c| {
            let item = w.index.item(c.item).unwrap().unwrap();
            let name = item
                .identity
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, c.confidence.code())
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("fake.zip".to_string(), "low"),
            ("flat.zip".to_string(), "high"),
            ("nested.zip".to_string(), "high"),
        ]
    );
}

#[test]
fn partial_downloads_that_stopped_changing() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("movie.mp4.crdownload"), "x");
    file(&d.join("running.part"), "x");
    file(&d.join("cache.tmp"), "x");
    file(&d.join("fine.txt"), "x");
    age(&d.join("movie.mp4.crdownload"), 3);
    age(&d.join("cache.tmp"), 3);
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(
        w.found(Some(DetectorId::DownloadIncomplete)),
        ["Downloads/cache.tmp", "Downloads/movie.mp4.crdownload"],
        "running.part changed a moment ago"
    );
}

#[test]
fn empty_files_and_folders_with_their_rules() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("zero.txt"), "");
    file(&d.join("fresh.txt"), "");
    file(&d.join("full.txt"), "x");
    file(&d.join("only metadata/.DS_Store"), "x");
    file(&d.join("only metadata/._shadow"), "x");
    fs::create_dir_all(d.join("empty")).unwrap();
    fs::create_dir_all(d.join("new empty")).unwrap();
    file(&d.join("busy/a.txt"), "x");
    for p in ["zero.txt", "only metadata", "empty", "busy"] {
        age(&d.join(p), 30);
    }
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(Some(DetectorId::EmptyFile)), ["Downloads/zero.txt"]);
    assert_eq!(
        w.found(Some(DetectorId::EmptyDir)),
        ["Downloads/empty", "Downloads/only metadata"]
    );
}

#[test]
fn a_folder_the_index_thinks_is_empty_but_has_new_files_is_not_suggested() {
    let mut w = world();
    let d = w.downloads();
    fs::create_dir_all(d.join("looks empty")).unwrap();
    age(&d.join("looks empty"), 30);
    w.scan();
    // Something appears after the scan.
    file(&d.join("looks empty/new.txt"), "x");
    age(&d.join("looks empty"), 30);
    run(&mut w, &apps(&[])).unwrap();
    assert!(w.found(Some(DetectorId::EmptyDir)).is_empty());
}

#[test]
fn a_mount_point_and_a_location_root_are_never_empty_folders() {
    let mut w = world();
    let d = w.downloads();
    fs::create_dir_all(d.join("mnt")).unwrap();
    fs::create_dir_all(d.join("nested root")).unwrap();
    fs::create_dir_all(d.join("plain")).unwrap();
    for p in ["mnt", "nested root", "plain"] {
        age(&d.join(p), 30);
    }
    w.scan();
    // Another volume is mounted on `mnt` (an unmounted mount point is an empty folder).
    w.volumes.volumes.push(kipple_platform::VolumeInfo {
        id: VolumeId("usb".into()),
        mount_point: d.join("mnt"),
        fs_type: "fakefs".into(),
        read_only: false,
        caps: common::CAPS,
    });
    // A Location of its own sits on `nested root`.
    let mut nested = w.locations[0].clone();
    nested.id = kipple_core::location::LocationId(2);
    nested.path = d.join("nested root");
    nested.kind = LocationKind::Custom;
    w.index.put_location(&nested).unwrap();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(Some(DetectorId::EmptyDir)), ["Downloads/plain"]);
}

#[test]
fn large_old_files_and_old_screenshots() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("vm.img"), vec![1u8; 5000]);
    file(&d.join("small.bin"), vec![1u8; 500]);
    file(&d.join("recent.img"), vec![1u8; 5000]);
    file(&d.join("Screenshot old.png"), "png");
    file(&d.join("Screenshot new.png"), "png");
    age(&d.join("vm.img"), 800);
    age(&d.join("small.bin"), 800);
    age(&d.join("Screenshot old.png"), 90);
    w.scan();
    w.sql("UPDATE item SET type_category = 'screenshots', is_screenshot = 1 WHERE name LIKE 'Screenshot%'");
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(Some(DetectorId::LargeOld)), ["Downloads/vm.img"]);
    assert_eq!(
        w.found(Some(DetectorId::ScreenshotOld)),
        ["Downloads/Screenshot old.png"]
    );
}

#[test]
fn candidates_carry_codes_parameters_confidence_and_reclaimable_bytes() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("vm.img"), vec![1u8; 5000]);
    age(&d.join("vm.img"), 800);
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    let c = &w.index.candidates(None, None, 10).unwrap().candidates[0];
    assert_eq!(
        (c.detector, c.reason_code.as_str(), c.reclaim_bytes),
        (DetectorId::LargeOld, "large_old", 5000)
    );
    assert_eq!(
        c.confidence.code(),
        "low",
        "no last-used signal, only the modified time"
    );
    let params = c.reason_params_json.as_deref().unwrap();
    assert!(
        params.contains("\"size\":5000") && params.contains("\"age_days\":8"),
        "{params}"
    );
    assert!(c.group.is_none());
}

#[test]
fn a_run_replaces_the_candidates_and_a_cancelled_run_changes_nothing() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("a.txt"), "");
    file(&d.join("b.txt"), "");
    age(&d.join("a.txt"), 30);
    age(&d.join("b.txt"), 30);
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None), ["Downloads/a.txt", "Downloads/b.txt"]);

    // b is trashed meanwhile (outside Kipple), and the index learns of it.
    fs::remove_file(d.join("b.txt")).unwrap();
    w.scan();
    // A run cancelled before it published changes nothing, and leaves no half-run staged.
    let before = w.found(None);
    let cancelled = run_with(&mut w, &apps(&[]), &DetectorId::ALL, &CancelAt::new(2));
    assert!(matches!(cancelled, Err(DetectError::Cancelled)));
    assert_eq!(w.found(None), before);
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None), ["Downloads/a.txt"]);
}

#[test]
fn an_offline_location_keeps_its_candidates_but_hides_them_and_is_not_recomputed() {
    let mut w = world();
    let d = w.downloads();
    let docs = w.documents();
    file(&d.join("a.txt"), "");
    file(&docs.join("c.txt"), "");
    age(&d.join("a.txt"), 30);
    age(&docs.join("c.txt"), 30);
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None).len(), 2);

    let mut offline = w.locations[1].clone();
    offline.online = false;
    w.index.put_location(&offline).unwrap();
    assert_eq!(w.found(None), ["Downloads/a.txt"], "hidden");
    // Its files look gone (the drive is away); a run must not treat that as anything.
    fs::remove_file(docs.join("c.txt")).unwrap();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None), ["Downloads/a.txt"]);
    let mut back = offline.clone();
    back.online = true;
    w.index.put_location(&back).unwrap();
    assert_eq!(
        w.found(None),
        ["Documents/c.txt", "Downloads/a.txt"],
        "its stored candidates come back"
    );
}

#[test]
fn marks_hide_candidates_at_once_survive_reruns_and_follow_a_move() {
    let mut w = world();
    let d = w.downloads();
    for name in ["keep.txt", "never.txt", "other.txt", "folder/in.txt"] {
        file(&d.join(name), "");
        age(&d.join(name), 30);
    }
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None).len(), 4);

    // File mark: hidden at once, and still hidden after a rerun.
    let never = w.item(&d.join("never.txt")).id.unwrap();
    let mark = set_mark(
        &mut w.index,
        &mut w.state,
        MarkKind::NeverSuggest,
        MarkRequest::File(never),
        now(),
    )
    .unwrap();
    assert_eq!(w.found(None).len(), 3);
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None).len(), 3);

    // The file moves (a rename keeps its ID): still hidden.
    fs::rename(d.join("never.txt"), d.join("renamed.txt")).unwrap();
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert!(
        !w.found(None).iter().any(|p| p.contains("renamed")),
        "{:?}",
        w.found(None)
    );

    // Folder mark covers what is inside.
    let inside = w.item(&d.join("folder/in.txt")).id.unwrap();
    set_mark(
        &mut w.index,
        &mut w.state,
        MarkKind::Pinned,
        MarkRequest::Folder(inside),
        now(),
    )
    .unwrap();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None), ["Downloads/keep.txt", "Downloads/other.txt"]);

    // Clearing the file mark brings it back on the next run.
    assert!(clear_mark(&mut w.state, mark).unwrap());
    run(&mut w, &apps(&[])).unwrap();
    assert!(w.found(None).iter().any(|p| p.contains("renamed")));

    // A detector mark hides the whole detector.
    set_mark(
        &mut w.index,
        &mut w.state,
        MarkKind::NeverSuggest,
        MarkRequest::Detector(DetectorId::EmptyFile),
        now(),
    )
    .unwrap();
    assert!(w.found(Some(DetectorId::EmptyFile)).is_empty());
    run(&mut w, &apps(&[])).unwrap();
    assert!(w.found(Some(DetectorId::EmptyFile)).is_empty());
}

#[test]
fn a_folder_mark_follows_its_folder_to_a_new_place() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("old name/zero.txt"), "");
    age(&d.join("old name/zero.txt"), 30);
    w.scan();
    let inside = w.item(&d.join("old name/zero.txt")).id.unwrap();
    set_mark(
        &mut w.index,
        &mut w.state,
        MarkKind::NeverSuggest,
        MarkRequest::Folder(inside),
        now(),
    )
    .unwrap();
    fs::rename(d.join("old name"), d.join("new name")).unwrap();
    // A new empty file appears in the moved folder.
    file(&d.join("new name/another.txt"), "");
    age(&d.join("new name/another.txt"), 30);
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert!(w.found(None).is_empty(), "{:?}", w.found(None));
    // The mark remembers where it found the folder.
    let marks = w.state.marks().unwrap();
    assert!(
        matches!(&marks[0].target, kipple_core::marks::MarkTarget::Folder(f) if f.path == d.join("new name"))
    );
}

#[test]
fn detect_all_runs_every_detector_and_reports_counts() {
    let mut w = world();
    let d = w.downloads();
    file(&d.join("zero.txt"), "");
    age(&d.join("zero.txt"), 30);
    w.scan();
    let installed = apps(&[]);
    let ports = DetectPorts {
        volumes: &w.volumes,
        directories: &NativeDirectories,
        installed: &installed,
    };
    let summary = detect_all(&mut w.index, &mut w.state, &ports, &config(), &(), now()).unwrap();
    assert_eq!(summary.candidates.len(), DetectorId::ALL.len());
    assert!(summary.candidates.contains(&(DetectorId::EmptyFile, 1)));
}

fn run_duplicates(
    w: &mut World,
    control: &dyn kipple_engine::scan::Control,
) -> Result<(), DetectError> {
    let ports = kipple_engine::hash::HashPorts {
        volumes: &w.volumes,
        placeholders: &w.placeholders,
    };
    let scope = kipple_engine::hash::readable_scope(&w.index, &w.volumes).unwrap();
    kipple_engine::hash::hash_all(&scope, 1024, &mut w.index, &ports, &(), now()).unwrap();
    run_with(w, &apps(&[]), &[DetectorId::Duplicate], control)
}

#[cfg(unix)]
#[test]
fn hard_links_of_one_file_are_not_duplicates_of_each_other() {
    let mut w = world();
    let d = w.downloads();
    let content = vec![5u8; 4000];
    file(&d.join("a.bin"), &content);
    fs::hard_link(d.join("a.bin"), d.join("link.bin")).unwrap();
    w.scan();
    run_duplicates(&mut w, &()).unwrap();
    assert!(w.found(None).is_empty(), "trashing a link frees nothing");
    // A real copy is a duplicate; the two links count once.
    file(&d.join("copy.bin"), &content);
    w.scan();
    run_duplicates(&mut w, &()).unwrap();
    assert_eq!(w.found(None).len(), 1);
    let group = w.index.duplicate_groups(None, 10).unwrap();
    assert_eq!(group.len(), 1);
    let candidate = &w.index.candidates(None, None, 10).unwrap().candidates[0];
    let params = candidate.reason_params_json.as_deref().unwrap();
    assert!(params.contains("\"copies\":2"), "{params}");
}

#[test]
fn a_cancelled_duplicate_run_leaves_no_groups_behind() {
    let mut w = world();
    let d = w.downloads();
    // Enough sets that a batch of groups is staged before the run is cancelled: checks come
    // before each detector and every 128 sets, a batch is written every 256 groups.
    for i in 0..400 {
        file(&d.join(format!("a{i}.bin")), vec![1u8; 2000 + i]);
        file(&d.join(format!("b{i}.bin")), vec![1u8; 2000 + i]);
    }
    w.scan();
    let groups = |w: &World| -> i64 {
        rusqlite::Connection::open(&w.db)
            .unwrap()
            .query_row("SELECT count(*) FROM duplicate_group", [], |r| r.get(0))
            .unwrap()
    };
    // Stops at its fourth check (set 384), after the first batch was staged.
    let cancelled = run_duplicates(&mut w, &CancelAt::new(4));
    assert!(
        matches!(cancelled, Err(DetectError::Cancelled)),
        "{cancelled:?}"
    );
    assert_eq!(groups(&w), 0, "nothing published, nothing left staged");
    run_duplicates(&mut w, &()).unwrap();
    assert_eq!(groups(&w), 400);
}

#[test]
fn a_run_for_some_locations_leaves_the_others_as_they_were() {
    let mut w = world();
    let d = w.downloads();
    let docs = w.documents();
    file(&d.join("a.txt"), "");
    file(&docs.join("b.txt"), "");
    age(&d.join("a.txt"), 30);
    age(&docs.join("b.txt"), 30);
    w.scan();
    run(&mut w, &apps(&[])).unwrap();
    assert_eq!(w.found(None).len(), 2);
    fs::remove_file(d.join("a.txt")).unwrap();
    fs::remove_file(docs.join("b.txt")).unwrap();
    file(&d.join("c.txt"), "");
    age(&d.join("c.txt"), 30);
    w.scan();
    let downloads = kipple_core::location::LocationId(1);
    let ports = DetectPorts {
        volumes: &w.volumes,
        directories: &NativeDirectories,
        installed: &apps(&[]),
    };
    kipple_engine::detect::detect_in(
        &mut w.index,
        &mut w.state,
        &ports,
        &config(),
        &[DetectorId::EmptyFile],
        Some(&[downloads]),
        &(),
        now(),
    )
    .unwrap();
    // The scan dropped b's Item (and its candidate); c is found, Documents wasn't looked at.
    assert_eq!(w.found(None), ["Downloads/c.txt"]);
}
