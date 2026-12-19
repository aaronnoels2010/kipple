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
    "ps1",
    "psm1",
    "bat",
    "cmd",
    "vbs",
    "vbe",
    "wsf",
    "wsh",
    "jse",
    "scpt",
    "applescript",
    "py",
    "pl",
    "rb",
];

/// `.lnk` and `.desktop` files launch another program; `.jar` runs Java.
const EXECUTABLE_EXTENSIONS: &[&str] = &["app", "com", "scr", "jar", "lnk", "desktop"];

/// Sniffed types that are programs whatever the name says.
const EXECUTABLE_MIMES: &[&str] = &[
    "application/vnd.microsoft.portable-executable",
    "application/x-executable",
    "application/x-mach-binary",
    "application/x-sharedlib",
    "application/x-elf",
    "application/x-msdownload",
];

/// Whether opening this Item needs the user's confirmation, and why. `executable_bit` is the
/// file's Unix execute permission (always `false` on Windows). It only counts for files with no
/// known type: exFAT and FAT volumes mark every file executable.
pub fn open_risk(
    kind: ItemKind,
    name: &str,
    category: TypeCategory,
    mime: Option<&str>,
    executable_bit: bool,
) -> Option<OpenRisk> {
    if kind == ItemKind::Dir {
        return None;
    }
    let ext = extension_of(name);
    let ext = ext.as_deref();
    if kind == ItemKind::Bundle {
        return (ext == Some("app")).then_some(OpenRisk::Executable);
    }
    if category == TypeCategory::Installers {
        return Some(OpenRisk::Installer);
    }
    if ext.is_some_and(|e| SCRIPT_EXTENSIONS.contains(&e)) {
        return Some(OpenRisk::Script);
    }
    if ext.is_some_and(|e| EXECUTABLE_EXTENSIONS.contains(&e))
        || mime.is_some_and(|m| EXECUTABLE_MIMES.contains(&m))
        || (executable_bit && category == TypeCategory::Other)
    {
        return Some(OpenRisk::Executable);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn risk(kind: ItemKind, name: &str, mime: Option<&str>, bit: bool) -> Option<OpenRisk> {
        open_risk(kind, name, TypeCategory::of(kind, name, false), mime, bit)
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
