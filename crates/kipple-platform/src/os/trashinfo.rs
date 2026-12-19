// SPDX-License-Identifier: GPL-3.0-or-later
//! `.trashinfo` files of the freedesktop Trash (K-4.6): which file an entry was, so a new entry
//! can be matched to the path that was just trashed without listing the whole Trash.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// The original path from the text of a `.trashinfo`. A relative `Path=` (a Trash on another
/// volume) is relative to `topdir`, the volume's mount point.
pub(crate) fn original_path(text: &str, topdir: &Path) -> Option<PathBuf> {
    let value = text
        .lines()
        .skip_while(|line| line.trim() != "[Trash Info]")
        .find_map(|line| line.strip_prefix("Path="))?;
    let path = PathBuf::from(OsString::from_vec(percent_decode(value)?));
    Some(if path.is_absolute() {
        path
    } else {
        topdir.join(path)
    })
}

fn percent_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_path_is_decoded() {
        let text =
            "[Trash Info]\nPath=/home/zoe/my%20file%C3%A9.txt\nDeletionDate=2026-01-01T00:00:00\n";
        assert_eq!(
            original_path(text, Path::new("/mnt/usb")),
            Some(PathBuf::from("/home/zoe/my fileé.txt"))
        );
    }

    #[test]
    fn relative_path_is_under_the_topdir() {
        let text = "[Trash Info]\nPath=docs/a.txt\n";
        assert_eq!(
            original_path(text, Path::new("/mnt/usb")),
            Some(PathBuf::from("/mnt/usb/docs/a.txt"))
        );
    }

    #[test]
    fn broken_text_gives_nothing() {
        assert_eq!(original_path("Path=/a", Path::new("/")), None);
        assert_eq!(
            original_path("[Trash Info]\nPath=/a%zz", Path::new("/")),
            None
        );
        assert_eq!(
            original_path("[Trash Info]\nPath=/a%4", Path::new("/")),
            None
        );
    }
}
