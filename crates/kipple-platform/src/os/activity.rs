// SPDX-License-Identifier: GPL-3.0-or-later
//! What uses the memory and the processor now, per app (FUNCTIONAL_PLAN §9a, ADR-0009), and
//! closing an app because the user says so. Asked only while the user looks at it.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use sysinfo::{
    MINIMUM_CPU_UPDATE_INTERVAL, Pid, Process, ProcessRefreshKind, ProcessStatus,
    ProcessesToUpdate, System, UpdateKind,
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
    /// [`close_app`] takes it: the user's own, and not a part of the system or Kipple.
    pub closable: bool,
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
        let own = Own::of(system);
        let programs = system.processes().values().map(|p| AppUse {
            name: name_of(p),
            closable: own.may_close(p),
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
        .with_user(UpdateKind::OnlyIfNotSet)
        .without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
}

fn name_of(process: &Process) -> String {
    app_name(process.exe(), &process.name().to_string_lossy())
}

/// Who asks: only the user's own programs can be closed, and never Kipple, what started it, or
/// what it started (its web view is a program of its own on Windows and Linux).
struct Own<'a> {
    system: &'a System,
    me: Option<&'a Process>,
}

impl<'a> Own<'a> {
    fn of(system: &'a System) -> Self {
        let me = sysinfo::get_current_pid().ok();
        Self {
            system,
            me: me.and_then(|pid| system.process(pid)),
        }
    }

    /// Whether `process` is `other`, or was started by it, directly or not.
    fn comes_from(&self, process: &Process, other: &Process) -> bool {
        let mut parents = std::iter::successors(Some(process), |p| {
            p.parent().and_then(|pid| self.system.process(pid))
        });
        // A bound: a reused number can make the parents go round. Then it isn't known: protected.
        parents.by_ref().take(64).any(|p| p.pid() == other.pid()) || parents.next().is_some()
    }

    fn may_close(&self, process: &Process) -> bool {
        self.me.is_some_and(|me| {
            me.user_id().is_some()
                && process.user_id() == me.user_id()
                && !self.comes_from(process, me)
                && !self.comes_from(me, process)
        }) && process
            .exe()
            .is_some_and(|exe| !of_the_system(crate::Os::current(), &exe.to_string_lossy()))
    }
}

