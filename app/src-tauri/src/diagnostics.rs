// SPDX-License-Identifier: GPL-3.0-or-later
//! Diagnostics export (K-8.3): a `.zip` the user can attach to a bug report, holding the logs,
//! the version and OS, the settings and what the Locations are. Nothing in it names a file, a
//! folder, a Location or the user unless they opt in to paths.
//!
//! The logs are scrubbed when they're written (`logging.rs`). This module redacts the rest the
//! same way, with the same salt, so a tag in the settings matches the same tag in the logs, and
//! also replaces the OS user name wherever it appears.

use std::io::Write;
use std::path::Path;

use serde_json::{Map, Value, json};
use tauri::AppHandle;
use zip::write::SimpleFileOptions;

use crate::ipc::Coded;
use crate::logging::{random_key, read_key};
use crate::own_data::OwnDirs;
use crate::redact::Redactor;
use crate::settings;

/// The most recent log files that go in, and the most of each (its end, where the news is).
const MAX_LOG_FILES: usize = 7;
const MAX_LOG_BYTES: usize = 2_000_000;

/// What a Location tells a developer.
pub struct LocationInfo {
    pub id: i64,
    /// `downloads`, `custom`, `external`…
    pub kind: String,
    pub enabled: bool,
    pub online: bool,
    pub path: String,
}

pub struct Report<'a> {
    pub version: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    pub portable: bool,
    /// The saved settings, as stored.
    pub settings: Value,
    pub locations: Vec<LocationInfo>,
    /// `(file name, content)`.
    pub logs: Vec<(String, String)>,
    /// The OS user name, to keep out of everything.
    pub user: &'a str,
}

/// Redacts text: path-like text becomes a tag, and the user name goes.
struct Scrubber<'a> {
    redactor: &'a Redactor,
    user: &'a str,
}

impl Scrubber<'_> {
    fn text(&self, text: &str) -> String {
        let scrubbed = self.redactor.scrub(text);
        replace_ignoring_case(&scrubbed, self.user, "<user>")
    }

    fn value(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.text(s)),
            Value::Array(a) => Value::Array(a.iter().map(|v| self.value(v)).collect()),
            // Keys too: a key can be a path.
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (self.text(k), self.value(v)))
                    .collect::<Map<_, _>>(),
            ),
            other => other.clone(),
        }
    }
}

