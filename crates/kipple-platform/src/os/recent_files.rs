// SPDX-License-Identifier: GPL-3.0-or-later
//! Readers of the "recent files" lists the desktops keep: GTK's `recently-used.xbel`, KDE's
//! `RecentDocuments/*.desktop` and Windows' Recent `.lnk` shortcuts. They work on bytes or
//! text, so they're tested on every OS; only the adapters that call them are OS-specific.

// Each OS calls only its own readers; the tests run all of them on every OS.
#![allow(dead_code)]

use std::path::PathBuf;

use kipple_core::time::Timestamp;

/// Local files in a `recently-used.xbel` (a `file://` bookmark per file), each with the time it
/// was last visited, else last modified in the list. Other URIs (web pages, `smb://`) and
/// bookmarks without a time are skipped.
pub(crate) fn parse_xbel(text: &str) -> Vec<(PathBuf, Timestamp)> {
    let mut found = Vec::new();
    for tag in text.split("<bookmark ").skip(1) {
        let Some(end) = tag.find('>') else { continue };
        let tag = &tag[..end];
        let time = |name| attribute(tag, name).and_then(|t| Timestamp::from_rfc3339_utc(&t));
        let time = time("visited").or_else(|| time("modified"));
        let path = attribute(tag, "href").and_then(|uri| file_uri_path(&uri));
        if let Some((path, time)) = path.zip(time) {
            found.push((path, time));
        }
    }
    found
}

/// The value of `name="…"` in an XML start tag, with entities resolved. The name must start the
/// attribute: `added` doesn't match inside `xml:added`.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(at) = rest.find(name) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + name.len()..].trim_start();
        rest = &rest[at + name.len()..];
        if before.is_some_and(|c| !c.is_whitespace()) {
            continue;
        }
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else {
            continue;
        };
        let quote = value.chars().next().filter(|q| matches!(q, '"' | '\''))?;
        let value = &value[1..];
        return value.find(quote).map(|end| unescape_xml(&value[..end]));
    }
    None
}

fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest.find(';').and_then(|end| {
            let c = match &rest[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                n => {
                    let n = n.strip_prefix('#')?;
                    match n.strip_prefix(['x', 'X']) {
                        Some(hex) => char::from_u32(u32::from_str_radix(hex, 16).ok()?)?,
                        None => char::from_u32(n.parse().ok()?)?,
                    }
                }
            };
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The local path of a `file:///…` URI, percent-decoded. `None` for other schemes and for
/// remote hosts. An empty or `localhost` host is local.
pub(crate) fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = match rest.strip_prefix("localhost") {
        Some(path) => path,
        None => rest,
    };
    if !path.starts_with('/') {
        return None;
    }
    let bytes = percent_decode(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    #[cfg(not(unix))]
    String::from_utf8(bytes).ok().map(PathBuf::from)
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

/// The file a KDE `RecentDocuments/*.desktop` entry points at: its `URL=` line, in the
/// `[Desktop Entry]` group. KDE writes a `file://` URI; a plain absolute path is accepted too.
pub(crate) fn kde_recent_target(text: &str) -> Option<PathBuf> {
    let mut in_entry = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some(value) = line.strip_prefix("URL=") {
            let value = value.trim();
            return file_uri_path(value).or_else(|| {
                let path = PathBuf::from(value);
                path.is_absolute().then_some(path)
            });
        }
    }
    None
}

/// The target of a Windows shortcut (MS-SHLLINK): the local path in its LinkInfo block. `None`
/// for a shortcut without one (a network or shell-folder target) or a damaged file. Reads the
/// bytes only: nothing is resolved through the shell, so no drive spins up and no network is hit.
pub(crate) fn lnk_target(bytes: &[u8]) -> Option<PathBuf> {
    const HAS_TARGET_ID_LIST: u32 = 1;
    const HAS_LINK_INFO: u32 = 1 << 1;
    const VOLUME_ID_AND_LOCAL_BASE_PATH: usize = 1;
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    // The header: its size (always 0x4C) and the CLSID of a shell link.
    if u32_at(0)? != 0x4C
        || bytes.get(4..20)? != b"\x01\x14\x02\x00\x00\x00\x00\x00\xC0\x00\x00\x00\x00\x00\x00\x46"
    {
        return None;
    }
    let flags = u32_at(0x14)?;
    if flags & HAS_LINK_INFO == 0 {
        return None;
    }
    let mut info = 0x4C;
    if flags & HAS_TARGET_ID_LIST != 0 {
        let id_list = usize::from(u16::from_le_bytes(
            bytes.get(info..info + 2)?.try_into().ok()?,
        ));
        info += 2 + id_list;
    }
    let size = usize::try_from(u32_at(info)?).ok()?;
    let block = bytes.get(info..info.checked_add(size)?)?;
    let field = |at: usize| -> Option<usize> {
        usize::try_from(u32::from_le_bytes(block.get(at..at + 4)?.try_into().ok()?)).ok()
    };
    let header_size = field(4)?;
    if field(8)? & VOLUME_ID_AND_LOCAL_BASE_PATH == 0 {
        return None;
    }
    // Strings, NUL-terminated, at offsets from the start of the block.
    let ansi = |at: usize| -> Option<String> {
        let tail = block.get(at..)?;
        let end = tail.iter().position(|&b| b == 0)?;
        Some(String::from_utf8_lossy(&tail[..end]).into_owned())
    };
    let wide = |at: usize| -> Option<String> {
        let tail = block.get(at..)?;
        let units: Vec<u16> = tail
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .take_while(|&unit| unit != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    };
    // From header size 0x24 on, Unicode versions follow; they hold names the ANSI code page
    // can't.
    let full = if header_size >= 0x24 {
        let base = wide(field(0x1C)?)?;
        let suffix = wide(field(0x20)?)?;
        base + &suffix
    } else {
        ansi(field(0x10)?)? + &ansi(field(0x18)?)?
    };
    (!full.is_empty()).then(|| PathBuf::from(full))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xbel_bookmarks_give_local_files_with_their_newest_time() {
        let xbel = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks">
  <bookmark href="file:///home/zoe/My%20Docs/report%20%26%20notes.pdf" added="2026-10-01T08:00:00Z" modified="2026-10-02T09:00:00Z" visited="2026-10-21T10:20:30.5Z">
    <info><metadata owner="http://freedesktop.org"><bookmark:applications>
      <bookmark:application name="Evince" exec="evince %u" modified="2026-10-21T10:20:30Z" count="3"/>
    </bookmark:applications></metadata></info>
  </bookmark>
  <bookmark href='file://localhost/home/zoe/a&amp;b.txt' added="2026-10-01T08:00:00Z" modified="2026-10-03T00:00:00Z" visited="x"/>
  <bookmark href="https://example.com/page" modified="2026-10-03T00:00:00Z" visited="2026-10-03T00:00:00Z"/>
  <bookmark href="file:///home/zoe/no-time.txt"/>
  <bookmark href="file://nas/share/x.txt" modified="2026-10-03T00:00:00Z"/>
</xbel>"#;
        let found = parse_xbel(xbel);
        assert_eq!(
            found,
            [
                (
                    PathBuf::from("/home/zoe/My Docs/report & notes.pdf"),
                    Timestamp::from_rfc3339_utc("2026-10-21T10:20:30.5Z").unwrap()
                ),
                (
                    PathBuf::from("/home/zoe/a&b.txt"),
                    Timestamp::from_rfc3339_utc("2026-10-03T00:00:00Z").unwrap()
                ),
            ],
            "the visited time, else modified; no web pages, remote hosts or untimed bookmarks"
        );
    }

    #[test]
    fn an_empty_or_broken_xbel_has_no_files() {
        assert!(parse_xbel("").is_empty());
        assert!(parse_xbel("<xbel><bookmark href=\"file:///a\" visited=").is_empty());
    }

    #[test]
    fn xml_entities_and_uri_escapes_are_resolved() {
        assert_eq!(
            unescape_xml("a&amp;b &#65;&#x42; &bogus; &"),
            "a&b AB &bogus; &"
        );
        assert_eq!(
            file_uri_path("file:///tmp/caf%C3%A9.txt"),
            Some(PathBuf::from("/tmp/café.txt"))
        );
        assert_eq!(file_uri_path("file:///tmp/%zz"), None);
        assert_eq!(file_uri_path("file:///tmp/%4"), None);
        assert_eq!(file_uri_path("http://example.com/a"), None);
        assert_eq!(file_uri_path("file://host/a"), None);
    }

    #[test]
    fn kde_entries_point_at_a_file_by_uri_or_path() {
        let entry = "[Desktop Entry]\nIcon=application-pdf\nName=Report\nType=Link\nURL=file:///home/zoe/Report%201.pdf\n";
        assert_eq!(
            kde_recent_target(entry),
            Some(PathBuf::from("/home/zoe/Report 1.pdf"))
        );
        assert_eq!(
            kde_recent_target("[Desktop Entry]\nURL=/home/zoe/a.txt\n"),
            Some(PathBuf::from("/home/zoe/a.txt"))
        );
        for no in [
            "[Desktop Entry]\nName=x\n",
            "[Other]\nURL=file:///a\n",
            "[Desktop Entry]\nURL=https://example.com/\n",
            "",
        ] {
            assert_eq!(kde_recent_target(no), None, "{no}");
        }
    }

    /// A shortcut as Windows writes it, with a LinkInfo block holding `base` + `suffix`, in
    /// ANSI, and in Unicode too when `unicode`.
    fn lnk(id_list: Option<&[u8]>, base: &str, suffix: &str, unicode: bool) -> Vec<u8> {
        let mut out = vec![0x4C, 0, 0, 0];
        out.extend(b"\x01\x14\x02\x00\x00\x00\x00\x00\xC0\x00\x00\x00\x00\x00\x00\x46");
        let flags: u32 = 2 | u32::from(id_list.is_some());
        out.extend(flags.to_le_bytes());
        out.resize(0x4C, 0);
        if let Some(list) = id_list {
            out.extend((list.len() as u16).to_le_bytes());
            out.extend(list);
        }
        let header: u32 = if unicode { 0x24 } else { 0x1C };
        let volume_id = [0x10, 0, 0, 0, 3, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0]; // minimal
        let mut strings = Vec::new();
        let at = |bytes: &[u8], strings: &mut Vec<u8>| {
            let offset = header + volume_id.len() as u32 + strings.len() as u32;
            strings.extend(bytes);
            offset
        };
        let base_at = at(&[base.as_bytes(), b"\0"].concat(), &mut strings);
        let suffix_at = at(&[suffix.as_bytes(), b"\0"].concat(), &mut strings);
        let wide = |s: &str| -> Vec<u8> {
            s.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        let (base_w, suffix_w) = if unicode {
            (
                at(&wide(base), &mut strings),
                at(&wide(suffix), &mut strings),
            )
        } else {
            (0, 0)
        };
        let size = header + volume_id.len() as u32 + strings.len() as u32;
        out.extend(size.to_le_bytes());
        out.extend(header.to_le_bytes());
        out.extend(1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
        out.extend(header.to_le_bytes()); // VolumeIDOffset
        out.extend(base_at.to_le_bytes());
        out.extend(0u32.to_le_bytes()); // CommonNetworkRelativeLinkOffset
        out.extend(suffix_at.to_le_bytes());
        if unicode {
            out.extend(base_w.to_le_bytes());
            out.extend(suffix_w.to_le_bytes());
        }
        out.extend(volume_id);
        out.extend(strings);
        out
    }

    #[test]
    fn a_shortcuts_target_is_its_local_base_path_and_suffix() {
        let id_list = [3u8; 10];
        let bytes = lnk(
            Some(&id_list),
            r"C:\Users\zoe",
            r"\Documents\report.pdf",
            false,
        );
        assert_eq!(
            lnk_target(&bytes),
            Some(PathBuf::from(r"C:\Users\zoe\Documents\report.pdf"))
        );
        let bytes = lnk(None, r"D:\Fotos", r"\Zoë.png", true);
        assert_eq!(
            lnk_target(&bytes),
            Some(PathBuf::from(r"D:\Fotos\Zoë.png")),
            "Unicode wins"
        );
    }

    #[test]
    fn damaged_or_foreign_shortcuts_have_no_target() {
        let good = lnk(None, r"C:\a", r"\b.txt", true);
        assert!(lnk_target(&good).is_some());
        for len in [0, 10, 0x4C, 0x50, good.len() - 4] {
            assert_eq!(lnk_target(&good[..len]), None, "cut at {len}");
        }
        let mut other = good.clone();
        other[4] = 0;
        assert_eq!(lnk_target(&other), None, "not a shell link");
        let mut no_info = good.clone();
        no_info[0x14] = 0;
        assert_eq!(lnk_target(&no_info), None, "no LinkInfo block");
        let mut network = good;
        network[0x4C + 8] = 2; // CommonNetworkRelativeLink only
        assert_eq!(lnk_target(&network), None);
    }
}
