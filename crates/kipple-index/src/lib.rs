// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLite storage: index.db (rebuildable cache) and state.db (journal, marks, tags).

#![forbid(unsafe_code)]

mod conn;
mod index;
mod journal;
mod marks;
mod path_bytes;
mod plans;
mod query;
mod schema;
mod state;
mod state_schema;
mod stats;
mod storage;

pub use index::{
    CandidateCursor, CandidatePage, Cursor, DetectorSummary, DuplicateGroup, DuplicateGroupWrite,
    HashUpdate, IndexDb, Page, RowScan, StoredCandidate,
};
pub use journal::{
    BatchEnd, BatchId, BatchRow, BatchSummary, EntryCounts, EntryId, EntryRow, EntryUpdate,
    NewBatch, NewEntry,
};
pub use plans::{PlanBody, PlanRow};
pub use query::{
    BrowseItem, BrowsePage, ItemDetail, ItemFilter, ItemStatus, QueryCursor, QueryKey, Sort,
    SortKey,
};
pub use rusqlite::Error;
pub use schema::SCHEMA_VERSION;
pub use state::{Migration, STATE_SCHEMA_VERSION, StateDb, StateError, backup_path};
pub use state_schema::MIGRATIONS;
pub use stats::{DailyStat, StatDelta, StatTotals};
pub use storage::{BigFile, StorageAt, StorageDisk, StorageEntry, StorageLevel, StorageShare};
