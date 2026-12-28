// SPDX-License-Identifier: GPL-3.0-or-later
//! "Keep my disk clean" (FUNCTIONAL_PLAN §9a, ADR-0006, ADR-0010): with the user's yes, Kipple
//! says when more than their limit can be cleaned up, when something grows fast, and when the
//! disk is almost full. It never cleans up by itself: the message leads to the usual screens.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use kipple_i18n_rs::{Arg, key};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt as _;

use crate::outlook::{Forecast, OutlookView, outlook};
use crate::own_files::{Access, write_atomic};
use crate::plans::PlansState;
use crate::space::{HOUR_MS, now_ms};

const GB: f64 = 1e9;
const DAY_MS: f64 = 24.0 * HOUR_MS;
/// It asks the container engines: not at every check of the clock.
const CHECK_EVERY_MS: f64 = 12.0 * HOUR_MS;
/// At most one message in this time…
const QUIET_MS: f64 = 7.0 * DAY_MS;
/// …but an almost full disk can't wait for that.
const URGENT_QUIET_MS: f64 = DAY_MS;
const ALMOST_FULL: f64 = 0.05;
const SOON_DAYS: f64 = 14.0;
/// In about a week.
const GREW_FAST: f64 = 10.0 * GB;

/// When Kipple last looked and spoke, in `keep_clean.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Told {
    checked: Option<f64>,
    told: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Message {
    /// Watching started.
    On {
        limit: f64,
    },
    Full {
        free: f64,
    },
    /// At this pace.
    Soon {
        days: f64,
        free: f64,
    },
    Clean {
        bytes: f64,
        limit: f64,
    },
    Grew {
        bytes: f64,
    },
}

/// Whether `then` was longer than `quiet` ago; a clock that was set back counts as long ago.
fn since(then: Option<f64>, now: f64, quiet: f64) -> bool {
    then.is_none_or(|then| !(0.0..quiet).contains(&(now - then)))
}

/// What the file says, or what this run remembers: a full disk can refuse the file.
static REMEMBERED: Mutex<Option<Told>> = Mutex::new(None);

/// The one thing worth a message now, most urgent first.
fn message(
    view: &OutlookView,
    containers: f64,
    limit: f64,
    told: Told,
    now: f64,
) -> Option<Message> {
    if view.free < view.total * ALMOST_FULL && since(told.told, now, URGENT_QUIET_MS) {
        return Some(Message::Full { free: view.free });
    }
    if !since(told.told, now, QUIET_MS) {
        return None;
    }
    if let Forecast::Full { days } = view.forecast
        && days <= SOON_DAYS
    {
        let free = view.free;
        return Some(Message::Soon { days, free });
    }
    let caches: f64 = view.ready.iter().filter_map(|c| c.bytes).sum();
    let bytes = caches + containers;
    if bytes >= limit {
        return Some(Message::Clean { bytes, limit });
    }
    let grew = view.grew.as_ref().map_or(0.0, |g| g.bytes);
    (grew >= GREW_FAST).then_some(Message::Grew { bytes: grew })
}

fn file(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("keep_clean.json"))
}

fn load(file: &Path) -> Told {
    std::fs::read(file)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

fn save(file: &Path, told: Told) {
    let saved = serde_json::to_vec(&told)
        .map_err(std::io::Error::other)
        .and_then(|text| write_atomic(file, &text, Access::Private));
    if let Err(e) = saved {
        tracing::warn!(error = %e, "couldn't keep when a message was sent");
    }
}

/// Looks whether there is something to say, twice a day, if the user switched it on.
pub(crate) fn check(app: &AppHandle) {
    let settings = crate::own_data::OwnDirs::from_app(app)
        .map(|dirs| crate::settings::load(&dirs.settings_file()))
        .unwrap_or_default();
    let Some(file) = file(app).filter(|_| settings.keep_clean) else {
        return;
    };
    // Only the background loop comes here, so nobody waits for this.
    let mut remembered = REMEMBERED.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut told, now) = (remembered.unwrap_or_else(|| load(&file)), now_ms());
    if !since(told.checked, now, CHECK_EVERY_MS) {
        return;
    }
    let Ok(view) = outlook(app) else {
        return;
    };
    let home = &app.state::<PlansState>().machine.home;
    let containers = crate::containers::safe_bytes(&kipple_platform::containers(home));
    let limit = f64::from(settings.clean_limit()) * GB;
    let message = message(&view, containers, limit, told, now);
    told.checked = Some(now);
    if message.is_some() {
        told.told = Some(now);
    }
    *remembered = Some(told);
    save(&file, told);
    if let Some(message) = message {
        show(app, message);
    }
}

/// Says that watching started: the system asks its question about messages now, not in a week.
pub(crate) fn started(app: &AppHandle, limit: u32) {
    let limit = f64::from(limit) * GB;
    show(app, Message::On { limit });
}

fn show(app: &AppHandle, message: Message) {
    let locale = crate::tray::locale(app);
    let (title, body) = texts(locale, message);
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!(error = %e, "couldn't show a message");
    }
}

