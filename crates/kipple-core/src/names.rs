// SPDX-License-Identifier: GPL-3.0-or-later
//! Name validity per target OS (ARCHITECTURE §7.2), and the keys that tell whether two names
//! are the same file-system entry.
//!
//! The rules are chosen by the *target*, never the host: a plan for a USB stick formatted as
//! exFAT must obey the Windows rules even when Kipple runs on a Mac, and the tests check the
//! Windows rules on every host. Everything here is lexical and pure.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

/// A family of file-system naming rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameRules {
    /// NTFS, ReFS, exFAT, FAT32 and SMB shares: also the strictest, so a Windows-formatted drive
    /// mounted on macOS or Linux is checked with it.
    Windows,
    /// APFS and HFS+.
    MacOs,
    /// ext4, btrfs, xfs and friends: only `/` and NUL are off limits.
    Linux,
}

impl NameRules {
    pub const ALL: &'static [NameRules] = &[Self::Windows, Self::MacOs, Self::Linux];

    /// The stable code used in Issue parameters. Never change an existing one.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Linux => "linux",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }

    /// The longest name (one path component): UTF-16 units on Windows, UTF-8 bytes elsewhere.
    pub const fn max_name_len(self) -> usize {
        255
    }

    /// The longest whole path, measured like [`NameRules::max_name_len`].
    ///
    /// Windows: `MAX_PATH` (260) minus the terminating NUL. Long-path support depends on an
    /// application manifest and a registry switch, so Kipple doesn't rely on it.
    pub const fn max_path_len(self) -> usize {
        match self {
            Self::Windows => 259,
            Self::MacOs => 1023,
            Self::Linux => 4095,
        }
    }

    /// Whether `name` (one path component) is acceptable.
    pub fn check_name(self, name: &OsStr) -> Result<(), NameProblem> {
        if name.is_empty() {
            return Err(NameProblem::Empty);
        }
        let Some(text) = name.to_str() else {
            // A Unix name that isn't UTF-8 can't exist on a Windows-style volume, and Kipple
            // never writes one anywhere else (it only moves such a file under its own name).
            return match self {
                Self::Windows => Err(NameProblem::NotUnicode),
                Self::MacOs | Self::Linux => {
                    byte_len_check(name.len(), self.max_name_len(), NameProblem::TooLong)
                }
            };
        };
        if text == "." || text == ".." {
            return Err(NameProblem::DotName);
        }
        if let Some(c) = text.chars().find(|&c| self.is_illegal_char(c)) {
            return Err(NameProblem::IllegalChar(c));
        }
        if self == Self::Windows {
            if text.ends_with('.') {
                return Err(NameProblem::TrailingDot);
            }
            if text.ends_with(' ') {
                return Err(NameProblem::TrailingSpace);
            }
            if let Some(reserved) = windows_reserved(text) {
                return Err(NameProblem::ReservedName(reserved));
            }
        }
        let len = match self {
            Self::Windows => text.encode_utf16().count(),
            Self::MacOs | Self::Linux => text.len(),
        };
        byte_len_check(len, self.max_name_len(), NameProblem::TooLong)
    }

    /// [`NameRules::check_name`], plus: a name Kipple composes itself (a rename) must be in NFC.
    /// macOS hands out NFD names, and the same text in two forms would look like two different
    /// names to the plan but one entry to APFS.
    pub fn check_new_name(self, name: &OsStr) -> Result<(), NameProblem> {
        self.check_name(name)?;
        match name.to_str() {
            Some(text) if !is_nfc(text) => Err(NameProblem::NotNormalised),
            _ => Ok(()),
        }
    }

    /// Whether a whole path fits.
    pub fn check_path(self, path: &Path) -> Result<(), NameProblem> {
        let text = path.to_string_lossy();
        let len = match self {
            Self::Windows => text.encode_utf16().count(),
            Self::MacOs | Self::Linux => path.as_os_str().len(),
        };
        byte_len_check(len, self.max_path_len(), NameProblem::PathTooLong)
    }

    fn is_illegal_char(self, c: char) -> bool {
        match self {
            Self::Windows => {
                c < '\u{20}' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            }
            // `:` is the old HFS separator: Finder shows it as `/` and the other way round.
            Self::MacOs => matches!(c, '/' | ':' | '\0'),
            Self::Linux => matches!(c, '/' | '\0'),
        }
    }
}

fn byte_len_check(
    len: usize,
    max: usize,
    problem: fn(usize) -> NameProblem,
) -> Result<(), NameProblem> {
    if len > max { Err(problem(max)) } else { Ok(()) }
}

