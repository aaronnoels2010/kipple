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
            trash,
        } => {
            let r = bench(files, keep.as_deref(), last_used_in.as_deref(), trash)?;
            let mut lines = vec![
                ("files", r.files),
                ("items", r.first_scan.summary.items),
                ("first_scan_ms", ms(r.first_scan.took)),
                ("optimize_ms", ms(r.optimize)),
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
            let d = &r.detect;
            lines.extend([
                ("detect_filled", d.filled),
                ("detect_rescan_ms", ms(d.rescan.took)),
                ("hash_ms", ms(d.hash.took)),
                ("hash_sizes", d.hash.summary.sizes),
                ("hash_quick", d.hash.summary.quick),
                ("hash_full", d.hash.summary.full),
                ("hash_mb", d.hash.summary.bytes / 1_048_576),
                ("detect_ms", ms(d.detect.took)),
                ("detect_candidates", d.detect.summary.candidates),
                ("detect_duplicates", d.detect.summary.duplicates),
                ("detect_duplicate_groups", d.detect.summary.groups),
                ("detect_empty_files", d.detect.summary.empty_files),
                ("detect_empty_dirs", d.detect.summary.empty_dirs),
            ]);
            for (id, (took, found)) in kipple_core::detect::DetectorId::ALL
                .iter()
                .zip(d.detect.summary.per_detector)
            {
                let (ms_key, found_key) = detector_keys(*id);
                lines.push((ms_key, ms(took)));
                lines.push((found_key, found));
            }
            if let Some(bytes) = d.detect.summary.peak_before {
                lines.push(("peak_before_detect_mb", bytes / 1_048_576));
            }
            let more = &r.more;
            lines.extend([
                ("browse_first_ms", ms(more.browse_first)),
                ("browse_worst_ms", ms(more.browse_worst)),
                ("browse_rare_worst_ms", ms(more.browse_rare_worst)),
                ("browse_walk_worst_ms", ms(more.browse_walk_worst)),
                ("search_common_ms", ms(more.search_common)),
                ("search_rare_ms", ms(more.search_rare)),
                ("thumbnails_made", more.thumbnails_made),
                ("thumbnail_each_ms", ms(more.thumbnail_each)),
                ("plan_ops", more.plan_ops),
                ("plan_validate_ms", ms(more.plan_validate)),
                ("plan_build_ms", ms(more.plan_build)),
                ("preview_text_ms", ms(r.preview.text)),
                ("preview_image_ms", ms(r.preview.image)),
                ("preview_pdf_ms", ms(r.preview.pdf)),
                ("preview_video_ms", ms(r.preview.video)),
                ("preview_worst_ms", ms(r.preview.worst())),
            ]);
            if let Some(t) = r.trash {
                lines.extend([
                    ("trash_ops", t.ops),
                    ("trash_done", t.done),
                    ("trash_ms", ms(t.took)),
                    ("trash_restored", t.restored),
                    ("trash_restore_ms", ms(t.restore_took)),
                ]);
            }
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

/// The output keys of a detector's time and candidates (`key=value` lines have static keys).
fn detector_keys(id: kipple_core::detect::DetectorId) -> (&'static str, &'static str) {
    use kipple_core::detect::DetectorId::*;
    match id {
        Duplicate => ("detector_duplicate_ms", "detector_duplicate_found"),
        InstallerOld => ("detector_installer_old_ms", "detector_installer_old_found"),
        ArchiveExtracted => (
            "detector_archive_extracted_ms",
            "detector_archive_extracted_found",
        ),
        DownloadIncomplete => (
            "detector_download_incomplete_ms",
            "detector_download_incomplete_found",
        ),
        EmptyFile => ("detector_empty_file_ms", "detector_empty_file_found"),
        EmptyDir => ("detector_empty_dir_ms", "detector_empty_dir_found"),
        LargeOld => ("detector_large_old_ms", "detector_large_old_found"),
        ScreenshotOld => (
            "detector_screenshot_old_ms",
            "detector_screenshot_old_found",
        ),
    }
}
