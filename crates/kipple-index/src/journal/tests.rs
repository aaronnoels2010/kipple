// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn batch(ops: usize) -> NewBatch {
    NewBatch {
        plan_id: Some("plan-1".into()),
        source_kind: PlanKind::Cleanup,
        source_ref: Some("detector:duplicates".into()),
        created_at: Timestamp(1_000),
        op_count: ops,
        bytes: 42,
    }
}

fn entry(seq: usize, step: &str) -> NewEntry {
    NewEntry {
        seq,
        op_kind: OpKind::Move,
        step: step.into(),
        src_path: Some(PathBuf::from(format!("/a/{seq}"))),
        dst_path: Some(PathBuf::from(format!("/b/{seq}"))),
        tmp_path: None,
        identity_json: Some("{\"i\":1}".into()),
        content_json: Some("{\"c\":1}".into()),
    }
}

fn done(entry: EntryId, at: i64) -> EntryUpdate {
    EntryUpdate {
        entry,
        status: EntryStatus::Done,
        undo_json: None,
        error: None,
        error_params_json: None,
        updated_at: Timestamp(at),
    }
}

#[test]
fn the_batch_and_every_entry_are_written_ahead_as_pending() {
    let mut db = StateDb::open_in_memory().unwrap();
    let entries = [entry(0, ""), entry(1, "to_temp"), entry(1, "to_final")];
    let (id, ids) = db.begin_batch(&batch(2), &entries).unwrap();
    assert_eq!(ids.len(), 3);

    let row = db.batch(id).unwrap().unwrap();
    assert_eq!(row.status, BatchStatus::Running);
    assert_eq!(row.source_kind, PlanKind::Cleanup);
    assert_eq!((row.op_count, row.bytes), (2, 42));
    assert_eq!(row.started_at, Some(Timestamp(1_000)));
    assert_eq!(row.finished_at, None);

    let stored = db.entries(id).unwrap();
    assert_eq!(stored.len(), 3);
    assert!(stored.iter().all(|e| e.status == EntryStatus::Pending));
    assert_eq!(
        stored
            .iter()
            .map(|e| (e.seq, e.step.as_str()))
            .collect::<Vec<_>>(),
        [(0, ""), (1, "to_temp"), (1, "to_final")]
    );
    assert_eq!(stored[0].src_path, Some(PathBuf::from("/a/0")));
    assert_eq!(stored[0].identity_json.as_deref(), Some("{\"i\":1}"));
    assert_eq!(stored[1].id, ids[1]);
}

#[test]
fn the_write_ahead_commit_is_all_or_nothing() {
    let mut db = StateDb::open_in_memory().unwrap();
    // The same (seq, step) twice breaks the UNIQUE constraint: nothing of the batch stays.
    let result = db.begin_batch(&batch(2), &[entry(0, ""), entry(0, "")]);
    assert!(result.is_err());
    assert!(db.batches_with_status(BatchStatus::ALL).unwrap().is_empty());
}

#[test]
fn updates_are_written_as_a_group_and_keep_the_undo_info_unless_replaced() {
    let mut db = StateDb::open_in_memory().unwrap();
    let (id, ids) = db
        .begin_batch(&batch(2), &[entry(0, ""), entry(1, "")])
        .unwrap();
    db.update_entries(&[
        EntryUpdate {
            undo_json: Some("{\"undo\":1}".into()),
            ..done(ids[0], 2_000)
        },
        EntryUpdate {
            entry: ids[1],
            status: EntryStatus::Failed,
            undo_json: None,
            error: Some(ErrorCode::LockedByProcess),
            error_params_json: Some("{\"app\":\"Word\"}".into()),
            updated_at: Timestamp(2_500),
        },
    ])
    .unwrap();
    // A later update without undo info keeps the earlier one.
    db.update_entries(&[done(ids[0], 3_000)]).unwrap();

    let stored = db.entries(id).unwrap();
    assert_eq!(stored[0].status, EntryStatus::Done);
    assert_eq!(stored[0].undo_json.as_deref(), Some("{\"undo\":1}"));
    assert_eq!(stored[0].updated_at, Timestamp(3_000));
    assert_eq!(stored[1].status, EntryStatus::Failed);
    assert_eq!(stored[1].error, Some(ErrorCode::LockedByProcess));
    assert_eq!(
        stored[1].error_params_json.as_deref(),
        Some("{\"app\":\"Word\"}")
    );
    db.update_entries(&[]).unwrap();
}