/// A program the session or the system itself needs: without it the user can be logged out or
/// left without a desktop.
fn of_the_system(os: crate::Os, program: &str) -> bool {
    match os {
        crate::Os::MacOs => {
            // The apps that come with macOS are apps like any other; Safari is in a cryptex.
            const APPS: [&str; 3] = [
                "/System/Applications/",
                "/System/Cryptexes/App/System/Applications/",
                "/System/Volumes/Preboot/Cryptexes/App/System/Applications/",
            ];
            const SYSTEM: [&str; 6] = [
                "/System/",
                "/usr/libexec/",
                "/usr/sbin/",
                "/usr/bin/",
                "/sbin/",
                "/bin/",
            ];
            !APPS.iter().any(|a| program.starts_with(a))
                && SYSTEM.iter().any(|s| program.starts_with(s))
        }
        crate::Os::Windows => program
            .strip_prefix(r"\\?\")
            .unwrap_or(program)
            .get(1..)
            .is_some_and(|p| p.to_ascii_lowercase().starts_with(r":\windows\")),
        // Linux keeps apps and the desktop in the same folders: by name.
        crate::Os::Linux => {
            const NAMES: [&str; 18] = [
                "bash",
                "dash",
                "fish",
                "i3",
                "init",
                "login",
                "niri",
                "openbox",
                "picom",
                "river",
                "sh",
                "ssh",
                "sshd",
                "startplasma-x11",
                "x",
                "xorg",
                "xwayland",
                "zsh",
            ];
            const STARTS: [&str; 40] = [
                "agetty",
                "at-spi",
                "cinnamon",
                "dbus",
                "dconf",
                "evolution-",
                "gdm",
                "gnome-keyring",
                "gnome-session",
                "gnome-shell",
                "gpg-agent",
                "gsd-",
                "gvfs",
                "hyprland",
                "ibus",
                "kactivitymanagerd",
                "kded",
                "kglobalaccel",
                "ksmserver",
                "kwin",
                "labwc",
                "lightdm",
                "mate-session",
                "mutter",
                "pipewire",
                "plasma",
                "polkit",
                "pulseaudio",
                "sddm",
                "ssh-agent",
                "sway",
                "systemd",
                "wayfire",
                "webkit",
                "wireplumber",
                "xdg-",
                "xfce4-session",
                "xfdesktop",
                "xfsettingsd",
                "xfwm4",
            ];
            let name = program.rsplit('/').next().unwrap_or(program);
            let name = name.to_ascii_lowercase();
            program.starts_with("/usr/libexec/")
                || NAMES.contains(&name.as_str())
                || STARTS.iter().any(|start| name.starts_with(start))
        }
    }
}

/// How long an app gets to close before the answer is "still open".
const CLOSING: Duration = Duration::from_secs(4);

/// Closes every process of the app `name` (as in [`AppUse`]); whether it is gone. Without
/// `force` the app is asked, so it can offer to save first and may stay open. With `force` it is
/// stopped at once, and what wasn't saved is lost.
pub fn close_app(name: &str, force: bool) -> PortResult<bool> {
    let mut system = System::new().map_err(|_| PortError::Unsupported)?;
    let who = ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::Always)
        .with_user(UpdateKind::Always)
        .without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, who);
    let pids = {
        let own = Own::of(&system);
        let app: Vec<&Process> = running(&system, name).collect();
        // One that is protected protects the whole app, as in the list.
        if !app.iter().all(|p| own.may_close(p)) {
            return Err(PortError::Unsupported);
        }
        let pids: Vec<Pid> = app.iter().map(|p| p.pid()).collect();
        if force {
            stop(&app);
        } else {
            // The app itself: its helpers go with it.
            let main = app
                .into_iter()
                .filter(|p| p.parent().is_none_or(|parent| !pids.contains(&parent)));
            ask(&main.collect::<Vec<_>>());
        }
        pids
    };
    let end = Instant::now() + CLOSING;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        // A new look each time: macOS tells only then that one has ended but is still listed.
        let mut now = System::new().map_err(|_| PortError::Unsupported)?;
        now.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            true,
            ProcessRefreshKind::nothing().without_tasks(),
        );
        let gone = |pid: &Pid| now.process(*pid).is_none_or(has_ended);
        if pids.iter().all(gone) {
            return Ok(true);
        }
        if Instant::now() >= end {
            return Ok(false);
        }
    }
}

fn running<'a>(system: &'a System, name: &str) -> impl Iterator<Item = &'a Process> {
    system
        .processes()
        .values()
        .filter(move |p| !has_ended(p) && name_of(p) == name)
}

/// Stopped, and only waits for the program that started it to notice.
fn has_ended(process: &Process) -> bool {
    matches!(
        process.status(),
        ProcessStatus::Zombie | ProcessStatus::Dead
    )
}

#[cfg(not(windows))]
fn stop(app: &[&Process]) {
    for process in app {
        process.kill();
    }
}