/// The device names Windows reserves, with or without an extension (`CON.txt`), whatever the
/// case, and also followed by spaces (`CON .txt`).
fn windows_reserved(name: &str) -> Option<String> {
    let base = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = base.to_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        upper.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n.chars().collect::<Vec<_>>()[..],
                ['0'..='9' | '¹' | '²' | '³']
            )
        })
    });
    reserved.then_some(upper)
}

/// Why a name was refused. Codes and parameters only (ADR-0004).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameProblem {
    Empty,
    /// `.` or `..`.
    DotName,
    /// A character the OS forbids in names (`:` on Windows, `/` everywhere).
    IllegalChar(char),
    /// A Windows device name (`CON`, `NUL`, `COM1`…), as upper case.
    ReservedName(String),
    TrailingDot,
    TrailingSpace,
    /// The name is longer than this many UTF-16 units (Windows) or bytes.
    TooLong(usize),
    /// The whole path is longer than this many UTF-16 units (Windows) or bytes.
    PathTooLong(usize),
    /// The name isn't valid Unicode, so a Windows-style volume can't hold it.
    NotUnicode,
    /// A new name that isn't in NFC.
    NotNormalised,
}

impl NameProblem {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::DotName => "dot_name",
            Self::IllegalChar(_) => "illegal_char",
            Self::ReservedName(_) => "reserved_name",
            Self::TrailingDot => "trailing_dot",
            Self::TrailingSpace => "trailing_space",
            Self::TooLong(_) => "too_long",
            Self::PathTooLong(_) => "path_too_long",
            Self::NotUnicode => "not_unicode",
            Self::NotNormalised => "not_normalised",
        }
    }
}

/// Whether `text` is in Unicode normalisation form C.
pub fn is_nfc(text: &str) -> bool {
    match is_nfc_quick(text.chars()) {
        IsNormalized::Yes => true,
        IsNormalized::No => false,
        IsNormalized::Maybe => text.nfc().eq(text.chars()),
    }
}

/// What a Windows file system sees in a name: a trailing dot or space is dropped (`Windows.` is
/// `Windows`) and an alternate data stream suffix is not part of the name (`file.txt:stream`).
/// Compare protected names on this, so `C:\Windows.` can't slip past a check for `Windows`.
pub fn windows_canonical_name(name: &str) -> &str {
    let base = name.split(':').next().unwrap_or(name);
    base.trim_end_matches(['.', ' '])
}