fn texts(locale: kipple_i18n_rs::Locale, message: Message) -> (String, String) {
    use crate::tray::{text, whole};
    let gb = |bytes: f64| whole(bytes / GB);
    let (title, body, args): (_, _, Vec<(&str, Arg)>) = match message {
        Message::On { limit } => (
            key::NOTIFY_ON_TITLE,
            key::NOTIFY_ON_BODY,
            vec![("limit", gb(limit))],
        ),
        Message::Full { free } => (
            key::NOTIFY_FULL_TITLE,
            key::NOTIFY_FULL_BODY,
            vec![("free", gb(free))],
        ),
        Message::Soon { days, free } => (
            key::NOTIFY_SOON_TITLE,
            key::NOTIFY_FULL_BODY,
            vec![("count", whole(days.max(1.0))), ("free", gb(free))],
        ),
        Message::Clean { bytes, limit } => (
            key::NOTIFY_CLEAN_TITLE,
            key::NOTIFY_CLEAN_BODY,
            vec![("size", gb(bytes)), ("limit", gb(limit))],
        ),
        Message::Grew { bytes } => (
            key::NOTIFY_GREW_TITLE,
            key::NOTIFY_GREW_BODY,
            vec![("size", gb(bytes))],
        ),
    };
    (text(locale, title, &args), text(locale, body, &args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::SpaceChangeView;

    fn view(free: f64, forecast: Forecast, grew: f64) -> OutlookView {
        OutlookView {
            total: 500.0 * GB,
            free: free * GB,
            forecast,
            grew: Some(SpaceChangeView {
                location_id: None,
                name: "x".into(),
                bytes: grew * GB,
            }),
            since: None,
            ready: vec![],
        }
    }

    const NOW: f64 = 1000.0 * DAY_MS;

    fn at(view: &OutlookView, containers: f64, told_days_ago: Option<f64>) -> Option<Message> {
        let told = Told {
            checked: None,
            told: told_days_ago.map(|d| NOW - d * DAY_MS),
        };
        message(view, containers * GB, 20.0 * GB, told, NOW)
    }

    #[test]
    fn it_speaks_above_the_limit_and_at_most_once_a_week() {
        let calm = view(200.0, Forecast::Steady, 1.0);
        assert_eq!(at(&calm, 19.0, None), None);
        let said = at(&calm, 45.0, None);
        assert!(matches!(said, Some(Message::Clean { .. })), "{said:?}");
        assert_eq!(at(&calm, 45.0, Some(6.0)), None);
        assert!(at(&calm, 45.0, Some(7.0)).is_some());
        assert!(
            at(&calm, 45.0, Some(-1.0)).is_some(),
            "the clock was set back"
        );
    }

    #[test]
    fn an_almost_full_disk_goes_first_and_waits_a_day() {
        let full = view(20.0, Forecast::Full { days: 2.0 }, 50.0);
        let free = full.free;
        assert_eq!(at(&full, 45.0, Some(1.0)), Some(Message::Full { free }));
        assert_eq!(at(&full, 45.0, Some(0.5)), None);
    }

    #[test]
    fn a_disk_that_will_be_full_soon_is_not_called_almost_full() {
        let soon = view(100.0, Forecast::Full { days: 10.0 }, 0.0);
        let said = Message::Soon {
            days: 10.0,
            free: soon.free,
        };
        assert_eq!(at(&soon, 45.0, None), Some(said));
        assert_eq!(at(&soon, 45.0, Some(1.0)), None);
        assert_eq!(
            at(&view(100.0, Forecast::Full { days: 30.0 }, 0.0), 0.0, None),
            None
        );
    }

    #[test]
    fn something_that_grows_fast_is_said() {
        let grew = view(200.0, Forecast::Steady, 12.0);
        let bytes = 12.0 * GB;
        assert_eq!(at(&grew, 0.0, None), Some(Message::Grew { bytes }));
    }

    #[test]
    fn every_message_has_its_texts() {
        let bytes = 45.0 * GB;
        let limit = 20.0 * GB;
        for locale in [kipple_i18n_rs::Locale::En, kipple_i18n_rs::Locale::Nl] {
            for message in [
                Message::On { limit },
                Message::Full { free: bytes },
                Message::Soon {
                    days: 1.0,
                    free: bytes,
                },
                Message::Clean { bytes, limit },
                Message::Grew { bytes },
            ] {
                let (title, body) = texts(locale, message);
                assert!(!title.is_empty() && !body.is_empty(), "{message:?}");
                assert!(
                    !title.contains('{') && !body.contains('{'),
                    "{title} {body}"
                );
            }
        }
    }

    #[test]
    fn when_it_spoke_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("keep_clean.json");
        assert_eq!(load(&file), Told::default());
        let told = Told {
            checked: Some(2.0),
            told: Some(1.0),
        };
        save(&file, told);
        assert_eq!(load(&file), told);
    }
}
