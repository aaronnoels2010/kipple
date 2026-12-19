// SPDX-License-Identifier: GPL-3.0-or-later
//! Which Items are risky to open (K-2.10): opening a program, an installer or a script runs
//! code, so `items.open` asks the user first. Decided from the name, the category, the sniffed
//! MIME type and (on Unix) the executable permission bit; never from the UI.

use crate::category::{TypeCategory, extension_of};
use crate::item::ItemKind;

/// Why opening an Item needs a confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRisk {
    /// A program: `.exe`, `.com`, an app bundle, a binary with the execute bit, a launcher.
    Executable,
    /// A package that installs software: `.dmg`, `.pkg`, `.msi`, `.deb`…
    Installer,
    /// A script an interpreter runs: `.sh`, `.ps1`, `.bat`, `.py`…
    Script,
}

impl OpenRisk {
    /// The stable code sent to the UI, which shows the translated wording (ADR-0004).
    pub const fn code(self) -> &'static str {
        match self {
            Self::Executable => "executable",
            Self::Installer => "installer",
            Self::Script => "script",
        }
    }
}

const SCRIPT_EXTENSIONS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "command",
    "tool",
    "ps1",
    "psm1",
    "bat",
    "cmd",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "reg",
    "inf",
    "scpt",
    "applescript",
    "terminal",
    "py",
    "pl",
    "rb",
];

/// Programs and launchers: `.lnk` and `.desktop` start another program, `.cpl` and `.msc` are
/// Windows control panels and consoles, `.run` is a Linux self-extracting installer, `.jar`
/// runs Java.
const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "app", "com", "scr", "pif", "jar", "lnk", "desktop", "cpl", "msc", "run",
];

/// Folders macOS loads or runs as code. (`.mpkg` and `.pkg` bundles are installers.)
const EXECUTABLE_BUNDLES: &[&str] = &[
    "app", "prefpane", "saver", "workflow", "plugin", "appex", "kext", "xpc", "action",
];

/// Sniffed types that are programs whatever the name says.
const EXECUTABLE_MIMES: &[&str] = &[
    "application/vnd.microsoft.portable-executable",
    "application/x-executable",
    "application/x-mach-binary",
    "application/x-sharedlib",
    "application/x-elf",
    "application/x-msdownload",
];

const SCRIPT_MIMES: &[&str] = &[
    "text/x-shellscript",
    "application/x-sh",
    "application/x-shellscript",
    "text/x-python",
    "text/x-perl",
    "text/x-ruby",
    "application/x-bat",
    "application/x-msdos-program",
];

/// What the first bytes of a file say about running it: a program (Windows PE, ELF, Mach-O) or
/// a script (`#!`). Read at open time: the name and the scan-time type may be out of date.
pub fn sniff_risk(head: &[u8]) -> Option<OpenRisk> {
    const PROGRAMS: [&[u8]; 6] = [
        b"MZ",
        b"\x7fELF",
        &[0xfe, 0xed, 0xfa, 0xce],
        &[0xfe, 0xed, 0xfa, 0xcf],
        &[0xce, 0xfa, 0xed, 0xfe],
        &[0xcf, 0xfa, 0xed, 0xfe],
    ];
    if head.starts_with(b"#!") {
        Some(OpenRisk::Script)
    } else if PROGRAMS.iter().any(|magic| head.starts_with(magic)) {
        Some(OpenRisk::Executable)
    } else {
        None
    }
}

