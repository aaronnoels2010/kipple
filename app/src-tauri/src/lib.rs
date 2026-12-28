// SPDX-License-Identifier: GPL-3.0-or-later
//! Kipple's Tauri shell: windows, plugins and wiring. Holds no business logic (ARCHITECTURE §2).
#![forbid(unsafe_code)]

mod analysis;
mod appearance;
mod apps;
mod cleanup;
mod containers;
mod diagnostics;
mod disk;
mod history;
mod ipc;
mod item_access;
mod items;
mod keep_clean;
mod locations;
mod locations_store;
mod logging;
mod navigation;
mod open;
mod outlook;
mod own_data;
mod own_files;
mod permissions;
mod pick;
mod plans;
mod portable;
mod prefs;
mod preview;
mod redact;
mod rename;
mod rename_presets;
mod scans;
mod settings;
mod space;
mod stats;
mod storage;
mod tidy;
mod tray;
// Debug builds on Windows: WebDriver's WebView2 arguments (K-8.7).
#[cfg(any(test, all(windows, debug_assertions)))]
mod webview_args;

use appearance::AppearanceState;
use navigation::{Decision, Platform};
use settings::ThemePreference;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;

const MAIN_WINDOW: &str = "main";
/// What the login entry starts Kipple with: with the tray icon on, no window then.
const BACKGROUND: &str = "--background";

pub fn run() {
    let mut context = tauri::generate_context!();
    let mode = portable::apply(&mut context);
    let ipc = ipc::specta_builder();
    let invoke_handler = ipc.invoke_handler();
    tauri::Builder::default()
        .invoke_handler(invoke_handler)
        // Must be registered first: a second launch focuses the running instance instead.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // It can come from another thread; a window is only made on the main one.
            let main = app.clone();
            let _ = app.run_on_main_thread(move || open_main_window(&main));
        }))
        // Its injected click handler would bypass `on_navigation` (and has no IPC permission
        // anyway), so every link goes through the guard below instead.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        // Rust opens the native folder dialog itself (ADR-0007); the webview gets no dialog
        // permission, so it can't open one, let alone pass a path.
        .plugin(tauri_plugin_dialog::init())
        // Only Rust sends messages (keep_clean.rs); the webview gets no permission for it.
        .plugin(tauri_plugin_notification::init())
        // The login entry is set from Rust (prefs.rs); the webview gets no autostart permission.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![BACKGROUND]),
        ))
        // The only custom scheme: per-item tokens, never paths (ADR-0007).
        .register_asynchronous_uri_scheme_protocol(preview::SCHEME, |ctx, request, responder| {
            preview::handle_scheme(ctx.app_handle(), request, responder);
        })
        .setup(move |app| {
            // First, so everything after it is logged. Without these folders, run unlogged.
            let paths = app.path();
            if let (Ok(logs), Ok(data)) = (paths.app_log_dir(), paths.app_data_dir()) {
                logging::init(&logs, &data.join("redaction.key"));
            }
            tracing::info!(
                version = %app.package_info().version,
                os = std::env::consts::OS,
                "Kipple started"
            );
            match &mode {
                portable::Mode::Installed => {}
                portable::Mode::Portable => tracing::info!("portable mode: data in KippleData"),
                portable::Mode::Unwritable(error) => tracing::warn!(
                    error = %error,
                    "portable marker found but KippleData can't be created; using the user folders"
                ),
            }
            ipc.mount_events(app);
            let settings_path = app
                .path()
                .app_config_dir()?
                .join("config")
                .join("settings.json");
            let prefs = settings::load(&settings_path);
            app.manage(AppearanceState::load(settings_path));
            // macOS: no read anywhere in Kipple can download an online-only file. Windows: cloud
            // files show up as such (readers check `is_placeholder` before reading).
            if let Err(e) = kipple_platform::never_download_placeholders() {
                tracing::warn!(error = %e, "couldn't turn off cloud downloads");
            }
            let locations = locations::LocationsState::from_app(app.handle())?;
            app.manage(scans::Scans::from_app(app.handle(), &locations)?);
            app.manage(items::Browse::new(locations.index_path()));
            app.manage(open::OpenState::default());
            app.manage(space::Looks::new(&app.path().app_data_dir()?));
            app.manage(disk::DiskState::new(&app.path().app_data_dir()?));
            app.manage(containers::ContainersState::default());
            app.manage(apps::Apps::default());
            app.manage(apps::Running::default());
            let plans = plans::PlansState::from_app(app.handle(), &locations)?;
            // Before the first apply: batches a crash cut short become `interrupted` (K-4.7).
            if let Err(e) = plans.reconcile(&kipple_platform::NativeDirectories) {
                tracing::warn!(code = %e.code, "couldn't check for interrupted batches");
            }
            app.manage(plans);
            app.manage(rename_presets::Presets::from_app(app.handle())?);
            app.manage(locations);
            app.manage(preview::PreviewState::from_app(app.handle())?);

            let in_tray = prefs.keep_in_tray && tray::show(app.handle());
            let background = in_tray
                && prefs.onboarding == settings::OnboardingStep::Done
                && std::env::args().any(|arg| arg == BACKGROUND);
            if background {
                show_in_dock(app.handle(), false);
            } else {
                create_main_window(app.handle())?;
            }
            // Online checks can be slow (a disconnected network share): after the window is up.
            let locations = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                locations::refresh_and_notify(&locations);
                // Rescans are quick (S4): bring the index up to date with what happened while
                // Kipple was closed.
                scans::start(&locations, None);
            });
            outlook::watch(app.handle());
            Ok(())
        })
        .build(context)
        .expect("Kipple failed to start")
        .run(|app, event| match event {
            // The last window closed (Quit has a code): stay in the tray.
            tauri::RunEvent::ExitRequested {
                api, code: None, ..
            } if tray::is_on(app) => {
                api.prevent_exit();
                show_in_dock(app, false);
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => open_main_window(app),
            tauri::RunEvent::Exit => {
                if let Some(scans) = app.try_state::<scans::Scans>() {
                    // Scans stop at the next folder; give them a moment to commit what they wrote.
                    scans.cancel(None);
                    scans.wait(std::time::Duration::from_secs(2));
                }
            }
            _ => {}
        });
}

