// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless harness: `gen-tree`, `scan` and `bench` (K-2.11). Results are `key=value` lines on
//! stdout; a failure is an error code on stderr (exit 1), a usage error exits 2.

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::time::Duration;

use kipple_cli::CliError;
use kipple_cli::args::{Command, USAGE, parse};
use kipple_cli::bench::{Timed, bench};
use kipple_cli::scan::scan_dir;
use kipple_cli::tree::gen_tree;
use kipple_engine::scan::ScanSummary;

fn main() -> ExitCode {
    let command = match parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(command) {
        Ok(lines) => {
            for (key, value) in lines {
                println!("{key}={value}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {}", e.code());
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<Vec<(&'static str, u64)>, CliError> {
    Ok(match command {
        Command::GenTree { dir, files } => {
            let tree = gen_tree(&dir, files)?;
            vec![("files", tree.files), ("folders", tree.folders)]
        }
        Command::Scan { dir, index } => summary(&scan_dir(&dir, index.as_deref())?),
        Command::Bench {
            files,
            keep,
            last_used_in,
        } => {
            let r = bench(files, keep.as_deref(), last_used_in.as_deref())?;
            let mut lines = vec![
                ("files", r.files),
                ("items", r.first_scan.summary.items),
                ("first_scan_ms", ms(r.first_scan.took)),
                ("rescan_ms", ms(r.rescan.took)),
                ("rescan_written", written(&r.rescan)),
                ("changed", r.changed),
                ("changed_rescan_ms", ms(r.changed_rescan.took)),
                ("changed_rescan_written", written(&r.changed_rescan)),
                ("search_ms", ms(r.search)),
                ("enriched", r.enrich.summary.items),
                ("enrich_ms", ms(r.enrich.took)),
                ("last_used_ms", ms(r.last_used.took)),
                ("last_used_calls", r.last_used.calls),
                ("last_used_signals", r.last_used.signals),
                ("last_used_items", r.last_used.items),
            ];
            if let Some((took, signals)) = r.last_used.folder {
                lines.push(("last_used_dir_ms", ms(took)));
                lines.push(("last_used_dir_signals", signals));
            }
            if let Some(bytes) = r.peak_memory {
                lines.push(("peak_memory_mb", bytes / 1_048_576));
            }
            lines
        }
    })
}

fn summary(s: &ScanSummary) -> Vec<(&'static str, u64)> {
    vec![
        ("folders", s.folders),
        ("items", s.items),
        ("added", s.added),
        ("updated", s.updated),
        ("removed", s.removed),
        ("unreadable", s.unreadable),
    ]
}

/// How many index rows a scan added, updated or removed.
fn written(t: &Timed) -> u64 {
    t.summary.added + t.summary.updated + t.summary.removed
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}
