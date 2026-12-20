// SPDX-License-Identifier: GPL-3.0-or-later
//! Rename presets (K-6.4): `<app config dir>/config/rename-presets.json`, portable and
//! hand-editable (ADR-0003). A preset is a name and a list of steps, nothing about files. The
//! file is versioned; an entry this version can't read is kept as it is (a newer Kipple wrote
//! it), and a file that isn't JSON is set aside, never overwritten. "Holiday photos" ships in the
//! code as a built-in example: it can be used and copied but not changed or deleted.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use kipple_core::rename::{MAX_STEPS, Step, check_steps};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::own_files::{Access, set_aside, write_atomic};
use crate::rename::StepView;

const VERSION: u32 = 1;
/// The longest preset name, in characters.
const MAX_NAME_CHARS: usize = 64;
/// The most presets a user can keep.
const MAX_PRESETS: usize = 200;
/// The largest presets file read: a bigger one is not one Kipple wrote, and is set aside.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// The built-in presets: stable IDs the UI turns into words (`rename.preset.<id>`).
const BUILT_IN: &[&str] = &["holiday_photos"];

#[derive(Debug, Serialize, Deserialize)]
struct File {
    version: u32,
    presets: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    name: String,
    steps: Vec<StepView>,
}

/// A preset as the UI lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct PresetView {
    /// Built-in: a stable ID (shown through a locale string). Yours: the name.
    pub id: String,
    pub builtin: bool,
    /// `None` for a built-in one.
    pub name: Option<String>,
    pub steps: Vec<StepView>,
}

/// "Holiday photos": `IMG_4821.JPG` becomes `2026-10-20_Holiday_001.jpg` (the date the photo was
/// taken, a counter, a lower-case extension).
fn holiday_photos() -> Vec<StepView> {
    serde_json::from_value(json!([
        {"type": "replace", "find": "^.*$", "with": "Holiday", "regex": true, "match_case": true, "scope": "stem"},
        {"type": "date", "source": "exif_date", "format": "%Y-%m-%d", "position": "start", "separator": "_"},
        {"type": "sequence", "start": 1, "by": 1, "digits": 3, "position": "end", "separator": "_"},
        {"type": "case", "style": "lower", "scope": "extension"}
    ]))
    .expect("the built-in preset is valid")
}

fn built_in_views() -> Vec<PresetView> {
    vec![PresetView {
        id: BUILT_IN[0].into(),
        builtin: true,
        name: None,
        steps: holiday_photos(),
    }]
}

fn empty() -> File {
    File {
        version: VERSION,
        presets: Vec::new(),
    }
}

/// The stored file, its entries as raw JSON. A missing file means none; one that isn't a preset
/// file (not JSON, or over [`MAX_FILE_BYTES`]) is set aside.
fn load_raw(path: &Path) -> std::io::Result<File> {
    use std::io::Read;
    let mut text = String::new();
    match std::fs::File::open(path) {
        Ok(file) => file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
        Err(e) => return Err(e),
    };
    if text.len() as u64 > MAX_FILE_BYTES {
        tracing::warn!("rename presets file too large, set aside");
        set_aside(path);
        return Ok(empty());
    }
    match serde_json::from_str::<File>(&text) {
        Ok(file) => Ok(file),
        Err(e) => {
            tracing::warn!(error = %e, "unreadable rename presets file, set aside");
            set_aside(path);
            Ok(empty())
        }
    }
}

/// Writes `file` back with at least this version's number: a newer Kipple's stays.
fn save_raw(path: &Path, file: File) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&File {
        version: file.version.max(VERSION),
        presets: file.presets,
    })? + "\n";
    write_atomic(path, text.as_bytes(), Access::Normal)
}

/// An entry in the shape this version knows (its steps may still not run).
fn parse(raw: &Value) -> Option<Entry> {
    serde_json::from_value(raw.clone()).ok()
}

/// An entry this version can read and run; anything else (a newer step, a hand-edited bad regex)
/// isn't listed, but stays in the file.
fn usable(raw: &Value) -> Option<Entry> {
    let entry = parse(raw)?;
    let core: Vec<Step> = entry.steps.iter().cloned().map(Step::from).collect();
    let usable = !core.is_empty() && core.len() <= MAX_STEPS && check_steps(&core).is_empty();
    usable.then_some(entry)
}

fn io_failed(error: &std::io::Error) -> Coded {
    tracing::error!(error = %error, "rename presets file");
    Coded::new("rename_presets_failed")
}

pub struct Presets {
    path: PathBuf,
    /// One read-modify-write at a time.
    lock: Mutex<()>,
}

