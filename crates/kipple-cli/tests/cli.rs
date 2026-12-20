// SPDX-License-Identifier: GPL-3.0-or-later
//! The `kipple-cli` binary end to end: generate a tree, scan it twice, and the refusals.
// Test fixtures change files.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kipple-cli"))
        .args(args)
        .output()
        .unwrap()
}

/// A temp folder under `target/`: the OS temp folder is protected on macOS (`/private`), so
/// `scan` would refuse it.
fn temp() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

/// The `key=value` lines of a successful run.
fn fields(out: &Output) -> BTreeMap<String, u64> {
    assert!(
        out.status.success(),
        "{:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.parse().unwrap()))
        .collect()
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn a_generated_tree_scans_and_rescans_without_changes() {
    let dir = temp();
    let tree = dir.path().join("tree");
    let index = dir.path().join("index.db");

    let made = fields(&cli(&["gen-tree", s(&tree), "--files", "500"]));
    assert_eq!(made["files"], 500);

    let first = fields(&cli(&["scan", s(&tree), "--index", s(&index)]));
    // Files and folders; the `.git` folder is one opaque item.
    assert!(first["items"] > 500, "{first:?}");
    assert_eq!(first["added"], first["items"]);
    assert_eq!(first["unreadable"], 0);

    // NTFS may update a folder's entry in its parent's listing late (ARCHITECTURE §7.1 step 3):
    // one write then, which is what a rescan is for.
    if cfg!(windows) {
        fields(&cli(&["scan", s(&tree), "--index", s(&index)]));
    }
    let again = fields(&cli(&["scan", s(&tree), "--index", s(&index)]));
    assert_eq!(again["items"], first["items"]);
    assert_eq!(
        (again["added"], again["updated"], again["removed"]),
        (0, 0, 0)
    );
}

#[test]
fn the_same_seed_generates_the_same_tree() {
    let dir = temp();
    let listing = |root: &Path| {
        let mut paths: Vec<_> = walk(root)
            .into_iter()
            .map(|p| p.strip_prefix(root).unwrap().to_owned())
            .collect();
        paths.sort();
        paths
    };
    fields(&cli(&[
        "gen-tree",
        s(&dir.path().join("a")),
        "--files",
        "300",
    ]));
    fields(&cli(&[
        "gen-tree",
        s(&dir.path().join("b")),
        "--files",
        "300",
    ]));
    assert_eq!(
        listing(&dir.path().join("a")),
        listing(&dir.path().join("b"))
    );
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        }
        out.push(path);
    }
    out
}

#[test]
fn gen_tree_refuses_a_folder_that_isnt_empty() {
    let dir = temp();
    std::fs::write(dir.path().join("keep.txt"), "mine").unwrap();
    let out = cli(&["gen-tree", s(dir.path()), "--files", "10"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cli_folder_not_empty"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn changing_files_never_follows_a_link_out_of_the_tree() {
    let dir = temp();
    let outside = dir.path().join("outside.txt");
    std::fs::write(&outside, "mine").unwrap();
    let tree = dir.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("link.txt")).unwrap();
    std::fs::write(tree.join("real.txt"), "").unwrap();

    let changed = kipple_cli::tree::touch_some(&tree, 1).unwrap();
    assert_eq!(changed, 1);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine");
    assert_eq!(std::fs::read_to_string(tree.join("real.txt")).unwrap(), "x");
}

#[test]
fn scan_refuses_a_file() {
    let dir = temp();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "").unwrap();
    let out = cli(&["scan", s(&file), "--index", s(&dir.path().join("index.db"))]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("location_not_a_folder"));
}

#[test]
fn usage_errors_exit_2() {
    for args in [
        &[][..],
        &["frobnicate"],
        &["scan"],
        &["gen-tree", "x", "--files"],
        &["gen-tree", "x", "--files", "many"],
        &["bench", "--unknown"],
    ] {
        let out = cli(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("usage:"),
            "{args:?}"
        );
    }
}

#[test]
fn bench_reports_every_phase() {
    let report = fields(&cli(&["bench", "--files", "300"]));
    for key in [
        "files",
        "first_scan_ms",
        "rescan_ms",
        "changed_rescan_ms",
        "search_ms",
        "enrich_ms",
        "enriched",
        "last_used_ms",
        "last_used_calls",
        "last_used_signals",
        "last_used_items",
        "browse_worst_ms",
        "search_common_ms",
        "thumbnail_each_ms",
        "plan_build_ms",
        "preview_text_ms",
        "preview_image_ms",
        "preview_pdf_ms",
        "preview_video_ms",
        "preview_worst_ms",
        "peak_memory_mb",
    ] {
        assert!(report.contains_key(key), "{key} missing: {report:?}");
    }
    assert_eq!(report["files"], 300);
    assert!(report["enriched"] > 300, "{report:?}");
    assert!(report["last_used_calls"] >= 1, "{report:?}");
    // The real Trash is only used when asked for.
    assert!(!report.contains_key("trash_ms"), "{report:?}");
    // A folder nobody opened files from: asking the OS about it is timed too.
    let dir = temp();
    let asked = fields(&cli(&[
        "bench",
        "--files",
        "50",
        "--last-used-in",
        dir.path().to_str().unwrap(),
    ]));
    assert!(asked.contains_key("last_used_dir_ms"), "{asked:?}");
    assert!(asked.contains_key("last_used_dir_signals"), "{asked:?}");
    assert!(report["changed"] > 0, "{report:?}");
}
