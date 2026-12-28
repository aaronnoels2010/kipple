// SPDX-License-Identifier: GPL-3.0-or-later
//! The menu bar / tray icon (FUNCTIONAL_PLAN §8, opt-in): with it on, Kipple stays when its
//! window closes, so it keeps looking at the space. The window's webview is destroyed then, not
//! hidden (ADR-0004, spike S8). Its texts come from the Rust catalog.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::time::Duration;

use kipple_i18n_rs::{Arg, Locale, format, key};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Wry};
use tauri_specta::Event;

use crate::outlook::{Forecast, OutlookView, outlook};

const ID: &str = "kipple";
const OPEN: &str = "open";
const CLEAN: &str = "clean";
const QUIT: &str = "quit";
const GB: f64 = 1e9;
/// As on Overview: less than this isn't worth a clean-up.
const WORTH_BYTES: f64 = 500_000_000.0;

/// The user chose the clean-up in the tray menu: it is on Overview.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct OverviewWanted;

pub fn is_on(app: &AppHandle) -> bool {
    app.tray_by_id(ID).is_some()
}

/// Shows the icon. On the main thread only.
pub fn show(app: &AppHandle) -> bool {
    if is_on(app) {
        return true;
    }
    // macOS colours the silhouette to fit the menu bar; elsewhere the app's own icon is visible
    // on a light and a dark bar.
    let (icon, template) = if cfg!(target_os = "macos") {
        (tauri::include_image!("icons/tray-template.png"), true)
    } else {
        (tauri::include_image!("icons/32x32.png"), false)
    };
    let build = || -> tauri::Result<()> {
        TrayIconBuilder::with_id(ID)
            .icon(icon)
            .icon_as_template(template)
            .tooltip("Kipple")
            .menu(&menu(app, locale(app), None)?)
            .on_menu_event(|app, event| match event.id().as_ref() {
                OPEN => crate::open_main_window(app),
                CLEAN => {
                    crate::open_main_window(app);
                    let _ = OverviewWanted.emit(app);
                }
                QUIT => app.exit(0),
                _ => {}
            })
            .build(app)
            .map(drop)
    };
    // On Linux the library behind the icon panics where the system doesn't have it.
    match catch_unwind(AssertUnwindSafe(build)) {
        Ok(Ok(())) => {
            refresh_later(app);
            true
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "couldn't show the tray icon");
            false
        }
        Err(_) => {
            tracing::warn!("this system has no tray library");
            false
        }
    }
}

/// Shows or removes the icon, from any thread but the main one; whether that worked.
pub fn set(app: &AppHandle, on: bool) -> bool {
    let (done, result) = mpsc::channel();
    let main = app.clone();
    let asked = app.run_on_main_thread(move || {
        let ok = if on {
            show(&main)
        } else {
            main.remove_tray_by_id(ID);
            true
        };
        // Nobody waits any more: the caller said it failed, so there must be no icon.
        if done.send(ok).is_err() && on {
            main.remove_tray_by_id(ID);
        }
    });
    asked.is_ok()
        && result
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or(false)
}

/// Brings the numbers and the language of the menu up to date. Not on the main thread: it reads
/// what runs.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(ID) else {
        return;
    };
    let view = outlook(app).ok();
    let updated = menu(app, locale(app), view.as_ref()).and_then(|menu| tray.set_menu(Some(menu)));
    if let Err(e) = updated {
        tracing::warn!(error = %e, "couldn't update the tray menu");
    }
}

pub fn refresh_later(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || refresh(&app));
}

pub(crate) fn locale(app: &AppHandle) -> Locale {
    Locale::from_tag(&crate::prefs::locale_tag(app).unwrap_or_default())
}