/// Whether `name` looks like a Windows 8.3 short name (`PROGRA~1`, `DOCUME~1.TXT`): the same
/// folder under another spelling, which a lexical check can't tell from the long name.
pub fn looks_like_short_name(name: &str) -> bool {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    // A short name keeps at least one character of the long name before `~N`.
    let tail = stem.rfind('~').filter(|&i| i > 0).map(|i| &stem[i + 1..]);
    stem.len() <= 8
        && ext.len() <= 3
        && tail.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// What two names must have in common to be one entry on a volume: case is ignored on a
/// case-insensitive one, and normalisation form on one that normalises names (APFS, HFS+). Text
/// that isn't valid Unicode is compared as it is.
pub fn name_key(name: &OsStr, case_sensitive: bool, normalises: bool) -> OsString {
    let Some(text) = name.to_str() else {
        return name.to_os_string();
    };
    let mut key: String = if normalises {
        text.nfc().collect()
    } else {
        text.to_owned()
    };
    if !case_sensitive {
        // Per character: `str::to_lowercase` would turn a final `Σ` into `ς`, so `ΣΟΦΟΣ` and
        // `σοφοσ` would be two names where a file system sees one.
        key = key.chars().flat_map(char::to_lowercase).collect();
        if normalises {
            // Lower-casing can un-compose (`İ`), so settle the form again.
            key = key.nfc().collect();
        }
    }
    key.into()
}

/// [`name_key`] for every component of `path`: equal keys mean the same entry on that volume.
pub fn path_key(path: &Path, case_sensitive: bool, normalises: bool) -> Vec<OsString> {
    path.components()
        .map(|c| name_key(c.as_os_str(), case_sensitive, normalises))
        .collect()
}

/// A rename from `from` to `to` (full paths) that changes nothing a volume tells apart: only
/// letter case or Unicode form, anywhere in the path, so the folder is the same one too. On a
/// volume that ignores that, it must go through a temporary name (two journaled steps), because
/// the target "already exists": it is the file itself.
pub fn is_case_only_change(from: &Path, to: &Path, case_sensitive: bool, normalises: bool) -> bool {
    from != to
        && path_key(from, case_sensitive, normalises) == path_key(to, case_sensitive, normalises)
}

#[cfg(test)]
mod tests {
    use super::*;
    use NameProblem::*;
    use NameRules::*;

    fn check(rules: NameRules, name: &str) -> Result<(), NameProblem> {
        rules.check_name(OsStr::new(name))
    }

    #[test]
    fn windows_rules_apply_on_every_host() {
        #[rustfmt::skip]
        let cases: &[(&str, Result<(), NameProblem>)] = &[
            ("report.pdf", Ok(())),
            ("Zoë's notes (2).txt", Ok(())),
            ("", Err(Empty)),
            (".", Err(DotName)),
            ("..", Err(DotName)),
            ("a<b", Err(IllegalChar('<'))),
            ("a>b", Err(IllegalChar('>'))),
            ("a:b", Err(IllegalChar(':'))),
            ("a\"b", Err(IllegalChar('"'))),
            ("a/b", Err(IllegalChar('/'))),
            ("a\\b", Err(IllegalChar('\\'))),
            ("a|b", Err(IllegalChar('|'))),
            ("a?b", Err(IllegalChar('?'))),
            ("a*b", Err(IllegalChar('*'))),
            ("a\tb", Err(IllegalChar('\t'))),
            ("a\0b", Err(IllegalChar('\0'))),
            ("a.", Err(TrailingDot)),
            ("a...", Err(TrailingDot)),
            ("a ", Err(TrailingSpace)),
            ("CON", Err(ReservedName("CON".into()))),
            ("con", Err(ReservedName("CON".into()))),
            ("Con.txt", Err(ReservedName("CON".into()))),
            ("nul.tar.gz", Err(ReservedName("NUL".into()))),
            ("AUX", Err(ReservedName("AUX".into()))),
            ("PRN.log", Err(ReservedName("PRN".into()))),
            ("COM1", Err(ReservedName("COM1".into()))),
            ("lpt9.txt", Err(ReservedName("LPT9".into()))),
            ("COM²", Err(ReservedName("COM²".into()))),
            ("CON .txt", Err(ReservedName("CON".into()))),
            ("CONIN$", Err(ReservedName("CONIN$".into()))),
            ("COM10", Ok(())),
            ("CONSOLE", Ok(())),
            ("CON-1.txt", Ok(())),
            ("xCON", Ok(())),
            (".con", Ok(())),
        ];
        for (name, expected) in cases {
            assert_eq!(&check(Windows, name), expected, "{name:?}");
        }
    }

    #[test]
    fn macos_and_linux_forbid_little() {
        #[rustfmt::skip]
        type Check = Result<(), NameProblem>;
        let cases: &[(&str, Check, Check)] = &[
            // (name, macOS, Linux)
            ("a:b", Err(IllegalChar(':')), Ok(())),
            ("a/b", Err(IllegalChar('/')), Err(IllegalChar('/'))),
            ("a\0b", Err(IllegalChar('\0')), Err(IllegalChar('\0'))),
            ("a<b>|?*\"\\", Ok(()), Ok(())),
            ("CON", Ok(()), Ok(())),
            ("trailing.", Ok(()), Ok(())),
            ("trailing ", Ok(()), Ok(())),
            ("", Err(Empty), Err(Empty)),
            ("..", Err(DotName), Err(DotName)),
            (".hidden", Ok(()), Ok(())),
        ];
        for (name, mac, linux) in cases {
            assert_eq!(&check(MacOs, name), mac, "macOS {name:?}");
            assert_eq!(&check(Linux, name), linux, "Linux {name:?}");
        }
    }

    #[test]
    fn name_length_is_counted_in_the_unit_of_each_os() {
        let ascii_255 = "a".repeat(255);
        let ascii_256 = "a".repeat(256);
        for rules in NameRules::ALL {
            assert_eq!(check(*rules, &ascii_255), Ok(()));
            assert_eq!(check(*rules, &ascii_256), Err(TooLong(255)), "{rules:?}");
        }
        // 128 × "é" = 128 UTF-16 units but 256 UTF-8 bytes.
        let accents = "é".repeat(128);
        assert_eq!(check(Windows, &accents), Ok(()));
        assert_eq!(check(MacOs, &accents), Err(TooLong(255)));
        assert_eq!(check(Linux, &accents), Err(TooLong(255)));
        // 128 × "😀" = 256 UTF-16 units, so it is too long on Windows.
        assert_eq!(check(Windows, &"😀".repeat(128)), Err(TooLong(255)));
        assert_eq!(check(Windows, &"😀".repeat(127)), Ok(()));
    }

    #[test]
    fn path_length_has_its_own_limit_per_os() {
        let path = |n: usize| std::path::PathBuf::from("a".repeat(n));
        assert_eq!(Windows.check_path(&path(259)), Ok(()));
        assert_eq!(Windows.check_path(&path(260)), Err(PathTooLong(259)));
        assert_eq!(MacOs.check_path(&path(1023)), Ok(()));
        assert_eq!(MacOs.check_path(&path(1024)), Err(PathTooLong(1023)));
        assert_eq!(Linux.check_path(&path(4095)), Ok(()));
        assert_eq!(Linux.check_path(&path(4096)), Err(PathTooLong(4095)));
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let name = OsStr::from_bytes(b"caf\xe9.txt");
        assert_eq!(Windows.check_name(name), Err(NotUnicode));
        assert_eq!(MacOs.check_name(name), Ok(()));
        assert_eq!(Linux.check_name(name), Ok(()));
    }

    #[test]
    fn new_names_must_be_nfc() {
        let nfc = "caf\u{e9}.txt";
        let nfd = "cafe\u{301}.txt";
        for rules in NameRules::ALL {
            assert_eq!(rules.check_new_name(OsStr::new(nfc)), Ok(()));
            assert_eq!(rules.check_new_name(OsStr::new(nfd)), Err(NotNormalised));
            // A file that already has an NFD name can still be *moved* under it.
            assert_eq!(rules.check_name(OsStr::new(nfd)), Ok(()));
        }
        assert!(is_nfc("plain ascii"));
        assert!(is_nfc(nfc));
        assert!(!is_nfc(nfd));
        assert!(is_nfc("한국어"));
    }

    #[test]
    fn name_keys_fold_what_the_volume_folds() {
        let key = |name: &str, case_sensitive, normalises| {
            name_key(OsStr::new(name), case_sensitive, normalises)
        };
        let (nfc, nfd) = ("caf\u{e9}", "cafe\u{301}");
        assert_ne!(key("Report", true, false), key("report", true, false));
        assert_eq!(key("Report", false, false), key("report", false, false));
        assert_ne!(
            key(nfc, true, false),
            key(nfd, true, false),
            "ext4 keeps both forms"
        );
        assert_eq!(key(nfc, true, true), key(nfd, true, true), "APFS");
        assert_eq!(key("CAFÉ", false, true), key(nfd, false, true));
        assert_ne!(key("a", false, true), key("b", false, true));
    }

    #[test]
    fn lower_casing_folds_each_letter_alone_so_a_final_sigma_matches() {
        let key = |n: &str| name_key(OsStr::new(n), false, true);
        assert_eq!(key("ΣΟΦΟΣ"), key("σοφοσ"));
        assert_ne!(key("ΣΟΦΟΣ"), key("σοφος"), "ς is a different letter");
    }

    #[test]
    fn windows_names_are_compared_without_their_tricks() {
        for (name, canonical) in [
            ("Windows.", "Windows"),
            ("Windows. .", "Windows"),
            ("Windows ", "Windows"),
            ("file.txt:stream", "file.txt"),
            ("file.txt::$DATA", "file.txt"),
            ("Windows", "Windows"),
            ("a.b", "a.b"),
        ] {
            assert_eq!(windows_canonical_name(name), canonical, "{name}");
        }
    }

    #[test]
    fn short_names_are_recognised() {
        for name in ["PROGRA~1", "DOCUME~1", "progra~2", "A~1.TXT", "PROGR~10"] {
            assert!(looks_like_short_name(name), "{name}");
        }
        for name in [
            "Program Files",
            "a~b",
            "tilde~",
            "~1",
            "long~1.html",
            "file.txt",
            "x~1y",
        ] {
            assert!(!looks_like_short_name(name), "{name}");
        }
    }

    #[test]
    fn case_only_changes() {
        let p = Path::new;
        // (from, to, case_sensitive, normalises, case-only)
        #[rustfmt::skip]
        let cases = [
            ("/a/Foo.txt", "/a/foo.txt", false, false, true),
            ("/a/Foo.txt", "/a/foo.txt", true, false, false),
            ("/a/Foo.txt", "/a/Foo.txt", false, false, false),
            ("/a/Foo.txt", "/a/bar.txt", false, false, false),
            ("/a/caf\u{e9}", "/a/cafe\u{301}", false, true, true),
            ("/a/caf\u{e9}", "/a/cafe\u{301}", false, false, false),
            ("/A/Foo.txt", "/a/foo.txt", false, false, true),
            ("/a/Foo.txt", "/b/foo.txt", false, false, false),
        ];
        for (from, to, cs, norm, expected) in cases {
            assert_eq!(
                is_case_only_change(p(from), p(to), cs, norm),
                expected,
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn rule_codes_round_trip() {
        for rules in NameRules::ALL {
            assert_eq!(NameRules::from_code(rules.code()), Some(*rules));
        }
        assert_eq!(NameRules::from_code("amiga"), None);
    }
}

#[cfg(test)]
mod properties {
    use super::*;
    use proptest::prelude::*;

    /// Names built only from characters that every OS accepts.
    fn safe_name() -> impl Strategy<Value = String> {
        "[A-Za-z0-9_()é-][A-Za-z0-9 _().é-]{0,40}[A-Za-z0-9_()é-]"
            .prop_filter("not a device name", |n| windows_reserved(n).is_none())
    }

    fn any_rules() -> impl Strategy<Value = NameRules> {
        prop::sample::select(NameRules::ALL.to_vec())
    }

    proptest! {
        #[test]
        fn safe_names_are_accepted_everywhere(name in safe_name(), rules in any_rules()) {
            prop_assert_eq!(rules.check_name(OsStr::new(&name)), Ok(()));
        }

        #[test]
        fn a_slash_is_never_accepted(
            a in "[a-z]{0,5}", b in "[a-z]{0,5}", rules in any_rules()
        ) {
            let name = format!("{a}/{b}");
            prop_assert!(rules.check_name(OsStr::new(&name)).is_err());
        }

        #[test]
        fn windows_illegal_characters_are_never_accepted(
            a in "[a-z]{1,5}", b in "[a-z]{1,5}",
            bad in prop::sample::select(vec!['<', '>', ':', '"', '/', '\\', '|', '?', '*', '\0', '\u{1f}'])
        ) {
            let name = format!("{a}{bad}{b}");
            prop_assert_eq!(
                Windows_check(&name),
                Err(NameProblem::IllegalChar(bad))
            );
        }

        #[test]
        fn windows_trailing_dots_and_spaces_are_never_accepted(
            base in "[a-z]{1,8}", tail in "[. ]{1,4}"
        ) {
            let name = format!("{base}{tail}");
            prop_assert!(Windows_check(&name).is_err());
        }

        #[test]
        fn reserved_device_names_are_refused_in_any_case_and_with_any_extension(
            device in prop::sample::select(vec!["CON", "PRN", "AUX", "NUL", "COM1", "COM9", "LPT1", "LPT9"]),
            flips in prop::collection::vec(any::<bool>(), 4),
            ext in prop::option::of("[a-z]{1,4}")
        ) {
            let cased: String = device.chars().enumerate()
                .map(|(i, c)| if flips[i % flips.len()] { c.to_ascii_lowercase() } else { c })
                .collect();
            let name = match ext { Some(e) => format!("{cased}.{e}"), None => cased };
            prop_assert!(matches!(Windows_check(&name), Err(NameProblem::ReservedName(_))));
        }

        #[test]
        fn no_rule_set_accepts_a_name_that_is_too_long(
            n in 256usize..600, rules in any_rules()
        ) {
            let name = "a".repeat(n);
            prop_assert_eq!(
                rules.check_name(OsStr::new(&name)),
                Err(NameProblem::TooLong(255))
            );
        }

        #[test]
        fn checking_never_panics(name in any::<String>(), rules in any_rules()) {
            let _ = rules.check_name(OsStr::new(&name));
            let _ = rules.check_new_name(OsStr::new(&name));
        }

        #[test]
        fn name_keys_are_idempotent_and_form_blind_where_asked(
            name in any::<String>(), case_sensitive in any::<bool>(), normalises in any::<bool>()
        ) {
            let once = name_key(OsStr::new(&name), case_sensitive, normalises);
            let twice = name_key(&once, case_sensitive, normalises);
            prop_assert_eq!(&once, &twice);
            if normalises {
                let nfd: String = unicode_normalization::UnicodeNormalization::nfd(name.as_str()).collect();
                prop_assert_eq!(once, name_key(OsStr::new(&nfd), case_sensitive, true));
            }
        }

        #[test]
        fn case_variants_share_a_key_on_case_insensitive_volumes(name in "[a-zA-Z0-9 ._-]{1,20}") {
            let upper = name.to_uppercase();
            let lower = name.to_lowercase();
            prop_assert_eq!(
                name_key(OsStr::new(&upper), false, false),
                name_key(OsStr::new(&lower), false, false)
            );
        }
    }

    #[allow(non_snake_case)]
    fn Windows_check(name: &str) -> Result<(), NameProblem> {
        NameRules::Windows.check_name(OsStr::new(name))
    }
}
