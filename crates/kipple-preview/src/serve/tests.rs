// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::disallowed_methods)] // test fixtures write files

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kipple_platform::fake::FakePlaceholders;
use kipple_platform::{Os, ProtectedPaths};

use super::*;

#[derive(Default)]
struct FakeCatalog {
    items: Mutex<BTreeMap<i64, Target>>,
}

impl FakeCatalog {
    fn put(&self, id: i64, target: Target) {
        self.items.lock().unwrap().insert(id, target);
    }
}

impl Catalog for FakeCatalog {
    fn target(&self, id: ItemId) -> Option<Target> {
        self.items.lock().unwrap().get(&id.0).cloned()
    }
}

struct World {
    dir: tempfile::TempDir,
    catalog: Arc<FakeCatalog>,
    placeholders: Arc<Mutex<FakePlaceholders>>,
    previewer: Previewer,
}

/// Lets a test flip placeholders after the Previewer was made.
struct SharedPlaceholders(Arc<Mutex<FakePlaceholders>>);

impl Placeholders for SharedPlaceholders {
    fn is_placeholder(&self, path: &Path) -> kipple_platform::PortResult<bool> {
        self.0.lock().unwrap().is_placeholder(path)
    }
}

fn protected(dir: &Path) -> ProtectedPaths {
    // The real rules plus Kipple's own folder, as in the app.
    ProtectedPaths::for_os(Os::current(), dir, Path::new("/"), &[dir.join("own")])
}

/// Under `target/`, not the system temp folder: the OS's own rules protect that one.
fn temp_dir() -> tempfile::TempDir {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    // No `..` left in it: that alone makes a path protected.
    tempfile::tempdir_in(target.canonicalize().unwrap()).unwrap()
}

fn world() -> World {
    let dir = temp_dir();
    let catalog = Arc::new(FakeCatalog::default());
    let placeholders = Arc::new(Mutex::new(FakePlaceholders {
        placeholders: Some(BTreeMap::new()),
    }));
    let previewer = Previewer::new(
        catalog.clone(),
        Arc::new(SharedPlaceholders(placeholders.clone())),
        protected(dir.path()),
    );
    World {
        dir,
        catalog,
        placeholders,
        previewer,
    }
}

impl World {
    fn file(&self, id: i64, name: &str, content: &[u8]) -> PathBuf {
        let path = self.dir.path().join("docs").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        self.catalog.put(
            id,
            Target {
                path: path.clone(),
                kind: ItemKind::File,
                is_placeholder: false,
                location_online: true,
                excluded: false,
            },
        );
        path
    }

    fn edit(&self, id: i64, change: impl FnOnce(&mut Target)) {
        change(self.catalog.items.lock().unwrap().get_mut(&id).unwrap());
    }

    fn token(&self, id: i64) -> String {
        self.previewer.open(ItemId(id)).unwrap().token
    }

    fn mark_placeholder(&self, path: PathBuf) {
        self.placeholders
            .lock()
            .unwrap()
            .placeholders
            .as_mut()
            .unwrap()
            .insert(path, true);
    }
}

#[test]
fn open_issues_a_token_with_the_kind_type_and_size() {
    let w = world();
    w.file(1, "a.png", b"12345");
    let opened = w.previewer.open(ItemId(1)).unwrap();
    assert_eq!(opened.kind, PreviewKind::Image);
    assert_eq!(opened.mime, "image/png");
    assert_eq!(opened.size, 5);
    assert!(crate::token::is_token(&opened.token));
}

#[test]
fn a_response_has_an_explicit_type_nosniff_and_accepts_ranges() {
    let w = world();
    // Named .png, holds HTML: stays image/png, and nosniff stops the webview from guessing.
    w.file(1, "evil.png", b"<script>alert(1)</script>");
    let r = w.previewer.respond("GET", &w.token(1), None);
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("image/png"));
    assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(r.header("accept-ranges"), Some("bytes"));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert_eq!(r.body, b"<script>alert(1)</script>");
}

#[test]
fn html_is_served_as_plain_text() {
    let w = world();
    w.file(1, "page.html", b"<h1>hi</h1>");
    let r = w.previewer.respond("GET", &w.token(1), None);
    assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
}

