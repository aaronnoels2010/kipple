// SPDX-License-Identifier: GPL-3.0-or-later
//! Marks (CONTEXT.md, ARCHITECTURE §6.2): what the user decided about a file, a folder or a
//! detector, so Kipple stops suggesting it. A mark names its target by [`Identity`]
//! (`volume_id + file_id`, the path as fallback), so it survives a move. Marks live in state.db
//! and are applied as the last step of every detector run.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::detect::DetectorId;
use crate::identity::{FileId, Identity, VolumeId};
use crate::time::Timestamp;

/// A mark's row ID in state.db.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MarkId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkKind {
    /// "Keep this": the user pinned it. Never a candidate; the UI shows the pin.
    Pinned,
    /// "Never suggest this again".
    NeverSuggest,
}

impl MarkKind {
    pub const ALL: [MarkKind; 2] = [Self::Pinned, Self::NeverSuggest];

    /// The stable code stored in state.db. Never change an existing code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::NeverSuggest => "never_suggest",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.code() == code)
    }
}

/// What a mark applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkTarget {
    /// One file.
    File(Identity),
    /// A folder and everything inside it.
    Folder(Identity),
    /// Everything one detector finds.
    Detector(DetectorId),
}

impl MarkTarget {
    /// The stable scope code stored in state.db.
    pub const fn scope_code(&self) -> &'static str {
        match self {
            Self::File(_) => "file",
            Self::Folder(_) => "folder",
            Self::Detector(_) => "detector",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub id: MarkId,
    pub kind: MarkKind,
    pub target: MarkTarget,
    pub created: Timestamp,
}

/// The targets of some marks.
#[derive(Debug, Default, Clone)]
struct Targets {
    files: HashSet<(VolumeId, FileId)>,
    /// Files on volumes without stable IDs.
    file_paths: HashSet<PathBuf>,
    folders: Vec<PathBuf>,
    detectors: HashSet<DetectorId>,
}

impl Targets {
    fn add(
        &mut self,
        target: &MarkTarget,
        mut folder_now: impl FnMut(&Identity) -> Option<PathBuf>,
    ) {
        match target {
            MarkTarget::File(id) => match id.file {
                Some(file) => {
                    self.files.insert((id.volume.clone(), file));
                }
                None => {
                    self.file_paths.insert(id.path.clone());
                }
            },
            MarkTarget::Folder(id) => self
                .folders
                .push(folder_now(id).unwrap_or_else(|| id.path.clone())),
            MarkTarget::Detector(detector) => {
                self.detectors.insert(*detector);
            }
        }
    }

    fn covers(&self, volume: &VolumeId, file: Option<FileId>, path: &Path) -> bool {
        let file_marked = match file {
            Some(file) => self.files.contains(&(volume.clone(), file)),
            None => self.file_paths.contains(path),
        };
        file_marked || self.folders.iter().any(|folder| path.starts_with(folder))
    }

    fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.file_paths.is_empty()
            && self.folders.is_empty()
            && self.detectors.is_empty()
    }
}

/// The marks of a run, ready to answer "is this hidden?" for every streamed row. Folder marks
/// are looked up by where their folder is *now*: [`MarkSet::new`] gets that from the caller.
#[derive(Debug, Default, Clone)]
pub struct MarkSet {
    all: Targets,
    pinned: Targets,
}

impl MarkSet {
    /// `folder_now` gives where a folder mark's folder is today (the caller finds it by file ID);
    /// `None` falls back to the path the mark was made with.
    pub fn new(marks: &[Mark], mut folder_now: impl FnMut(&Identity) -> Option<PathBuf>) -> Self {
        let mut set = Self::default();
        for mark in marks {
            set.all.add(&mark.target, &mut folder_now);
            if mark.kind == MarkKind::Pinned {
                set.pinned.add(&mark.target, &mut folder_now);
            }
        }
        set
    }

    /// Whether a mark hides `detector`'s suggestion about the item with this identity.
    pub fn hides(
        &self,
        volume: &VolumeId,
        file: Option<FileId>,
        path: &Path,
        detector: DetectorId,
    ) -> bool {
        self.all.detectors.contains(&detector) || self.all.covers(volume, file, path)
    }