/// Whether opening this Item needs the user's confirmation, and why. The two closures read what
/// costs I/O and are called only when the name, category and `mime` did not decide: the first
/// bytes of the file, and its Unix execute permission (always `false` on Windows). The execute
/// bit only counts for files with no known type: exFAT and FAT volumes mark every file executable.
pub fn open_risk(
    kind: ItemKind,
    name: &str,
    category: TypeCategory,
    mime: Option<&str>,
    head: impl FnOnce() -> Vec<u8>,
    executable_bit: impl FnOnce() -> bool,
) -> Option<OpenRisk> {
    if kind == ItemKind::Dir {
        return None;
    }
    let ext = extension_of(name);
    let ext = ext.as_deref();
    if category == TypeCategory::Installers {
        return Some(OpenRisk::Installer);
    }
    if kind == ItemKind::Bundle {
        return ext
            .is_some_and(|e| EXECUTABLE_BUNDLES.contains(&e))
            .then_some(OpenRisk::Executable);
    }
    if ext.is_some_and(|e| SCRIPT_EXTENSIONS.contains(&e))
        || mime.is_some_and(|m| SCRIPT_MIMES.contains(&m))
    {
        return Some(OpenRisk::Script);
    }
    if ext.is_some_and(|e| EXECUTABLE_EXTENSIONS.contains(&e))
        || mime.is_some_and(|m| EXECUTABLE_MIMES.contains(&m))
    {
        return Some(OpenRisk::Executable);
    }
    sniff_risk(&head()).or_else(|| {
        (category == TypeCategory::Other && executable_bit()).then_some(OpenRisk::Executable)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn risk(kind: ItemKind, name: &str, mime: Option<&str>, bit: bool) -> Option<OpenRisk> {
        risk_with(kind, name, mime, &[], bit)
    }

    fn risk_with(
        kind: ItemKind,
        name: &str,
        mime: Option<&str>,
        head: &[u8],
        bit: bool,
    ) -> Option<OpenRisk> {
        open_risk(
            kind,
            name,
            TypeCategory::of(kind, name, false),
            mime,
            || head.to_vec(),
            || bit,
        )
    }

    #[test]
    fn installers_programs_and_scripts_ask() {
        use OpenRisk::*;
        let cases = [
            ("Setup.exe", Installer),
            ("App.dmg", Installer),
            ("tool.msi", Installer),
            ("run.sh", Script),
            ("go.PS1", Script),
            ("do.bat", Script),
            ("old.com", Executable),
            ("Launch.lnk", Executable),
            ("a.hta", Script),
            ("b.reg", Script),
            ("c.inf", Script),
            ("d.vbs", Script),
            ("e.JS", Script),
            ("f.wsf", Script),
            ("g.tool", Script),
            ("h.terminal", Script),
            ("i.cpl", Executable),
            ("j.msc", Executable),
            ("k.scr", Executable),
            ("l.pif", Executable),
            ("m.jar", Executable),
            ("n.desktop", Executable),
            ("o.run", Executable),
            ("p.AppImage", Installer),
            ("q.msix", Installer),
            ("r.appx", Installer),
            ("s.deb", Installer),
        ];
        for (name, expected) in cases {
            assert_eq!(
                risk(ItemKind::File, name, None, false),
                Some(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn app_bundles_are_programs_and_other_bundles_are_not() {
        assert_eq!(
            risk(ItemKind::Bundle, "Kipple.app", None, false),
            Some(OpenRisk::Executable)
        );
        assert_eq!(
            risk(ItemKind::Bundle, "Photos.photoslibrary", None, false),
            None
        );
    }

    #[test]
    fn plain_files_and_folders_open_without_asking() {
        for name in ["photo.jpg", "notes.txt", "report.pdf", "main.rs"] {
            assert_eq!(risk(ItemKind::File, name, None, false), None, "{name}");
        }
        assert_eq!(risk(ItemKind::Dir, "setup.exe", None, true), None);
    }

    #[test]
    fn a_sniffed_program_asks_whatever_its_name() {
        let pe = Some("application/vnd.microsoft.portable-executable");
        assert_eq!(
            risk(ItemKind::File, "report", pe, false),
            Some(OpenRisk::Executable)
        );
        assert_eq!(
            risk(ItemKind::File, "photo.jpg", pe, false),
            Some(OpenRisk::Executable)
        );
    }

    #[test]
    fn the_first_bytes_decide_over_the_name() {
        let cases: [(&[u8], Option<OpenRisk>); 5] = [
            (b"MZ\x90\x00", Some(OpenRisk::Executable)),
            (b"\x7fELF\x02", Some(OpenRisk::Executable)),
            (&[0xcf, 0xfa, 0xed, 0xfe, 7], Some(OpenRisk::Executable)),
            (b"#!/bin/sh\n", Some(OpenRisk::Script)),
            (b"plain text", None),
        ];
        for (head, expected) in cases {
            assert_eq!(
                risk_with(ItemKind::File, "photo.jpg", None, head, false),
                expected
            );
        }
    }

    #[test]
    fn a_script_mime_asks() {
        assert_eq!(
            risk(ItemKind::File, "thing", Some("text/x-shellscript"), false),
            Some(OpenRisk::Script)
        );
    }

    #[test]
    fn nothing_is_read_once_the_name_decided() {
        let boom = || -> Vec<u8> { panic!("read") };
        let bit = || -> bool { panic!("stat") };
        let got = open_risk(ItemKind::File, "a.sh", TypeCategory::Code, None, boom, bit);
        assert_eq!(got, Some(OpenRisk::Script));
    }

    #[test]
    fn the_execute_bit_counts_only_for_files_of_no_known_type() {
        assert_eq!(
            risk(ItemKind::File, "mytool", None, true),
            Some(OpenRisk::Executable)
        );
        // FAT volumes mark everything executable.
        assert_eq!(risk(ItemKind::File, "holiday.jpg", None, true), None);
        assert_eq!(risk(ItemKind::File, "mytool", None, false), None);
    }

    #[test]
    fn codes_are_stable() {
        let codes =
            [OpenRisk::Executable, OpenRisk::Installer, OpenRisk::Script].map(OpenRisk::code);
        assert_eq!(codes, ["executable", "installer", "script"]);
    }
}