#[test]
fn ranges_get_a_206_with_the_right_bytes() {
    let w = world();
    w.file(1, "v.mp4", b"0123456789");
    let token = w.token(1);
    let ask = |range: &str| w.previewer.respond("GET", &token, Some(range));

    let r = ask("bytes=2-5");
    assert_eq!((r.status, r.body.as_slice()), (206, &b"2345"[..]));
    assert_eq!(r.header("content-range"), Some("bytes 2-5/10"));
    assert_eq!(r.header("content-length"), Some("4"));

    let r = ask("bytes=7-");
    assert_eq!((r.status, r.body.as_slice()), (206, &b"789"[..]));
    assert_eq!(r.header("content-range"), Some("bytes 7-9/10"));

    assert_eq!(ask("bytes=-3").body, b"789");

    // An end past the file is cut to the file.
    let r = ask("bytes=8-999");
    assert_eq!((r.status, r.body.as_slice()), (206, &b"89"[..]));
}

#[test]
fn ranges_outside_the_file_are_416_and_odd_ranges_answer_the_whole_file() {
    let w = world();
    w.file(1, "v.mp4", b"0123456789");
    let token = w.token(1);
    let r = w.previewer.respond("GET", &token, Some("bytes=10-"));
    assert_eq!(r.status, 416);
    assert_eq!(r.header("content-range"), Some("bytes */10"));
    assert_eq!(
        w.previewer.respond("GET", &token, Some("bytes=-0")).status,
        416
    );
    for odd in [
        "bytes=0-1,4-5",
        "items=0-1",
        "bytes=5-2",
        "bytes=abc",
        "bytes=1",
    ] {
        let r = w.previewer.respond("GET", &token, Some(odd));
        assert_eq!((r.status, r.body.len()), (200, 10), "{odd}");
    }
}

#[test]
fn a_huge_range_is_cut_to_a_chunk() {
    let w = world();
    let path = w.file(1, "big.mp4", b"");
    let big = MAX_WHOLE + 1024;
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_len(big)
        .unwrap();
    let token = w.token(1);
    let r = w.previewer.respond("GET", &token, Some("bytes=0-"));
    assert_eq!(r.status, 206);
    assert_eq!(r.body.len() as u64, MAX_CHUNK);
    assert_eq!(
        r.header("content-range"),
        Some(format!("bytes 0-{}/{big}", MAX_CHUNK - 1).as_str())
    );
    // No Range on a file past the whole-file limit: the first chunk, as a 206.
    let r = w.previewer.respond("GET", &token, None);
    assert_eq!((r.status, r.body.len() as u64), (206, MAX_CHUNK));
}

#[test]
fn head_has_headers_and_no_body_and_other_methods_are_refused() {
    let w = world();
    w.file(1, "a.txt", b"hello");
    let token = w.token(1);
    let r = w.previewer.respond("HEAD", &token, None);
    assert_eq!((r.status, r.body.len()), (200, 0));
    assert_eq!(r.header("content-length"), Some("5"));
    assert_eq!(w.previewer.respond("POST", &token, None).status, 405);
    assert_eq!(w.previewer.respond("PUT", &token, None).status, 405);
}

// --- Security: paths never come from the webview ---

#[test]
fn the_url_can_only_name_a_token_never_a_path() {
    let w = world();
    let outside = w.dir.path().join("outside.txt");
    std::fs::write(&outside, "not for the webview").unwrap();
    w.file(1, "a.txt", b"ok");
    let _live = w.token(1);
    let absolute = outside.to_string_lossy().into_owned();
    for bad in [
        "..",
        "../outside.txt",
        "../../../../etc/passwd",
        "..%2f..%2foutside.txt",
        "%2e%2e/%2e%2e/outside.txt",
        "docs/a.txt",
        "a.txt",
        "1",
        "",
        absolute.as_str(),
        "C:\\Windows\\win.ini",
        "\\\\server\\share\\file",
    ] {
        let r = w.previewer.respond("GET", bad, None);
        assert_eq!((r.status, r.body.len()), (404, 0), "{bad}");
    }
}

#[test]
fn a_token_follows_the_item_not_the_path_it_had() {
    let w = world();
    let old = w.file(1, "a.txt", b"first");
    let token = w.token(1);
    // The file moved: the index now says so, and the same token serves the new place.
    let new = w.dir.path().join("docs").join("renamed.txt");
    std::fs::rename(&old, &new).unwrap();
    w.edit(1, |t| t.path = new);
    assert_eq!(w.previewer.respond("GET", &token, None).body, b"first");
}

#[test]
fn an_expired_or_unknown_token_is_a_404() {
    let w = world();
    w.file(1, "a.txt", b"x");
    let short = Previewer::with_ttl(
        w.catalog.clone(),
        Arc::new(SharedPlaceholders(w.placeholders.clone())),
        protected(w.dir.path()),
        Duration::ZERO,
    );
    let token = short.open(ItemId(1)).unwrap().token;
    assert_eq!(short.respond("GET", &token, None).status, 404);
    assert_eq!(
        w.previewer.respond("GET", &"0".repeat(32), None).status,
        404
    );
}