fn menu(app: &AppHandle, locale: Locale, view: Option<&OutlookView>) -> tauri::Result<Menu<Wry>> {
    let item = |id: &str, text: String| MenuItemBuilder::with_id(id, text).build(app);
    let mut menu = MenuBuilder::new(app);
    if let Some(view) = view {
        for (i, line) in facts(locale, view).into_iter().enumerate() {
            let line = MenuItemBuilder::with_id(format!("fact{i}"), line).enabled(false);
            menu = menu.item(&line.build(app)?);
        }
        menu = menu.separator();
        if let Some(clean) = clean(locale, view) {
            menu = menu.item(&item(CLEAN, clean)?);
        }
    }
    menu.item(&item(OPEN, text(locale, key::TRAY_OPEN, &[]))?)
        .separator()
        .item(&item(QUIT, text(locale, key::TRAY_QUIT, &[]))?)
        .build()
}

/// A test formats every key, so none is ever missing.
pub(crate) fn text(locale: Locale, key: &str, args: &[(&str, Arg)]) -> String {
    format(locale, key, args).unwrap_or_default()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "small, not negative"
)]
pub(crate) fn whole(n: f64) -> Arg<'static> {
    Arg::Number(n.round() as u64)
}

/// The free space, and when the disk is full if that is known.
fn facts(locale: Locale, view: &OutlookView) -> Vec<String> {
    let mut lines = vec![text(
        locale,
        key::TRAY_FREE,
        &[
            ("free", whole(view.free / GB)),
            ("total", whole(view.total / GB)),
        ],
    )];
    if let Forecast::Full { days } = view.forecast {
        // The units of the card on Overview.
        let (key, count) = match days {
            d if d < 14.0 => (key::TRAY_FULL_DAYS, d.max(1.0)),
            d if d < 60.0 => (key::TRAY_FULL_WEEKS, d / 7.0),
            d => (key::TRAY_FULL_MONTHS, d / 30.0),
        };
        lines.push(text(locale, key, &[("count", whole(count))]));
    }
    lines
}

fn clean(locale: Locale, view: &OutlookView) -> Option<String> {
    let bytes: f64 = view.ready.iter().filter_map(|c| c.bytes).sum();
    (bytes >= WORTH_BYTES).then(|| {
        text(
            locale,
            key::TRAY_CLEAN,
            &[("size", whole((bytes / GB).max(1.0)))],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::CacheView;

    fn view(forecast: Forecast, ready: f64) -> OutlookView {
        OutlookView {
            total: 494.4 * GB,
            free: 61.2 * GB,
            forecast,
            grew: None,
            since: None,
            ready: vec![CacheView {
                id: "npm".into(),
                name: "npm".into(),
                effect: "downloaded".into(),
                bytes: Some(ready),
                in_use: false,
            }],
        }
    }

    #[test]
    fn the_menu_says_what_is_free_and_when_the_disk_is_full() {
        let lines = |days| facts(Locale::En, &view(Forecast::Full { days }, 0.0));
        assert_eq!(lines(0.0), ["61 GB free of 494 GB", "Full in about 1 day"]);
        assert_eq!(lines(41.0)[1], "Full in about 6 weeks");
        assert_eq!(lines(90.0)[1], "Full in about 3 months");
        let dutch = facts(Locale::Nl, &view(Forecast::Full { days: 41.0 }, 0.0));
        assert_eq!(
            dutch,
            ["61 GB vrij van 494 GB", "Vol over ongeveer 6 weken"]
        );
    }

    #[test]
    fn the_menu_gives_no_date_that_is_not_known_and_no_small_clean_up() {
        for forecast in [Forecast::Steady, Forecast::Learning { days: 3.0 }] {
            assert_eq!(facts(Locale::En, &view(forecast, 0.0)).len(), 1);
        }
        let clean = |bytes| clean(Locale::En, &view(Forecast::Steady, bytes));
        assert_eq!(clean(0.4 * GB), None);
        assert_eq!(clean(24.0 * GB).unwrap(), "Free up about 24 GB…");
    }

    #[test]
    fn every_fixed_text_exists_in_both_languages() {
        for locale in [Locale::En, Locale::Nl] {
            for key in [key::TRAY_OPEN, key::TRAY_QUIT] {
                assert!(!text(locale, key, &[]).is_empty());
            }
        }
    }
}
