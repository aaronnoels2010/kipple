// SPDX-License-Identifier: GPL-3.0-or-later
//! The apps on this computer, the space they take, and what starts with it (FUNCTIONAL_PLAN §9a,
//! ADR-0009). Read-only: Kipple shows them and opens the system's own screens. The rules over
//! text are plain functions, compiled and tested on every OS; `native` reads each OS's sources.
// Which rules an OS uses is up to its `native`.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use kipple_core::time::Timestamp;

use crate::PortResult;

/// An app people know they have: not every package or component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDetails {
    /// A bundle ID (macOS), an Uninstall key (Windows), a desktop file ID (Linux).
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    /// The folder that is the app's alone: to measure and to show.
    pub folder: Option<PathBuf>,
    /// The size the system keeps; without it, measure `folder`.
    pub size: Option<u64>,
    /// Only macOS keeps this (Spotlight).
    pub last_used: Option<Timestamp>,
}

/// Something that starts by itself when the computer starts or the user logs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupItem {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// For every user of this computer, not only this one.
    pub everyone: bool,
}

/// The apps on this computer. A source that can't be read gives fewer apps, not an error.
pub fn app_details(home: &Path) -> PortResult<Vec<AppDetails>> {
    let mut apps = native::apps(home);
    let mut seen = HashSet::new();
    apps.retain(|a| seen.insert(a.id.clone()));
    drop_shared_folders(&mut apps);
    Ok(apps)
}

/// A folder with another app in it (a vendor's folder) isn't the app's alone: measuring it would
/// count the other app twice.
fn drop_shared_folders(apps: &mut [AppDetails]) {
    let folders: Vec<_> = apps.iter().map(|a| a.folder.clone()).collect();
    for (i, app) in apps.iter_mut().enumerate() {
        let shared = app.folder.as_ref().is_some_and(|folder| {
            folders.iter().enumerate().any(|(j, other)| {
                i != j
                    && other
                        .as_ref()
                        .is_some_and(|other| other.starts_with(folder))
            })
        });
        if shared {
            app.folder = None;
        }
    }
}

/// What starts by itself, as far as the system lets an app see it: macOS keeps the login items
/// of newer apps to itself.
pub fn startup_items(home: &Path) -> PortResult<Vec<StartupItem>> {
    Ok(native::startup(home))
}

/// Folders measured at the same time: enough for an SSD, without taking the disk over.
const MEASURERS: usize = 4;

/// The space each folder takes, in the same order; `None` for one that can't be read at all.
pub fn folder_sizes(folders: &[PathBuf]) -> Vec<Option<u64>> {
    folder_sizes_without(folders, &HashSet::new(), None)
}

/// [`folder_sizes`] without the folders `skip` inside them, which aren't read either. With
/// `give_way` it is background work: one folder at a time at low I/O priority, and it stops, with
/// `None` for what is left, once the flag is set.
pub fn folder_sizes_without(
    folders: &[PathBuf],
    skip: &HashSet<PathBuf>,
    give_way: Option<&AtomicBool>,
) -> Vec<Option<u64>> {
    let measurers = if give_way.is_some() { 1 } else { MEASURERS };
    let next = AtomicUsize::new(0);
    let sizes = Mutex::new(vec![None; folders.len()]);
    std::thread::scope(|scope| {
        for _ in 0..measurers.min(folders.len()) {
            scope.spawn(|| {
                // Per thread, so not in the caller.
                let _io = give_way.map(|_| super::BackgroundIo::begin());
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(folder) = folders.get(i) else {
                        break;
                    };
                    let size = folder_size(folder, skip, give_way);
                    if let Ok(mut sizes) = sizes.lock() {
                        sizes[i] = size;
                    }
                }
            });
        }
    });
    sizes.into_inner().unwrap_or_default()
}

