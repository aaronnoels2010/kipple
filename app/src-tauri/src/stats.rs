// SPDX-License-Identifier: GPL-3.0-or-later
//! Stats (K-5.9) for Overview: "space saved" and "files tidied" from `stat_daily` (written by the
//! Executor when it finishes a batch), and how much the Trash holds (the Trash reminder).

use kipple_core::time::{DAY_NS, Timestamp, local_day};
use kipple_index::{StatDelta, StateDb};
use kipple_platform::{PortResult, TrashUsage};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::plans::{PlansState, blocking};

/// The longest stretch of days Overview may ask for.
const MAX_DAYS: u32 = 366;

/// One day's counts. Numbers are `f64`: specta has no 64-bit integers.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct DayStats {
    /// `YYYY-MM-DD`, the user's local day.
    pub day: String,
    /// Bytes that went to the Trash (or were deleted for good), minus what Undo put back.
    pub bytes_reclaimed: f64,
    /// Files trashed, moved and renamed: what Kipple tidied.
    pub files_tidied: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StatsView {
    /// Since the first day anything was counted.
    pub bytes_reclaimed: f64,
    pub files_tidied: f64,
    /// The first counted day (`YYYY-MM-DD`), `None` before anything was done.
    pub since: Option<String>,
    /// The asked-for recent days that have counts, oldest first (the sparkline).
    pub days: Vec<DayStats>,
}

/// What the scans found in the enabled, online Locations: the kipple meter's whole.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
pub struct ScannedView {
    pub files: f64,
    pub bytes: f64,
}

fn scanned_view((files, bytes): (u64, u64)) -> ScannedView {
    let unsigned = |n: u64| number(i64::try_from(n).unwrap_or(i64::MAX));
    ScannedView {
        files: unsigned(files),
        bytes: unsigned(bytes),
    }
}

/// How much the Trash holds now. `None`: the OS won't say (macOS without Full Disk Access).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
pub struct TrashUsageView {
    pub bytes: Option<f64>,
    pub items: Option<f64>,
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counts and bytes stay far below 2^53; specta has no i64"
)]
fn number(n: i64) -> f64 {
    n as f64
}

/// Files trashed, moved and renamed. Never below zero on screen (an Undo on another day than
/// the work it undid makes that day's sum negative).
fn tidied(s: &StatDelta) -> f64 {
    number(s.files_trashed + s.files_moved + s.files_renamed).max(0.0)
}

/// The totals and the last `days` days (today included), with `today` the user's local day.
fn summary(
    db: &StateDb,
    now: Timestamp,
    utc_offset_secs: i32,
    days: u32,
) -> Result<StatsView, Coded> {
    let failed = |e: kipple_index::StateError| {
        tracing::error!(error = %e, "can't read the statistics");
        Coded::new("stats_unavailable")
    };
    let back = i64::from(days.clamp(1, MAX_DAYS) - 1) * DAY_NS;
    let from = local_day(Timestamp(now.0.saturating_sub(back)), utc_offset_secs);
    let totals = db.stats_total().map_err(failed)?;
    let recent = db.stats_days(&from).map_err(failed)?;
    Ok(StatsView {
        bytes_reclaimed: number(totals.stats.bytes_reclaimed).max(0.0),
        files_tidied: tidied(&totals.stats),
        since: totals.first_day,
        days: recent
            .iter()
            .map(|d| DayStats {
                day: d.day.clone(),
                bytes_reclaimed: number(d.stats.bytes_reclaimed),
                files_tidied: tidied(&d.stats),
            })
            .collect(),
    })
}

fn usage_view(usage: PortResult<TrashUsage>) -> TrashUsageView {
    let unsigned = |n: u64| number(i64::try_from(n).unwrap_or(i64::MAX));
    match usage {
        Ok(TrashUsage::Available { bytes, items }) => TrashUsageView {
            bytes: Some(unsigned(bytes)),
            items: Some(unsigned(items)),
        },
        Ok(TrashUsage::Unavailable) | Err(_) => TrashUsageView {
            bytes: None,
            items: None,
        },
    }
}

/// Space saved and files tidied: in total, and per day for the last `days` days.
#[tauri::command]
#[specta::specta]
pub async fn stats_summary(app: AppHandle, days: u32) -> Result<StatsView, Coded> {
    blocking(move || {
        let now = Timestamp::from_system_time(std::time::SystemTime::now());
        let offset = kipple_platform::local_utc_offset_secs();
        summary(&app.state::<PlansState>().db()?, now, offset, days)
    })
    .await
}