    /// Whether the item was pinned (a file or folder mark of kind [`MarkKind::Pinned`]): the
    /// original, when it has duplicates.
    pub fn is_pinned(&self, volume: &VolumeId, file: Option<FileId>, path: &Path) -> bool {
        self.pinned.covers(volume, file, path)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(file: Option<u128>, path: &str) -> Identity {
        Identity {
            volume: VolumeId("v".into()),
            file: file.map(FileId),
            path: path.into(),
        }
    }

    fn mark(target: MarkTarget) -> Mark {
        Mark {
            id: MarkId(1),
            kind: MarkKind::NeverSuggest,
            target,
            created: Timestamp(0),
        }
    }

    const D: DetectorId = DetectorId::EmptyFile;

    #[test]
    fn a_file_mark_follows_the_file_id_not_the_path() {
        let set = MarkSet::new(&[mark(MarkTarget::File(id(Some(7), "/a/x")))], |_| None);
        let v = VolumeId("v".into());
        assert!(
            set.hides(&v, Some(FileId(7)), Path::new("/b/moved"), D),
            "moved"
        );
        assert!(
            !set.hides(&v, Some(FileId(8)), Path::new("/a/x"), D),
            "another file at the path"
        );
        assert!(!set.hides(&VolumeId("w".into()), Some(FileId(7)), Path::new("/a/x"), D));
    }

    #[test]
    fn without_file_ids_the_path_decides() {
        let set = MarkSet::new(&[mark(MarkTarget::File(id(None, "/a/x")))], |_| None);
        let v = VolumeId("v".into());
        assert!(set.hides(&v, None, Path::new("/a/x"), D));
        assert!(!set.hides(&v, None, Path::new("/a/y"), D));
    }

    #[test]
    fn a_folder_mark_covers_what_is_inside_it_wherever_the_folder_is_now() {
        let marks = [mark(MarkTarget::Folder(id(Some(5), "/old/place")))];
        let v = VolumeId("v".into());
        let stale = MarkSet::new(&marks, |_| None);
        assert!(stale.hides(&v, Some(FileId(1)), Path::new("/old/place/a/b"), D));
        let moved = MarkSet::new(&marks, |_| Some("/new/place".into()));
        assert!(moved.hides(&v, Some(FileId(1)), Path::new("/new/place/a"), D));
        assert!(
            moved.hides(&v, Some(FileId(5)), Path::new("/new/place"), D),
            "the folder itself"
        );
        assert!(!moved.hides(&v, Some(FileId(1)), Path::new("/old/place/a"), D));
        assert!(
            !moved.hides(&v, Some(FileId(1)), Path::new("/new/placement/a"), D),
            "a sibling with the same prefix"
        );
    }

    #[test]
    fn a_detector_mark_hides_only_that_detector() {
        let set = MarkSet::new(&[mark(MarkTarget::Detector(DetectorId::LargeOld))], |_| {
            None
        });
        let v = VolumeId("v".into());
        assert!(set.hides(&v, Some(FileId(1)), Path::new("/a"), DetectorId::LargeOld));
        assert!(!set.hides(&v, Some(FileId(1)), Path::new("/a"), DetectorId::EmptyFile));
        assert!(MarkSet::default().is_empty() && !set.is_empty());
    }

    #[test]
    fn only_pinned_marks_pin() {
        let mut pinned = mark(MarkTarget::File(id(Some(1), "/a")));
        pinned.kind = MarkKind::Pinned;
        let never = mark(MarkTarget::File(id(Some(2), "/b")));
        let set = MarkSet::new(&[pinned, never], |_| None);
        let v = VolumeId("v".into());
        assert!(set.is_pinned(&v, Some(FileId(1)), Path::new("/a")));
        assert!(!set.is_pinned(&v, Some(FileId(2)), Path::new("/b")));
        assert!(set.hides(&v, Some(FileId(2)), Path::new("/b"), D));
    }

    #[test]
    fn codes_round_trip() {
        for kind in MarkKind::ALL {
            assert_eq!(MarkKind::from_code(kind.code()), Some(kind));
        }
        assert_eq!(MarkKind::from_code("x"), None);
    }
}
