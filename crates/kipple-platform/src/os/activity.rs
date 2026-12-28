// SPDX-License-Identifier: GPL-3.0-or-later
//! What uses the memory and the processor now, per app (FUNCTIONAL_PLAN §9a, ADR-0009). Read
//! only: Kipple never stops a process. Asked only while the user looks at it.

use std::collections::HashMap;
use std::path::Path;

use sysinfo::{
    MINIMUM_CPU_UPDATE_INTERVAL, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind,
};

use crate::{PortError, PortResult};

/// An app and its helpers together.
#[derive(Debug, Clone, PartialEq)]
pub struct AppUse {
    pub name: String,
    /// Memory in use, about: what processes share is counted for each.
    pub memory: u64,
    /// Percent of the whole processor since the last look.
    pub cpu: f32,
    pub processes: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub memory_total: u64,
    pub memory_used: u64,
    pub cpu: f32,
    pub apps: Vec<AppUse>,
}

/// Looks at the running programs. The processor use is over the time between two looks.
#[derive(Debug, Default)]
pub struct ActivityMonitor(Option<System>);

impl ActivityMonitor {
    pub fn look(&mut self) -> PortResult<Activity> {
        let system = match &mut self.0 {
            Some(system) => system,
            first => {
                let system = first.insert(System::new().map_err(|_| PortError::Unsupported)?);
                refresh(system);
                std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
                system
            }
        };
        refresh(system);
        // A process's use is per core: 100% is one core.
        #[expect(clippy::cast_precision_loss, reason = "a number of cores")]
        let cores = system.cpus().len().max(1) as f32;
        let programs = system.processes().values().map(|p| AppUse {
            name: app_name(p.exe(), &p.name().to_string_lossy()),
            memory: p.memory(),
            cpu: p.cpu_usage() / cores,
            processes: 1,
        });
        Ok(Activity {
            apps: per_app(programs),
            memory_total: system.total_memory(),
            memory_used: system.used_memory(),
            cpu: system.global_cpu_usage(),
        })
    }
}

fn refresh(system: &mut System) {
    system.refresh_memory();
    system.refresh_cpu_usage();
    let what = ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_exe(UpdateKind::OnlyIfNotSet)
        .without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
}

/// The app a program belongs to: the outermost macOS bundle, or the program without `.exe`.
fn app_name(program: Option<&Path>, process: &str) -> String {
    let path = program.map(Path::to_string_lossy).unwrap_or_default();
    let file = path.rsplit(['/', '\\']).next().filter(|f| !f.is_empty());
    let name = super::apps::app_of_program(&path).unwrap_or(file.unwrap_or(process));
    let exe = name
        .len()
        .checked_sub(4)
        .and_then(|n| name.split_at_checked(n));
    match exe {
        Some((stem, end)) if !stem.is_empty() && end.eq_ignore_ascii_case(".exe") => stem.into(),
        _ => name.into(),
    }
}

/// Adds up the programs of each app, most memory first.
fn per_app(programs: impl Iterator<Item = AppUse>) -> Vec<AppUse> {
    let mut apps: HashMap<String, AppUse> = HashMap::new();
    for p in programs {
        apps.entry(p.name.clone())
            .and_modify(|app| {
                app.memory = app.memory.saturating_add(p.memory);
                app.cpu += p.cpu;
                app.processes += p.processes;
            })
            .or_insert(p);
    }
    let mut apps: Vec<_> = apps.into_values().collect();
    apps.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.name.cmp(&b.name)));
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_count_for_their_app() {
        let name = |path: &str| app_name(Some(Path::new(path)), "x");
        let helper =
            "/Applications/Arc.app/Contents/Frameworks/Arc Helper.app/Contents/MacOS/Arc Helper";
        assert_eq!(name(helper), "Arc");
        assert_eq!(name(r"C:\Program Files\Editor\editor.EXE"), "editor");
        assert_eq!(name("/usr/lib/firefox/firefox"), "firefox");
        assert_eq!(app_name(None, "kernel_task"), "kernel_task");
        assert_eq!(app_name(None, "é€"), "é€");

        let one = |name: &str, memory, cpu| AppUse {
            name: name.into(),
            memory,
            cpu,
            processes: 1,
        };
        let apps = per_app([one("a", 5, 1.0), one("b", 9, 0.5), one("a", 6, 2.0)].into_iter());
        assert_eq!((apps[0].name.as_str(), apps[0].memory), ("a", 11));
        assert_eq!((apps[0].processes, apps[0].cpu), (2, 3.0));
        assert_eq!(apps.len(), 2);
    }

    #[test]
    fn this_computer_has_programs_that_use_memory() {
        let mut monitor = ActivityMonitor::default();
        let now = monitor.look().unwrap();
        assert!(now.memory_total > 0 && now.memory_used > 0);
        assert!(now.apps.iter().any(|a| a.memory > 0));
        assert!(
            monitor
                .look()
                .unwrap()
                .apps
                .iter()
                .all(|a| a.cpu.is_finite())
        );
    }
}
