// SPDX-License-Identifier: GPL-3.0-or-later
//! The one policy for "may Kipple touch this Item's file at all": used by previews, thumbnails,
//! open and reveal, so they can't drift apart. It looks at the index's facts about the Item and
//! its Location; the file system checks (placeholder, the handle's real path) are the callers'.

use std::path::Path;

use kipple_core::item::ItemKind;
use kipple_core::paths::is_within;
use kipple_platform::ProtectedPaths;

/// What the caller wants to do with the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Read the content: regular files only.
    Preview,
    /// Hand to the OS to open. Links are refused: the OS would follow them out of the Location.
    Open,
    /// Show in the file manager. Any kind, links included (nothing is read or run).
    Reveal,
}

/// Why an Item can't be used. The codes are what the UI turns into text (ADR-0004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotFound,
    NotAFile,
    /// A link Item can't be opened.
    Link,
    Placeholder,
    Protected,
    Excluded,
    Offline,
    /// The path isn't inside its Location (any more).
    Outside,
    Unsupported,
    Unreadable,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::NotFound => "preview_not_found",
            Self::NotAFile => "preview_not_a_file",
            Self::Link => "preview_link",
            Self::Placeholder => "preview_placeholder",
            Self::Protected => "preview_protected",
            Self::Excluded => "preview_excluded",
            Self::Offline => "preview_offline",
            Self::Outside => "preview_outside_location",
            Self::Unsupported => "preview_unsupported",
            Self::Unreadable => "preview_unreadable",
        }
    }
}

/// The index's facts about an Item and its Location.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    pub path: &'a Path,
    pub kind: ItemKind,
    pub location_root: &'a Path,
    pub case_sensitive: bool,
    pub enabled: bool,
    pub online: bool,
    /// Under a folder the user excluded.
    pub excluded: bool,
}

pub fn vet(subject: &Subject, protected: &ProtectedPaths, purpose: Purpose) -> Result<(), Refusal> {
    match (purpose, subject.kind) {
        (Purpose::Preview, kind) if kind != ItemKind::File => return Err(Refusal::NotAFile),
        (Purpose::Open, ItemKind::Symlink) => return Err(Refusal::Link),
        _ => {}
    }
    if !subject.enabled || !subject.online {
        return Err(Refusal::Offline);
    }
    if !is_within(subject.location_root, subject.path, subject.case_sensitive) {
        return Err(Refusal::Outside);
    }
    if subject.excluded {
        return Err(Refusal::Excluded);
    }
    if protected.is_protected(subject.path) {
        return Err(Refusal::Protected);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use kipple_platform::Os;

    /// `path` made absolute on the OS the tests run on: `/loc` has no drive on Windows.
    fn abs(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(path)
        }
    }

    fn protected() -> ProtectedPaths {
        // Windows rules: nothing under a Unix temp folder is protected, `..` always is.
        ProtectedPaths::for_os(Os::Windows, Path::new("/h"), Path::new("C:\\"), &[])
    }

    fn subject<'a>(path: &'a Path, root: &'a Path) -> Subject<'a> {
        Subject {
            path,
            kind: ItemKind::File,
            location_root: root,
            case_sensitive: true,
            enabled: true,
            online: true,
            excluded: false,
        }
    }

    #[test]
    fn a_file_inside_an_enabled_online_location_passes_for_every_purpose() {
        let (path, root) = (abs("/loc/a.txt"), abs("/loc"));
        let s = subject(&path, &root);
        for purpose in [Purpose::Preview, Purpose::Open, Purpose::Reveal] {
            assert_eq!(vet(&s, &protected(), purpose), Ok(()));
        }
    }

    #[test]
    fn each_refusal_has_one_cause() {
        let root = abs("/loc");
        let (inside, elsewhere, wandering, own_file) = (
            abs("/loc/a.txt"),
            abs("/elsewhere/a.txt"),
            abs("/loc/../etc/passwd"),
            abs("/loc/own/index.db"),
        );
        let p = protected();
        let mut s = subject(&inside, &root);
        s.online = false;
        assert_eq!(vet(&s, &p, Purpose::Open), Err(Refusal::Offline));
        s.online = true;
        s.enabled = false;
        assert_eq!(vet(&s, &p, Purpose::Open), Err(Refusal::Offline));
        s.enabled = true;
        s.excluded = true;
        assert_eq!(vet(&s, &p, Purpose::Reveal), Err(Refusal::Excluded));
        s.excluded = false;
        s.path = &elsewhere;
        assert_eq!(vet(&s, &p, Purpose::Open), Err(Refusal::Outside));
        s.path = &wandering;
        assert!(vet(&s, &p, Purpose::Open).is_err());
        let own = ProtectedPaths::for_os(
            Os::Windows,
            Path::new("/h"),
            Path::new("C:\\"),
            &[abs("/loc/own")],
        );
        s.path = &own_file;
        assert_eq!(vet(&s, &own, Purpose::Reveal), Err(Refusal::Protected));
    }

    #[test]
    fn kinds_by_purpose() {
        let p = protected();
        let (link, root) = (abs("/loc/l"), abs("/loc"));
        let mut s = subject(&link, &root);
        s.kind = ItemKind::Symlink;
        assert_eq!(vet(&s, &p, Purpose::Open), Err(Refusal::Link));
        assert_eq!(vet(&s, &p, Purpose::Reveal), Ok(()));
        assert_eq!(vet(&s, &p, Purpose::Preview), Err(Refusal::NotAFile));
        s.kind = ItemKind::Dir;
        assert_eq!(vet(&s, &p, Purpose::Open), Ok(()));
        assert_eq!(vet(&s, &p, Purpose::Preview), Err(Refusal::NotAFile));
    }
}
