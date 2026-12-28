// SPDX-License-Identifier: GPL-3.0-or-later
//! The real [`Facts`]: the machine as the platform ports see it (ADR-0005). The Validator is
//! pure; this is what feeds it at plan time and again at apply time.
//!
//! Nothing here reads a file's content or changes anything: it asks the ports for attributes
//! (so a cloud placeholder is never downloaded) and for a canonical folder.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Component, Path, PathBuf};

use kipple_core::location::{Location, TrashSupport};
use kipple_core::names::looks_like_short_name;
use kipple_core::paths::child;
use kipple_platform::{
    EntryKind, FileOps, Os, Placeholders, PortError, ProtectedPaths, SyncProvider, SyncRoot, Trash,
    VolumeInfo, Volumes, sync_root_of,
};

use crate::validator::{Existing, Facts, LockHolder};

/// The ports [`PlatformFacts`] reads through.
#[derive(Clone, Copy)]
pub struct Ports<'a> {
    pub volumes: &'a dyn Volumes,
    pub files: &'a dyn FileOps,
    pub placeholders: &'a dyn Placeholders,
    pub trash: &'a dyn Trash,
    pub protected: &'a ProtectedPaths,
}

pub struct PlatformFacts<'a> {
    os: Os,
    ports: Ports<'a>,
    locations: Vec<Location>,
    destination_roots: Vec<PathBuf>,
    sync_roots: Vec<SyncRoot>,
    /// The real folder of a parent, by parent, for this run: a plan of thousands of files in a few
    /// folders resolves each folder once (the Validator asks per operation).
    parents: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for PlatformFacts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlatformFacts")
            .field("os", &self.os)
            .field("locations", &self.locations.len())
            .finish_non_exhaustive()
    }
}

impl<'a> PlatformFacts<'a> {
    /// `locations` and `sync_roots` are snapshots: a plan is judged against one moment.
    pub fn new(
        os: Os,
        ports: Ports<'a>,
        locations: Vec<Location>,
        sync_roots: Vec<SyncRoot>,
    ) -> Self {
        Self {
            os,
            ports,
            locations,
            destination_roots: Vec::new(),
            sync_roots,
            parents: RefCell::default(),
        }
    }

    /// Folders the user picked in a native dialog (destination tokens, already resolved).
    pub fn with_destination_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.destination_roots = roots;
        self
    }

    /// `path` itself or the nearest ancestor that exists, with what lies between (outermost
    /// first). `None` if nothing exists up to the root.
    fn nearest_existing(&self, path: &Path) -> Option<(PathBuf, Vec<std::ffi::OsString>)> {
        let mut missing = Vec::new();
        let mut at = path;
        loop {
            match self.ports.files.stat(at) {
                Ok(_) => {
                    missing.reverse();
                    return Some((at.to_path_buf(), missing));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    missing.push(at.file_name()?.to_os_string());
                    at = at.parent()?;
                }
                Err(_) => return None,
            }
        }
    }
}

fn has_short_name(path: &Path) -> bool {
    path.components().any(|c| match c {
        Component::Normal(part) => part.to_str().is_none_or(looks_like_short_name),
        _ => false,
    })
}

impl PlatformFacts<'_> {
    /// `folder` made real: links followed, the part that doesn't exist yet kept as written.
    /// `None` if it can't be.
    fn resolve_folder(&self, folder: &Path) -> Option<PathBuf> {
        // Windows takes `gone\..` off by the text before it looks at the disk, so that is found
        // even where `gone` isn't; Unix needs `gone` to be there. Every folder a `..` leaves must
        // exist, on every OS.
        let leaves_real_folders = folder
            .ancestors()
            .filter(|at| at.ends_with(Component::ParentDir))
            .all(|at| {
                at.parent().is_some_and(|left| {
                    self.ports.files.stat(left).is_ok_and(|entry| {
                        matches!(entry.kind, EntryKind::Dir | EntryKind::Symlink)
                    })
                })
            });
        if !leaves_real_folders {
            return None;
        }
        let (existing, missing) = self.nearest_existing(folder)?;
        // A folder a plan creates has a plain name; `..` in it could lead anywhere.
        if missing
            .iter()
            .any(|part| part == ".." || part == "." || Path::new(part).components().count() != 1)
        {
            return None;
        }
        let mut resolved = kipple_platform::canonical(&existing).ok()?;
        for part in &missing {
            resolved = child(&resolved, part);
        }
        Some(resolved)
    }

    /// The volume as its port reports it (`caps.trash` may be `Unknown`).
    fn volume_without_trash(&self, path: &Path) -> Option<VolumeInfo> {
        let (existing, _) = self.nearest_existing(path)?;
        self.ports.volumes.volume_of(&existing).ok()
    }
}

