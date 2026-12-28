// SPDX-License-Identifier: GPL-3.0-or-later
//! Which file is at the place a step left one, against fakes: the same file ID is not enough
//! where the OS hands a deleted file's ID to the next new file (Linux inodes).

use std::path::{Path, PathBuf};

use kipple_core::identity::{FileId, VolumeId};
use kipple_core::location::{StorageKind, TrashSupport, VolumeCaps};
use kipple_index::EntryId;
use kipple_platform::fake::FakeVolumes;

use super::*;

/// When the step ran, by the file system's clock (the ctime the rename left) and by the
/// journal's (a little later).
const STEP: Timestamp = Timestamp(5_000);
const RECORDED: Timestamp = Timestamp(5_100);
const ID: u128 = 7;

/// `stat` answers with one entry, wherever it is asked.
struct OneEntry(DirEntry);

impl FileOps for OneEntry {
    fn stat(&self, _: &Path) -> std::io::Result<DirEntry> {
        Ok(self.0.clone())
    }
    fn rename_no_replace(&self, _: &Path, _: &Path) -> std::io::Result<()> {
        unreachable!("undo only looks")
    }
    fn create_dir(&self, _: &Path) -> std::io::Result<()> {
        unreachable!("undo only looks")
    }
    fn remove_empty_dir(&self, _: &Path) -> std::io::Result<()> {
        unreachable!("undo only looks")
    }
    fn remove_permanently(&self, _: &Path, _: &dyn Fn(&Path) -> bool) -> std::io::Result<()> {
        unreachable!("undo only looks")
    }
}

fn volumes() -> FakeVolumes {
    let caps = VolumeCaps {
        trash: TrashSupport::Yes,
        case_sensitive: true,
        stable_file_ids: true,
        storage: StorageKind::Ssd,
    };
    FakeVolumes::single("v1", at("/"), caps)
}

/// `path` under the volume root: `/` here, `C:\` on Windows (where `/` isn't absolute, so no
/// volume holds it).
fn at(path: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:{}", path.replace('/', "\\")))
    } else {
        PathBuf::from(path)
    }
}

/// What is at the place now: file `ID`, born at `born`, with `stamp`.
fn found(kind: EntryKind, born: Option<i64>, stamp: &ContentStamp) -> DirEntry {
    DirEntry {
        name: "c2.txt".into(),
        kind,
        size: stamp.size,
        modified: stamp.modified,
        changed: stamp.changed,
        created: born.map(Timestamp),
        file_id: Some(FileId(ID)),
        hidden: false,
        placeholder: false,
        mount_point: false,
    }
}

/// The ctime is the step's: a rename sets it.
fn left(size: u64) -> ContentStamp {
    ContentStamp {
        size,
        modified: Timestamp(1_000),
        changed: Some(STEP),
        hash: None,
    }
}

fn identity(path: &str) -> Identity {
    Identity {
        volume: VolumeId("v1".into()),
        file: Some(FileId(ID)),
        path: at(path),
    }
}

fn entry(op_kind: OpKind, undo: &UndoInfo) -> EntryRow {
    EntryRow {
        id: EntryId(1),
        batch: BatchId(1),
        seq: 0,
        op_kind,
        step: String::new(),
        src_path: Some(at("/a/c.txt")),
        dst_path: Some(at("/a/c2.txt")),
        tmp_path: None,
        status: EntryStatus::Done,
        identity_json: None,
        content_json: None,
        undo_json: Some(undo.to_json()),
        error: None,
        error_params_json: None,
        updated_at: RECORDED,
    }
}

