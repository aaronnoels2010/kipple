// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless harness for tests and benchmarks: generate a tree, scan a folder, benchmark the scan
//! and the rest of the performance targets.
//! The binary (`main.rs`) only parses arguments and prints; the work lives here so integration
//! tests and benchmarks share it.

#![forbid(unsafe_code)]

pub mod args;
pub mod bench;
pub mod bench_more;
pub mod bench_preview;
pub mod bench_trash;
pub mod scan;
pub mod tree;

use kipple_engine::detect::DetectError;
use kipple_engine::enrich::EnrichError;
use kipple_engine::hash::HashError;
use kipple_engine::locations::AddError;
use kipple_engine::scan::ScanError;

/// Why a command failed. Each has a stable code, printed instead of a message (no paths).
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error("the folder isn't empty")]
    FolderNotEmpty,
    #[error("no home folder")]
    NoHome,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Index(#[from] kipple_index::Error),
    #[error(transparent)]
    State(#[from] kipple_index::StateError),
    #[error(transparent)]
    Port(#[from] kipple_platform::PortError),
    #[error(transparent)]
    Location(#[from] AddError),
    #[error(transparent)]
    Scan(#[from] ScanError),
    #[error(transparent)]
    Enrich(#[from] EnrichError),
    #[error(transparent)]
    Hash(#[from] HashError),
    #[error(transparent)]
    Detect(#[from] DetectError),
    #[error(transparent)]
    Apply(#[from] kipple_engine::executor::ExecutorError),
    #[error("a preview was refused")]
    PreviewRefused,
}

impl CliError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::FolderNotEmpty => "cli_folder_not_empty",
            Self::NoHome => "cli_no_home",
            Self::Io(_) => "cli_io_failed",
            Self::Index(_) => "cli_index_failed",
            Self::State(_) => "cli_state_failed",
            Self::Port(_) => "cli_port_failed",
            Self::Location(e) => e.code(),
            Self::Scan(e) => e.code(),
            Self::Enrich(e) => e.code(),
            Self::Hash(e) => e.code(),
            Self::Detect(e) => e.code(),
            Self::Apply(_) => "cli_apply_failed",
            Self::PreviewRefused => "cli_preview_refused",
        }
    }
}
