// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::disallowed_methods)] // test fixtures write files

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use kipple_platform::fake::FakeThumbnails;

use super::*;

const SALT: [u8; 16] = [7; 16];

fn png_file(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let path = dir.join(name);
    image::RgbImage::new(w, h).save(&path).unwrap();
    path
}

fn dims(png: &[u8]) -> (u32, u32) {
    let image = image::load_from_memory(png).unwrap();
    (image.width(), image.height())
}

fn chain(native: FakeThumbnails, dir: &Path) -> (Arc<FakeThumbnails>, Thumbnailer) {
    let native = Arc::new(native);
    let cache = ThumbCache::open(dir.join("cache"), DEFAULT_CAP).unwrap();
    (native.clone(), Thumbnailer::new(native, cache))
}

#[test]
fn sizes_round_up_to_a_bucket() {
    assert_eq!(
        [1, 64, 65, 200, 256, 300, 512, 4000].map(bucket),
        [64, 64, 128, 256, 256, 512, 512, 512]
    );
}

#[test]
fn a_key_follows_path_size_and_mtime_and_hides_the_path() {
    let a = Key::new(&SALT, Path::new("/x/secret-name.jpg"), 128, 5);
    assert_eq!(a, Key::new(&SALT, Path::new("/x/secret-name.jpg"), 128, 5));
    assert_ne!(a, Key::new(&SALT, Path::new("/x/other.jpg"), 128, 5));
    assert_ne!(a, Key::new(&SALT, Path::new("/x/secret-name.jpg"), 256, 5));
    assert_ne!(a, Key::new(&SALT, Path::new("/x/secret-name.jpg"), 128, 6));
    assert!(!a.0.contains("secret"), "{}", a.0);
}

#[test]
fn the_os_thumbnail_comes_first_and_is_cached() {
    let dir = tempfile::tempdir().unwrap();
    let file = png_file(dir.path(), "a.png", 400, 300);
    let os_png = std::fs::read(png_file(dir.path(), "os.png", 10, 10)).unwrap();
    let (native, t) = chain(
        FakeThumbnails {
            thumbnails: Some(BTreeMap::from([(file.clone(), os_png.clone())])),
            ..Default::default()
        },
        dir.path(),
    );
    assert_eq!(t.thumbnail(&file, 100), Some(os_png.clone()));
    assert_eq!(t.thumbnail(&file, 100), Some(os_png));
    assert_eq!(
        native.calls.load(Ordering::SeqCst),
        1,
        "the second ask is a cache hit"
    );
}

#[test]
fn without_an_os_thumbnail_our_decoder_shrinks_keeping_the_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let file = png_file(dir.path(), "wide.png", 1000, 500);
    let (_, t) = chain(
        FakeThumbnails {
            thumbnails: Some(BTreeMap::new()),
            ..Default::default()
        },
        dir.path(),
    );
    assert_eq!(dims(&t.thumbnail(&file, 128).unwrap()), (128, 64));
}

#[test]
fn a_machine_without_a_generator_still_gets_thumbnails_and_small_images_are_not_enlarged() {
    let dir = tempfile::tempdir().unwrap();
    let small = png_file(dir.path(), "small.png", 20, 10);
    let (_, t) = chain(FakeThumbnails::default(), dir.path());
    assert_eq!(dims(&t.thumbnail(&small, 256).unwrap()), (20, 10));
}

#[test]
fn a_file_nobody_can_thumbnail_has_none_and_the_answer_is_cached() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.bin");
    std::fs::write(&file, b"just bytes").unwrap();
    let (native, t) = chain(
        FakeThumbnails {
            thumbnails: Some(BTreeMap::new()),
            ..Default::default()
        },
        dir.path(),
    );
    assert_eq!(t.thumbnail(&file, 128), None);
    assert_eq!(t.thumbnail(&file, 128), None);
    assert_eq!(
        native.calls.load(Ordering::SeqCst),
        1,
        "\"none\" is remembered too"
    );
}

#[test]
fn a_missing_file_has_no_thumbnail_and_leaves_no_cache_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (_, t) = chain(FakeThumbnails::default(), dir.path());
    assert_eq!(t.thumbnail(&dir.path().join("gone.png"), 64), None);
    assert_eq!(t.cache().total_bytes(), 0);
}