/// Files and bytes in the enabled, online Locations.
#[tauri::command]
#[specta::specta]
pub async fn scanned_totals(app: AppHandle) -> Result<ScannedView, Coded> {
    blocking(move || {
        app.state::<crate::items::Browse>()
            .with(kipple_index::IndexDb::scanned_totals)
            .map(scanned_view)
    })
    .await
}

/// How much the Trash holds now (it can take a while: it adds up the Trash's files).
#[tauri::command]
#[specta::specta]
pub async fn trash_usage(app: AppHandle) -> Result<TrashUsageView, Coded> {
    blocking(move || {
        let usage = app.state::<PlansState>().machine.trash.usage();
        if let Err(e) = &usage {
            tracing::warn!(error = %e, "can't tell how much the Trash holds");
        }
        Ok(usage_view(usage))
    })
    .await
}

#[cfg(test)]
mod tests {
    use kipple_core::journal::BatchStatus;
    use kipple_core::time::days_from_civil;
    use kipple_index::{BatchEnd, BatchId};

    use super::*;

    fn count(db: &mut StateDb, day: &str, delta: StatDelta) {
        db.conn()
            .execute(
                "INSERT INTO batch (source_kind, status, created_at, op_count, bytes) \
                 VALUES ('cleanup', 'running', 1, 1, 0)",
                [],
            )
            .unwrap();
        let id = BatchId(db.conn().last_insert_rowid());
        let end = BatchEnd {
            status: BatchStatus::Completed,
            finished_at: Timestamp(1),
            summary_code: None,
            summary_params_json: None,
        };
        db.finish_batch_counted(id, &end, day, &delta).unwrap();
    }

    #[test]
    fn the_summary_has_the_totals_and_the_recent_days() {
        let mut db = StateDb::open_in_memory().unwrap();
        let trashed = |bytes, files| StatDelta {
            bytes_reclaimed: bytes,
            files_trashed: files,
            ..StatDelta::default()
        };
        count(&mut db, "2026-03-02", trashed(5_000, 5));
        count(&mut db, "2026-12-18", trashed(1_000, 1));
        count(
            &mut db,
            "2026-12-20",
            StatDelta {
                files_renamed: 4,
                files_moved: 2,
                ..trashed(-1_000, -1)
            },
        );
        // 2026-12-20T12:00Z
        let now = Timestamp::from_secs(days_from_civil(2026, 12, 20) * 86_400 + 12 * 3_600);
        let view = summary(&db, now, 0, 7).unwrap();
        assert_eq!(view.bytes_reclaimed, 5_000.0);
        assert_eq!(view.files_tidied, 11.0);
        assert_eq!(view.since.as_deref(), Some("2026-03-02"));
        assert_eq!(
            view.days
                .iter()
                .map(|d| (d.day.as_str(), d.bytes_reclaimed, d.files_tidied))
                .collect::<Vec<_>>(),
            [("2026-12-18", 1_000.0, 1.0), ("2026-12-20", -1_000.0, 5.0)]
        );
        assert_eq!(summary(&db, now, 0, 1).unwrap().days.len(), 1, "today only");
    }

    #[test]
    fn nothing_done_yet_is_zero_and_no_start_day() {
        let view = summary(&StateDb::open_in_memory().unwrap(), Timestamp(0), 0, 30).unwrap();
        assert_eq!((view.bytes_reclaimed, view.files_tidied), (0.0, 0.0));
        assert!(view.since.is_none() && view.days.is_empty());
    }

    #[test]
    fn scanned_totals_become_numbers() {
        assert_eq!(
            scanned_view((3, 18_000_000_000)),
            ScannedView {
                files: 3.0,
                bytes: 18e9
            }
        );
    }

    #[test]
    fn a_trash_the_os_hides_has_no_size() {
        let shown = usage_view(Ok(TrashUsage::Available {
            bytes: 3_200,
            items: 2,
        }));
        assert_eq!((shown.bytes, shown.items), (Some(3_200.0), Some(2.0)));
        assert_eq!(usage_view(Ok(TrashUsage::Unavailable)).bytes, None);
        assert_eq!(
            usage_view(Err(kipple_platform::PortError::Unsupported)).bytes,
            None
        );
    }
}