#[test]
fn a_finished_batch_has_its_status_and_summary() {
    let mut db = StateDb::open_in_memory().unwrap();
    let (id, _) = db.begin_batch(&batch(0), &[]).unwrap();
    db.finish_batch(
        id,
        &BatchEnd {
            status: BatchStatus::Partial,
            finished_at: Timestamp(9_000),
            summary_code: Some("applied".into()),
            summary_params_json: Some("{\"done\":1}".into()),
        },
    )
    .unwrap();
    let row = db.batch(id).unwrap().unwrap();
    assert_eq!(row.status, BatchStatus::Partial);
    assert_eq!(row.finished_at, Some(Timestamp(9_000)));
    assert_eq!(row.summary_code.as_deref(), Some("applied"));
}

#[test]
fn unfinished_batches_are_found_by_status() {
    let mut db = StateDb::open_in_memory().unwrap();
    let (running, _) = db.begin_batch(&batch(0), &[]).unwrap();
    let (finished, _) = db.begin_batch(&batch(0), &[]).unwrap();
    db.finish_batch(
        finished,
        &BatchEnd {
            status: BatchStatus::Completed,
            finished_at: Timestamp(2),
            summary_code: None,
            summary_params_json: None,
        },
    )
    .unwrap();
    let open = db
        .batches_with_status(&[BatchStatus::Running, BatchStatus::Interrupted])
        .unwrap();
    assert_eq!(open.iter().map(|b| b.id).collect::<Vec<_>>(), [running]);
    assert!(db.batch(BatchId(999)).unwrap().is_none());
}

#[test]
fn a_path_that_is_not_unicode_survives() {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/a/\xff\xfe.txt"));
        let mut db = StateDb::open_in_memory().unwrap();
        let mut e = entry(0, "");
        e.src_path = Some(odd.clone());
        let (id, _) = db.begin_batch(&batch(1), &[e]).unwrap();
        assert_eq!(db.entries(id).unwrap()[0].src_path, Some(odd));
    }
}

#[test]
fn a_code_this_build_does_not_know_is_refused() {
    let mut db = StateDb::open_in_memory().unwrap();
    let (id, ids) = db.begin_batch(&batch(1), &[entry(0, "")]).unwrap();
    db.conn()
        .execute(
            "UPDATE journal_entry SET status = 'from_the_future' WHERE id = ?1",
            [ids[0].0],
        )
        .unwrap();
    assert!(db.entries(id).is_err());
}

#[test]
fn the_status_codes_are_the_ones_the_schema_allows() {
    // `batch.status` has a CHECK list: it must stay equal to the core enum.
    let mut db = StateDb::open_in_memory().unwrap();
    for status in BatchStatus::ALL {
        let (id, _) = db.begin_batch(&batch(0), &[]).unwrap();
        db.finish_batch(
            id,
            &BatchEnd {
                status: *status,
                finished_at: Timestamp(1),
                summary_code: None,
                summary_params_json: None,
            },
        )
        .unwrap_or_else(|e| panic!("{status:?}: {e}"));
    }
}

#[test]
fn a_batch_is_marked_interrupted_and_running_again_without_losing_its_end() {
    let mut db = StateDb::open_in_memory().unwrap();
    let (id, _) = db.begin_batch(&batch(0), &[]).unwrap();
    db.set_batch_status(id, BatchStatus::Interrupted).unwrap();
    let row = db.batch(id).unwrap().unwrap();
    assert_eq!(
        (row.status, row.finished_at),
        (BatchStatus::Interrupted, None)
    );
    db.set_batch_status(id, BatchStatus::Running).unwrap();
    assert_eq!(db.batch(id).unwrap().unwrap().status, BatchStatus::Running);
    // Rolled back is final: a finish time given before stays.
    db.finish_batch(
        id,
        &BatchEnd {
            status: BatchStatus::Partial,
            finished_at: Timestamp(7),
            summary_code: None,
            summary_params_json: None,
        },
    )
    .unwrap();
    db.set_batch_status(id, BatchStatus::RolledBack).unwrap();
    let row = db.batch(id).unwrap().unwrap();
    assert_eq!(
        (row.status, row.finished_at),
        (BatchStatus::RolledBack, Some(Timestamp(7)))
    );
}

