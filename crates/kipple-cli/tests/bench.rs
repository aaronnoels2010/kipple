// SPDX-License-Identifier: GPL-3.0-or-later
//! K-2.6 benchmarks on generated trees (the targets come from spike S4, K-0.5):
//! - 100k files: first scan < 60 s, rescan < 5 s;
//! - 1M files: peak memory stays below 150 MB through a first scan and the rescans.
//!
//! Ignored by default (generating 1M files takes minutes); run them in release:
//!   cargo test -p kipple-cli --release --test bench -- --ignored --nocapture --test-threads 1
//! or by hand: `cargo run -p kipple-cli --release -- bench --files 100000`.
//! Peak memory is the process's peak so far, so for a clean 1M reading run that test alone
//! (`... --test bench memory_stays_flat -- --ignored`) or `kipple-cli bench --files 1000000`.
//! `a_thousand_trashes_go_and_come_back` uses the real Trash: run it on a throwaway machine.

use std::time::Duration;

use kipple_cli::bench::{Report, bench};

fn run(files: u64) -> Report {
    let report = bench(files, None, None, 0).unwrap();
    eprintln!("{report:#?}");
    report
}

#[test]
#[ignore = "generates 100k files; run in release with --ignored"]
fn a_100k_tree_scans_within_the_targets() {
    let r = run(100_000);
    let first = r.first_scan.summary;
    assert!(first.items > 100_000 && first.added == first.items);
    assert!(
        r.first_scan.took < Duration::from_secs(60),
        "first scan took {:?}",
        r.first_scan.took
    );
    let again = r.rescan.summary;
    assert_eq!((again.added, again.updated, again.removed), (0, 0, 0));
    assert!(
        r.rescan.took < Duration::from_secs(5),
        "rescan took {:?}",
        r.rescan.took
    );
    assert!(r.changed_rescan.summary.updated >= r.changed);
}

#[test]
#[ignore = "generates 1M files; run in release with --ignored"]
fn memory_stays_flat_at_1m_files() {
    let r = run(1_000_000);
    let again = r.rescan.summary;
    assert_eq!((again.added, again.updated, again.removed), (0, 0, 0));
    let peak = r.peak_memory.expect("peak memory is measured on every OS") / 1_048_576;
    assert!(peak < 150, "peak memory {peak} MB");
}

/// Moves 1,000 files to the real Trash of whoever runs it, and back with an Undo.
#[test]
#[ignore = "uses the real Trash; run on a throwaway machine with --ignored"]
fn a_thousand_trashes_go_and_come_back() {
    let r = bench(5_000, None, None, 1_000).unwrap();
    let t = r.trash.expect("asked for");
    assert_eq!((t.ops, t.done, t.restored), (1_000, 1_000, 1_000), "{t:?}");
}