/// Everything in `folder`, links not followed, and a file with several names counted once. What
/// can't be read inside it is left out.
fn folder_size(
    folder: &Path,
    skip: &HashSet<PathBuf>,
    give_way: Option<&AtomicBool>,
) -> Option<u64> {
    let mut total = 0u64;
    let mut seen = HashSet::new();
    let mut entries = std::fs::read_dir(folder).ok()?;
    // Paths, not open folders: an app with many folders would run out of file handles.
    let mut pending = Vec::new();
    loop {
        if give_way.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return None;
        }
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let path = entry.path();
                if !skip.contains(&path) {
                    pending.push(path);
                }
            } else if kind.is_file()
                && let Ok(meta) = entry.metadata()
                && shared_file(&meta).is_none_or(|id| seen.insert(id))
            {
                total = total.saturating_add(on_disk(&meta));
            }
        }
        entries = loop {
            let Some(next) = pending.pop() else {
                return Some(total);
            };
            if let Ok(next) = std::fs::read_dir(next) {
                break next;
            }
        };
    }
}

/// Which file it is, for one with more than one name.
#[cfg(unix)]
fn shared_file(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}
#[cfg(not(unix))]
fn shared_file(_: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// What a file takes on the disk: apps are often stored compressed on macOS.
#[cfg(unix)]
fn on_disk(meta: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::blocks(meta).saturating_mul(512)
}
#[cfg(not(unix))]
fn on_disk(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

/// A visible application's `.desktop` file: its name. Hidden entries are helpers of other apps.
pub(crate) fn menu_entry(text: &str) -> Option<String> {
    let mut name = None;
    let mut is_app = false;
    for (key, value) in super::recent_files::desktop_entry(text) {
        match key {
            "Name" => name = Some(value),
            "Type" => is_app = value == "Application",
            "NoDisplay" | "Hidden" if value == "true" => return None,
            _ => {}
        }
    }
    name.filter(|n| is_app && !n.is_empty()).map(str::to_owned)
}

/// An autostart `.desktop` file: its name, and whether it is on.
pub(crate) fn autostart_entry(text: &str) -> Option<(String, bool)> {
    let mut name = None;
    let mut enabled = true;
    for (key, value) in super::recent_files::desktop_entry(text) {
        match key {
            "Name" => name = Some(value),
            "Hidden" if value == "true" => enabled = false,
            "X-GNOME-Autostart-enabled" if value == "false" => enabled = false,
            _ => {}
        }
    }
    name.filter(|n| !n.is_empty())
        .map(|n| (n.to_owned(), enabled))
}

/// Version and size in bytes per installed package of a dpkg `status` file (`Installed-Size` is
/// in KiB).
pub(crate) fn dpkg_sizes(text: &str) -> HashMap<&str, (Option<&str>, Option<u64>)> {
    text.split("\n\n")
        .filter_map(|paragraph| {
            let field = |name: &str| {
                paragraph.lines().find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    (key == name).then(|| value.trim())
                })
            };
            let kib = field("Installed-Size").and_then(|s| s.parse::<u64>().ok());
            Some((
                field("Package")?,
                (field("Version"), kib.map(|k| k.saturating_mul(1024))),
            ))
        })
        .collect()
}

/// A line of `rpm -qf` with [`RPM_FILES`]: name, version, size and one file of a package. Each
/// line names its file, because the answers don't line up with the question: a file can have no
/// owner (a message) or two. `None` for such a message.
pub(crate) fn rpm_file(line: &str) -> Option<(&str, &str, u64, &str)> {
    let mut parts = line.splitn(4, '\t');
    let (name, version, size) = (parts.next()?, parts.next()?, parts.next()?);
    Some((name, version, size.parse().ok()?, parts.next()?))
}

pub(crate) const RPM_FILES: &str = "[%{=NAME}\t%{=VERSION}\t%{=SIZE}\t%{FILENAMES}\n]";

/// The jobs `launchctl print-disabled` says are switched off: `"com.x.agent" => disabled` (older
/// systems: `true`).
pub(crate) fn launchctl_disabled(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|line| {
            let (label, state) = line.split_once("=>")?;
            matches!(state.trim(), "disabled" | "true")
                .then(|| label.trim().trim_matches('"').to_owned())
        })
        .collect()
}

