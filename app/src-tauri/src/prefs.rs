// SPDX-License-Identifier: GPL-3.0-or-later
//! Settings (K-8.2): the preferences the Settings screen sets, and config export and import.
//! Theme has its own commands (`appearance.rs`); locations have theirs (`locations.rs`).
//!
//! The file dialogs are opened by Rust, and the files they pick never pass through the webview
//! (ADR-0007). An imported config can bring rules (v1); they are always stored disabled, so
//! importing a file never starts something the user didn't switch on.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;

use crate::ipc::Coded;
use crate::own_data::OwnDirs;
use crate::settings::{self, LanguagePreference, OnboardingStep, Settings, Thresholds};

/// The marker and schema number of an exported config file.
const CONFIG_KEY: &str = "kipple_config";
const CONFIG_VERSION: u64 = 1;
/// An imported file bigger than this isn't a Kipple config.
const MAX_CONFIG_BYTES: u64 = 1_000_000;

/// What the Settings screen shows.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SettingsView {
    pub language: LanguagePreference,
    pub launch_at_login: bool,
    pub update_check: bool,
    pub thresholds: Thresholds,
    /// Portable mode: no login entry and no update check (the app has no fixed place).
    pub portable: bool,
    /// The onboarding step to show; `done` once finished or skipped.
    pub onboarding: OnboardingStep,
}

