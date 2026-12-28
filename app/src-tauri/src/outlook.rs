// SPDX-License-Identifier: GPL-3.0-or-later
//! "Your disk never gets full again" (FUNCTIONAL_PLAN §9a, ADR-0006, ADR-0009): Kipple looks at
//! the space twice a day while it runs, says when the disk is full at this pace, and has the safe
//! clean-up ready. It only measures here: a clean-up is always the user's, through a plan.

use std::time::Duration;

use kipple_core::time::Timestamp;
use kipple_platform::{KnownCache, disk_space, known_caches};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::plans::{PlansState, blocking};
use crate::settings::{self, OnboardingStep};
use crate::space::{
    CacheView, HOUR_MS, LOOK_EVERY_MS, Look, Looks, SpaceChangeView, compare_newest, now_ms,
};

const DAY_MS: f64 = 24.0 * HOUR_MS;
/// A forecast needs this many days of looks, and this many looks.
const MIN_DAYS: f64 = 7.0;
const MIN_LOOKS: usize = 5;
/// Older looks say little about the pace now.
const PACE_DAYS: f64 = 60.0;
/// More of the disk than this freed between two looks is a clean-up.
const CLEAN_UP: f64 = 0.01;
/// Further away than this isn't worth a date.
const MAX_FORECAST_DAYS: f64 = 365.0;

/// After the start: the window and the first scan go first.
const FIRST_CHECK: Duration = Duration::from_secs(3 * 60);
/// How often to see whether a look is due, by the clock: a timer stands still during sleep.
const CHECK_EVERY: Duration = Duration::from_secs(15 * 60);

/// When the disk is full, at the pace of the last weeks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Forecast {
    /// Not enough looks yet: this many more days.
    Learning {
        days: f64,
    },
    /// Not within a year.
    Steady,
    Full {
        days: f64,
    },
}

/// The disk with the home folder, now and soon.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct OutlookView {
    pub total: f64,
    pub free: f64,
    pub forecast: Forecast,
    /// What grew most since about a week ago.
    pub grew: Option<SpaceChangeView>,
    /// Unix milliseconds of the look `grew` is compared with.
    pub since: Option<f64>,
    /// The known caches that can go now, with their size at the last look; biggest first.
    pub ready: Vec<CacheView>,
}

/// What was used a day between the looks, without the large clean-ups: right after one, the disk
/// still fills as fast as before.
fn forecast(looks: &[Look], total: f64, free: f64, now: f64) -> Forecast {
    let points: Vec<(f64, f64)> = looks
        .iter()
        .filter(|l| now - l.at <= PACE_DAYS * DAY_MS)
        .filter_map(|l| Some((l.at / DAY_MS, l.free?)))
        .collect();
    let (days, used) = points
        .windows(2)
        .map(|w| (w[1].0 - w[0].0, w[0].1 - w[1].1))
        .filter(|(_, used)| *used > -CLEAN_UP * total)
        .fold((0.0, 0.0), |(days, sum), (d, used)| (days + d, sum + used));
    if days < MIN_DAYS || points.len() < MIN_LOOKS {
        #[expect(clippy::cast_precision_loss, reason = "a handful of looks")]
        let looks_left = MIN_LOOKS.saturating_sub(points.len()) as f64 * LOOK_EVERY_MS / DAY_MS;
        return Forecast::Learning {
            days: (MIN_DAYS - days).max(looks_left).ceil().max(1.0),
        };
    }
    let left = free / (used / days);
    if used > 0.0 && left <= MAX_FORECAST_DAYS {
        Forecast::Full { days: left.floor() }
    } else {
        Forecast::Steady
    }
}

/// Whether a part of the cache was made after the look: cleaned up and made again by its app, so
/// the size of the look is wrong. Where the disk doesn't say when, it counts as made after.
fn made_after(cache: &KnownCache, look: f64) -> bool {
    cache.folders.iter().any(|folder| {
        std::fs::metadata(folder)
            .and_then(|m| m.created())
            .map_or(true, |made| {
                Timestamp::from_system_time(made).0 as f64 / 1e6 > look
            })
    })
}

/// How the disk does, and what can go. From the last look: this reads no cache.
#[tauri::command]
#[specta::specta]
pub async fn space_outlook(app: AppHandle) -> Result<OutlookView, Coded> {
    blocking(move || outlook(&app)).await
}

pub(crate) fn outlook(app: &AppHandle) -> Result<OutlookView, Coded> {
    let machine = &app.state::<PlansState>().machine;
    let space = disk_space(&machine.home).map_err(|e| {
        tracing::warn!(error = %e, "can't read the disk space");
        Coded::new("space_unavailable")
    })?;
    let looks = app.state::<Looks>().load();
    let known = known_caches(machine.os, &machine.home);
    // Can't see what runs: nothing is ready.
    let programs = (machine.programs)();
    let now = now_ms();
    // An older look says too little about what a clean-up frees now.
    let last = looks.last().filter(|l| now - l.at < DAY_MS);
    let mut ready: Vec<_> = known
        .iter()
        .filter(|c| c.removable() && programs.as_deref().is_some_and(|p| !c.in_use(p)))
        .filter_map(|cache| {
            let last = last?;
            if made_after(cache, last.at) {
                return None;
            }
            let bytes = (*last.sizes.get(&format!("cache:{}", cache.id))?)?;
            (bytes > 0.0).then(|| CacheView::of(cache, Some(bytes), false))
        })
        .collect();
    ready.sort_by(|a, b| b.bytes.unwrap_or(0.0).total_cmp(&a.bytes.unwrap_or(0.0)));
    let since = compare_newest(&looks, &known);
    #[expect(clippy::cast_precision_loss, reason = "bytes stay far below 2^53")]
    let (total, free) = (space.total as f64, space.free as f64);
    Ok(OutlookView {
        total,
        free,
        forecast: forecast(&looks, total, free, now),
        since: since.as_ref().map(|s| s.since),
        grew: since.and_then(|s| s.changes.into_iter().find(|c| c.bytes > 0.0)),
        ready,
    })
}

