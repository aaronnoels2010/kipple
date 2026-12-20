// SPDX-License-Identifier: GPL-3.0-or-later
//! What a zip archive holds, read from its central directory (the listing at its end): names and
//! uncompressed sizes, without extracting or decompressing anything. `archive_extracted` (K-5.4)
//! compares it with the folder beside the archive. ZIP64 archives (over 4 GiB or 65,535 entries)
//! are read too. Anything unexpected is `None`: the detector then can't vouch for the folder.

use std::io::{Read, Seek, SeekFrom};

/// One file in an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Its path inside the archive, as components (`["photos", "a.jpg"]`): never empty, never
    /// `..` or absolute.
    pub components: Vec<String>,
    /// Uncompressed, in bytes.
    pub size: u64,
}

/// The most entries read: an archive with more is not compared.
pub const MAX_ENTRIES: usize = 20_000;
/// The largest central directory read (names and headers): MAX_ENTRIES with long names fit.
const MAX_DIRECTORY: u64 = 16 * 1024 * 1024;

const EOCD: u32 = 0x0605_4b50;
const EOCD_LEN: usize = 22;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const ZIP64_EOCD: u32 = 0x0606_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn read_at(file: &mut (impl Read + Seek), at: u64, len: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(len).ok()?);
    file.take(len).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == len).then_some(bytes)
}

/// The files (not folders) listed by the zip archive `file` of `len` bytes. `None` when it isn't
/// a zip, is damaged or encrypted in its listing, or lists more than [`MAX_ENTRIES`].
pub fn zip_listing(file: &mut (impl Read + Seek), len: u64) -> Option<Vec<ArchiveEntry>> {
    // The end record is in the last 22 bytes, plus a comment of up to 64 KiB.
    let tail_len = len.min(EOCD_LEN as u64 + 65_535);
    let tail_start = len - tail_len;
    let tail = read_at(file, tail_start, tail_len)?;
    let at = (0..=tail.len().checked_sub(EOCD_LEN)?)
        .rev()
        .find(|&i| u32_at(&tail, i) == Some(EOCD))?;
    let mut count = u64::from(u16_at(&tail, at + 10)?);
    let mut dir_len = u64::from(u32_at(&tail, at + 12)?);
    let mut dir_start = u64::from(u32_at(&tail, at + 16)?);
    if count == 0xFFFF || dir_len == 0xFFFF_FFFF || dir_start == 0xFFFF_FFFF {
        // ZIP64: a locator right before the end record says where the real one is.
        let locator_at = (tail_start + at as u64).checked_sub(20)?;
        let locator = read_at(file, locator_at, 20)?;
        if u32_at(&locator, 0)? != ZIP64_LOCATOR {
            return None;
        }
        let record = read_at(file, u64_at(&locator, 8)?, 56)?;
        if u32_at(&record, 0)? != ZIP64_EOCD {
            return None;
        }
        count = u64_at(&record, 32)?;
        dir_len = u64_at(&record, 40)?;
        dir_start = u64_at(&record, 48)?;
    }
    if count > MAX_ENTRIES as u64
        || dir_len > MAX_DIRECTORY
        || dir_start.checked_add(dir_len)? > len
    {
        return None;
    }
    let dir = read_at(file, dir_start, dir_len)?;
    let mut entries = Vec::new();
    let mut at = 0usize;
    for _ in 0..count {
        if u32_at(&dir, at)? != CENTRAL_HEADER {
            return None;
        }
        let size32 = u32_at(&dir, at + 24)?;
        let name_len = usize::from(u16_at(&dir, at + 28)?);
        let extra_len = usize::from(u16_at(&dir, at + 30)?);
        let comment_len = usize::from(u16_at(&dir, at + 32)?);
        let name = dir.get(at + 46..at + 46 + name_len)?;
        let extra = dir.get(at + 46 + name_len..at + 46 + name_len + extra_len)?;
        at += 46 + name_len + extra_len + comment_len;
        let size = if size32 == 0xFFFF_FFFF {
            zip64_size(extra)?
        } else {
            u64::from(size32)
        };
        let name = String::from_utf8_lossy(name).replace('\\', "/");
        if name.ends_with('/') {
            continue; // a folder
        }
        let components: Vec<String> = name
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .map(str::to_owned)
            .collect();
        if name.starts_with('/') || components.is_empty() || components.iter().any(|c| c == "..") {
            return None;
        }
        entries.push(ArchiveEntry { components, size });
    }
    Some(entries)
}

/// The uncompressed size in a ZIP64 extra field (ID 1), where it comes first.
fn zip64_size(mut extra: &[u8]) -> Option<u64> {
    while extra.len() >= 4 {
        let id = u16_at(extra, 0)?;
        let len = usize::from(u16_at(extra, 2)?);
        let body = extra.get(4..4 + len)?;
        if id == 1 {
            return u64_at(body, 0);
        }
        extra = &extra[4 + len..];
    }
    None
}

#[cfg(test)]
#[path = "../tests/index_world/zip.rs"]
mod zip_fixture;

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::zip_fixture::zip;
    use super::*;

    fn list(bytes: &[u8]) -> Option<Vec<ArchiveEntry>> {
        zip_listing(&mut Cursor::new(bytes), bytes.len() as u64)
    }

    #[test]
    fn a_zip_lists_its_files_with_their_sizes_and_skips_folders() {
        let bytes = zip(&[
            ("photos/", b""),
            ("photos/a.jpg", b"abc"),
            ("b.txt", b"hello"),
        ]);
        let entries = list(&bytes).unwrap();
        assert_eq!(
            entries,
            [
                ArchiveEntry {
                    components: vec!["photos".into(), "a.jpg".into()],
                    size: 3
                },
                ArchiveEntry {
                    components: vec!["b.txt".into()],
                    size: 5
                },
            ]
        );
    }

    #[test]
    fn what_is_no_zip_or_escapes_its_folder_is_not_listed() {
        assert_eq!(list(b"not a zip at all, just text"), None);
        assert_eq!(list(b""), None);
        assert_eq!(list(&zip(&[("../evil", b"x")])), None);
        assert_eq!(list(&zip(&[("/abs", b"x")])), None);
        let mut cut = zip(&[("a", b"x")]);
        cut.truncate(cut.len() - 30);
        assert_eq!(list(&cut), None, "damaged");
    }
}