/// `text` with every `needle` (any case) replaced. A needle under 3 characters would hit
/// ordinary words, so it's left alone.
fn replace_ignoring_case(text: &str, needle: &str, with: &str) -> String {
    if needle.chars().count() < 3 {
        return text.to_owned();
    }
    let (lower_text, lower_needle) = (text.to_lowercase(), needle.to_lowercase());
    // Lowercasing can change a text's length (rare scripts): then match exactly instead.
    if lower_text.len() != text.len() {
        return text.replace(needle, with);
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = lower_text[at..].find(&lower_needle) {
        out.push_str(&text[at..at + found]);
        out.push_str(with);
        at += found + lower_needle.len();
    }
    out.push_str(&text[at..]);
    out
}

/// The zip's bytes.
pub fn build(
    report: &Report,
    include_paths: bool,
    redactor: &Redactor,
) -> zip::result::ZipResult<Vec<u8>> {
    let scrub = Scrubber {
        redactor,
        user: report.user,
    };
    // With the opt-in, the settings and Locations go as they are; logs always keep their tags.
    let shown = |value: Value| {
        if include_paths {
            value
        } else {
            scrub.value(&value)
        }
    };
    let locations: Vec<Value> = report
        .locations
        .iter()
        .map(|l| {
            let mut entry =
                json!({ "id": l.id, "kind": l.kind, "enabled": l.enabled, "online": l.online });
            if include_paths {
                entry["path"] = l.path.clone().into();
            }
            entry
        })
        .collect();
    let info = json!({
        "version": report.version,
        "os": report.os,
        "arch": report.arch,
        "portable": report.portable,
        "paths_included": include_paths,
    });

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut add = |name: &str, content: &str| -> zip::result::ZipResult<()> {
        zip.start_file(name, options)?;
        zip.write_all(content.as_bytes())?;
        Ok(())
    };
    let pretty = |value: &Value| serde_json::to_string_pretty(value).unwrap_or_default() + "\n";
    add("info.json", &pretty(&info))?;
    add("settings.json", &pretty(&shown(report.settings.clone())))?;
    add("locations.json", &pretty(&Value::Array(locations)))?;
    for (name, content) in &report.logs {
        // File names are Kipple's own (`kipple.2026-01-01.log`), but pass them through anyway.
        let name = format!("logs/{}", scrub.text(name).replace(['/', '\\'], "_"));
        add(&name, &scrub.text(content))?;
    }
    Ok(zip.finish()?.into_inner())
}

/// The newest log files, each cut to its last [`MAX_LOG_BYTES`] (only that much is read).
/// Links are skipped: a log folder entry that points elsewhere isn't a log.
fn read_logs(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .collect();
    // Daily files are named by date: the last names are the newest.
    files.sort_by_key(|e| e.file_name());
    files
        .iter()
        .rev()
        .take(MAX_LOG_FILES)
        .filter_map(|e| {
            let tail = read_tail(&e.path(), MAX_LOG_BYTES)?;
            Some((
                e.file_name().to_string_lossy().into_owned(),
                String::from_utf8_lossy(&tail).into_owned(),
            ))
        })
        .collect()
}

/// The last `max` bytes of a file.
fn read_tail(path: &Path, max: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max as u64)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(max as u64).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn user_name(home: &Path) -> String {
    home.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Writes the diagnostics zip to a place the user picks. `false` if they cancelled.
#[tauri::command]
#[specta::specta]
pub async fn diagnostics_export(app: AppHandle, include_paths: bool) -> Result<bool, Coded> {
    let dirs = OwnDirs::from_app(&app).ok_or_else(|| Coded::new("diagnostics_failed"))?;
    let locations: Vec<LocationInfo> =
        tauri::Manager::state::<crate::locations::LocationsState>(&app)
            .locations()
            .into_iter()
            .map(|l| LocationInfo {
                id: l.id.0,
                kind: l.kind.code().to_owned(),
                enabled: l.enabled,
                online: l.online,
                path: l.path.to_string_lossy().into_owned(),
            })
            .collect();
    let version = app.package_info().version.to_string();
    let save = crate::pick::Pick::Save {
        name: "kipple-diagnostics.zip",
        extensions: &["zip"],
    };
    let Some(target) = crate::pick::pick(&app, save)
        .await
        .map_err(|_| Coded::new("diagnostics_failed"))?
    else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let stored = settings::load(&dirs.settings_file());
        let report = Report {
            version: &version,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            portable: dirs.portable,
            settings: serde_json::to_value(&stored).unwrap_or_default(),
            locations,
            logs: read_logs(&dirs.logs),
            user: &user_name(&dirs.home),
        };
        let redactor = Redactor::new(read_key(&dirs.key_file()).unwrap_or_else(random_key));
        let bytes = build(&report, include_paths, &redactor)
            .map_err(|_| Coded::new("diagnostics_failed"))?;
        crate::own_files::write_atomic(&target, &bytes, crate::own_files::Access::Normal)
            .map_err(|_| Coded::new("diagnostics_write_failed"))
    })
    .await
    .map_err(|_| Coded::new("diagnostics_failed"))??;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    const USER: &str = "zoe";
    const SECRETS: &[&str] = &[
        "zoe",
        "Zoe",
        "Belastingen",
        "Vakantie",
        "/Users",
        "aangifte",
    ];

    fn report<'a>() -> Report<'a> {
        Report {
            version: "0.1.0",
            os: "macos",
            arch: "aarch64",
            portable: false,
            settings: json!({
                "theme": "dark",
                "thresholds": { "large_old_months": 12 },
                // A key from a newer version could hold anything, a path included.
                "backupFolder": "/Users/zoe/Documents/Belastingen",
                "recent": ["/Users/zoe/Vakantie/aangifte.pdf"],
                "/Users/zoe/Documents": 1,
                "note": "Zoe's setup",
            }),
            locations: vec![LocationInfo {
                id: 1,
                kind: "custom".into(),
                enabled: true,
                online: true,
                path: "/Users/zoe/Documents/Belastingen".into(),
            }],
            logs: vec![(
                "kipple.2026-01-01.log".into(),
                "INFO scan done for Zoe at /Users/zoe/Vakantie/aangifte.pdf\n".into(),
            )],
            user: USER,
        }
    }

    fn unzip(bytes: Vec<u8>) -> Vec<(String, String)> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..archive.len())
            .map(|i| {
                let mut file = archive.by_index(i).unwrap();
                let mut text = String::new();
                file.read_to_string(&mut text).unwrap();
                (file.name().unwrap().to_string(), text)
            })
            .collect()
    }

    fn redactor() -> Redactor {
        Redactor::new([7; 32])
    }

    #[test]
    fn nothing_names_a_path_a_location_or_the_user_by_default() {
        let files = unzip(build(&report(), false, &redactor()).unwrap());
        let names: Vec<_> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "info.json",
                "settings.json",
                "locations.json",
                "logs/kipple.2026-01-01.log"
            ]
        );
        for (name, text) in &files {
            for secret in SECRETS {
                assert!(!text.contains(secret), "{name} contains {secret}: {text}");
            }
        }
    }

    #[test]
    fn what_is_left_is_still_useful() {
        let files = unzip(build(&report(), false, &redactor()).unwrap());
        let get = |name: &str| &files.iter().find(|(n, _)| n == name).unwrap().1;
        let info: Value = serde_json::from_str(get("info.json")).unwrap();
        assert_eq!(info["version"], "0.1.0");
        assert_eq!(info["os"], "macos");
        assert_eq!(info["paths_included"], false);
        let settings: Value = serde_json::from_str(get("settings.json")).unwrap();
        assert_eq!(settings["theme"], "dark");
        assert_eq!(settings["thresholds"]["large_old_months"], 12);
        assert!(
            settings["backupFolder"]
                .as_str()
                .unwrap()
                .starts_with("<path#")
        );
        let locations: Value = serde_json::from_str(get("locations.json")).unwrap();
        assert_eq!(locations[0]["kind"], "custom");
        assert!(locations[0].get("path").is_none());
        assert!(get("logs/kipple.2026-01-01.log").contains("scan done for <user>"));
    }

    #[test]
    fn a_tag_in_the_settings_matches_the_same_path_in_a_log() {
        let r = redactor();
        let files = unzip(build(&report(), false, &r).unwrap());
        let tag = r.tag("/Users/zoe/Vakantie/aangifte.pdf");
        assert!(files.iter().filter(|(_, t)| t.contains(&tag)).count() >= 2);
    }

    #[test]
    fn opting_in_adds_the_settings_and_location_paths() {
        let files = unzip(build(&report(), true, &redactor()).unwrap());
        let text = |name: &str| files.iter().find(|(n, _)| n == name).unwrap().1.clone();
        assert!(text("settings.json").contains("/Users/zoe/Documents/Belastingen"));
        assert!(text("locations.json").contains("/Users/zoe/Documents/Belastingen"));
        assert!(text("info.json").contains("\"paths_included\": true"));
        // The logs keep their tags: the paths in them were never stored.
        assert!(!text("logs/kipple.2026-01-01.log").contains("/Users/zoe/Vakantie"));
    }

    #[test]
    fn short_user_names_are_not_replaced_in_ordinary_words() {
        assert_eq!(replace_ignoring_case("a to b", "to", "<user>"), "a to b");
        assert_eq!(
            replace_ignoring_case("hi ZOE, zoe!", "zoe", "<user>"),
            "hi <user>, <user>!"
        );
    }

    #[test]
    fn only_the_newest_logs_go_in_and_only_their_end() {
        let dir = tempfile::tempdir().unwrap();
        #[allow(clippy::disallowed_methods)] // test fixture
        for day in 1..=9 {
            std::fs::write(
                dir.path().join(format!("kipple.2026-01-0{day}.log")),
                format!("day {day}"),
            )
            .unwrap();
        }
        #[allow(clippy::disallowed_methods)]
        std::fs::write(dir.path().join("redaction.key"), "secret").unwrap();
        let logs = read_logs(dir.path());
        assert_eq!(logs.len(), MAX_LOG_FILES);
        assert_eq!(logs[0].0, "kipple.2026-01-09.log");
        assert!(logs.iter().all(|(n, _)| n.ends_with(".log")));
    }

    #[test]
    fn a_big_log_is_cut_to_its_end_and_a_linked_one_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        #[allow(clippy::disallowed_methods)] // test fixture
        {
            let big = format!("START{}END", "x".repeat(MAX_LOG_BYTES));
            std::fs::write(dir.path().join("kipple.2026-01-02.log"), big).unwrap();
            std::fs::write(dir.path().join("elsewhere.txt"), "secret").unwrap();
        }
        #[cfg(unix)]
        #[allow(clippy::disallowed_methods)] // test fixture
        std::os::unix::fs::symlink(
            dir.path().join("elsewhere.txt"),
            dir.path().join("kipple.2026-01-03.log"),
        )
        .unwrap();
        let logs = read_logs(dir.path());
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].1.len(), MAX_LOG_BYTES);
        assert!(logs[0].1.ends_with("END") && !logs[0].1.contains("START"));
    }
}