#[cfg(not(windows))]
fn ask(app: &[&Process]) {
    // macOS: Quit, as from the Dock. A signal would end an app without the question to save.
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSRunningApplication;
        for process in app {
            let window = i32::try_from(process.pid().as_u32())
                .ok()
                .and_then(NSRunningApplication::runningApplicationWithProcessIdentifier);
            match window {
                Some(app) => {
                    app.terminate();
                }
                None => {
                    process.kill_with(sysinfo::Signal::Term);
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    for process in app {
        process.kill_with(sysinfo::Signal::Term);
    }
}

#[cfg(windows)]
fn stop(app: &[&Process]) {
    taskkill(app, true);
}

/// Closes the windows, as the button in their corner does.
#[cfg(windows)]
fn ask(app: &[&Process]) {
    taskkill(app, false);
}

/// The system's own tool, by its full path. Whether it worked shows in what still runs.
#[cfg(windows)]
fn taskkill(app: &[&Process], force: bool) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let mut command = std::process::Command::new(Path::new(&root).join(r"System32\taskkill.exe"));
    command.creation_flags(CREATE_NO_WINDOW);
    if force {
        command.arg("/F");
    }
    for process in app {
        command.arg("/PID").arg(process.pid().to_string());
    }
    let _ = command.output();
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
                app.closable &= p.closable;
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
            closable: memory != 6,
        };
        let apps = per_app([one("a", 5, 1.0), one("b", 9, 0.5), one("a", 6, 2.0)].into_iter());
        assert!(!apps[0].closable, "one protected program protects the app");
        assert!(apps[1].closable);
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

    #[test]
    fn the_system_and_the_desktop_are_not_for_closing() {
        use crate::Os::{Linux, MacOs, Windows};
        for (os, program) in [
            (
                MacOs,
                "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder",
            ),
            (MacOs, "/usr/libexec/logd"),
            (MacOs, "/bin/zsh"),
            (Windows, r"C:\Windows\explorer.exe"),
            (Windows, r"c:\WINDOWS\System32\svchost.exe"),
            (Windows, r"\\?\C:\Windows\explorer.exe"),
            (Linux, "/usr/bin/gnome-shell"),
            (Linux, "/usr/lib/systemd/systemd"),
            (Linux, "/usr/bin/kwin_wayland"),
            (Linux, "/usr/bin/bash"),
            (Linux, "/usr/lib/xorg/Xorg"),
        ] {
            assert!(of_the_system(os, program), "{program}");
        }
        for (os, program) in [
            (MacOs, "/Applications/Arc.app/Contents/MacOS/Arc"),
            (MacOs, "/System/Applications/Mail.app/Contents/MacOS/Mail"),
            (
                MacOs,
                "/System/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari",
            ),
            (Windows, r"C:\Program Files\Editor\editor.exe"),
            (Linux, "/usr/lib/firefox/firefox"),
            (Linux, "/usr/bin/xournalpp"),
        ] {
            assert!(!of_the_system(os, program), "{program}");
        }
    }

    #[test]
    fn kipple_does_not_close_itself() {
        let me = std::env::current_exe().unwrap();
        let name = app_name(Some(&me), "");
        assert!(close_app(&name, true).is_err());
    }

    /// Not a test: what [`an_app_closes`] starts and closes.
    #[test]
    #[ignore = "only waits"]
    fn waits() {
        std::thread::sleep(Duration::from_secs(60));
    }

    const WAITS: [&str; 3] = ["--exact", "os::activity::tests::waits", "--ignored"];

    /// Not as a child of this process: those are protected. The one in between ends at once.
    fn start_apart(program: &Path) {
        let mut between = if cfg!(windows) {
            let mut cmd = std::process::Command::new("cmd");
            cmd.args(["/C", "start", "/B", ""]).arg(program).args(WAITS);
            cmd
        } else {
            let mut sh = std::process::Command::new("sh");
            sh.args(["-c", "\"$@\" >/dev/null 2>&1 &", "sh"])
                .arg(program)
                .args(WAITS);
            sh
        };
        between
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        assert!(between.status().unwrap().success());
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn what_kipple_started_is_protected() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("kipple-child-{}", std::process::id());
        let program = dir
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let mut child = std::process::Command::new(&program)
            .args(WAITS)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let refused = close_app(&name, true).is_err();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(refused);
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn an_app_closes() {
        let dir = tempfile::tempdir().unwrap();
        for force in [false, true] {
            // Its own name, so nothing else on this computer can be meant.
            let name = format!("kipple-close-{}-{force}", std::process::id());
            let program = dir
                .path()
                .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
            start_apart(&program);
            let started = Instant::now();
            let runs = |name: &str| {
                let now = ActivityMonitor::default().look().unwrap();
                now.apps.into_iter().find(|a| a.name == name)
            };
            while runs(&name).is_none() {
                assert!(
                    started.elapsed() < Duration::from_secs(20),
                    "it never started"
                );
                std::thread::sleep(Duration::from_millis(200));
            }
            assert!(runs(&name).unwrap().closable);
            // A program without a window can't be asked on Windows.
            let expected = force || !cfg!(windows);
            assert_eq!(close_app(&name, force).unwrap(), expected);
            assert!(close_app(&name, true).unwrap());
            assert!(
                close_app(&name, force).unwrap(),
                "nothing left is closed, too"
            );
        }
    }
}
