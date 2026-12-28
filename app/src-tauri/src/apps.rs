// SPDX-License-Identifier: GPL-3.0-or-later
//! The Apps screen (FUNCTIONAL_PLAN §9a, ADR-0009): the apps on this computer with their sizes,
//! what starts with it and what runs. Kipple closes a running app when the user says so; for
//! everything else it shows where the app is, or opens the system's own settings. The UI names an app by its ID, never by a path (ADR-0007).

use std::path::PathBuf;
use std::sync::Mutex;

use kipple_platform::{
    Activity, ActivityMonitor, AppDetails, StartupItem, app_details, close_app, folder_sizes,
    startup_items,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::ipc::Coded;
use crate::plans::blocking;

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct AppView {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    /// `None`: not known (yet); see `measurable`.
    pub bytes: Option<f64>,
    /// `apps_sizes` can tell its size.
    pub measurable: bool,
    /// Unix milliseconds; `None` when the system doesn't keep it.
    pub last_used: Option<f64>,
    /// `apps_reveal` can show it.
    pub can_reveal: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct AppSizeView {
    pub id: String,
    pub bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StartupView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// For every user of this computer.
    pub everyone: bool,
}

/// An app and its helpers, as they run now.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct AppUseView {
    pub name: String,
    pub memory: f64,
    /// Percent of the whole processor.
    pub cpu: f64,
    pub processes: u32,
    /// `apps_close` takes it.
    pub closable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ActivityView {
    pub memory_total: f64,
    pub memory_used: f64,
    pub cpu: f64,
    /// The apps that use the most memory, and those that use the most processor time.
    pub apps: Vec<AppUseView>,
}

/// The system screens the Apps screen can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AppsPane {
    /// Where the user switches startup apps on and off.
    Startup,
    /// Where the user uninstalls apps.
    Installed,
    /// The system's own process list, where the user can stop an app that hangs.
    Activity,
}

/// The URL that opens `pane` on `os` (`std::env::consts::OS`), if that OS has one.
fn pane_url(pane: AppsPane, os: &str) -> Option<&'static str> {
    match (pane, os) {
        (AppsPane::Startup, "macos") => {
            Some("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
        }
        (AppsPane::Startup, "windows") => Some("ms-settings:startupapps"),
        (AppsPane::Installed, "windows") => Some("ms-settings:appsfeatures"),
        (AppsPane::Activity, "macos") => {
            Some("file:///System/Applications/Utilities/Activity%20Monitor.app")
        }
        (AppsPane::Activity, "windows") => Some("taskmgr.exe"),
        _ => None,
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "bytes stay far below 2^53; specta has no u64"
)]
fn number(n: u64) -> f64 {
    n as f64
}

#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds stay far below 2^53"
)]
fn view(app: AppDetails) -> AppView {
    AppView {
        measurable: app.size.is_none() && app.folder.is_some(),
        can_reveal: app.folder.is_some(),
        bytes: app.size.map(number),
        last_used: app.last_used.map(|t| (t.0 / 1_000_000) as f64),
        id: app.id,
        name: app.name,
        version: app.version,
    }
}

fn unavailable(what: &'static str) -> impl Fn(kipple_platform::PortError) -> Coded {
    move |e| {
        tracing::warn!(error = %e, what, "can't list the apps");
        Coded::new("apps_unavailable")
    }
}

fn home(app: &AppHandle) -> Result<PathBuf, Coded> {
    app.path()
        .home_dir()
        .map_err(|_| Coded::new("apps_unavailable"))
}

/// The apps as last listed: measuring and showing one don't ask the system for all again.
#[derive(Default)]
pub struct Apps(Mutex<Option<Vec<AppDetails>>>);

fn list(app: &AppHandle) -> Result<Vec<AppDetails>, Coded> {
    let apps = app_details(&home(app)?).map_err(unavailable("apps"))?;
    if let Ok(mut last) = app.state::<Apps>().0.lock() {
        *last = Some(apps.clone());
    }
    Ok(apps)
}

fn last_listed(app: &AppHandle) -> Result<Vec<AppDetails>, Coded> {
    let last = app.state::<Apps>().0.lock().ok().and_then(|l| l.clone());
    last.map_or_else(|| list(app), Ok)
}

/// The apps on this computer, with the sizes the system keeps.
#[tauri::command]
#[specta::specta]
pub async fn apps_list(app: AppHandle) -> Result<Vec<AppView>, Coded> {
    blocking(move || Ok(list(&app)?.into_iter().map(view).collect())).await
}

/// The sizes the system doesn't keep, measured now: it can take a while.
#[tauri::command]
#[specta::specta]
pub async fn apps_sizes(app: AppHandle) -> Result<Vec<AppSizeView>, Coded> {
    blocking(move || {
        let (ids, folders): (Vec<_>, Vec<_>) = last_listed(&app)?
            .into_iter()
            .filter(|a| a.size.is_none())
            .filter_map(|a| Some((a.id, a.folder?)))
            .unzip();
        Ok(ids
            .into_iter()
            .zip(folder_sizes(&folders))
            .filter_map(|(id, bytes)| {
                Some(AppSizeView {
                    id,
                    bytes: number(bytes?),
                })
            })
            .collect())
    })
    .await
}

