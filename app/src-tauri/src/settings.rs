// SPDX-License-Identifier: GPL-3.0-or-later
//! `<app config dir>/config/settings.json`: the user's preferences (ADR-0003, portable,
//! hand-editable config). Reading is lenient: a bad value falls back to its default without
//! losing the rest, keys from a newer Kipple are kept, and a file that isn't JSON is set aside as
//! `settings.json.bad` instead of being overwritten.

use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use specta::Type;

use crate::own_files::{Access, set_aside, write_atomic};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
}

/// The UI language: follow the OS, or a language Kipple ships.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePreference {
    #[default]
    System,
    En,
    Nl,
}

impl LanguagePreference {
    /// The locale this forces, if any.
    pub fn locale(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::En => Some("en"),
            Self::Nl => Some("nl"),
        }
    }
}

/// Where onboarding is (K-8.1): saved at every step, so a restart resumes there. Skipping
/// jumps to `done`; a file without the key starts at `welcome` (a first launch).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStep {
    #[default]
    Welcome,
    Locations,
    Permissions,
    Scan,
    QuickWins,
    Done,
}

/// Which copy of a set of duplicates is suggested to keep (K-5.8); the codes are
/// `kipple_core::detect::KeepRule`'s.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum KeepRulePreference {
    #[default]
    InDocuments,
    Oldest,
    ShortestPath,
}

impl KeepRulePreference {
    pub const fn rule(self) -> kipple_core::detect::KeepRule {
        use kipple_core::detect::KeepRule;
        match self {
            Self::InDocuments => KeepRule::InDocuments,
            Self::Oldest => KeepRule::Oldest,
            Self::ShortestPath => KeepRule::ShortestPath,
        }
    }
}

/// What counts as old or large for the cleanup detectors (FUNCTIONAL_PLAN §3). The detectors
/// read these ([`Thresholds::for_detectors`]); each value is kept within [`Thresholds::LIMITS`].
/// (A "stale" threshold comes back with the Stale status facet, which nothing computes yet; an
/// old `stale_months` key is ignored.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct Thresholds {
    /// An installer this many days old can go.
    pub installer_age_days: u32,
    /// A screenshot this many days old can go.
    pub screenshot_age_days: u32,
    /// "Large" starts at this many megabytes (decimal, like the sizes the UI shows).
    pub large_file_mb: u32,
    /// A large file not used for this many months is suggested.
    pub large_old_months: u32,
}

impl Default for Thresholds {
    fn default() -> Self {
        // The detectors' own defaults (`kipple_core::detect::Thresholds`).
        Self {
            installer_age_days: 30,
            screenshot_age_days: 30,
            large_file_mb: 500,
            large_old_months: 12,
        }
    }
}

impl Thresholds {
    /// The smallest and largest value any threshold may have.
    pub const LIMITS: (u32, u32) = (1, 100_000);

    /// The detectors' thresholds: these settings, and the detectors' own defaults for what
    /// Settings doesn't expose. A month is a twelfth of 365 days (12 months: 365 days);
    /// "large" is decimal megabytes.
    pub fn for_detectors(self) -> kipple_core::detect::Thresholds {
        let t = self.clamped();
        kipple_core::detect::Thresholds {
            installer_age_days: t.installer_age_days,
            screenshot_age_days: t.screenshot_age_days,
            large_bytes: u64::from(t.large_file_mb) * 1_000_000,
            large_age_days: u32::try_from(u64::from(t.large_old_months) * 365 / 12)
                .unwrap_or(u32::MAX),
            ..kipple_core::detect::Thresholds::default()
        }
    }

