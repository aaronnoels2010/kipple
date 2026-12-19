// SPDX-License-Identifier: GPL-3.0-or-later
//! `Thumbnails` port contract (ADR-0005): the fake and the real adapter of the OS the tests run
//! on obey the same rules. CI runs this on macOS, Windows and Ubuntu.
#![allow(clippy::disallowed_methods)]
// test fixtures write files

use std::collections::BTreeMap;
use std::path::Path;

use kipple_platform::fake::FakeThumbnails;
use kipple_platform::{NativeThumbnails, PortError, Thumbnails};

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend(data);
    out.extend(&body);
    out.extend(crc32(&body).to_be_bytes());
}

/// A `size`x`size` RGB PNG with a gradient, written with uncompressed deflate blocks.
fn png(size: u32) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..size {
        raw.push(0); // filter: none
        for x in 0..size {
            raw.extend([(x * 255 / size) as u8, (y * 255 / size) as u8, 128]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend(*block);
    }
    z.extend(adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(size.to_be_bytes());
    header.extend(size.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn dimensions(png: &[u8]) -> (u32, u32) {
    let word = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (word(16), word(20))
}

#[test]
fn a_listed_path_gives_its_png_and_any_other_has_none() {
    let path = Path::new("/a/photo.heic");
    let fake = FakeThumbnails {
        thumbnails: Some(BTreeMap::from([(path.to_path_buf(), png(8))])),
        ..FakeThumbnails::default()
    };
    assert_eq!(fake.thumbnail(path, 64).unwrap(), Some(png(8)));
    assert_eq!(fake.thumbnail(Path::new("/a/other"), 64).unwrap(), None);
}

#[test]
fn a_fake_without_a_generator_is_unsupported() {
    let fake = FakeThumbnails::default();
    assert!(matches!(
        fake.thumbnail(Path::new("/a"), 64),
        Err(PortError::Unsupported)
    ));
}

/// The real adapter on a real PNG: whatever the OS answers must be a PNG that fits `size`, or
/// "none"/"unsupported" (a headless runner may have no generator). macOS always has one.
#[test]
fn the_native_adapter_gives_a_png_that_fits_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("picture.png");
    std::fs::write(&file, png(300)).unwrap();
    match NativeThumbnails::new().thumbnail(&file, 64) {
        Ok(Some(bytes)) => {
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "a PNG");
            let (w, h) = dimensions(&bytes);
            assert!(w > 0 && h > 0, "{w}x{h}");
            // Some generators answer at 2x for retina; none should come close to the original.
            assert!(w.max(h) <= 256, "{w}x{h}");
        }
        Ok(None) | Err(PortError::Unsupported) => {
            if cfg!(target_os = "macos") {
                panic!("QuickLook must thumbnail a PNG on macOS");
            }
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn the_native_adapter_never_panics_on_a_missing_or_broken_file() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("broken.png");
    std::fs::write(&broken, b"not an image").unwrap();
    for path in [dir.path().join("missing.png"), broken] {
        let _ = NativeThumbnails::new().thumbnail(&path, 64);
    }
}