/// What to change; missing fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Type)]
pub struct SettingsPatch {
    pub language: Option<LanguagePreference>,
    pub launch_at_login: Option<bool>,
    pub update_check: Option<bool>,
    pub thresholds: Option<Thresholds>,
    pub onboarding: Option<OnboardingStep>,
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct ImportReport {
    /// Rules that came with the file; all are stored disabled.
    pub rules: u32,
}

impl SettingsView {
    fn of(settings: &Settings, portable: bool) -> Self {
        Self {
            language: settings.language,
            launch_at_login: settings.launch_at_login && !portable,
            update_check: settings.update_check && !portable,
            thresholds: settings.thresholds,
            portable,
            onboarding: settings.onboarding,
        }
    }
}

/// Applies `patch`. Portable mode can't turn on the login entry or the update check.
fn apply(settings: &mut Settings, patch: &SettingsPatch, portable: bool) -> Result<(), Coded> {
    if portable && (patch.launch_at_login == Some(true) || patch.update_check == Some(true)) {
        return Err(Coded::new("settings_not_in_portable_mode"));
    }
    if let Some(language) = patch.language {
        settings.language = language;
    }
    if let Some(on) = patch.launch_at_login {
        settings.launch_at_login = on;
    }
    if let Some(on) = patch.update_check {
        settings.update_check = on;
    }
    if let Some(thresholds) = patch.thresholds {
        settings.thresholds = thresholds.clamped();
    }
    if let Some(step) = patch.onboarding {
        settings.onboarding = step;
    }
    Ok(())
}

/// The config file's content: what moves between computers (not the login entry, which belongs
/// to this one).
fn export_config(settings: &Settings) -> String {
    let mut out = Map::new();
    out.insert(CONFIG_KEY.into(), CONFIG_VERSION.into());
    out.insert("language".into(), json(&settings.language));
    out.insert("theme".into(), json(&settings.theme));
    out.insert("update_check".into(), settings.update_check.into());
    out.insert("thresholds".into(), json(&settings.thresholds));
    if let Some(rules) = settings.other().get("rules") {
        out.insert("rules".into(), rules.clone());
    }
    serde_json::to_string_pretty(&out).unwrap_or_default() + "\n"
}

fn json(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

/// Takes a config file into `settings`. Anything wrong with a single value keeps the current
/// one; a file that isn't a Kipple config changes nothing. Every imported rule is disabled.
fn import_config(
    settings: &mut Settings,
    text: &str,
    portable: bool,
) -> Result<ImportReport, Coded> {
    let invalid = || Coded::new("config_invalid");
    let Value::Object(file) = serde_json::from_str(text).map_err(|_| invalid())? else {
        return Err(invalid());
    };
    if file.get(CONFIG_KEY).and_then(Value::as_u64).is_none() {
        return Err(invalid());
    }
    // The same lenient reading as settings.json: through Settings itself.
    let picked: Settings = serde_json::from_value(Value::Object(
        ["language", "theme", "thresholds", "update_check"]
            .iter()
            .filter_map(|key| Some((key.to_string(), file.get(*key)?.clone())))
            .collect(),
    ))
    .map_err(|_| invalid())?;
    let has = |key: &str| file.contains_key(key);
    if has("language") {
        settings.language = picked.language;
    }
    if has("theme") {
        settings.theme = picked.theme;
    }
    if has("thresholds") {
        settings.thresholds = picked.thresholds;
    }
    if has("update_check") {
        settings.update_check = picked.update_check && !portable;
    }
    let mut rules = 0;
    if let Some(Value::Array(imported)) = file.get("rules") {
        let disabled: Vec<Value> = imported
            .iter()
            .filter_map(|rule| {
                let mut rule = rule.as_object()?.clone();
                rule.insert("enabled".into(), false.into());
                Some(Value::Object(rule))
            })
            .collect();
        rules = u32::try_from(disabled.len()).unwrap_or(u32::MAX);
        settings
            .other_mut()
            .insert("rules".into(), Value::Array(disabled));
    }
    Ok(ImportReport { rules })
}

fn dirs(app: &AppHandle) -> Result<OwnDirs, Coded> {
    OwnDirs::from_app(app).ok_or_else(|| Coded::new("settings_unavailable"))
}

fn view(app: &AppHandle) -> Result<SettingsView, Coded> {
    let dirs = dirs(app)?;
    Ok(SettingsView::of(
        &settings::load(&dirs.settings_file()),
        dirs.portable,
    ))
}

#[tauri::command]
#[specta::specta]
pub fn settings_get(app: AppHandle) -> Result<SettingsView, Coded> {
    view(&app)
}

#[tauri::command]
#[specta::specta]
pub fn settings_set(app: AppHandle, patch: SettingsPatch) -> Result<SettingsView, Coded> {
    let dirs = dirs(&app)?;
    // Refused early, before the login entry is touched.
    apply(&mut Settings::default(), &patch, dirs.portable)?;
    if let Some(on) = patch.launch_at_login {
        let autostart = app.autolaunch();
        let result = if on {
            autostart.enable()
        } else {
            autostart.disable()
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, "couldn't change the login entry");
            return Err(Coded::new("settings_autostart_failed"));
        }
    }
    let saved = settings::update(&dirs.settings_file(), |s| {
        let _ = apply(s, &patch, dirs.portable);
    })
    .map_err(|_| Coded::new("settings_save_failed"))?;
    Ok(SettingsView::of(&saved, dirs.portable))
}

/// The language to show: the user's choice, or the OS's.
#[tauri::command]
#[specta::specta]
pub fn get_locale(app: AppHandle) -> Option<String> {
    let chosen = dirs(&app)
        .ok()
        .and_then(|d| settings::load(&d.settings_file()).language.locale());
    chosen.map(str::to_owned).or_else(sys_locale::get_locale)
}

/// Saves the config to a file the user picks. `false` if they cancelled.
#[tauri::command]
#[specta::specta]
pub async fn config_export(app: AppHandle) -> Result<bool, Coded> {
    let dirs = dirs(&app)?;
    let text = export_config(&settings::load(&dirs.settings_file()));
    let picker = app.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = picker
            .dialog()
            .file()
            .add_filter("JSON", &["json"])
            .set_file_name("kipple-config.json");
        if let Some(window) = picker.get_webview_window(crate::MAIN_WINDOW) {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_save_file()
    })
    .await
    .map_err(|_| Coded::new("config_dialog_failed"))?;
    let Some(path) = chosen.and_then(|p| p.into_path().ok()) else {
        return Ok(false);
    };
    crate::own_files::write_atomic(&path, text.as_bytes(), crate::own_files::Access::Normal)
        .map_err(|_| Coded::new("config_write_failed"))?;
    Ok(true)
}

