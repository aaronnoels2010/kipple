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
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt as _;

use crate::ipc::Coded;
use crate::own_data::OwnDirs;
use crate::pick::{Pick, PickError, pick};
use crate::settings::{
    self, KeepRulePreference, LanguagePreference, OnboardingStep, Settings, Thresholds,
};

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
    /// Stay in the menu bar / tray when the window closes.
    pub keep_in_tray: bool,
    /// Say when there is much to clean up, or the disk gets full.
    pub keep_clean: bool,
    pub clean_limit_gb: u32,
    pub update_check: bool,
    pub thresholds: Thresholds,
    pub keep_rule: KeepRulePreference,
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
    pub keep_in_tray: Option<bool>,
    pub keep_clean: Option<bool>,
    pub clean_limit_gb: Option<u32>,
    pub update_check: Option<bool>,
    pub thresholds: Option<Thresholds>,
    pub onboarding: Option<OnboardingStep>,
    pub keep_rule: Option<KeepRulePreference>,
}

impl SettingsPatch {
    /// Changes what the detectors find: they run again.
    fn changes_detectors(&self) -> bool {
        self.thresholds.is_some() || self.keep_rule.is_some()
    }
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
            keep_in_tray: settings.keep_in_tray,
            keep_clean: settings.keep_clean,
            clean_limit_gb: settings.clean_limit(),
            update_check: settings.update_check && !portable,
            thresholds: settings.thresholds,
            keep_rule: settings.keep_rule,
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
    if let Some(on) = patch.keep_in_tray {
        settings.keep_in_tray = on;
    }
    if let Some(on) = patch.keep_clean {
        settings.keep_clean = on;
    }
    if let Some(limit) = patch.clean_limit_gb {
        settings.clean_limit_gb = limit.clamp(1, 1000);
    }
    if let Some(on) = patch.update_check {
        settings.update_check = on;
    }
    if let Some(thresholds) = patch.thresholds {
        settings.thresholds = thresholds;
    }
    if let Some(step) = patch.onboarding {
        settings.onboarding = step;
    }
    if let Some(rule) = patch.keep_rule {
        settings.keep_rule = rule;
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
    out.insert("keep_rule".into(), json(&settings.keep_rule));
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
    // A value that isn't valid is skipped: the current setting stays.
    fn valid<T: serde::de::DeserializeOwned>(file: &Map<String, Value>, key: &str) -> Option<T> {
        serde_json::from_value(file.get(key)?.clone()).ok()
    }
    if let Some(language) = valid(&file, "language") {
        settings.language = language;
    }
    if let Some(theme) = valid(&file, "theme") {
        settings.theme = theme;
    }
    if let Some(on) = valid::<bool>(&file, "update_check") {
        settings.update_check = on && !portable;
    }
    if let Some(given) = file.get("thresholds") {
        settings.thresholds = settings.thresholds.merged(given);
    }
    if let Some(rule) = valid(&file, "keep_rule") {
        settings.keep_rule = rule;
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
pub async fn settings_get(app: AppHandle) -> Result<SettingsView, Coded> {
    blocking(move || view(&app)).await
}

/// Saves the patch, then changes the login entry to match; if the OS refuses, the saved value
/// goes back, so the file never says something the OS doesn't do.
fn change_settings(
    path: &std::path::Path,
    patch: &SettingsPatch,
    portable: bool,
    set_login: impl FnOnce(bool) -> Result<(), String>,
) -> Result<Settings, Coded> {
    // Refused before anything is written.
    apply(&mut Settings::default(), patch, portable)?;
    let mut before = false;
    let saved = settings::update(path, |s| {
        before = s.launch_at_login;
        let _ = apply(s, patch, portable);
    })
    .map_err(|_| Coded::new("settings_save_failed"))?;
    let changed = patch.launch_at_login.filter(|on| *on != before);
    if let Some(Err(e)) = changed.map(set_login) {
        tracing::warn!(error = %e, "couldn't change the login entry");
        let _ = settings::update(path, |s| s.launch_at_login = before);
        return Err(Coded::new("settings_autostart_failed"));
    }
    Ok(saved)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_set(app: AppHandle, patch: SettingsPatch) -> Result<SettingsView, Coded> {
    let dirs = dirs(&app)?;
    blocking(move || {
        let autostart = app.autolaunch();
        let saved = change_settings(&dirs.settings_file(), &patch, dirs.portable, |on| {
            let result = if on {
                autostart.enable()
            } else {
                autostart.disable()
            };
            result.map_err(|e| e.to_string())
        })?;
        if let Some(on) = patch.keep_in_tray
            && !crate::tray::set(&app, on)
        {
            let _ = settings::update(&dirs.settings_file(), |s| {
                s.keep_in_tray = !on;
                // Asked for together: neither happened.
                s.keep_clean &= patch.keep_clean != Some(true);
            });
            return Err(Coded::new("settings_tray_failed"));
        }
        if patch.keep_clean == Some(true) {
            crate::keep_clean::started(&app, saved.clean_limit());
        }
        if patch.language.is_some() {
            crate::tray::refresh(&app);
        }
        if patch.changes_detectors() {
            rerun_detectors(&app);
        }
        Ok(SettingsView::of(&saved, dirs.portable))
    })
    .await
}

/// Runs the detectors again over every Location, with the saved settings.
fn rerun_detectors(app: &AppHandle) {
    use tauri::Manager as _;
    if let Some(scans) = app.try_state::<crate::scans::Scans>() {
        scans.analysis().request(None);
    }
}

/// The language to show: the user's choice, or the OS's.
#[tauri::command]
#[specta::specta]
pub async fn get_locale(app: AppHandle) -> Option<String> {
    blocking(move || Ok(locale_tag(&app))).await.ok().flatten()
}

/// The user's language, or the OS's.
pub(crate) fn locale_tag(app: &AppHandle) -> Option<String> {
    let chosen = dirs(app)
        .ok()
        .and_then(|d| settings::load(&d.settings_file()).language.locale());
    chosen.map(str::to_owned).or_else(sys_locale::get_locale)
}

/// Runs file and settings I/O off the async runtime's threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Coded> + Send + 'static,
) -> Result<T, Coded> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| Coded::new("settings_unavailable"))?
}

fn pick_error(e: PickError) -> Coded {
    match e {
        PickError::Failed | PickError::NotAPath => Coded::new("config_dialog_failed"),
    }
}

/// Saves the config to a file the user picks. `false` if they cancelled.
#[tauri::command]
#[specta::specta]
pub async fn config_export(app: AppHandle) -> Result<bool, Coded> {
    let dirs = dirs(&app)?;
    let save = Pick::Save {
        name: "kipple-config.json",
        extensions: &["json"],
    };
    let Some(path) = pick(&app, save).await.map_err(pick_error)? else {
        return Ok(false);
    };
    blocking(move || {
        let text = export_config(&settings::load(&dirs.settings_file()));
        crate::own_files::write_atomic(&path, text.as_bytes(), crate::own_files::Access::Normal)
            .map_err(|_| Coded::new("config_write_failed"))?;
        Ok(true)
    })
    .await
}

/// Reads a config from a file the user picks. `None` if they cancelled.
#[tauri::command]
#[specta::specta]
pub async fn config_import(app: AppHandle) -> Result<Option<ImportReport>, Coded> {
    let dirs = dirs(&app)?;
    let Some(path) = pick(&app, Pick::File(&["json"]))
        .await
        .map_err(pick_error)?
    else {
        return Ok(None);
    };
    blocking(move || {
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
        if report.is_some() {
            rerun_detectors(&app);
        }
        failure.map_or(Ok(report), Err)
    })
    .await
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
        s.thresholds.large_old_months = 6;
        import_config(&mut s, &rules_file(""), false).unwrap();
        assert_eq!(s.language, LanguagePreference::Nl);
        assert_eq!(s.theme, ThemePreference::Dark);
        assert_eq!(s.thresholds.installer_age_days, 90);
        assert_eq!(
            s.thresholds.large_old_months, 6,
            "a threshold the file lacks keeps its value"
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
        a.keep_rule = KeepRulePreference::ShortestPath;
        a.update_check = true;
        a.launch_at_login = true;
        let mut b = Settings::default();
        import_config(&mut b, &export_config(&a), false).unwrap();
        assert_eq!(b.language, a.language);
        assert_eq!(b.thresholds, a.thresholds);
        assert_eq!(b.keep_rule, KeepRulePreference::ShortestPath);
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
        let (_dir, path) = file();
        let patch = SettingsPatch {
            thresholds: Some(Thresholds {
                large_old_months: 0,
                installer_age_days: u32::MAX,
                ..Thresholds::default()
            }),
            ..Default::default()
        };
        let s = change_settings(&path, &patch, false, |_| Ok(())).unwrap();
        assert_eq!(s.thresholds.large_old_months, 1);
        assert_eq!(s.thresholds.installer_age_days, 100_000);
    }

    #[test]
    fn an_invalid_value_in_an_import_keeps_the_current_setting() {
        let mut s = Settings::default();
        s.language = LanguagePreference::Nl;
        s.theme = ThemePreference::Dark;
        s.thresholds.large_old_months = 6;
        import_config(
            &mut s,
            r#"{"kipple_config":1,"language":"klingon","theme":7,"thresholds":{"large_old_months":"many","large_file_mb":9}}"#,
            false,
        )
        .unwrap();
        assert_eq!(s.language, LanguagePreference::Nl);
        assert_eq!(s.theme, ThemePreference::Dark);
        assert_eq!(s.thresholds.large_old_months, 6);
        assert_eq!(s.thresholds.large_file_mb, 9);
    }

    fn file() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        (dir, path)
    }

