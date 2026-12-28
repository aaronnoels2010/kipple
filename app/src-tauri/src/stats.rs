// SPDX-License-Identifier: GPL-3.0-or-later
//! Stats (K-5.9) for Overview: "space saved" and "files tidied" from `stat_daily` (written by the
//! Executor when it finishes a batch), and how much the Trash holds (the Trash reminder).

use kipple_core::time::{DAY_NS, Timestamp, local_day};
use kipple_engine::executor::UndoInfo;
use kipple_index::{StatDelta, StateDb};
use kipple_platform::{PortResult, TrashUsage};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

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

/// How much the Trash holds now. `None`: it can't be told.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
pub struct TrashUsageView {
    pub bytes: Option<f64>,
    pub items: Option<f64>,
    /// The OS won't show the Trash (macOS without Full Disk Access): this is only what Kipple put
    /// there and is still there, and a folder in it has no size.
    pub only_kipple: bool,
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

/// `kipple` counts what Kipple itself trashed: asked only when the OS keeps the Trash closed.
fn usage_view(
    usage: PortResult<TrashUsage>,
    kipple: impl FnOnce() -> Option<(u64, u64)>,
) -> TrashUsageView {
    let unsigned = |n: u64| number(i64::try_from(n).unwrap_or(i64::MAX));
    let (found, only_kipple) = match usage {
        Ok(TrashUsage::Available { bytes, items }) => (Some((bytes, items)), false),
        Ok(TrashUsage::Unavailable) => (kipple(), true),
        Err(_) => (None, false),
    };
    TrashUsageView {
        bytes: found.map(|(bytes, _)| unsigned(bytes)),
        items: found.map(|(_, items)| unsigned(items)),
        only_kipple,
    }
}

/// (bytes, items) of what Kipple trashed that is still where the Trash put it. macOS doesn't let
/// Kipple list the Trash, but does say whether a file it knows by path is there.
fn still_in_trash(undo_infos: &[String]) -> (u64, u64) {
    undo_infos
        .iter()
        .filter_map(|json| {
            let Ok(UndoInfo::Trashed {
                location, stamp, ..
            }) = serde_json::from_str(json)
            else {
                return None;
            };
            let found = std::fs::symlink_metadata(location.path()?).ok()?;
            let bytes = if found.is_dir() { 0 } else { found.len() };
            // Another file can get the name of one that left the Trash. A folder's time changes
            // with what is in it.
            let same = bytes == stamp.size
                && (found.is_dir()
                    || found
                        .modified()
                        .is_ok_and(|t| Timestamp::from_system_time(t) == stamp.modified));
            same.then_some(bytes)
        })
        .fold((0, 0), |(sum, items), bytes| (sum + bytes, items + 1))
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
        let plans = app.state::<PlansState>();
        let usage = plans.machine.trash.usage();
        if let Err(e) = &usage {
            tracing::warn!(error = %e, "can't tell how much the Trash holds");
        }
        Ok(usage_view(usage, || {
            // Read first, so that the files are looked at without holding the database.
            let infos = plans
                .db()
                .ok()?
                .trashed_undo_infos()
                .inspect_err(|e| tracing::warn!(error = %e, "can't read what Kipple trashed"))
                .ok()?;
            Some(still_in_trash(&infos))
        }))
    })
    .await
}

/// What opens the Trash on this OS. On macOS it is a folder that Finder shows; Kipple itself
/// may not list it.
fn trash_target(os: &str, home: &std::path::Path) -> String {
    match os {
        "macos" => home.join(".Trash").to_string_lossy().into_owned(),
        "windows" => "shell:RecycleBinFolder".into(),
        _ => "trash:///".into(),
    }
}

/// Shows the Trash in the system's file manager. Emptying it is up to the user there. On Linux a
/// desktop that can't show it goes unnoticed: `xdg-open` answers too late to wait for.
#[tauri::command]
#[specta::specta]
pub async fn trash_open(app: AppHandle) -> Result<(), Coded> {
    let home = app
        .path()
        .home_dir()
        .map_err(|_| Coded::new("open_failed"))?;
    // Without the error: its text can hold the path.
    app.opener()
        .open_url(trash_target(std::env::consts::OS, &home), None::<&str>)
        .map_err(|_| {
            tracing::warn!("couldn't open the Trash");
            Coded::new("open_failed")
        })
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
    fn each_os_opens_its_own_trash() {
        let home = std::path::Path::new("/Users/me");
        let target = |os| trash_target(os, home);
        assert_eq!(target("macos"), home.join(".Trash").to_string_lossy());
        assert_eq!(target("windows"), "shell:RecycleBinFolder");
        assert_eq!(target("linux"), "trash:///");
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
    #[expect(clippy::disallowed_methods, reason = "a test makes its own files")]
    fn what_kipple_trashed_counts_only_while_it_is_still_there() {
        use kipple_core::identity::ContentStamp;
        use kipple_core::item::ItemKind;
        use kipple_platform::TrashLocation;

        let dir = tempfile::tempdir().unwrap();
        let trashed = |name: &str, kind, size| {
            let info = UndoInfo::Trashed {
                location: TrashLocation::Path {
                    path: dir.path().join(name),
                },
                kind,
                stamp: ContentStamp {
                    size,
                    // As the file has it now, or nothing for one that is gone.
                    modified: std::fs::metadata(dir.path().join(name))
                        .and_then(|m| m.modified())
                        .map_or(Timestamp(0), Timestamp::from_system_time),
                    changed: None,
                    hash: None,
                },
            };
            info.to_json()
        };
        std::fs::write(dir.path().join("here"), "1234").unwrap();
        std::fs::write(dir.path().join("another"), "1").unwrap();
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        // Trashed by somebody else later: the name and size of Kipple's, another time.
        std::fs::write(dir.path().join("same-size"), "1234").unwrap();
        let old =
            trashed("same-size", ItemKind::File, 4).replace("\"modified\":", "\"modified\":1");
        // Finder's own file is not something Kipple put there.
        std::fs::write(dir.path().join(".DS_Store"), "x").unwrap();
        let infos = [
            trashed("here", ItemKind::File, 4),
            trashed("another", ItemKind::File, 9),
            trashed("folder", ItemKind::Dir, 0),
            trashed("emptied", ItemKind::File, 4),
            UndoInfo::PermanentlyDeleted.to_json(),
            old,
        ];
        assert_eq!(still_in_trash(&infos), (4, 2));
        assert_eq!(still_in_trash(&infos[3..]), (0, 0));
    }

    #[test]
    fn a_trash_the_os_hides_shows_what_kipple_put_there() {
        let shown = usage_view(
            Ok(TrashUsage::Available {
                bytes: 3_200,
                items: 2,
            }),
            || unreachable!(),
        );
        assert_eq!((shown.bytes, shown.items), (Some(3_200.0), Some(2.0)));
        let hidden = usage_view(Ok(TrashUsage::Unavailable), || Some((5, 1)));
        assert_eq!((hidden.bytes, hidden.only_kipple), (Some(5.0), true));
        assert_eq!(
            usage_view(Err(kipple_platform::PortError::Unsupported), || None).bytes,
            None
        );
    }
}