impl Facts for PlatformFacts<'_> {
    fn locations(&self) -> &[Location] {
        &self.locations
    }

    fn destination_roots(&self) -> &[PathBuf] {
        &self.destination_roots
    }

    fn resolve_parent(&self, path: &Path) -> Option<PathBuf> {
        let name = path.file_name()?;
        let parent = path.parent()?;
        let cached = self.parents.borrow().get(parent).cloned();
        let resolved = cached.unwrap_or_else(|| {
            let resolved = self.resolve_folder(parent);
            self.parents
                .borrow_mut()
                .insert(parent.to_path_buf(), resolved.clone());
            resolved
        })?;
        // `child`, not `Path::join`: a name such as `a:b` must not become a drive on Windows.
        let result = child(&resolved, name);
        if self.os == Os::Windows && has_short_name(&result) {
            // The same folder under another spelling: can't be told from the long name.
            return None;
        }
        Some(result)
    }

    fn is_protected(&self, path: &Path) -> bool {
        self.ports.protected.is_protected(path)
    }

    fn is_off_limits(&self, path: &Path) -> bool {
        self.ports.protected.is_off_limits(path)
    }

    fn volume_of(&self, path: &Path) -> Option<VolumeInfo> {
        let mut volume = self.volume_without_trash(path)?;
        // The volume port can't always tell (`Unknown`): the Trash port decides, so that the
        // Validator's `NoTrashOnVolume` sees the real answer.
        volume.caps.trash = if self.ports.trash.supports(&volume) {
            TrashSupport::Yes
        } else {
            TrashSupport::No
        };
        Some(volume)
    }

    fn entry(&self, path: &Path) -> Option<Existing> {
        // The OS looks the name up the way the volume does (case, Unicode form).
        match self.ports.files.stat(path) {
            Ok(stat) => Some(Existing { file: stat.file_id }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            // Can't look (no permission): something may be there, so don't say it is free.
            Err(_) => Some(Existing { file: None }),
        }
    }

    fn is_placeholder(&self, path: &Path) -> bool {
        match self.ports.placeholders.is_placeholder(path) {
            Ok(placeholder) => placeholder,
            // This OS has no such files (Linux): nothing is one.
            Err(PortError::Unsupported) => false,
            // Can't read the attributes: it may be online-only, and acting on it may download it.
            Err(PortError::Io(_)) => true,
        }
    }

    fn sync_provider_of(&self, path: &Path) -> Option<SyncProvider> {
        if self.sync_roots.is_empty() {
            return None;
        }
        // The Trash probe isn't needed to know about case, and it isn't free.
        let case_sensitive = self
            .volume_without_trash(path)
            .is_some_and(|volume| volume.caps.case_sensitive);
        sync_root_of(path, &self.sync_roots, case_sensitive).map(|root| root.provider.clone())
    }

    /// Needs Windows' Restart Manager, which no port wraps yet: nothing is reported as locked,
    /// and a locked file fails at apply time as `locked_by_process` (`ERROR_SHARING_VIOLATION`).
    fn lock_holder(&self, _path: &Path) -> Option<LockHolder> {
        None
    }

    fn os(&self) -> Os {
        self.os
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real files
mod tests {
    use std::path::PathBuf;

    use kipple_core::identity::VolumeId;
    use kipple_core::location::{StorageKind, VolumeCaps};
    use kipple_platform::fake::{FakePlaceholders, FakeVolumes};
    use kipple_platform::{
        NativeFileOps, PortResult, TrashError, TrashLocation, TrashUsage, canonical,
    };

    use super::*;

    /// A Trash that answers `supports` as told and does nothing else.
    struct Stub(bool);

    impl Trash for Stub {
        fn supports(&self, _volume: &VolumeInfo) -> bool {
            self.0
        }
        fn trash(&self, _path: &Path) -> Result<Option<TrashLocation>, TrashError> {
            unreachable!("the facts never trash")
        }
        fn restore(&self, _item: &TrashLocation, _to: &Path) -> Result<(), TrashError> {
            unreachable!("the facts never restore")
        }
        fn usage(&self) -> PortResult<TrashUsage> {
            unreachable!("the facts never ask for usage")
        }
    }

    struct World {
        _dir: tempfile::TempDir,
        root: PathBuf,
        volumes: FakeVolumes,
        placeholders: FakePlaceholders,
        protected: ProtectedPaths,
    }

    fn world(trash: TrashSupport) -> World {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path()).unwrap();
        let caps = VolumeCaps {
            trash,
            case_sensitive: true,
            stable_file_ids: true,
            storage: StorageKind::Ssd,
        };
        World {
            volumes: FakeVolumes::single("v", root.clone(), caps),
            placeholders: FakePlaceholders::default(),
            protected: ProtectedPaths::for_os(Os::Linux, &root, Path::new("/"), &[]),
            root,
            _dir: dir,
        }
    }

    fn facts<'a>(w: &'a World, trash: &'a Stub) -> PlatformFacts<'a> {
        PlatformFacts::new(
            Os::current(),
            Ports {
                volumes: &w.volumes,
                files: &NativeFileOps,
                placeholders: &w.placeholders,
                trash,
                protected: &w.protected,
            },
            Vec::new(),
            Vec::new(),
        )
    }

    #[test]
    fn the_trash_port_decides_the_volumes_trash_support() {
        let w = world(TrashSupport::Unknown);
        let yes = Stub(true);
        let no = Stub(false);
        let volume = |t: &Stub| facts(&w, t).volume_of(&w.root).unwrap();
        assert_eq!(volume(&yes).caps.trash, TrashSupport::Yes);
        assert_eq!(volume(&no).caps.trash, TrashSupport::No);
        assert_eq!(volume(&yes).id, VolumeId("v".into()));
    }

    #[test]
    fn a_folder_that_does_not_exist_is_on_its_nearest_ancestors_volume() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let missing = w.root.join("not").join("there").join("yet");
        assert_eq!(
            facts(&w, &stub).volume_of(&missing).map(|v| v.id),
            Some(VolumeId("v".into()))
        );
    }

    #[test]
    fn entry_sees_what_is_there_and_nothing_else() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        std::fs::write(w.root.join("a.txt"), "a").unwrap();
        let facts = facts(&w, &stub);
        assert!(facts.entry(&w.root.join("a.txt")).is_some());
        assert!(facts.entry(&w.root.join("b.txt")).is_none());
    }

    #[test]
    fn the_parent_is_made_real_and_the_final_name_kept() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        std::fs::create_dir(w.root.join("real")).unwrap();
        std::fs::write(w.root.join("real").join("f.txt"), "x").unwrap();
        let facts = facts(&w, &stub);
        // `..` in an existing part is followed.
        let wandering = w.root.join("real").join("..").join("real").join("f.txt");
        assert_eq!(
            facts.resolve_parent(&wandering),
            Some(w.root.join("real").join("f.txt"))
        );
        // A folder a plan will create: the parent stays as written, under the real ancestor.
        let future = w.root.join("new").join("sub").join("f.txt");
        assert_eq!(facts.resolve_parent(&future), Some(future));
    }

    #[test]
    fn a_name_that_would_leave_its_folder_is_kept_inside_it() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let facts = facts(&w, &stub);
        // `child`: `Path::join` would make `a:b` the drive `a:` on Windows.
        let resolved = facts
            .resolve_parent(&child(&w.root, "a:b".as_ref()))
            .unwrap();
        assert_eq!(resolved.parent(), Some(w.root.as_path()));
        assert_eq!(resolved.file_name().unwrap(), "a:b");
    }

    #[test]
    fn dots_in_a_folder_that_does_not_exist_are_refused() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let facts = facts(&w, &stub);
        let escape = w
            .root
            .join("gone")
            .join("..")
            .join("..")
            .join("etc")
            .join("x");
        assert_eq!(facts.resolve_parent(&escape), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_parent_is_followed_but_the_final_name_is_not() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let elsewhere = tempfile::tempdir().unwrap();
        let elsewhere_real = canonical(elsewhere.path()).unwrap();
        std::os::unix::fs::symlink(&elsewhere_real, w.root.join("link")).unwrap();
        std::os::unix::fs::symlink(&elsewhere_real, w.root.join("final-link")).unwrap();
        let facts = facts(&w, &stub);
        assert_eq!(
            facts.resolve_parent(&w.root.join("link").join("f.txt")),
            Some(elsewhere_real.join("f.txt"))
        );
        // The operation acts on the link itself, not on what it points to.
        assert_eq!(
            facts.resolve_parent(&w.root.join("final-link")),
            Some(w.root.join("final-link"))
        );
    }

    #[test]
    fn protection_comes_from_the_ports_and_locks_are_not_reported() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let facts = facts(&w, &stub);
        assert!(facts.is_protected(Path::new("/etc/passwd")));
        assert!(!facts.is_placeholder(&w.root));
        assert_eq!(facts.lock_holder(&w.root), None);
    }

    /// A placeholders port with a fixed answer.
    struct Placeholder(fn() -> PortResult<bool>);

    impl Placeholders for Placeholder {
        fn is_placeholder(&self, _path: &Path) -> PortResult<bool> {
            (self.0)()
        }
    }

    #[test]
    fn a_failed_attribute_read_counts_as_a_placeholder_but_no_such_files_does_not() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let with = |answer: fn() -> PortResult<bool>| {
            let placeholders = Placeholder(answer);
            let facts = PlatformFacts::new(
                Os::current(),
                Ports {
                    volumes: &w.volumes,
                    files: &NativeFileOps,
                    placeholders: &placeholders,
                    trash: &stub,
                    protected: &w.protected,
                },
                Vec::new(),
                Vec::new(),
            );
            facts.is_placeholder(&w.root)
        };
        assert!(with(|| Ok(true)));
        assert!(!with(|| Ok(false)));
        assert!(!with(|| Err(PortError::Unsupported)), "Linux has none");
        assert!(
            with(|| Err(io::Error::from(io::ErrorKind::PermissionDenied).into())),
            "can't tell, so don't risk a download"
        );
    }

    /// Counts the stats the facts make.
    struct Counting(std::sync::atomic::AtomicUsize);

    impl FileOps for Counting {
        fn stat(&self, path: &Path) -> io::Result<kipple_platform::DirEntry> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            NativeFileOps.stat(path)
        }
        fn rename_no_replace(&self, _: &Path, _: &Path) -> io::Result<()> {
            unreachable!()
        }
        fn create_dir(&self, _: &Path) -> io::Result<()> {
            unreachable!()
        }
        fn remove_empty_dir(&self, _: &Path) -> io::Result<()> {
            unreachable!()
        }
        fn remove_permanently(&self, _: &Path, _: &dyn Fn(&Path) -> bool) -> io::Result<()> {
            unreachable!()
        }
    }

    #[test]
    fn a_folder_is_resolved_once_however_many_files_are_in_it() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let counting = Counting(Default::default());
        let facts = PlatformFacts::new(
            Os::current(),
            Ports {
                volumes: &w.volumes,
                files: &counting,
                placeholders: &w.placeholders,
                trash: &stub,
                protected: &w.protected,
            },
            Vec::new(),
            Vec::new(),
        );
        let first = facts.resolve_parent(&w.root.join("a.txt"));
        let stats = counting.0.load(std::sync::atomic::Ordering::Relaxed);
        for n in 0..50 {
            assert_eq!(
                facts
                    .resolve_parent(&w.root.join(format!("f{n}.txt")))
                    .map(|p| p.parent().map(Path::to_path_buf)),
                Some(first.as_ref().unwrap().parent().map(Path::to_path_buf))
            );
        }
        assert_eq!(counting.0.load(std::sync::atomic::Ordering::Relaxed), stats);
    }

    #[test]
    fn with_no_sync_roots_nothing_is_looked_up() {
        let w = world(TrashSupport::Yes);
        let stub = Stub(true);
        let counting = Counting(Default::default());
        let facts = PlatformFacts::new(
            Os::current(),
            Ports {
                volumes: &w.volumes,
                files: &counting,
                placeholders: &w.placeholders,
                trash: &stub,
                protected: &w.protected,
            },
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(facts.sync_provider_of(&w.root.join("x")), None);
        assert_eq!(counting.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    }
}