    fn login(on: bool) -> SettingsPatch {
        SettingsPatch {
            launch_at_login: Some(on),
            ..Default::default()
        }
    }

    #[test]
    fn the_login_entry_changes_only_after_the_file_was_saved() {
        let (dir, path) = file();
        // A folder where the file should be: the save fails, so the OS is never asked.
        #[allow(clippy::disallowed_methods)] // test fixture
        std::fs::create_dir(&path).unwrap();
        let asked = std::cell::Cell::new(false);
        let err = change_settings(&path, &login(true), false, |_| {
            asked.set(true);
            Ok(())
        })
        .unwrap_err();
        assert_eq!(err.code, "settings_save_failed");
        assert!(!asked.get());
        drop(dir);
    }

    #[test]
    fn a_refused_login_entry_rolls_the_saved_value_back() {
        let (_dir, path) = file();
        let err =
            change_settings(&path, &login(true), false, |_| Err("denied".into())).unwrap_err();
        assert_eq!(err.code, "settings_autostart_failed");
        assert!(!settings::load(&path).launch_at_login);
        let ok = change_settings(&path, &login(true), false, |on| {
            assert!(on);
            Ok(())
        })
        .unwrap();
        assert!(ok.launch_at_login);
        assert!(settings::load(&path).launch_at_login);
    }

    #[test]
    fn the_login_entry_is_left_alone_when_the_value_did_not_change() {
        let (_dir, path) = file();
        change_settings(&path, &login(false), false, |_| panic!("not asked")).unwrap();
        let patch = SettingsPatch {
            language: Some(LanguagePreference::En),
            ..Default::default()
        };
        change_settings(&path, &patch, false, |_| panic!("not asked")).unwrap();
    }

    #[test]
    fn portable_mode_refuses_before_anything_is_saved() {
        let (_dir, path) = file();
        let err = change_settings(&path, &login(true), true, |_| Ok(())).unwrap_err();
        assert_eq!(err.code, "settings_not_in_portable_mode");
        assert!(!path.exists());
    }
}
