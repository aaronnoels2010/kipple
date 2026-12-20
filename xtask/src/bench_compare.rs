// SPDX-License-Identifier: GPL-3.0-or-later
//! `cargo xtask bench-compare`: checks a `kipple-cli bench` run against the committed per-OS
//! baseline (`bench/baseline.json`) for the nightly benchmark (K-8.4, docs/PERFORMANCE.md).
//!
//! Which numbers are compared, and how much slack they get (CI runners are noisy, and the
//! same runner image varies by 2x between days):
//! - **times** (`*_ms`): a regression is more than `time_factor` x the baseline (default 3, an
//!   entry may set its own) **and** more than the baseline + 50 ms, so values of a few ms never
//!   flap;
//! - **peak memory** (`peak_*_mb`): more than 1.5 x the baseline and more than baseline + 32 MB;
//! - everything else (counts, `hash_mb`) is shown and never compared.
//!
//! A number that **was within its FUNCTIONAL_PLAN §0 target in the baseline and is over it now**
//! fails too, whatever the factor says. A number already over its target in the baseline is
//! only reported (it is known, and in docs/PERFORMANCE.md).
//!
//! With no baseline for this OS and size, nothing fails: the run is reported, and the JSON to
//! paste into the baseline file is printed.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{Map, Value, json};

pub const DEFAULT_TIME_FACTOR: f64 = 3.0;
pub const TIME_SLACK_MS: f64 = 50.0;
pub const MEMORY_FACTOR: f64 = 1.5;
pub const MEMORY_SLACK_MB: f64 = 32.0;

/// The §0 targets (and the K-2.6 memory budget) a benchmark key is held to. `only_at`: the
/// target is for that tree size alone (the scan targets are for 100k files).
struct Target {
    key: &'static str,
    max: f64,
    only_at: Option<u64>,
}

const TARGETS: &[Target] = &[
    Target {
        key: "first_scan_ms",
        max: 60_000.0,
        only_at: Some(100_000),
    },
    Target {
        key: "rescan_ms",
        max: 5_000.0,
        only_at: Some(100_000),
    },
    Target {
        key: "browse_first_ms",
        max: 100.0,
        only_at: None,
    },
    Target {
        key: "browse_worst_ms",
        max: 100.0,
        only_at: None,
    },
    Target {
        key: "browse_walk_worst_ms",
        max: 100.0,
        only_at: None,
    },
    Target {
        key: "search_common_ms",
        max: 100.0,
        only_at: None,
    },
    Target {
        key: "search_rare_ms",
        max: 100.0,
        only_at: None,
    },
    Target {
        key: "preview_worst_ms",
        max: 300.0,
        only_at: None,
    },
    // K-2.6: peak memory through a 1M scan and the rescans (not a §0 line; §0's 200 MB is the
    // idle app, measured by the idle-memory job).
    Target {
        key: "peak_memory_mb",
        max: 150.0,
        only_at: Some(1_000_000),
    },
];

fn target_of(key: &str, files: u64) -> Option<f64> {
    TARGETS
        .iter()
        .find(|t| t.key == key && t.only_at.is_none_or(|n| n == files))
        .map(|t| t.max)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Time,
    Memory,
    Info,
}

pub fn kind_of(key: &str) -> Kind {
    if key.ends_with("_ms") {
        Kind::Time
    } else if key.starts_with("peak_") && key.ends_with("_mb") {
        Kind::Memory
    } else {
        Kind::Info
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Within the limit (or not compared).
    Ok,
    /// Past the baseline's limit.
    Regressed,
    /// Was within the §0 target, is over it now.
    OverTarget,
    /// Over the target, and it already was in the baseline: reported only.
    KnownOverTarget,
    /// In the baseline, not in this run.
    Missing,
    /// Compared kind, but no baseline (report only).
    New,
}

impl Status {
    pub const fn fails(self) -> bool {
        matches!(self, Self::Regressed | Self::OverTarget)
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Regressed => "REGRESSED",
            Self::OverTarget => "OVER TARGET",
            Self::KnownOverTarget => "over target (known)",
            Self::Missing => "missing",
            Self::New => "no baseline",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: String,
    pub value: Option<u64>,
    pub baseline: Option<u64>,
    pub limit: Option<f64>,
    pub target: Option<f64>,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub os: String,
    pub files: u64,
    /// The baseline had an entry for this OS and size.
    pub has_baseline: bool,
    pub source: Option<String>,
    pub rows: Vec<Row>,
}

impl Comparison {
    pub fn failed(&self) -> bool {
        self.rows.iter().any(|r| r.status.fails())
    }
}

/// The `key=value` lines of a run. Other lines are ignored.
pub fn parse_run(text: &str) -> Result<BTreeMap<String, u64>, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value
            .parse()
            .map_err(|_| format!("`{key}` is not a whole number"))?;
        out.insert(key.to_owned(), value);
    }
    if out.is_empty() {
        return Err("the run has no key=value lines".into());
    }
    Ok(out)
}