/// `%ProgramFiles%\App` with the variables filled in; an unknown one stays as it is.
pub(crate) fn expand_variables(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        match after
            .split_once('%')
            .and_then(|(name, tail)| Some((value(name)?, tail)))
        {
            Some((found, tail)) => {
                out.push_str(&found);
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// Whether Windows' `StartupApproved` value says the entry is on: the lowest bit of the first
/// byte is set for one that was switched off. No value: never switched, so on.
pub(crate) fn startup_approved(value: Option<&[u8]>) -> bool {
    value.and_then(<[u8]>::first).is_none_or(|b| b & 1 == 0)
}

/// Whether an app's `InstallLocation` is a folder of its own on a local drive. Some installers
/// write `C:\` or `C:\Program Files`, and measuring those would count everything.
pub(crate) fn own_install_folder(location: &str) -> bool {
    let mut parts = location.split(['\\', '/']).filter(|p| !p.is_empty());
    let local = parts
        .next()
        .is_some_and(|d| d.len() == 2 && d.ends_with(':'));
    let folders: Vec<_> = parts.map(str::to_lowercase).collect();
    if folders.iter().any(|f| f == "." || f == "..") {
        return false;
    }
    let shared = ["windows", "users", "program files", "program files (x86)"];
    match folders.as_slice() {
        [] => false,
        [first, ..] if first == "windows" => false,
        [only] => local && !shared.contains(&only.as_str()) && only != "programdata",
        [first, second] => {
            local && first != "users" && !(first.starts_with("program") && second == "common files")
        }
        _ => local,
    }
}

/// The outermost app a program path is in: `/Applications/A.app/Contents/…/B.app/…` is `A`.
pub(crate) fn app_of_program(program: &str) -> Option<&str> {
    program
        .split('/')
        .find_map(|part| part.strip_suffix(".app"))
        .filter(|name| !name.is_empty())
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use crate::os::macos::{INFO_PLIST_LIMIT, NativeInstalledApps};

    pub(super) fn apps(home: &Path) -> Vec<AppDetails> {
        let installed = NativeInstalledApps::new(home.to_path_buf());
        let used: HashMap<PathBuf, Timestamp> = installed
            .roots()
            .iter()
            .flat_map(|root| crate::os::spotlight::last_used_under(root))
            .map(|(path, signal)| (path, signal.at))
            .collect();
        installed
            .bundles()
            .into_iter()
            .map(|(path, app)| AppDetails {
                id: app.id,
                name: app.name,
                version: app.version,
                size: None,
                last_used: used.get(&path).copied(),
                folder: Some(path),
            })
            .collect()
    }

    /// The jobs switched off in one launchd domain. What the user switches off in System Settings
    /// is only partly in here; the rest isn't readable for other apps.
    fn switched_off(domain: &str) -> HashSet<String> {
        let timeout = std::time::Duration::from_secs(5);
        super::super::command::output("/bin/launchctl", &["print-disabled", domain], timeout)
            .map(|(_, text)| launchctl_disabled(&text))
            .unwrap_or_default()
    }

    pub(super) fn startup(home: &Path) -> Vec<StartupItem> {
        // SAFETY: getuid only returns a number.
        let mut off = switched_off(&format!("user/{}", unsafe { libc::getuid() }));
        off.extend(switched_off("system"));
        let mut items = launch_agents(home);
        for item in &mut items {
            item.enabled &= !off.contains(&item.id);
        }
        items
    }

    fn launch_agents(home: &Path) -> Vec<StartupItem> {
        [
            (home.join("Library/LaunchAgents"), false),
            ("/Library/LaunchAgents".into(), true),
            ("/Library/LaunchDaemons".into(), true),
        ]
        .iter()
        .flat_map(|(dir, everyone)| {
            let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
            files.filter_map(move |f| {
                let bytes = crate::os::recent_files::read_capped(&f.path(), INFO_PLIST_LIMIT)?;
                launch_agent(&bytes, *everyone)
            })
        })
        .collect()
    }

    /// A launchd job that starts at login or at boot; one that waits for something is left out.
    pub(super) fn launch_agent(bytes: &[u8], everyone: bool) -> Option<StartupItem> {
        let value = plist::Value::from_reader(std::io::Cursor::new(bytes)).ok()?;
        let job = value.as_dictionary()?;
        let on = |key: &str| job.get(key).and_then(plist::Value::as_boolean) == Some(true);
        let kept = job
            .get("KeepAlive")
            .is_some_and(|v| v.as_dictionary().is_some());
        if !(on("RunAtLoad") || on("KeepAlive") || kept) {
            return None;
        }
        let label = job.get("Label")?.as_string()?;
        let program = job
            .get("Program")
            .or_else(|| job.get("ProgramArguments")?.as_array()?.first())
            .and_then(plist::Value::as_string);
        Some(StartupItem {
            id: label.to_owned(),
            name: program.and_then(app_of_program).unwrap_or(label).to_owned(),
            enabled: !on("Disabled"),
            everyone,
        })
    }
}

#[cfg(target_os = "linux")]
mod native {
    use super::*;
    use crate::os::linux::{RPM_TIMEOUT, read_text, rpm_output, xdg_data_home};

    /// `*.desktop` files in `dir`, by ID (the name without `.desktop`).
    fn desktop_files(dir: &Path) -> Vec<(String, PathBuf, String)> {
        let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let mut found: Vec<_> = files
            .filter_map(|f| {
                let path = f.path();
                let id = path
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".desktop")?
                    .to_owned();
                let text = read_text(&path)?;
                Some((id, path, text))
            })
            .collect();
        found.sort();
        found
    }

    pub(super) fn apps(home: &Path) -> Vec<AppDetails> {
        let data = xdg_data_home(home);
        let mut apps = Vec::new();
        for base in [PathBuf::from("/var/lib/flatpak"), data.join("flatpak")] {
            apps.extend(flatpaks(&base));
        }
        apps.extend(snaps(Path::new("/var/lib/snapd")));
        let packaged = packaged(Path::new("/usr/share/applications"));
        apps.extend(packaged);
        for dir in [
            PathBuf::from("/usr/local/share/applications"),
            data.join("applications"),
        ] {
            apps.extend(
                desktop_files(&dir)
                    .into_iter()
                    .filter_map(|(id, _, text)| Some(app(id, menu_entry(&text)?))),
            );
        }
        apps
    }

    fn app(id: String, name: String) -> AppDetails {
        AppDetails {
            id,
            name,
            version: None,
            folder: None,
            size: None,
            last_used: None,
        }
    }

    fn flatpaks(base: &Path) -> Vec<AppDetails> {
        desktop_files(&base.join("exports/share/applications"))
            .into_iter()
            .filter_map(|(id, _, text)| {
                let folder = base.join("app").join(&id);
                Some(AppDetails {
                    folder: folder.is_dir().then_some(folder),
                    ..app(id, menu_entry(&text)?)
                })
            })
            .collect()
    }

    /// A Snap is one compressed file; its desktop files are named `<snap>_<app>.desktop`.
    fn snaps(base: &Path) -> Vec<AppDetails> {
        let mut seen = HashSet::new();
        desktop_files(&base.join("desktop/applications"))
            .into_iter()
            .filter_map(|(id, _, text)| {
                let name = menu_entry(&text)?;
                let snap = id.split('_').next()?.to_owned();
                let revision = std::fs::read_link(Path::new("/snap").join(&snap).join("current"));
                let size = revision.ok().and_then(|r| {
                    let file = format!("{snap}_{}.snap", r.file_name()?.to_str()?);
                    Some(std::fs::metadata(base.join("snaps").join(file)).ok()?.len())
                });
                seen.insert(snap).then(|| AppDetails {
                    size,
                    ..app(id, name)
                })
            })
            .collect()
    }

    /// The apps in the menu that a package brought, one per package: its size counts once.
    fn packaged(dir: &Path) -> Vec<AppDetails> {
        let files = desktop_files(dir);
        let status = read_text(Path::new("/var/lib/dpkg/status")).unwrap_or_default();
        let sizes = dpkg_sizes(&status);
        let mut owners: Owners = dpkg_owners(Path::new("/var/lib/dpkg/info"))
            .into_iter()
            .filter_map(|(file, package)| {
                let (version, size) = sizes.get(package.as_str())?;
                Some((file, (package, version.map(str::to_owned), *size)))
            })
            .collect();
        // A system can have both package managers.
        let others = files.iter().map(|(_, path, _)| path);
        let others: Vec<_> = others.filter(|p| !owners.contains_key(*p)).collect();
        owners.extend(rpm_owners(&others));
        let mut seen = HashSet::new();
        files
            .into_iter()
            .filter_map(|(id, path, text)| {
                let found = app(id, menu_entry(&text)?);
                let Some((package, version, size)) = owners.get(&path) else {
                    return Some(found);
                };
                seen.insert(package.clone()).then(|| AppDetails {
                    version: version.clone(),
                    size: *size,
                    ..found
                })
            })
            .collect()
    }

    type Owners = HashMap<PathBuf, (String, Option<String>, Option<u64>)>;

    /// The package of each menu entry, from dpkg's file lists (`<package>[:arch].list`).
    fn dpkg_owners(info: &Path) -> Vec<(PathBuf, String)> {
        let files = std::fs::read_dir(info).into_iter().flatten().flatten();
        files
            .filter_map(|f| {
                let name = f.file_name().to_str()?.strip_suffix(".list")?.to_owned();
                let package = name.split(':').next()?.to_owned();
                let text = read_text(&f.path())?;
                let owned: Vec<_> = text
                    .lines()
                    .filter(|l| l.starts_with("/usr/share/applications/"))
                    .map(|l| (PathBuf::from(l), package.clone()))
                    .collect();
                Some(owned)
            })
            .flatten()
            .collect()
    }

    fn rpm_owners(files: &[&PathBuf]) -> Owners {
        if files.is_empty() {
            return Owners::new();
        }
        let mut args: Vec<std::ffi::OsString> = ["-qf", "--qf", RPM_FILES].map(Into::into).into();
        args.extend(files.iter().map(|path| path.into()));
        // It fails when one file has no owner, and still answers for the others.
        let (_, text) = rpm_output(&args, RPM_TIMEOUT).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let (name, version, size, file) = rpm_file(line)?;
                let file = Path::new(file);
                files.iter().any(|f| *f == file).then(|| {
                    let owner = (name.to_owned(), Some(version.to_owned()), Some(size));
                    (file.to_path_buf(), owner)
                })
            })
            .collect()
    }

    /// The user's own file replaces the system's with the same name.
    pub(super) fn startup(home: &Path) -> Vec<StartupItem> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let mut seen = HashSet::new();
        [
            (config.join("autostart"), false),
            ("/etc/xdg/autostart".into(), true),
        ]
        .into_iter()
        .flat_map(|(dir, everyone)| {
            desktop_files(&dir)
                .into_iter()
                .map(move |(id, _, text)| (id, text, everyone))
        })
        .filter(|(id, _, _)| seen.insert(id.clone()))
        .filter_map(|(id, text, everyone)| {
            let (name, enabled) = autostart_entry(&text)?;
            Some(StartupItem {
                id,
                name,
                enabled,
                everyone,
            })
        })
        .collect()
    }
}