#[test]
fn an_unknown_item_is_not_found() {
    let w = world();
    assert_eq!(w.previewer.open(ItemId(99)).unwrap_err(), Refusal::NotFound);
}

#[test]
fn a_deleted_file_is_not_found() {
    let w = world();
    let path = w.file(1, "a.txt", b"x");
    let token = w.token(1);
    std::fs::remove_file(path).unwrap();
    assert_eq!(w.previewer.respond("GET", &token, None).status, 404);
}

// --- Security: placeholders are never read ---

#[test]
fn a_placeholder_is_refused_before_the_file_is_touched() {
    let w = world();
    // The file doesn't exist at all: had the open run first, the answer would be NotFound.
    // Placeholder proves the check came first.
    let path = w.dir.path().join("docs").join("cloud.pdf");
    w.catalog.put(
        1,
        Target {
            path: path.clone(),
            kind: ItemKind::File,
            is_placeholder: false,
            location_online: true,
            excluded: false,
        },
    );
    w.mark_placeholder(path);
    assert_eq!(
        w.previewer.open(ItemId(1)).unwrap_err(),
        Refusal::Placeholder
    );
}

#[test]
fn the_index_flag_alone_is_enough_to_refuse() {
    let w = world();
    w.file(1, "cloud.pdf", b"%PDF");
    w.edit(1, |t| t.is_placeholder = true);
    assert_eq!(
        w.previewer.open(ItemId(1)).unwrap_err(),
        Refusal::Placeholder
    );
}

#[test]
fn a_file_that_became_a_placeholder_after_the_token_was_issued_is_refused_on_the_request() {
    let w = world();
    let path = w.file(1, "a.pdf", b"%PDF");
    let token = w.token(1);
    assert_eq!(w.previewer.respond("GET", &token, None).status, 200);
    w.mark_placeholder(path);
    let r = w.previewer.respond("GET", &token, None);
    assert_eq!((r.status, r.body.len()), (403, 0));
    assert_eq!(r.header("x-kipple-refusal"), Some("preview_placeholder"));
}

#[test]
fn a_platform_without_placeholders_is_not_an_error() {
    let w = world();
    w.file(1, "a.txt", b"x");
    w.placeholders.lock().unwrap().placeholders = None;
    assert!(w.previewer.open(ItemId(1)).is_ok());
}

// --- Security: other refusals ---

#[test]
fn offline_excluded_and_protected_items_are_refused() {
    let w = world();
    w.file(1, "a.txt", b"x");
    w.edit(1, |t| t.location_online = false);
    assert_eq!(w.previewer.open(ItemId(1)).unwrap_err(), Refusal::Offline);

    w.edit(1, |t| {
        t.location_online = true;
        t.excluded = true;
    });
    assert_eq!(w.previewer.open(ItemId(1)).unwrap_err(), Refusal::Excluded);

    // Kipple's own folder is protected (index, settings, logs).
    let own = w.dir.path().join("own");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("index.db"), b"x").unwrap();
    w.edit(1, |t| {
        t.excluded = false;
        t.path = own.join("index.db");
    });
    assert_eq!(w.previewer.open(ItemId(1)).unwrap_err(), Refusal::Protected);
}

#[test]
fn folders_and_bundles_have_no_preview() {
    let w = world();
    w.file(1, "a.txt", b"x");
    for kind in [ItemKind::Dir, ItemKind::Bundle, ItemKind::Symlink] {
        w.edit(1, |t| t.kind = kind);
        assert_eq!(w.previewer.open(ItemId(1)).unwrap_err(), Refusal::NotAFile);
    }
}

#[cfg(unix)]
#[test]
fn a_link_swapped_in_for_a_file_is_not_followed() {
    let w = world();
    let outside = w.dir.path().join("outside.txt");
    std::fs::write(&outside, "not for the webview").unwrap();
    let path = w.file(1, "a.txt", b"x");
    let token = w.token(1);
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    let r = w.previewer.respond("GET", &token, None);
    assert_eq!((r.status, r.body.len()), (403, 0));
}

#[test]
fn a_file_with_an_unknown_name_is_text_only_if_it_looks_like_text() {
    let w = world();
    w.file(1, "Makefile", b"all:\n\techo hi\n");
    w.file(2, "blob.dat", &[0, 159, 146, 150, 0]);
    let opened = w.previewer.open(ItemId(1)).unwrap();
    assert_eq!(opened.kind, PreviewKind::Text);
    assert_eq!(opened.mime, "text/plain; charset=utf-8");
    assert_eq!(
        w.previewer.open(ItemId(2)).unwrap_err(),
        Refusal::Unsupported
    );
}
