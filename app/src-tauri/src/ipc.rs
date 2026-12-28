// SPDX-License-Identifier: GPL-3.0-or-later
//! Typed IPC: every command the UI can call, exported to TypeScript by tauri-specta.
//! The backend never sends display text, only codes + parameters (ADR-0004).

use std::collections::BTreeMap;

use serde::Serialize;
use specta::Type;

/// Something the UI should show, as a stable code plus parameters. The frontend turns it into
/// a translated sentence (`locales/{en,nl}`); the backend never formats text itself.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct Coded {
    pub code: String,
    pub params: BTreeMap<String, Param>,
}

impl Coded {
    pub fn new(code: &str) -> Self {
        Self {
            code: code.to_string(),
            params: BTreeMap::new(),
        }
    }
}

/// A parameter of a [`Coded`] message. Numbers are `f64` because specta refuses 64-bit
/// integers (no BigInt over IPC); serde sends NaN/±Infinity as `null`, which is why the
/// TypeScript type includes `null`. Only pass finite numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(untagged)]
pub enum Param {
    Text(String),
    Number(f64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct AppInfo {
    pub version: String,
    /// `macos`, `windows` or `linux`.
    pub os: String,
}

fn app_info_for(version: &str) -> AppInfo {
    AppInfo {
        version: version.to_string(),
        os: std::env::consts::OS.to_string(),
    }
}

#[tauri::command]
#[specta::specta]
pub fn app_info(app: tauri::AppHandle) -> AppInfo {
    app_info_for(&app.package_info().version.to_string())
}

/// The command list, shared by the invoke handler and the TypeScript export. Keep it in sync
/// with `command_names.rs` (a test checks it).
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .commands(tauri_specta::collect_commands![
            app_info,
            crate::prefs::get_locale,
            crate::prefs::settings_get,
            crate::prefs::settings_set,
            crate::prefs::config_export,
            crate::prefs::config_import,
            crate::own_data::data_remove_all,
            crate::diagnostics::diagnostics_export,
            crate::appearance::get_appearance,
            crate::appearance::set_theme_preference,
            crate::locations::locations_list,
            crate::locations::locations_defaults,
            crate::locations::locations_add_default,
            crate::locations::locations_add_via_dialog,
            crate::locations::locations_remove,
            crate::locations::locations_set_enabled,
            crate::scans::scan_start,
            crate::scans::scan_pause,
            crate::scans::scan_resume,
            crate::scans::scan_cancel,
            crate::scans::scan_status,
            crate::items::items_query,
            crate::items::items_search,
            crate::items::items_get,
            crate::items::items_cache_meta,
            crate::preview::preview_open,
            crate::preview::preview_thumbnail,
            crate::open::items_open,
            crate::open::items_reveal,
            crate::rename::rename_preview,
            crate::rename::plans_rename,
            crate::plans::plans_trash,
            crate::plans::plans_get,
            crate::plans::plans_discard,
            crate::plans::plans_apply,
            crate::rename_presets::rename_presets_list,
            crate::rename_presets::rename_presets_save,
            crate::rename_presets::rename_presets_delete,
            crate::plans::plans_retry,
            crate::plans::plans_move,
            crate::plans::destinations_pick,
            crate::plans::batches_skipped,
            crate::tidy::plans_tidy,
            crate::permissions::permissions_status,
            crate::permissions::permissions_open_settings,
            crate::stats::stats_summary,
            crate::stats::trash_usage,
            crate::stats::trash_open,
            crate::stats::scanned_totals,
            crate::storage::storage_level,
            crate::storage::storage_biggest,
            crate::storage::storage_disks,
            crate::space::space_overview,
            crate::containers::containers_look,
            crate::containers::containers_clean,
            crate::disk::space_disk,
            crate::disk::space_disk_reveal,
            crate::space::plans_caches,
            crate::outlook::space_outlook,
            crate::apps::apps_list,
            crate::apps::apps_sizes,
            crate::apps::apps_startup,
            crate::apps::apps_activity,
            crate::apps::apps_close,
            crate::apps::apps_reveal,
            crate::apps::apps_open_settings,
            crate::history::history_list,
            crate::history::history_entries,
            crate::history::history_undo,
            crate::history::recovery_list,
            crate::history::recovery_resume,
            crate::history::recovery_rollback,
            crate::cleanup::candidates_summary,
            crate::cleanup::candidates_query,
            crate::cleanup::duplicates_groups,
            crate::cleanup::duplicates_group,
            crate::cleanup::duplicates_keep,
            crate::cleanup::marks_set,
            crate::cleanup::marks_clear,
            crate::cleanup::marks_list,
            crate::cleanup::detectors_status,
            crate::cleanup::detectors_run,
        ])
        .events(tauri_specta::collect_events![
            crate::appearance::AppearanceChanged,
            crate::scans::ScanProgress,
            crate::items::IndexChanged,
            crate::locations::LocationOnlineChanged,
            crate::plans::BatchProgress,
            crate::analysis::DetectorsProgress,
            crate::analysis::DetectorsFinished,
            crate::tray::OverviewWanted
        ])
        .typ::<Coded>()
}

#[cfg(test)]
mod tests {
    use super::*;