/// What starts with the computer, as far as the system shows it.
#[tauri::command]
#[specta::specta]
pub async fn apps_startup(app: AppHandle) -> Result<Vec<StartupView>, Coded> {
    blocking(move || {
        let items = startup_items(&home(&app)?).map_err(unavailable("startup"))?;
        Ok(items
            .into_iter()
            .map(
                |StartupItem {
                     id,
                     name,
                     enabled,
                     everyone,
                 }| StartupView {
                    id,
                    name,
                    enabled,
                    everyone,
                },
            )
            .collect())
    })
    .await
}

/// Shows an app in the file manager. The path comes from the system's own list, by ID.
#[tauri::command]
#[specta::specta]
pub async fn apps_reveal(app: AppHandle, id: String) -> Result<(), Coded> {
    blocking(move || {
        let folder = last_listed(&app)?
            .into_iter()
            .find(|a| a.id == id)
            .and_then(|a| a.folder)
            .ok_or_else(|| Coded::new("app_not_found"))?;
        // Without the error: its text can hold the path.
        tauri_plugin_opener::reveal_item_in_dir(folder).map_err(|_| {
            tracing::warn!("couldn't show an app");
            Coded::new("open_failed")
        })
    })
    .await
}

/// The heaviest by memory, then the ones that are only heavy on the processor.
fn activity_view(now: Activity) -> ActivityView {
    const SHOWN: usize = 12;
    let mut by_cpu: Vec<_> = now.apps.iter().skip(SHOWN).collect();
    by_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    let busy = by_cpu.into_iter().take(SHOWN).filter(|a| a.cpu >= 1.0);
    let apps = now.apps.iter().take(SHOWN).chain(busy);
    ActivityView {
        apps: apps
            .map(|a| AppUseView {
                name: a.name.clone(),
                memory: number(a.memory),
                cpu: f64::from(a.cpu),
                processes: a.processes,
                closable: a.closable,
            })
            .collect(),
        memory_total: number(now.memory_total),
        memory_used: number(now.memory_used),
        cpu: f64::from(now.cpu),
    }
}

/// The running apps, between two looks.
#[derive(Default)]
pub struct Running(Mutex<ActivityMonitor>);

/// Which apps use the most memory and processor time now. Asked only while the screen is open.
#[tauri::command]
#[specta::specta]
pub async fn apps_activity(app: AppHandle) -> Result<ActivityView, Coded> {
    blocking(move || {
        let running = app.state::<Running>();
        let mut monitor = running
            .0
            .lock()
            .map_err(|_| Coded::new("apps_unavailable"))?;
        monitor
            .look()
            .map(activity_view)
            .map_err(unavailable("running apps"))
    })
    .await
}

/// Closes the app `name` of `apps_activity`; whether it is gone. Without `force` it is asked, and
/// can stay open to ask about unsaved work. The platform refuses what isn't the user's to close.
#[tauri::command]
#[specta::specta]
pub async fn apps_close(name: String, force: bool) -> Result<bool, Coded> {
    blocking(move || {
        close_app(&name, force).map_err(|e| {
            tracing::warn!(error = %e, "didn't close an app");
            Coded::new("app_close_refused")
        })
    })
    .await
}

/// The system screens this OS has: the UI hides the buttons of the others.
#[tauri::command]
#[specta::specta]
pub async fn apps_open_settings(app: AppHandle, pane: AppsPane) -> Result<(), Coded> {
    let url = pane_url(pane, std::env::consts::OS)
        .ok_or_else(|| Coded::new("permissions_pane_unsupported"))?;
    app.opener().open_url(url, None::<&str>).map_err(|e| {
        tracing::warn!(error = %e, "couldn't open the OS settings");
        Coded::new("permissions_open_failed")
    })
}

#[cfg(test)]
mod tests {
    use kipple_core::time::Timestamp;

    use super::*;

    #[test]
    fn an_app_without_a_known_size_is_measured_from_its_folder() {
        let app = |size, folder: Option<&str>| {
            view(AppDetails {
                id: "x".into(),
                name: "X".into(),
                version: None,
                folder: folder.map(Into::into),
                size,
                last_used: Some(Timestamp(5_000_000_000)),
            })
        };
        assert!(app(None, Some("/x")).measurable);
        assert!(!app(Some(7), Some("/x")).measurable);
        let bare = app(None, None);
        assert!(!bare.measurable && !bare.can_reveal);
        assert_eq!(bare.last_used, Some(5_000.0));
    }

    #[test]
    fn a_small_app_that_keeps_the_processor_busy_is_shown_too() {
        let mut apps: Vec<_> = (0..20)
            .map(|n| kipple_platform::AppUse {
                name: format!("app{n}"),
                memory: 100 - n,
                cpu: 0.1,
                processes: 1,
                closable: true,
            })
            .collect();
        apps[17].cpu = 40.0;
        let view = activity_view(kipple_platform::Activity {
            memory_total: 1,
            memory_used: 1,
            cpu: 41.0,
            apps,
        });
        assert_eq!(view.apps.len(), 13);
        assert_eq!(view.apps[12].name, "app17");
    }

    #[test]
    fn each_os_opens_only_the_screens_it_has() {
        use AppsPane::*;
        assert!(pane_url(Startup, "macos").is_some() && pane_url(Installed, "macos").is_none());
        assert!(pane_url(Startup, "windows").is_some() && pane_url(Installed, "windows").is_some());
        assert!(pane_url(Activity, "macos").is_some() && pane_url(Activity, "linux").is_none());
        assert!(pane_url(Startup, "linux").is_none() && pane_url(Installed, "linux").is_none());
    }
}