/// The inverse of a move of c.txt to c2.txt (whose ctime after it was `stamp.changed`), with
/// `now` at c2.txt.
fn undo_move(stamp: Option<ContentStamp>, now: DirEntry) -> Result<bool, UndoSkipReason> {
    let undo = UndoInfo::Moved {
        kind: ItemKind::File,
        after: Some(identity("/a/c2.txt")),
        stamp,
    };
    let row = entry(OpKind::Move, &undo);
    let (files, volumes) = (OneEntry(now), volumes());
    let undoer = Undoer {
        files: &files,
        volumes: &volumes,
    };
    match undoer.inverse(&[&row])? {
        Some((UndoStep::Op(Operation::Move { to, .. }), changed)) => {
            assert_eq!(to, at("/a/c.txt"));
            Ok(changed)
        }
        other => panic!("not a move back: {other:?}"),
    }
}

#[test]
fn a_file_born_after_the_step_is_not_the_file_it_moved_whatever_its_id() {
    // Linux gave the new c2.txt the inode the moved one had.
    let now = found(EntryKind::File, Some(STEP.0 + 1), &left(10));
    assert_eq!(
        undo_move(Some(left(1)), now),
        Err(UndoSkipReason::IdentityMismatch)
    );
}

#[test]
fn a_file_born_before_the_step_is_put_back() {
    let now = found(EntryKind::File, Some(900), &left(1));
    assert_eq!(undo_move(Some(left(1)), now), Ok(false));
    // Edited since: still the same file.
    let edited = ContentStamp {
        size: 2,
        changed: Some(Timestamp(9_000)),
        ..left(1)
    };
    let now = found(EntryKind::File, Some(900), &edited);
    assert_eq!(undo_move(Some(left(1)), now), Ok(true));
}

#[test]
fn born_in_the_same_tick_as_the_step_counts_only_while_untouched() {
    // The file clock ticks (1 ms on Linux, 15.6 ms on Windows): born and moved within one tick,
    // and still as the step left it, it is the file.
    let now = found(EntryKind::File, Some(STEP.0), &left(1));
    assert_eq!(undo_move(Some(left(1)), now), Ok(false));
    // Changed since, it can't be told from a new file made in that tick: skipped.
    let now = found(EntryKind::File, Some(STEP.0), &left(10));
    assert_eq!(
        undo_move(Some(left(1)), now),
        Err(UndoSkipReason::IdentityMismatch)
    );
}

#[test]
fn without_a_birth_time_the_ids_decide() {
    let now = found(EntryKind::File, None, &left(10));
    assert_eq!(undo_move(Some(left(1)), now), Ok(true));
}

#[test]
fn without_the_ctime_the_journal_time_of_the_step_counts() {
    let no_ctime = ContentStamp {
        changed: None,
        ..left(1)
    };
    let now = found(EntryKind::File, Some(RECORDED.0 + 1), &no_ctime);
    assert_eq!(
        undo_move(Some(no_ctime.clone()), now),
        Err(UndoSkipReason::IdentityMismatch)
    );
    let now = found(EntryKind::File, Some(RECORDED.0 - 1), &no_ctime);
    assert_eq!(undo_move(Some(no_ctime), now), Ok(false));
}

fn undo_create(born: Option<i64>) -> Result<(), UndoSkipReason> {
    let undo = UndoInfo::Created {
        identity: Some(identity("/a/new")),
    };
    let row = EntryRow {
        dst_path: Some(at("/a/new")),
        ..entry(OpKind::CreateDir, &undo)
    };
    let (files, volumes) = (OneEntry(found(EntryKind::Dir, born, &left(0))), volumes());
    let undoer = Undoer {
        files: &files,
        volumes: &volumes,
    };
    match undoer.inverse(&[&row])? {
        Some((UndoStep::Op(Operation::RemoveEmptyDir { .. }), _)) => Ok(()),
        other => panic!("not a removal: {other:?}"),
    }
}

#[test]
fn a_folder_born_after_the_step_that_made_one_is_not_removed() {
    // Made by the step: born before the journal said it was done.
    assert_eq!(undo_create(Some(RECORDED.0 - 50)), Ok(()));
    assert_eq!(
        undo_create(Some(RECORDED.0 + 1)),
        Err(UndoSkipReason::IdentityMismatch)
    );
    assert_eq!(undo_create(None), Ok(()));
}