pub fn limit_of(kind: Kind, baseline: f64, time_factor: f64) -> Option<f64> {
    match kind {
        Kind::Time => Some((baseline * time_factor).max(baseline + TIME_SLACK_MS)),
        Kind::Memory => Some((baseline * MEMORY_FACTOR).max(baseline + MEMORY_SLACK_MB)),
        Kind::Info => None,
    }
}

/// Compares `run` with the baseline file's entry for `os` and the run's `files`.
pub fn compare(
    run: &BTreeMap<String, u64>,
    baseline: &Value,
    os: &str,
) -> Result<Comparison, String> {
    let files = *run.get("files").ok_or("the run has no `files` line")?;
    let entry = baseline
        .get("entries")
        .and_then(|e| e.get(os))
        .and_then(|e| e.get(files.to_string()));
    let metrics = match entry {
        Some(entry) => Some(
            entry
                .get("metrics")
                .and_then(Value::as_object)
                .ok_or_else(|| format!("entries.{os}.{files}.metrics is not an object"))?,
        ),
        None => None,
    };
    let time_factor = entry
        .and_then(|e| e.get("time_factor"))
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_TIME_FACTOR);
    let mut keys: Vec<&str> = run.keys().map(String::as_str).collect();
    if let Some(metrics) = metrics {
        keys.extend(metrics.keys().map(String::as_str));
    }
    keys.sort_unstable();
    keys.dedup();

    let mut rows = Vec::new();
    for key in keys {
        let kind = kind_of(key);
        let value = run.get(key).copied();
        let base = match metrics.and_then(|m| m.get(key)) {
            Some(v) => Some(
                v.as_u64()
                    .ok_or_else(|| format!("baseline `{key}` is not a whole number"))?,
            ),
            None => None,
        };
        let target = target_of(key, files);
        let limit = base.and_then(|b| limit_of(kind, b as f64, time_factor));
        let status = match (value, base) {
            (None, Some(_)) => Status::Missing,
            (None, None) => continue,
            (Some(_), None) if kind == Kind::Info => Status::Ok,
            (Some(_), None) => Status::New,
            (Some(v), Some(b)) => {
                let v = v as f64;
                let over_target = target.is_some_and(|t| v > t);
                let was_over = target.is_some_and(|t| b as f64 > t);
                if over_target && !was_over {
                    Status::OverTarget
                } else if limit.is_some_and(|l| v > l) {
                    Status::Regressed
                } else if over_target {
                    Status::KnownOverTarget
                } else {
                    Status::Ok
                }
            }
        };
        rows.push(Row {
            key: key.to_owned(),
            value,
            baseline: base,
            limit,
            target,
            status,
        });
    }
    Ok(Comparison {
        os: os.to_owned(),
        files,
        has_baseline: entry.is_some(),
        source: entry
            .and_then(|e| e.get("source"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        rows,
    })
}

fn cell(n: Option<f64>) -> String {
    n.map_or_else(|| "–".into(), |n| format!("{n:.0}"))
}

/// The job summary: a Markdown table of the compared numbers, then the others folded away.
pub fn markdown(c: &Comparison) -> String {
    let mut out = String::new();
    let verdict = if !c.has_baseline {
        "no baseline: report only"
    } else if c.failed() {
        "**regressed**"
    } else {
        "ok"
    };
    let _ = writeln!(
        out,
        "### Benchmark · {} · {} files · {verdict}\n",
        c.os, c.files
    );
    if let Some(source) = &c.source {
        let _ = writeln!(out, "Baseline: {source}\n");
    }
    let _ = writeln!(out, "| Key | Value | Baseline | Limit | Target | Status |");
    let _ = writeln!(out, "|---|---|---|---|---|---|");
    let (compared, info): (Vec<_>, Vec<_>) =
        c.rows.iter().partition(|r| kind_of(&r.key) != Kind::Info);
    for r in compared {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {} | {} |",
            r.key,
            cell(r.value.map(|v| v as f64)),
            cell(r.baseline.map(|v| v as f64)),
            cell(r.limit),
            cell(r.target),
            r.status.label()
        );
    }
    let _ = writeln!(out, "\n<details><summary>Counts</summary>\n");
    for r in info {
        let _ = writeln!(out, "- `{}` = {}", r.key, cell(r.value.map(|v| v as f64)));
    }
    let _ = writeln!(out, "\n</details>");
    out
}

/// What to paste into the baseline file to adopt this run: its compared numbers.
pub fn baseline_entry(run: &BTreeMap<String, u64>, source: &str) -> Value {
    let metrics: Map<String, Value> = run
        .iter()
        .filter(|(k, _)| kind_of(k) != Kind::Info)
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    json!({ "source": source, "metrics": metrics })
}