#[test]
fn a_changed_file_gets_a_new_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let file = png_file(dir.path(), "a.png", 200, 200);
    let (native, t) = chain(
        FakeThumbnails {
            thumbnails: Some(BTreeMap::new()),
            ..Default::default()
        },
        dir.path(),
    );
    let first = t.thumbnail(&file, 64).unwrap();
    // Rewritten with other content and (by force) a later mtime.
    image::RgbImage::from_pixel(300, 100, image::Rgb([255, 0, 0]))
        .save(&file)
        .unwrap();
    std::fs::File::options()
        .append(true)
        .open(&file)
        .unwrap()
        .set_modified(SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    let second = t.thumbnail(&file, 64).unwrap();
    assert_ne!(first, second);
    assert_eq!(dims(&second), (64, 21));
    assert_eq!(native.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn the_cache_evicts_the_least_recently_used_when_over_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let cache = ThumbCache::open(dir.path().join("c"), 100).unwrap();
    let key = |n: i64| Key::new(&SALT, Path::new("/f"), 64, n);
    let png = |len: usize| Cached::Png(vec![1; len]);
    cache.put(&key(1), &png(40));
    cache.put(&key(2), &png(40));
    // Using 1 makes 2 the oldest.
    assert!(cache.get(&key(1)).is_some());
    cache.put(&key(3), &png(40));
    assert!(cache.total_bytes() <= 100);
    assert!(cache.get(&key(2)).is_none(), "the least recently used went");
    assert!(cache.get(&key(1)).is_some());
    assert!(cache.get(&key(3)).is_some());
}

#[test]
fn the_cache_survives_a_restart_and_drops_unfinished_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c");
    let key = Key::new(&SALT, Path::new("/f"), 64, 1);
    {
        let cache = ThumbCache::open(path.clone(), DEFAULT_CAP).unwrap();
        cache.put(&key, &Cached::Png(vec![7; 10]));
        cache.put(
            &Key::new(&SALT, Path::new("/g"), 64, 1),
            &Cached::NoThumbnail,
        );
    }
    std::fs::write(path.join("half-written.png.tmp"), b"x").unwrap();
    let cache = ThumbCache::open(path.clone(), DEFAULT_CAP).unwrap();
    assert_eq!(cache.get(&key), Some(Cached::Png(vec![7; 10])));
    assert_eq!(
        cache.get(&Key::new(&SALT, Path::new("/g"), 64, 1)),
        Some(Cached::NoThumbnail)
    );
    assert!(!path.join("half-written.png.tmp").exists());
}

#[test]
fn an_oversized_cache_is_trimmed_when_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c");
    {
        let cache = ThumbCache::open(path.clone(), DEFAULT_CAP).unwrap();
        for n in 0..10 {
            cache.put(
                &Key::new(&SALT, Path::new("/f"), 64, n),
                &Cached::Png(vec![0; 100]),
            );
        }
    }
    let cache = ThumbCache::open(path, 500).unwrap();
    assert!(cache.total_bytes() <= 500);
}

#[test]
fn the_cache_has_its_own_salt_so_names_differ_between_installs_and_stay_the_same_in_one() {
    let dir = tempfile::tempdir().unwrap();
    let a = ThumbCache::open(dir.path().join("a"), DEFAULT_CAP).unwrap();
    let b = ThumbCache::open(dir.path().join("b"), DEFAULT_CAP).unwrap();
    let again = ThumbCache::open(dir.path().join("a"), DEFAULT_CAP).unwrap();
    let path = Path::new("/x/photo.jpg");
    assert_ne!(a.key(path, 64, 1), b.key(path, 64, 1));
    assert_eq!(a.key(path, 64, 1), again.key(path, 64, 1));
}

#[cfg(unix)]
#[test]
fn the_cache_folder_and_its_files_are_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c");
    let cache = ThumbCache::open(path.clone(), DEFAULT_CAP).unwrap();
    let key = cache.key(Path::new("/f"), 64, 1);
    cache.put(&key, &Cached::Png(vec![1, 2, 3]));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o700);
    assert_eq!(mode(&path.join(&key.0)), 0o600);
}

#[test]
fn concurrent_writers_of_one_entry_never_leave_a_torn_file_or_a_temporary() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Arc::new(ThumbCache::open(dir.path().join("c"), DEFAULT_CAP).unwrap());
    let key = cache.key(Path::new("/f"), 64, 1);
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (cache, key) = (cache.clone(), key.clone());
            std::thread::spawn(move || {
                for _ in 0..20 {
                    cache.put(&key, &Cached::Png(vec![9; 4096]));
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(cache.get(&key), Some(Cached::Png(vec![9; 4096])));
    let leftovers = std::fs::read_dir(dir.path().join("c"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn an_image_with_a_huge_side_is_refused_by_the_decoder_limits() {
    let dir = tempfile::tempdir().unwrap();
    // A tiny file that claims 20000 x 20000 pixels: a grey 1-bit PNG header would do, but the
    // simplest honest fixture is a real PNG of that width and one row.
    let file = dir.path().join("wide.png");
    image::GrayImage::new(20_000, 1).save(&file).unwrap();
    let (_, t) = chain(
        FakeThumbnails {
            thumbnails: Some(BTreeMap::new()),
            ..Default::default()
        },
        dir.path(),
    );
    assert_eq!(t.thumbnail(&file, 128), None);
}

#[test]
fn cached_never_makes_a_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let file = png_file(dir.path(), "a.png", 200, 200);
    let (native, t) = chain(
        FakeThumbnails {
            thumbnails: Some(BTreeMap::new()),
            ..Default::default()
        },
        dir.path(),
    );
    assert_eq!(t.cached(&file, 64), None);
    assert_eq!(native.calls.load(Ordering::SeqCst), 0);
    let made = t.thumbnail(&file, 64).unwrap();
    assert_eq!(t.cached(&file, 64), Some(made));
}