impl Presets {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    pub fn from_app(app: &AppHandle) -> tauri::Result<Self> {
        Ok(Self::new(
            app.path()
                .app_config_dir()?
                .join("config")
                .join("rename-presets.json"),
        ))
    }

    fn list(&self) -> Result<Vec<PresetView>, Coded> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = built_in_views();
        all.extend(
            load_raw(&self.path)
                .map_err(|e| io_failed(&e))?
                .presets
                .iter()
                .filter_map(usable)
                .take(MAX_PRESETS)
                .map(|entry| PresetView {
                    id: entry.name.clone(),
                    builtin: false,
                    name: Some(entry.name),
                    steps: entry.steps,
                }),
        );
        Ok(all)
    }

    /// Adds a preset, or replaces the one with the same name.
    fn save(&self, name: &str, steps: Vec<StepView>) -> Result<PresetView, Coded> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(Coded::new("rename_preset_bad_name"));
        }
        if BUILT_IN.contains(&name) {
            return Err(Coded::new("rename_preset_name_reserved"));
        }
        if steps.is_empty() || steps.len() > MAX_STEPS {
            return Err(Coded::new("rename_preset_bad_steps"));
        }
        let core: Vec<Step> = steps.iter().cloned().map(Step::from).collect();
        if !check_steps(&core).is_empty() {
            return Err(Coded::new("rename_preset_bad_steps"));
        }
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = load_raw(&self.path).map_err(|e| io_failed(&e))?;
        let raw = &mut file.presets;
        let entry = Entry {
            name: name.into(),
            steps,
        };
        let value =
            serde_json::to_value(&entry).map_err(|_| Coded::new("rename_presets_failed"))?;
        match raw
            .iter()
            .position(|v| parse(v).is_some_and(|e| e.name == name))
        {
            Some(at) => raw[at] = value,
            None if raw.len() >= MAX_PRESETS => return Err(Coded::new("rename_presets_full")),
            None => raw.push(value),
        }
        save_raw(&self.path, file).map_err(|e| io_failed(&e))?;
        Ok(PresetView {
            id: entry.name.clone(),
            builtin: false,
            name: Some(entry.name),
            steps: entry.steps,
        })
    }

    fn delete(&self, id: &str) -> Result<(), Coded> {
        if BUILT_IN.contains(&id) {
            return Err(Coded::new("rename_preset_builtin"));
        }
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = load_raw(&self.path).map_err(|e| io_failed(&e))?;
        let before = file.presets.len();
        file.presets
            .retain(|v| !parse(v).is_some_and(|e| e.name == id));
        if file.presets.len() == before {
            return Err(Coded::new("rename_preset_not_found"));
        }
        save_raw(&self.path, file).map_err(|e| io_failed(&e))
    }
}

/// Runs `work` on a blocking thread: it reads and writes the file under a lock, which must not
/// hold up the async runtime.
async fn off_runtime<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Presets) -> Result<T, Coded> + Send + 'static,
) -> Result<T, Coded> {
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<Presets>()))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "rename presets task failed");
            Coded::new("rename_presets_failed")
        })?
}

/// The built-in presets, then the user's, in the order they were saved.
#[tauri::command]
#[specta::specta]
pub async fn rename_presets_list(app: AppHandle) -> Result<Vec<PresetView>, Coded> {
    off_runtime(app, Presets::list).await
}

/// Saves `steps` under `name` (replacing a preset of that name).
#[tauri::command]
#[specta::specta]
pub async fn rename_presets_save(
    app: AppHandle,
    name: String,
    steps: Vec<StepView>,
) -> Result<PresetView, Coded> {
    off_runtime(app, move |presets| presets.save(&name, steps)).await
}