/// Reads a config from a file the user picks. `None` if they cancelled.
#[tauri::command]
#[specta::specta]
pub async fn config_import(app: AppHandle) -> Result<Option<ImportReport>, Coded> {
    let dirs = dirs(&app)?;
    let picker = app.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = picker.dialog().file().add_filter("JSON", &["json"]);
        if let Some(window) = picker.get_webview_window(crate::MAIN_WINDOW) {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_pick_file()
    })
    .await
    .map_err(|_| Coded::new("config_dialog_failed"))?;
    let Some(path) = chosen.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let too_big = std::fs::metadata(&path).map_or(true, |m| m.len() > MAX_CONFIG_BYTES);
    let text = if too_big {
        None
    } else {
        std::fs::read_to_string(&path).ok()
    };
    let text = text.ok_or_else(|| Coded::new("config_invalid"))?;
    let mut report = None;
    let mut failure = None;
    settings::update(&dirs.settings_file(), |s| {
        match import_config(s, &text, dirs.portable) {
            Ok(r) => report = Some(r),
            Err(e) => failure = Some(e),
        }
    })
    .map_err(|_| Coded::new("settings_save_failed"))?;
    failure.map_or(Ok(report), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ThemePreference;

    fn rules_file(extra: &str) -> String {
        format!(
            r#"{{ "kipple_config": 1, "language": "nl", "theme": "dark",
                 "thresholds": {{ "installer_age_days": 90 }},
                 "rules": [ {{ "id": "a", "enabled": true }}, {{ "id": "b" }}, 7 ] {extra} }}"#
        )
    }

    #[test]
    fn imported_rules_are_disabled_whatever_the_file_says() {
        let mut s = Settings::default();
        let report = import_config(&mut s, &rules_file(""), false).unwrap();
        assert_eq!(report.rules, 2, "the entry that isn't a rule is dropped");
        let rules = s.other().get("rules").unwrap().as_array().unwrap();
        assert!(rules.iter().all(|r| r["enabled"] == false));
        assert_eq!(rules[0]["id"], "a");
    }

    #[test]
    fn an_import_sets_what_the_file_has_and_keeps_the_rest() {
        let mut s = Settings::default();
        s.thresholds.stale_months = 6;
        import_config(&mut s, &rules_file(""), false).unwrap();
        assert_eq!(s.language, LanguagePreference::Nl);
        assert_eq!(s.theme, ThemePreference::Dark);
        assert_eq!(s.thresholds.installer_age_days, 90);
        assert_eq!(
            s.thresholds.stale_months, 12,
            "a threshold the file lacks is the default"
        );
        assert!(!s.launch_at_login, "the login entry never travels");
    }

    #[test]
    fn a_file_that_is_not_a_kipple_config_changes_nothing() {
        for text in ["not json", "[1]", r#"{"language":"nl"}"#] {
            let mut s = Settings::default();
            assert_eq!(
                import_config(&mut s, text, false).unwrap_err().code,
                "config_invalid"
            );
            assert_eq!(s, Settings::default());
        }
    }

    #[test]
    fn export_then_import_gives_the_same_settings() {
        let mut a = Settings::default();
        a.language = LanguagePreference::En;
        a.thresholds.large_file_mb = 250;
        a.update_check = true;
        a.launch_at_login = true;
        let mut b = Settings::default();
        import_config(&mut b, &export_config(&a), false).unwrap();
        assert_eq!(b.language, a.language);
        assert_eq!(b.thresholds, a.thresholds);
        assert!(b.update_check);
        assert!(!b.launch_at_login);
    }

    #[test]
    fn portable_mode_never_gets_the_update_check_or_the_login_entry() {
        let mut s = Settings::default();
        import_config(&mut s, r#"{"kipple_config":1,"update_check":true}"#, true).unwrap();
        assert!(!s.update_check);
        let on = SettingsPatch {
            update_check: Some(true),
            ..Default::default()
        };
        assert_eq!(
            apply(&mut s, &on, true).unwrap_err().code,
            "settings_not_in_portable_mode"
        );
        let login = SettingsPatch {
            launch_at_login: Some(true),
            ..Default::default()
        };
        assert!(apply(&mut s, &login, true).is_err());
        assert!(apply(&mut s, &on, false).is_ok());
        assert!(s.update_check);
        // A stored "on" is shown as off in portable mode.
        assert!(!SettingsView::of(&s, true).update_check);
    }

    #[test]
    fn a_patch_moves_onboarding_and_a_config_never_carries_it() {
        let mut s = Settings::default();
        let patch = SettingsPatch {
            onboarding: Some(OnboardingStep::Permissions),
            ..Default::default()
        };
        apply(&mut s, &patch, true).unwrap();
        assert_eq!(
            SettingsView::of(&s, true).onboarding,
            OnboardingStep::Permissions
        );
        let exported = export_config(&s);
        assert!(!exported.contains("onboarding"), "{exported}");
        let mut other = Settings::default();
        import_config(
            &mut other,
            r#"{"kipple_config":1,"onboarding":"done"}"#,
            false,
        )
        .unwrap();
        assert_eq!(other.onboarding, OnboardingStep::Welcome);
    }

    #[test]
    fn thresholds_in_a_patch_are_kept_in_range() {
        let mut s = Settings::default();
        let patch = SettingsPatch {
            thresholds: Some(Thresholds {
                stale_months: 0,
                installer_age_days: u32::MAX,
                ..Thresholds::default()
            }),
            ..Default::default()
        };
        apply(&mut s, &patch, false).unwrap();
        assert_eq!(s.thresholds.stale_months, 1);
        assert_eq!(s.thresholds.installer_age_days, 100_000);
    }
}