#[cfg(windows)]
mod native {
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use windows_sys::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};

    use super::*;
    use crate::os::windows::{Key, each_uninstall_key, known_folder};

    pub(super) fn apps(_home: &Path) -> Vec<AppDetails> {
        let mut apps = Vec::new();
        each_uninstall_key(|app, key| {
            let folder = key
                .string_value("InstallLocation")
                .map(|l| {
                    expand_variables(l.trim().trim_matches('"'), |name| std::env::var(name).ok())
                })
                .filter(|l| own_install_folder(l))
                .map(PathBuf::from)
                .filter(|f| f.is_dir());
            apps.push(AppDetails {
                id: app.id,
                name: app.name,
                version: app.version,
                folder,
                // In KiB; some installers write 0.
                size: key
                    .dword_value("EstimatedSize")
                    .filter(|&kib| kib > 0)
                    .map(|kib| u64::from(kib) * 1024),
                last_used: None,
            });
        });
        apps
    }

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

    pub(super) fn startup(_home: &Path) -> Vec<StartupItem> {
        let mut items = Vec::new();
        for (hive, run, approved, everyone) in [
            (HKEY_CURRENT_USER, RUN, "Run", false),
            (HKEY_LOCAL_MACHINE, RUN, "Run", true),
            (HKEY_LOCAL_MACHINE, RUN_32, "Run32", true),
        ] {
            let Some(key) = Key::open(hive, run) else {
                continue;
            };
            let approved = switches(hive, approved);
            for name in key.value_names().into_iter().filter(|n| !n.is_empty()) {
                items.push(StartupItem {
                    id: format!("{run}\\{everyone}\\{name}"),
                    enabled: is_on(approved.as_ref(), &name),
                    name,
                    everyone,
                });
            }
        }
        for (folder, hive, everyone) in [
            (&FOLDERID_Startup, HKEY_CURRENT_USER, false),
            (&FOLDERID_CommonStartup, HKEY_LOCAL_MACHINE, true),
        ] {
            let approved = switches(hive, "StartupFolder");
            let dir = known_folder(folder).and_then(|d| std::fs::read_dir(d).ok());
            for file in dir.into_iter().flatten().flatten() {
                let path = file.path();
                let file = file.file_name().to_string_lossy().into_owned();
                if file.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                items.push(StartupItem {
                    id: format!("startup\\{everyone}\\{file}"),
                    name: path
                        .file_stem()
                        .map_or_else(|| file.clone(), |s| s.to_string_lossy().into_owned()),
                    enabled: is_on(approved.as_ref(), &file),
                    everyone,
                });
            }
        }
        items
    }

    fn switches(hive: HKEY, list: &str) -> Option<Key> {
        Key::open(hive, &format!("{APPROVED}\\{list}"))
    }

    fn is_on(approved: Option<&Key>, name: &str) -> bool {
        let mut data = [0u8; 64];
        let value = approved.and_then(|key| key.query(name, &mut data));
        startup_approved(value.map(|(_, len)| &data[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    #[allow(clippy::disallowed_methods)] // test fixture
    fn a_file_with_two_names_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), vec![1; 50_000]).unwrap();
        let once = folder_sizes(&[dir.path().into()]);
        std::fs::hard_link(dir.path().join("a"), dir.path().join("b")).unwrap();
        assert!(once[0].is_some_and(|size| size >= 50_000));
        assert_eq!(folder_sizes(&[dir.path().into()]), once);
    }

    #[test]
    fn a_menu_entry_is_a_visible_application() {
        let entry = |more: &str| menu_entry(&format!("[Desktop Entry]\nName=Files\n{more}"));
        assert_eq!(entry("Type=Application").as_deref(), Some("Files"));
        assert_eq!(entry("Type=Link"), None);
        assert_eq!(entry("Type=Application\nNoDisplay=true"), None);
        assert_eq!(entry("Type=Application\nHidden=true"), None);
        assert!(entry("Type=Application\nNoDisplay=false").is_some());
    }

    #[test]
    fn an_autostart_entry_can_be_switched_off_in_two_ways() {
        let on = |more: &str| {
            autostart_entry(&format!("[Desktop Entry]\nName=Sync\n{more}")).map(|(_, on)| on)
        };
        assert_eq!(on("Type=Application"), Some(true));
        assert_eq!(on("Hidden=true"), Some(false));
        assert_eq!(on("X-GNOME-Autostart-enabled=false"), Some(false));
        assert_eq!(autostart_entry("[Desktop Entry]\nHidden=true"), None);
    }

    #[test]
    fn dpkg_sizes_are_in_kib() {
        let sizes = dpkg_sizes(
            "Package: vlc\nInstalled-Size: 100\nVersion: 3.0\nDescription: Player\n plays\n\n\
             Package: tiny\nVersion: 1\n",
        );
        assert_eq!(sizes["vlc"], (Some("3.0"), Some(102_400)));
        assert_eq!(sizes["tiny"], (Some("1"), None));
    }

    #[test]
    fn rpm_names_the_file_on_each_line() {
        let file = "/usr/share/applications/gimp.desktop";
        assert_eq!(
            rpm_file(&format!("gimp\t2.10\t9000\t{file}")),
            Some(("gimp", "2.10", 9000, file))
        );
        assert_eq!(
            rpm_file(&format!("file {file} is not owned by any package")),
            None
        );
    }

    #[test]
    fn launchctl_lists_what_is_switched_off() {
        let text = "disabled services = {\n\t\"com.a\" => disabled\n\t\"com.b\" => enabled\n\t\"com.c\" => true\n}";
        let off = launchctl_disabled(text);
        assert!(off.contains("com.a") && off.contains("com.c") && off.len() == 2);
    }

    #[test]
    fn variables_in_a_path_are_filled_in() {
        let expand = |text: &str| {
            expand_variables(text, |name| {
                (name == "ProgramFiles").then(|| r"C:\Program Files".to_owned())
            })
        };
        assert_eq!(expand(r"%ProgramFiles%\App"), r"C:\Program Files\App");
        assert_eq!(expand(r"%Other%\100% App"), r"%Other%\100% App");
        assert_eq!(expand(r"C:\App"), r"C:\App");
    }

    #[test]
    fn a_vendors_folder_with_another_app_in_it_isnt_measured() {
        let app = |id: &str, folder: &str| AppDetails {
            id: id.into(),
            name: id.into(),
            version: None,
            folder: Some(folder.into()),
            size: None,
            last_used: None,
        };
        let mut apps = [
            app("vendor", "/v"),
            app("tool", "/v/tool"),
            app("other", "/vx"),
        ];
        drop_shared_folders(&mut apps);
        let kept: Vec<_> = apps.iter().map(|a| a.folder.is_some()).collect();
        assert_eq!(kept, [false, true, true]);
    }

    #[test]
    fn a_startup_entry_is_on_until_windows_says_it_was_switched_off() {
        assert!(startup_approved(None));
        assert!(startup_approved(Some(&[2, 0, 0, 0])));
        assert!(startup_approved(Some(&[6, 0, 0, 0])));
        assert!(!startup_approved(Some(&[3, 0, 0, 0, 1, 2, 3, 4])));
    }

    #[test]
    fn a_shared_folder_is_never_an_apps_own() {
        for own in [
            r"C:\Program Files\VideoLAN\VLC",
            r"C:\Program Files\7-Zip\",
            r"D:\Games",
            r"C:\Users\zoe\AppData\Local\Programs\Code",
        ] {
            assert!(own_install_folder(own), "{own}");
        }
        for shared in [
            "",
            r"C:\",
            "C:",
            r"C:\Program Files",
            r"C:\Program Files (x86)\",
            r"C:\Program Files\Common Files",
            r"C:\Windows\System32\drivers",
            r"C:\Users\zoe",
            r"C:\ProgramData",
            r"\\server\share\app",
            r"C:\Foo\..\..",
            r"C:\..\..\Windows",
            "relative",
        ] {
            assert!(!own_install_folder(shared), "{shared}");
        }
    }

    #[test]
    fn a_program_belongs_to_the_outermost_app() {
        assert_eq!(
            app_of_program("/Applications/A B.app/Contents/Library/Helper.app/Contents/MacOS/x"),
            Some("A B")
        );
        assert_eq!(app_of_program("/usr/local/bin/tool"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_launch_agents_that_start_by_themselves_count() {
        let job = |more: &str| {
            let text = format!(
                "<plist version=\"1.0\"><dict><key>Label</key><string>com.x.agent</string>\
                 <key>ProgramArguments</key><array><string>/Applications/X.app/Contents/MacOS/h</string></array>\
                 {more}</dict></plist>"
            );
            native::launch_agent(text.as_bytes(), false)
        };
        let started = job("<key>RunAtLoad</key><true/>").unwrap();
        assert_eq!(
            (started.id.as_str(), started.name.as_str(), started.enabled),
            ("com.x.agent", "X", true)
        );
        let off = job("<key>RunAtLoad</key><true/><key>Disabled</key><true/>").unwrap();
        assert!(!off.enabled);
        assert!(job("<key>KeepAlive</key><dict/>").is_some());
        assert_eq!(job("<key>StartInterval</key><integer>60</integer>"), None);
        assert_eq!(job("<key>RunAtLoad</key><false/>"), None);
    }

    #[test]
    fn folders_are_measured_with_everything_inside() {
        let dir = tempfile::tempdir().unwrap();
        #[allow(clippy::disallowed_methods)] // test fixture
        {
            std::fs::create_dir_all(dir.path().join("a/deep")).unwrap();
            std::fs::write(dir.path().join("a/deep/file"), vec![7u8; 100_000]).unwrap();
            std::fs::create_dir_all(dir.path().join("empty")).unwrap();
        }
        let sizes = folder_sizes(&[
            dir.path().join("a"),
            dir.path().join("missing"),
            dir.path().join("empty"),
        ]);
        assert!(sizes[0].unwrap() >= 90_000, "{sizes:?}");
        assert_eq!(sizes[1..], [None, Some(0)]);
    }

    #[test]
    fn this_computer_answers() {
        let home = tempfile::tempdir().unwrap();
        let apps = app_details(home.path()).unwrap();
        let ids: HashSet<_> = apps.iter().map(|a| &a.id).collect();
        assert_eq!(ids.len(), apps.len(), "one entry per app");
        assert!(apps.iter().all(|a| !a.name.trim().is_empty()));
        assert!(startup_items(home.path()).is_ok());
    }
}
