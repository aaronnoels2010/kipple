// SPDX-License-Identifier: GPL-3.0-or-later
//! Paths as BLOBs, losslessly, in the format `kipple_core::paths::to_bytes` owns (the raw bytes on
//! Unix, little-endian UTF-16 on Windows). The index is local, so it never travels between OSes.

use std::path::{Path, PathBuf};

pub fn encode(path: &Path) -> Vec<u8> {
    kipple_core::paths::to_bytes(path)
}

pub fn decode(bytes: &[u8]) -> PathBuf {
    kipple_core::paths::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for path in [
            "/Users/zoë/Belastingen 2025/aangifte.pdf",
            r"C:\Users\Zoë\x.txt",
            "",
            "日本語/写真.jpg",
        ] {
            assert_eq!(decode(&encode(Path::new(path))), Path::new(path));
        }
    }

    /// index.db's on-disk format: a change here would make every stored path unreadable.
    #[cfg(unix)]
    #[test]
    fn the_stored_format_is_the_raw_bytes() {
        assert_eq!(encode(Path::new("/a/é")), b"/a/\xc3\xa9");
    }

    #[cfg(windows)]
    #[test]
    fn the_stored_format_is_little_endian_utf16() {
        assert_eq!(encode(Path::new("é:")), [0xe9, 0x00, b':', 0x00]);
    }

    #[cfg(unix)]
    #[test]
    fn keeps_names_that_are_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/mnt/usb/caf\xe9.txt"));
        assert_eq!(decode(&encode(path)), path);
    }
}