/// Whether the newest look is old enough for another, by the clock.
fn due(looks: &[Look], now: f64) -> bool {
    looks
        .last()
        .is_none_or(|last| !(0.0..LOOK_EVERY_MS).contains(&(now - last.at)))
}

/// Looks twice a day while Kipple runs; one that was missed is made up once (ADR-0006). Not
/// before the user is through onboarding.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("space-looks".into())
        .spawn(move || {
            std::thread::sleep(FIRST_CHECK);
            loop {
                let ready = crate::own_data::OwnDirs::from_app(&app).is_some_and(|dirs| {
                    settings::load(&dirs.settings_file()).onboarding == OnboardingStep::Done
                });
                if ready && let Err(e) = crate::space::background_look(&app, due) {
                    tracing::warn!(code = %e.code, "couldn't look at the space");
                }
                if ready {
                    crate::keep_clean::check(&app);
                }
                crate::tray::refresh(&app);
                std::thread::sleep(CHECK_EVERY);
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "couldn't start the looks at the space");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: f64 = 1e9;

    /// A look a day, from the free space in GB of each.
    fn looks(free: &[f64]) -> (Vec<Look>, f64) {
        let looks: Vec<_> = free
            .iter()
            .enumerate()
            .map(|(day, free)| Look {
                at: (1000.0 + day as f64) * DAY_MS,
                free: Some(free * GB),
                sizes: Default::default(),
            })
            .collect();
        let now = looks.last().unwrap().at;
        (looks, now)
    }

    fn at(looks: &[Look], free: f64, now: f64) -> Forecast {
        forecast(looks, 500.0 * GB, free * GB, now)
    }

    /// `days` looks of a disk that fills 1 GB a day, with `jump` GB freed halfway.
    fn with_jump(days: u32, jump: f64) -> (Vec<Look>, f64) {
        let free: Vec<f64> = (0..days)
            .map(|day| 200.0 - f64::from(day) + if day >= days / 2 { jump } else { 0.0 })
            .collect();
        looks(&free)
    }

    #[test]
    fn a_disk_that_fills_steadily_gets_a_date() {
        let (looks, now) = with_jump(9, 0.0);
        assert_eq!(at(&looks, 86.0, now), Forecast::Full { days: 86.0 });
        // The space that is free now counts, not that of the last look.
        assert_eq!(at(&looks, 20.0, now), Forecast::Full { days: 20.0 });
    }

    #[test]
    fn a_large_clean_up_does_not_hide_the_pace() {
        for (days, freed) in [(60, 40.0), (60, 20.0), (12, 40.0)] {
            let (looks, now) = with_jump(days, freed);
            assert_eq!(at(&looks, 80.0, now), Forecast::Full { days: 80.0 });
        }
    }

    #[test]
    fn use_that_comes_in_bursts_counts() {
        // Nothing for days, then 8 GB: 16 GB in 8 days.
        let (looks, now) = looks(&[100.0, 100.0, 92.0, 92.0, 92.0, 92.0, 84.0, 84.0, 84.0]);
        assert_eq!(at(&looks, 84.0, now), Forecast::Full { days: 42.0 });
    }

    #[test]
    fn no_date_without_enough_looks_or_when_the_disk_does_not_fill() {
        let (short, now) = looks(&[100.0, 90.0, 80.0]);
        assert_eq!(at(&short, 80.0, now), Forecast::Learning { days: 5.0 });
        assert_eq!(at(&[], 1.0, now), Forecast::Learning { days: 7.0 });
        let (mut sparse, now) = looks(&[100.0; 11]);
        assert_eq!(at(&sparse, 100.0, now), Forecast::Steady);
        sparse.retain(|l| l.at == now || l.at == now - 10.0 * DAY_MS);
        assert_eq!(
            at(&sparse, 100.0, now),
            Forecast::Learning { days: 2.0 },
            "three more looks"
        );
        let (freed, now) = looks(&[80.0, 81.0, 82.0, 83.0, 84.0, 85.0, 86.0, 87.0, 88.0]);
        assert_eq!(at(&freed, 88.0, now), Forecast::Steady);
        let (slow, now) = looks(&[100.0, 99.9, 99.8, 99.7, 99.6, 99.5, 99.4, 99.3, 99.2]);
        assert_eq!(at(&slow, 99.2, now), Forecast::Steady);
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn a_cache_made_again_since_the_look_has_no_size_yet() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".cargo/registry/cache")).unwrap();
        let known = known_caches(kipple_platform::Os::current(), dir.path());
        assert_eq!(known.len(), 1);
        assert!(made_after(&known[0], now_ms() - DAY_MS));
        assert!(!made_after(&known[0], now_ms() + DAY_MS));
    }

    #[test]
    fn a_look_is_due_twice_a_day_by_the_clock() {
        let (one, at) = looks(&[1.0]);
        assert!(due(&[], at));
        assert!(!due(&one, at + 0.4 * DAY_MS));
        assert!(due(&one, at + 0.5 * DAY_MS));
        assert!(
            due(&one, at + 9.0 * DAY_MS),
            "asleep or closed: made up once"
        );
        assert!(due(&one, at - DAY_MS), "the clock was set back");
    }
}