/// Built in code (not in tauri.conf.json) so the navigation guard is always attached.
fn create_main_window(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<AppearanceState>();
    let theme = state.preference();
    let dev_url = tauri::is_dev()
        .then(|| app.config().build.dev_url.clone())
        .flatten();
    let (nav_app, popup_app) = (app.clone(), app.clone());
    let builder = WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::App("index.html".into()))
        .title("Kipple")
        .inner_size(1180.0, 740.0)
        .min_inner_size(960.0, 600.0)
        // Start in the saved theme: native chrome via `.theme`, the page via data-theme before
        // any app script runs (no flash). "System" is resolved by the page until the backend
        // reports the window's real theme.
        .theme(appearance::forced_theme(theme))
        .initialization_script(theme_bootstrap_script(theme))
        // Moves by drag & drop (K-7.1) use the page's own HTML5 drag events, which Windows only
        // delivers with Tauri's file-drop handler off. Kipple takes no files dropped from outside.
        .disable_drag_drop_handler()
        .on_navigation(move |url| {
            match navigation::decide(url, dev_url.as_ref(), Platform::current()) {
                Decision::Allow => true,
                Decision::OpenExternally => {
                    open_externally(&nav_app, url);
                    false
                }
                Decision::Block => false,
            }
        })
        // window.open / target="_blank": never a second webview (it would have no guard).
        .on_new_window(move |url, _features| {
            if navigation::decide(&url, None, Platform::current()) == Decision::OpenExternally {
                open_externally(&popup_app, &url);
            }
            NewWindowResponse::Deny
        });
    // tauri-driver (msedgedriver) needs its WebView2 arguments, which wry's own would override.
    #[cfg(all(windows, debug_assertions))]
    let builder = match webview_args::merged(std::env::var(webview_args::ENV).ok().as_deref()) {
        Some(args) => builder.additional_browser_args(&args),
        None => builder,
    };
    let window = builder.build()?;
    appearance::init(&window, &state);
    let (handle, observed) = (app.clone(), window.clone());
    window.on_window_event(move |event| {
        if let WindowEvent::ThemeChanged(_) = event {
            let state = handle.state::<AppearanceState>();
            appearance::on_window_theme_changed(&handle, &observed, &state);
        }
    });
    Ok(())
}

fn theme_bootstrap_script(theme: ThemePreference) -> String {
    match theme {
        ThemePreference::Light => "document.documentElement.dataset.theme = 'light';".into(),
        ThemePreference::Dark => "document.documentElement.dataset.theme = 'dark';".into(),
        ThemePreference::System => String::new(),
    }
}

fn open_externally(app: &AppHandle, url: &Url) {
    // Best effort: if no default browser/mail app is registered, the click simply does nothing.
    let _ = app.opener().open_url(url.as_str(), None::<&str>);
}

/// Brings the window to the front, or makes it again after Kipple was only in the tray. On the
/// main thread only.
fn open_main_window(app: &AppHandle) {
    if app.get_webview_window(MAIN_WINDOW).is_none() {
        show_in_dock(app, true);
        if let Err(e) = create_main_window(app) {
            tracing::error!(error = %e, "couldn't open the window");
        }
    }
    // A new window, too: opened from the tray it could be behind the app in front.
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// macOS: an app that is only in the menu bar has no icon in the Dock.
#[cfg_attr(not(target_os = "macos"), expect(unused_variables))]
fn show_in_dock(app: &AppHandle, shown: bool) {
    #[cfg(target_os = "macos")]
    {
        use tauri::ActivationPolicy::{Accessory, Regular};
        let _ = app.set_activation_policy(if shown { Regular } else { Accessory });
    }
}
