// SPDX-License-Identifier: GPL-3.0-or-later
//! SQLite storage: index.db (rebuildable cache) and state.db (journal, marks, tags).

#![forbid(unsafe_code)]

mod conn;
mod index;
mod path_bytes;
mod schema;
mod state;
mod state_schema;

pub use index::{Cursor, IndexDb, Page};
pub use rusqlite::Error;
pub use schema::SCHEMA_VERSION;
pub use state::{Migration, STATE_SCHEMA_VERSION, StateDb, StateError, backup_path};
pub use state_schema::MIGRATIONS;