#[test]
fn history_pages_newest_first_with_entry_counts_and_a_kind_filter() {
    let mut db = StateDb::open_in_memory().unwrap();
    let mut ids = Vec::new();
    for kind in [PlanKind::Cleanup, PlanKind::Rename, PlanKind::Cleanup] {
        let mut b = batch(2);
        b.source_kind = kind;
        let (id, entries) = db.begin_batch(&b, &[entry(0, ""), entry(1, "")]).unwrap();
        db.update_entries(&[done(entries[0], 5)]).unwrap();
        ids.push(id);
    }
    let page = db.batches_page(None, &[], &[], 2).unwrap();
    assert_eq!(
        page.iter().map(|s| s.batch.id).collect::<Vec<_>>(),
        [ids[2], ids[1]]
    );
    assert_eq!((page[0].counts.done, page[0].counts.pending), (1, 1));
    let older = db.batches_page(Some(ids[1]), &[], &[], 10).unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].batch.id, ids[0]);
    let renames = db.batches_page(None, &[PlanKind::Rename], &[], 10).unwrap();
    assert_eq!(renames.len(), 1);
    assert_eq!(renames[0].batch.id, ids[1]);
    db.set_batch_status(ids[0], BatchStatus::Interrupted)
        .unwrap();
    let interrupted = db
        .batches_page(None, &[], &[BatchStatus::Interrupted], 10)
        .unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].batch.id, ids[0]);
}

#[test]
fn history_counts_a_case_only_rename_once() {
    let mut db = StateDb::open_in_memory().unwrap();
    let (_, entries) = db
        .begin_batch(&batch(1), &[entry(0, "to_temp"), entry(0, "to_final")])
        .unwrap();
    db.update_entries(&[done(entries[0], 1), done(entries[1], 1)])
        .unwrap();
    let page = db.batches_page(None, &[], &[], 10).unwrap();
    assert_eq!((page[0].counts.done, page[0].counts.pending), (1, 0));
}

#[test]
fn history_counts_files_not_the_folders_made_or_removed_on_the_way() {
    let mut db = StateDb::open_in_memory().unwrap();
    let folder = |seq, op_kind| NewEntry {
        op_kind,
        src_path: None,
        ..entry(seq, "")
    };
    let (_, entries) = db
        .begin_batch(
            &batch(4),
            &[
                folder(0, OpKind::CreateDir),
                entry(1, ""),
                entry(2, ""),
                folder(3, OpKind::RemoveEmptyDir),
            ],
        )
        .unwrap();
    db.update_entries(&[done(entries[0], 1), done(entries[1], 1)])
        .unwrap();
    let page = db.batches_page(None, &[], &[], 10).unwrap();
    let c = &page[0].counts;
    assert_eq!((c.files, c.done, c.pending), (2, 1, 1));
}

#[test]
fn what_was_trashed_is_listed_once_it_is_done() {
    let mut db = StateDb::open_in_memory().unwrap();
    let trash = |seq| NewEntry {
        op_kind: OpKind::Trash,
        ..entry(seq, "")
    };
    let (_, ids) = db
        .begin_batch(&batch(3), &[trash(0), trash(1), entry(2, "")])
        .unwrap();
    let with_undo = |id, undo: &str| EntryUpdate {
        undo_json: Some(undo.into()),
        ..done(id, 2_000)
    };
    // The second trash never ran; the third step is a move.
    db.update_entries(&[with_undo(ids[0], "trashed"), with_undo(ids[2], "moved")])
        .unwrap();
    assert_eq!(db.trashed_undo_infos().unwrap(), ["trashed"]);
}
