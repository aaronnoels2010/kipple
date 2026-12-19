// SPDX-License-Identifier: GPL-3.0-or-later
//! Lexical path checks shared by Locations, protected paths and the validator.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf, Prefix};

/// A path as bytes, losslessly, for storage on this machine: the raw bytes on Unix (names needn't
/// be UTF-8), little-endian UTF-16 code units on Windows (names needn't be valid UTF-16). The one
/// owner of the format: index.db's BLOB columns and stored plans both use it, so it must never
/// change. It never has to travel between OSes.
#[cfg(unix)]
pub fn to_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

/// The inverse of [`to_bytes`].
#[cfg(unix)]
pub fn from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}

#[cfg(windows)]
pub fn to_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
pub fn from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    std::ffi::OsString::from_wide(&units).into()
}

/// `name` in the folder `dir`, appended as text. `Path::join` lets a name with a root or a drive
/// (`/x`, or `a:b` on Windows) replace `dir`; this way the result stays in the folder and the
/// name rules see (and refuse) the name.
pub fn child(dir: &Path, name: &OsStr) -> PathBuf {
    let mut path = dir.as_os_str().to_owned();
    let ends_in_separator = path
        .as_encoded_bytes()
        .last()
        .is_some_and(|&b| std::path::is_separator(char::from(b)));
    if !ends_in_separator {
        path.push(std::path::MAIN_SEPARATOR_STR);
    }
    path.push(name);
    path.into()
}

/// Whether `path` is `root` or lies inside it, compared component by component, ignoring case
/// when `case_sensitive` is false.
///
/// Purely lexical, and strict about it: a path with `..` anywhere is never inside, and an empty
/// or relative root contains nothing. Callers resolve symlinks first and pass Unicode in NFC
/// (macOS hands out NFD names), because that isn't normalised here. Names that aren't valid
/// UTF-8 are compared as bytes only, never "lossily".
pub fn is_within(root: &Path, path: &Path, case_sensitive: bool) -> bool {
    if !root.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let mut inner = path.components();
    root.components().all(|r| {
        inner
            .next()
            .is_some_and(|c| same_component(r, c, case_sensitive))
    })
}

fn same_component(a: Component, b: Component, case_sensitive: bool) -> bool {
    match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => same_prefix(a.kind(), b.kind()),
        _ => same_name(a.as_os_str(), b.as_os_str(), case_sensitive),
    }
}

/// Windows drive and share prefixes, with the verbatim forms (`\\?\C:`, `\\?\UNC\nas\share`,
/// which canonicalize returns) equal to the plain ones. Drive letters and server names are
/// always compared without case.
fn same_prefix(a: Prefix, b: Prefix) -> bool {
    fn plain(p: Prefix) -> Prefix {
        match p {
            Prefix::VerbatimDisk(d) => Prefix::Disk(d),
            Prefix::VerbatimUNC(server, share) => Prefix::UNC(server, share),
            other => other,
        }
    }
    match (plain(a), plain(b)) {
        (Prefix::Disk(x), Prefix::Disk(y)) => x.eq_ignore_ascii_case(&y),
        (Prefix::UNC(s1, h1), Prefix::UNC(s2, h2)) => {
            same_name(s1, s2, false) && same_name(h1, h2, false)
        }
        (x, y) => x == y,
    }
}

/// Whether two file names are the same, ignoring case when `case_sensitive` is false.
pub fn same_name(a: &OsStr, b: &OsStr, case_sensitive: bool) -> bool {
    if a == b {
        return true;
    }
    match (a.to_str(), b.to_str()) {
        (Some(a), Some(b)) => !case_sensitive && a.to_lowercase() == b.to_lowercase(),
        _ => false,
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn verbatim_and_plain_windows_prefixes_are_the_same_place() {
        assert!(is_within(
            Path::new(r"C:\Windows"),
            Path::new(r"\\?\C:\Windows\x.dll"),
            false
        ));
        assert!(is_within(
            Path::new(r"\\?\C:\Users"),
            Path::new(r"c:\users\zoe"),
            false
        ));
        assert!(is_within(
            Path::new(r"\\nas\share"),
            Path::new(r"\\?\UNC\nas\share\a.pdf"),
            false
        ));
        assert!(!is_within(
            Path::new(r"C:\Windows"),
            Path::new(r"\\?\D:\Windows\x"),
            false
        ));
    }
}
