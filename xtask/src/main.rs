// SPDX-License-Identifier: GPL-3.0-or-later
//! Kipple repository tooling: `cargo xtask <command>`.
//!
//!   cargo xtask layering               crates only depend inward (ARCHITECTURE §2)
//!   cargo xtask clippy-config          the generated clippy.toml files are up to date
//!   cargo xtask clippy-config --write  regenerate them from xtask/src/clippy_config.rs
//!   cargo xtask bench-compare --run FILE --os NAME [--baseline FILE] [--json FILE]
//!                             [--summary FILE] [--source TEXT]
//!                                      a `kipple-cli bench` run against bench/baseline.json

mod bench_compare;
mod clippy_config;
mod layering;

use std::path::Path;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("layering") => layering_cmd(),
        Some("clippy-config") => clippy_config_cmd(args.get(1).is_some_and(|a| a == "--write")),
        Some("bench-compare") => bench_compare_cmd(&args[1..]),
        _ => {
            eprintln!(
                "usage: cargo xtask <layering | clippy-config [--write] | bench-compare ...>"
            );
            ExitCode::from(2)
        }
    }
}

fn report(what: &str, problems: &[String]) -> ExitCode {
    if problems.is_empty() {
        println!("{what}: OK");
        return ExitCode::SUCCESS;
    }
    for p in problems {
        eprintln!("{what}: {p}");
    }
    ExitCode::FAILURE
}

fn layering_cmd() -> ExitCode {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = match Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
    {
        Ok(o) if o.status.success() => o,
        Ok(o) => {
            return report(
                "layering",
                &[String::from_utf8_lossy(&o.stderr).into_owned()],
            );
        }
        Err(e) => return report("layering", &[format!("could not run cargo metadata: {e}")]),
    };
    let graph = match layering::from_metadata(&String::from_utf8_lossy(&out.stdout)) {
        Ok(g) => g,
        Err(e) => return report("layering", &[e]),
    };
    let problems: Vec<String> = layering::check(&graph, &layering::kipple_rules())
        .iter()
        .map(ToString::to_string)
        .collect();
    report("layering", &problems)
}

fn clippy_config_cmd(write: bool) -> ExitCode {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut problems = Vec::new();
    for (rel, expected) in clippy_config::files() {
        let path = repo.join(rel);
        if write {
            if let Err(e) = write_file(&path, &expected) {
                problems.push(format!("could not write {rel}: {e}"));
            }
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(actual) if actual.replace("\r\n", "\n") == expected => {}
            Ok(_) => problems.push(format!(
                "{rel} is out of date; run `cargo xtask clippy-config --write`"
            )),
            Err(e) => problems.push(format!("could not read {rel}: {e}")),
        }
    }
    report("clippy-config", &problems)
}

const BENCH_USAGE: &str = "usage: cargo xtask bench-compare --run FILE --os NAME \
[--baseline FILE] [--json FILE] [--summary FILE] [--source TEXT]";

/// Exit 0: no regression (or no baseline to compare with), 1: a regression, 2: bad input.
fn bench_compare_cmd(args: &[String]) -> ExitCode {
    let mut flags = std::collections::BTreeMap::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match (flag.as_str(), rest.next()) {
            (
                "--run" | "--os" | "--baseline" | "--json" | "--summary" | "--source",
                Some(value),
            ) => {
                flags.insert(flag.as_str(), value.as_str());
            }
            _ => {
                eprintln!("{BENCH_USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(run_path), Some(os)) = (flags.get("--run"), flags.get("--os")) else {
        eprintln!("{BENCH_USAGE}");
        return ExitCode::from(2);
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let default_baseline = repo.join("bench/baseline.json");
    let baseline_path = flags
        .get("--baseline")
        .map_or(default_baseline, |p| Path::new(p).to_path_buf());
    let result = (|| -> Result<_, String> {
        let text = std::fs::read_to_string(run_path).map_err(|e| format!("{run_path}: {e}"))?;
        let run = bench_compare::parse_run(&text)?;
        let baseline: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&baseline_path)
                .map_err(|e| format!("{}: {e}", baseline_path.display()))?,
        )
        .map_err(|e| format!("{}: {e}", baseline_path.display()))?;
        let comparison = bench_compare::compare(&run, &baseline, os)?;
        Ok((run, comparison))
    })();
    let (run, comparison) = match result {
        Ok(ok) => ok,
        Err(e) => {
            eprintln!("bench-compare: {e}");
            return ExitCode::from(2);
        }
    };
    let markdown = bench_compare::markdown(&comparison);
    println!("{markdown}");
    let mut problems = Vec::new();
    if let Some(path) = flags.get("--summary")
        && let Err(e) = append_file(Path::new(path), &markdown)
    {
        problems.push(format!("could not write {path}: {e}"));
    }
    if let Some(path) = flags.get("--json") {
        let json = bench_compare::summary_json(&comparison, &run);
        let text = serde_json::to_string_pretty(&json).unwrap_or_default();
        if let Err(e) = write_file(Path::new(path), &text) {
            problems.push(format!("could not write {path}: {e}"));
        }
    }
    if !comparison.has_baseline {
        let source = flags
            .get("--source")
            .copied()
            .unwrap_or("describe the machine");
        let entry = bench_compare::baseline_entry(&run, source);
        println!(
            "No baseline for {os} at {} files: nothing fails. To adopt this run, put this under \
             entries.{os}.\"{}\" in {}:\n{}",
            comparison.files,
            comparison.files,
            baseline_path.display(),
            serde_json::to_string_pretty(&entry).unwrap_or_default()
        );
    }
    for p in &problems {
        eprintln!("bench-compare: {p}");
    }
    if comparison.failed() {
        eprintln!("bench-compare: a number regressed past its limit (see the table)");
        return ExitCode::FAILURE;
    }
    if problems.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

/// Repo tooling, not app code: ADR-0002's ban on file mutation doesn't apply here.
#[allow(clippy::disallowed_methods)]
fn write_file(path: &Path, content: &str) -> std::io::Result<()> {
    std::fs::write(path, content)
}

#[allow(clippy::disallowed_methods)]
fn append_file(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(content.as_bytes())
}