/// The JSON summary artifact.
pub fn summary_json(c: &Comparison, run: &BTreeMap<String, u64>) -> Value {
    json!({
        "os": c.os,
        "files": c.files,
        "has_baseline": c.has_baseline,
        "failed": c.failed(),
        "run": run,
        "rows": c.rows.iter().map(|r| json!({
            "key": r.key,
            "value": r.value,
            "baseline": r.baseline,
            "limit": r.limit,
            "target": r.target,
            "status": r.status.label(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
    }

    fn baseline(metrics: Value) -> Value {
        json!({ "entries": { "macos": { "100000": { "source": "test", "metrics": metrics } } } })
    }

    fn status(c: &Comparison, key: &str) -> Status {
        c.rows.iter().find(|r| r.key == key).unwrap().status
    }

    #[test]
    fn parses_key_value_lines() {
        let parsed = parse_run("files=10\nnoise\nfirst_scan_ms=5\n").unwrap();
        assert_eq!(parsed, run(&[("files", 10), ("first_scan_ms", 5)]));
        assert!(parse_run("files=ten").is_err());
        assert!(parse_run("").is_err());
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of("rescan_ms"), Kind::Time);
        assert_eq!(kind_of("peak_memory_mb"), Kind::Memory);
        assert_eq!(kind_of("peak_before_detect_mb"), Kind::Memory);
        // Bytes hashed, not memory.
        assert_eq!(kind_of("hash_mb"), Kind::Info);
        assert_eq!(kind_of("items"), Kind::Info);
    }

    #[test]
    fn small_times_get_absolute_slack_and_big_ones_the_factor() {
        assert_eq!(limit_of(Kind::Time, 2.0, 3.0), Some(52.0));
        assert_eq!(limit_of(Kind::Time, 1000.0, 3.0), Some(3000.0));
        assert_eq!(limit_of(Kind::Memory, 40.0, 3.0), Some(72.0));
        assert_eq!(limit_of(Kind::Memory, 100.0, 3.0), Some(150.0));
        assert_eq!(limit_of(Kind::Info, 100.0, 3.0), None);
    }

    #[test]
    fn noise_passes_and_a_real_regression_fails() {
        let base = baseline(json!({ "rescan_ms": 400, "enrich_ms": 10, "peak_memory_mb": 100 }));
        let noisy = run(&[
            ("files", 100_000),
            ("rescan_ms", 1100),
            ("enrich_ms", 55),
            ("peak_memory_mb", 140),
            ("items", 7),
        ]);
        let c = compare(&noisy, &base, "macos").unwrap();
        assert!(!c.failed(), "{c:#?}");
        assert_eq!(status(&c, "items"), Status::Ok);

        let slow = run(&[("files", 100_000), ("rescan_ms", 1300), ("enrich_ms", 61)]);
        let c = compare(&slow, &base, "macos").unwrap();
        assert!(c.failed());
        assert_eq!(status(&c, "rescan_ms"), Status::Regressed);
        assert_eq!(status(&c, "enrich_ms"), Status::Regressed);
        assert_eq!(status(&c, "peak_memory_mb"), Status::Missing);
    }

    #[test]
    fn an_entry_can_widen_the_time_factor() {
        let base = json!({ "entries": { "macos": { "100000": {
            "time_factor": 5, "metrics": { "rescan_ms": 400 } } } } });
        let c = compare(
            &run(&[("files", 100_000), ("rescan_ms", 1900)]),
            &base,
            "macos",
        )
        .unwrap();
        assert!(!c.failed());
    }

    #[test]
    fn losing_a_target_fails_and_a_known_miss_is_reported() {
        // Within the 3x factor, but past the 100 ms target it used to meet.
        let base = baseline(json!({ "browse_worst_ms": 60, "search_common_ms": 120 }));
        let c = compare(
            &run(&[
                ("files", 100_000),
                ("browse_worst_ms", 130),
                ("search_common_ms", 150),
            ]),
            &base,
            "macos",
        )
        .unwrap();
        assert_eq!(status(&c, "browse_worst_ms"), Status::OverTarget);
        assert_eq!(status(&c, "search_common_ms"), Status::KnownOverTarget);
        assert!(c.failed());
    }

    #[test]
    fn scan_targets_only_hold_at_100k() {
        assert_eq!(target_of("first_scan_ms", 100_000), Some(60_000.0));
        assert_eq!(target_of("first_scan_ms", 1_000_000), None);
        assert_eq!(target_of("browse_worst_ms", 1_000_000), Some(100.0));
    }

    #[test]
    fn no_baseline_reports_only_and_offers_an_entry() {
        let r = run(&[("files", 100_000), ("rescan_ms", 999_999), ("items", 3)]);
        let c = compare(&r, &baseline(json!({})), "windows").unwrap();
        assert!(!c.has_baseline);
        assert!(!c.failed());
        assert_eq!(status(&c, "rescan_ms"), Status::New);
        assert!(markdown(&c).contains("report only"));
        let entry = baseline_entry(&r, "windows-latest");
        assert_eq!(entry["metrics"], json!({ "rescan_ms": 999_999 }));
        let summary = summary_json(&c, &r);
        assert_eq!(summary["failed"], json!(false));
        assert_eq!(summary["run"]["items"], json!(3));
    }
}