    include!("command_names.rs");

    const BINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bindings/index.ts");
    const REGENERATE: &str = "KIPPLE_UPDATE_BINDINGS=1 cargo test -p kipple-app bindings";

    fn export(path: &std::path::Path) {
        let language = specta_typescript::Typescript::default().header(format!(
            "// SPDX-License-Identifier: GPL-3.0-or-later\n// Regenerate: {REGENERATE}\n"
        ));
        specta_builder()
            .export(language, path)
            .expect("export TypeScript bindings");
    }

    /// Exports into a fresh temporary folder (unique per call: tests run in parallel in one
    /// process) and returns the content; the folder is removed when `dir` drops.
    fn fresh_bindings() -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bindings.ts");
        export(&path);
        std::fs::read_to_string(&path).unwrap()
    }

    #[test]
    fn app_info_reports_version_and_os() {
        let info = app_info_for("1.2.3");
        assert_eq!(info.version, "1.2.3");
        assert!(
            ["macos", "windows", "linux"].contains(&info.os.as_str()),
            "{}",
            info.os
        );
    }

    #[test]
    fn coded_serializes_as_code_and_flat_params() {
        let coded = Coded {
            code: "installer_old".into(),
            params: BTreeMap::from([
                ("days".into(), Param::Number(214.0)),
                ("appInstalled".into(), Param::Bool(true)),
            ]),
        };
        assert_eq!(
            serde_json::to_value(&coded).unwrap(),
            serde_json::json!({ "code": "installer_old", "params": { "appInstalled": true, "days": 214.0 } })
        );
    }

    /// Fails when a command or type changed without regenerating the TypeScript bindings.
    #[test]
    fn bindings_are_up_to_date() {
        if std::env::var_os("KIPPLE_UPDATE_BINDINGS").is_some() {
            export(std::path::Path::new(BINDINGS));
            return;
        }
        let committed = std::fs::read_to_string(BINDINGS).unwrap_or_default();
        assert!(
            committed == fresh_bindings(),
            "app/src/bindings/index.ts is stale; run: {REGENERATE}"
        );
    }

    /// `collect_commands!` and command_names.rs (which build.rs turns into permissions) must list
    /// the same commands, or a command compiles but is rejected by the ACL at runtime.
    #[test]
    fn exported_commands_match_the_permission_manifest() {
        let bindings = fresh_bindings();
        let mut exported: Vec<&str> = bindings
            .split("__TAURI_INVOKE")
            .skip(2) // the import line, then one segment per command call
            .filter_map(|call| call.split("(\"").nth(1)?.split('"').next())
            .collect();
        exported.sort_unstable();
        let mut declared = COMMAND_NAMES.to_vec();
        declared.sort_unstable();
        assert_eq!(exported, declared);
    }
}