#[tauri::command]
#[specta::specta]
pub async fn rename_presets_delete(app: AppHandle, id: String) -> Result<(), Coded> {
    off_runtime(app, move |presets| presets.delete(&id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presets() -> (tempfile::TempDir, Presets) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/rename-presets.json");
        (dir, Presets::new(path))
    }

    fn steps() -> Vec<StepView> {
        serde_json::from_str(r#"[{"type":"prefix","text":"x_"}]"#).unwrap()
    }

    #[test]
    fn holiday_photos_ships_and_is_valid() {
        let (_dir, presets) = presets();
        let all = presets.list().unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].builtin && all[0].id == "holiday_photos" && all[0].name.is_none());
        let core: Vec<Step> = all[0].steps.iter().cloned().map(Step::from).collect();
        assert!(check_steps(&core).is_empty());
    }

    #[test]
    fn a_saved_preset_is_listed_replaced_and_deleted_with_a_versioned_file() {
        let (_dir, presets) = presets();
        presets.save("  Mine ", steps()).unwrap();
        presets
            .save(
                "Mine",
                serde_json::from_str(r#"[{"type":"trim"}]"#).unwrap(),
            )
            .unwrap();
        let all = presets.list().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].name.as_deref(), Some("Mine"));
        assert_eq!(
            all[1].steps,
            serde_json::from_str::<Vec<StepView>>(r#"[{"type":"trim"}]"#).unwrap()
        );
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&presets.path).unwrap()).unwrap();
        assert_eq!(file["version"], 1);
        assert_eq!(file["presets"][0]["steps"][0]["type"], "trim");
        presets.delete("Mine").unwrap();
        assert_eq!(presets.list().unwrap().len(), 1);
        assert_eq!(
            presets.delete("Mine").unwrap_err().code,
            "rename_preset_not_found"
        );
    }

    #[test]
    fn names_steps_and_the_built_in_are_checked() {
        let (_dir, presets) = presets();
        let code = |r: Result<PresetView, Coded>| r.unwrap_err().code;
        assert_eq!(code(presets.save("  ", steps())), "rename_preset_bad_name");
        assert_eq!(
            code(presets.save(&"n".repeat(65), steps())),
            "rename_preset_bad_name"
        );
        assert_eq!(
            code(presets.save("holiday_photos", steps())),
            "rename_preset_name_reserved"
        );
        assert_eq!(code(presets.save("a", vec![])), "rename_preset_bad_steps");
        let bad: Vec<StepView> =
            serde_json::from_str(r#"[{"type":"replace","find":"(","with":"","regex":true}]"#)
                .unwrap();
        assert_eq!(code(presets.save("a", bad)), "rename_preset_bad_steps");
        assert_eq!(
            presets.delete("holiday_photos").unwrap_err().code,
            "rename_preset_builtin"
        );
    }

    #[test]
    fn an_entry_from_a_newer_kipple_survives_a_save() {
        let (_dir, presets) = presets();
        #[allow(clippy::disallowed_methods)] // test fixture
        {
            std::fs::create_dir_all(presets.path.parent().unwrap()).unwrap();
            std::fs::write(
                &presets.path,
                r#"{"version":9,"presets":[{"name":"Future","steps":[{"type":"hologram"}]}]}"#,
            )
            .unwrap();
        }
        presets.save("Mine", steps()).unwrap();
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&presets.path).unwrap()).unwrap();
        assert_eq!(file["presets"][0]["name"], "Future");
        assert_eq!(file["presets"][1]["name"], "Mine");
        // Listing shows only what this version understands.
        assert_eq!(presets.list().unwrap().len(), 2);
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    fn write_file(presets: &Presets, text: &str) {
        std::fs::create_dir_all(presets.path.parent().unwrap()).unwrap();
        std::fs::write(&presets.path, text).unwrap();
    }

    #[test]
    fn a_newer_version_number_is_kept_on_save() {
        let (_dir, presets) = presets();
        write_file(&presets, r#"{"version":9,"presets":[]}"#);
        presets.save("Mine", steps()).unwrap();
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&presets.path).unwrap()).unwrap();
        assert_eq!(file["version"], 9);
    }

    #[test]
    fn a_hand_edited_file_lists_only_valid_entries_up_to_the_cap() {
        let (_dir, presets) = presets();
        let bad = json!({"name": "Bad", "steps": [{"type": "replace", "find": "(", "with": "", "regex": true}]});
        let good = |i: usize| json!({"name": format!("p{i}"), "steps": [{"type": "trim"}]});
        let mut entries = vec![bad];
        entries.extend((0..MAX_PRESETS + 5).map(good));
        write_file(
            &presets,
            &json!({"version": 1, "presets": entries}).to_string(),
        );
        let all = presets.list().unwrap();
        assert_eq!(all.len(), 1 + MAX_PRESETS);
        assert!(all.iter().all(|p| p.name.as_deref() != Some("Bad")));
    }

    #[test]
    fn a_file_over_a_mebibyte_is_set_aside() {
        let (_dir, presets) = presets();
        let padding = "x".repeat(MAX_FILE_BYTES as usize);
        write_file(
            &presets,
            &json!({"version": 1, "presets": [], "pad": padding}).to_string(),
        );
        assert_eq!(presets.list().unwrap().len(), 1);
        assert!(presets.path.with_extension("json.bad").exists());
    }

    #[test]
    fn a_file_that_is_not_json_is_set_aside() {
        let (_dir, presets) = presets();
        #[allow(clippy::disallowed_methods)] // test fixture
        {
            std::fs::create_dir_all(presets.path.parent().unwrap()).unwrap();
            std::fs::write(&presets.path, "{ nope").unwrap();
        }
        assert_eq!(presets.list().unwrap().len(), 1);
        assert!(presets.path.with_extension("json.bad").exists());
    }
}