    /// Every value kept within [`Thresholds::LIMITS`].
    pub fn clamped(self) -> Self {
        let c = |n: u32| n.clamp(Self::LIMITS.0, Self::LIMITS.1);
        Self {
            installer_age_days: c(self.installer_age_days),
            screenshot_age_days: c(self.screenshot_age_days),
            large_file_mb: c(self.large_file_mb),
            large_old_months: c(self.large_old_months),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Highest schema version that wrote this file; never lowered (a newer Kipple may rely on it).
    #[serde(default)]
    version: u32,
    #[serde(default, deserialize_with = "lenient")]
    pub theme: ThemePreference,
    #[serde(default, deserialize_with = "lenient")]
    pub language: LanguagePreference,
    /// Start Kipple when the user logs in (the OS entry is set to match).
    #[serde(default, deserialize_with = "lenient")]
    pub launch_at_login: bool,
    /// Keep a menu bar / tray icon, and stay there when the window closes.
    #[serde(default, deserialize_with = "lenient")]
    pub keep_in_tray: bool,
    /// "Keep my disk clean": say when there is much to clean up or the disk gets full.
    #[serde(default, deserialize_with = "lenient")]
    pub keep_clean: bool,
    /// In GB; 0 is the default. Read it with [`Settings::clean_limit`].
    #[serde(default, deserialize_with = "lenient")]
    pub clean_limit_gb: u32,
    /// Check for a new version (v1 wires the updater; until then this is only stored). Off by
    /// default, and never on in portable mode.
    #[serde(default, deserialize_with = "lenient")]
    pub update_check: bool,
    #[serde(default, deserialize_with = "lenient_thresholds")]
    pub thresholds: Thresholds,
    /// This computer's onboarding progress (not part of an exported config).
    #[serde(default, deserialize_with = "lenient")]
    pub onboarding: OnboardingStep,
    #[serde(default, deserialize_with = "lenient")]
    pub keep_rule: KeepRulePreference,
    /// Keys this version doesn't know (e.g. written by a newer Kipple); preserved on save.
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Settings {
    /// From how many GB that can be cleaned up Kipple says so.
    pub fn clean_limit(&self) -> u32 {
        match self.clean_limit_gb {
            0 => 20,
            limit => limit.min(1000),
        }
    }
}

/// An invalid value becomes the default instead of failing the whole file.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
}

/// Thresholds with a bad value keep the others; out-of-range ones are clamped.
fn lenient_thresholds<'de, D: Deserializer<'de>>(d: D) -> Result<Thresholds, D::Error> {
    Ok(Thresholds::default().merged(&Value::deserialize(d)?))
}

impl Thresholds {
    /// These thresholds with every valid value in `given` (a JSON object) taken over, clamped.
    /// A missing or invalid value keeps the one here.
    pub fn merged(self, given: &Value) -> Self {
        let Some(given) = given.as_object() else {
            return self;
        };
        let Ok(Value::Object(mut merged)) = serde_json::to_value(self) else {
            return self;
        };
        for (key, value) in given {
            if value.is_u64() && merged.contains_key(key) {
                merged.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value::<Self>(Value::Object(merged)).map_or(self, Self::clamped)
    }
}

/// Missing or unreadable files give the defaults. A file that isn't a JSON object is renamed to
/// `settings.json.bad` so the next save can't destroy what the user wrote.
pub fn load(path: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&text) {
        Ok(settings) => settings,
        Err(_) => {
            set_aside(path);
            Settings::default()
        }
    }
}

/// Writes atomically, creating the config folder if needed.
pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    let mut settings = settings.clone();
    settings.version = settings.version.max(VERSION);
    let text = serde_json::to_string_pretty(&settings)? + "\n";
    write_atomic(path, text.as_bytes(), Access::Normal)
}

/// One settings change at a time, from any part of the app: each reads the file, changes its
/// own keys and saves, so none overwrites another's with a stale copy.
static UPDATING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Applies `change` to the saved settings and saves them; returns what was saved.
pub fn update(path: &Path, change: impl FnOnce(&mut Settings)) -> std::io::Result<Settings> {
    let _guard = UPDATING.lock().unwrap_or_else(|e| e.into_inner());
    let mut settings = load(path);
    change(&mut settings);
    settings.thresholds = settings.thresholds.clamped();
    save(path, &settings)?;
    Ok(settings)
}

impl Settings {
    /// What the detectors run with on `os`: these thresholds and keep rule.
    pub fn detect_config(&self, os: kipple_platform::Os) -> kipple_engine::detect::DetectConfig {
        kipple_engine::detect::DetectConfig {
            thresholds: self.thresholds.for_detectors(),
            keep_rule: self.keep_rule.rule(),
            ..kipple_engine::detect::DetectConfig::new(os)
        }
    }

    /// The keys and values Kipple doesn't know (from a newer version, or rules).
    pub fn other(&self) -> &Map<String, Value> {
        &self.other
    }

    pub fn other_mut(&mut self) -> &mut Map<String, Value> {
        &mut self.other
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_settings_map_onto_the_detector_thresholds() {
        let d = super::Thresholds {
            installer_age_days: 10,
            screenshot_age_days: 5,
            large_file_mb: 200,
            large_old_months: 6,
        }
        .for_detectors();
        assert_eq!(
            (
                d.installer_age_days,
                d.screenshot_age_days,
                d.large_bytes,
                d.large_age_days
            ),
            (10, 5, 200_000_000, 182)
        );
        assert_eq!(
            d.empty_age_days,
            kipple_core::detect::Thresholds::default().empty_age_days
        );
    }

    #[test]
    fn the_keep_rule_codes_are_the_cores() {
        for rule in [
            super::KeepRulePreference::InDocuments,
            super::KeepRulePreference::Oldest,
            super::KeepRulePreference::ShortestPath,
        ] {
            assert_eq!(
                serde_json::to_value(rule).unwrap(),
                rule.rule().code(),
                "{rule:?}"
            );
        }
        let s = super::Settings {
            keep_rule: super::KeepRulePreference::Oldest,
            ..Default::default()
        };
        let config = s.detect_config(kipple_platform::Os::Linux);
        assert_eq!(config.keep_rule, kipple_core::detect::KeepRule::Oldest);
        assert_eq!(
            config.thresholds,
            super::Thresholds::default().for_detectors()
        );
    }

    #[test]
    fn the_default_settings_are_the_detectors_defaults() {
        assert_eq!(
            super::Thresholds::default().for_detectors(),
            kipple_core::detect::Thresholds::default()
        );
    }

    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    fn write(path: &Path, content: &str) {
        std::fs::write(path, content).unwrap();
    }

    fn read_json(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn missing_file_gives_defaults() {
        let d = dir();
        assert_eq!(load(&d.path().join("settings.json")), Settings::default());
        assert_eq!(Settings::default().theme, ThemePreference::System);
    }

    #[test]
    fn save_then_load_round_trips_and_creates_the_folder() {
        let d = dir();
        let path = d.path().join("config/settings.json");
        let s = Settings {
            theme: ThemePreference::Dark,
            ..Default::default()
        };
        save(&path, &s).unwrap();
        assert_eq!(load(&path).theme, ThemePreference::Dark);
        let json = read_json(&path);
        assert_eq!(json["theme"], "dark");
        assert_eq!(json["version"], 1);
    }

    #[test]
    fn a_file_that_is_not_json_is_set_aside_not_overwritten() {
        let d = dir();
        let path = d.path().join("settings.json");
        write(&path, "{ not json");
        assert_eq!(load(&path), Settings::default());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.bad")).unwrap(),
            "{ not json"
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_non_object_json_file_is_set_aside_too() {
        let d = dir();
        let path = d.path().join("settings.json");
        write(&path, "[1, 2, 3]");
        assert_eq!(load(&path), Settings::default());
        assert!(path.with_extension("json.bad").exists());
    }

    #[test]
    fn an_unknown_value_falls_back_without_losing_other_keys() {
        let d = dir();
        let path = d.path().join("settings.json");
        write(
            &path,
            r#"{ "version": 1, "theme": "purple", "language": "nl" }"#,
        );
        let s = load(&path);
        assert_eq!(s.theme, ThemePreference::System);
        save(&path, &s).unwrap();
        assert_eq!(
            read_json(&path)["language"],
            "nl",
            "keys from other versions must survive a save"
        );
    }

    #[test]
    fn a_newer_version_is_never_downgraded() {
        let d = dir();
        let path = d.path().join("settings.json");
        write(
            &path,
            r#"{ "version": 7, "theme": "light", "futureThing": true }"#,
        );
        let s = load(&path);
        save(&path, &s).unwrap();
        let json = read_json(&path);
        assert_eq!(json["version"], 7);
        assert_eq!(json["futureThing"], true);
    }

    #[test]
    fn save_leaves_no_temporary_files() {
        let d = dir();
        let path = d.path().join("settings.json");
        save(&path, &Settings::default()).unwrap();
        let names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn the_new_preferences_have_safe_defaults_and_round_trip() {
        let d = dir();
        let path = d.path().join("settings.json");
        let s = load(&path);
        assert_eq!(s.language, LanguagePreference::System);
        assert!(!s.launch_at_login);
        assert!(!s.update_check);
        assert_eq!(s.thresholds, Thresholds::default());
        update(&path, |s| {
            s.language = LanguagePreference::Nl;
            s.launch_at_login = true;
            s.thresholds.screenshot_age_days = 7;
        })
        .unwrap();
        let again = load(&path);
        assert_eq!(again.language, LanguagePreference::Nl);
        assert!(again.launch_at_login);
        assert_eq!(again.thresholds.screenshot_age_days, 7);
        assert_eq!(again.thresholds.large_old_months, 12);
    }

    #[test]
    fn a_bad_threshold_keeps_the_others_and_ranges_are_enforced() {
        let d = dir();
        let path = d.path().join("settings.json");
        write(
            &path,
            r#"{ "thresholds": { "large_old_months": "many", "stale_months": 3, "installer_age_days": 90, "large_file_mb": 0 }, "language": "klingon" }"#,
        );
        let s = load(&path);
        assert_eq!(s.thresholds.large_old_months, 12);
        assert_eq!(s.thresholds.installer_age_days, 90);
        assert_eq!(s.thresholds.large_file_mb, 1, "clamped up from 0");
        assert_eq!(s.language, LanguagePreference::System);
    }

    #[test]
    fn onboarding_starts_at_welcome_and_its_step_is_kept() {
        let d = dir();
        let path = d.path().join("settings.json");
        assert_eq!(load(&path).onboarding, OnboardingStep::Welcome);
        update(&path, |s| s.onboarding = OnboardingStep::QuickWins).unwrap();
        assert_eq!(read_json(&path)["onboarding"], "quick_wins");
        assert_eq!(load(&path).onboarding, OnboardingStep::QuickWins);
        write(&path, r#"{ "onboarding": "somewhere", "theme": "dark" }"#);
        let s = load(&path);
        assert_eq!(
            (s.onboarding, s.theme),
            (OnboardingStep::Welcome, ThemePreference::Dark)
        );
    }

    #[test]
    fn updates_from_two_places_do_not_undo_each_other() {
        let d = dir();
        let path = d.path().join("settings.json");
        update(&path, |s| s.theme = ThemePreference::Dark).unwrap();
        update(&path, |s| s.update_check = true).unwrap();
        let s = load(&path);
        assert_eq!(s.theme, ThemePreference::Dark);
        assert!(s.update_check);
    }
}
