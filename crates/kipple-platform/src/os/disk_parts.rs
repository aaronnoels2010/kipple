// SPDX-License-Identifier: GPL-3.0-or-later
//! What a disk is divided into for "The whole disk" (FUNCTIONAL_PLAN §9a, ADR-0009): every folder
//! of the home folder, hidden ones too, what each app keeps, and the shared folders. Only shown,
//! never offered: what may go is up to [`super::caches`].

use std::path::{Path, PathBuf};

use super::caches::subfolders;
use crate::Os;

/// What a part is, for the sentence the UI says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// A folder the user sees in the home folder.
    Folder,
    /// A hidden folder of a program Kipple doesn't know.
    Hidden,
    /// What an app keeps: its data and its caches.
    AppData,
    /// Containers and virtual machines: they can hold databases.
    Containers,
    /// Packages a developer tool downloads.
    Packages,
    /// Tools to make software, with their add-ons and indexes.
    DevTools,
    AiModels,
    PhoneBackups,
    /// The installed apps.
    Apps,
    /// Folders the system and all users share.
    System,
}

impl PartKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Hidden => "hidden",
            Self::AppData => "app_data",
            Self::Containers => "containers",
            Self::Packages => "packages",
            Self::DevTools => "dev_tools",
            Self::AiModels => "ai_models",
            Self::PhoneBackups => "phone_backups",
            Self::Apps => "apps",
            Self::System => "system",
        }
    }
}

/// Folders that belong together. `Apps` and `System` are one each, without a name of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskPart {
    pub name: String,
    pub kind: PartKind,
    pub folders: Vec<PathBuf>,
}

/// The folder names of programs that can take much: lower case, without a dot in front.
const KNOWN: &[(&str, PartKind, &[&str])] = &[
    ("Colima", PartKind::Containers, &["colima", "lima"]),
    (
        "Docker",
        PartKind::Containers,
        &["docker", "docker desktop"],
    ),
    ("Podman", PartKind::Containers, &["containers", "podman"]),
    (
        "Rancher Desktop",
        PartKind::Containers,
        &["rancher-desktop", "rd"],
    ),
    ("OrbStack", PartKind::Containers, &["orbstack"]),
    ("npm", PartKind::Packages, &["npm", "npm-cache"]),
    ("pnpm", PartKind::Packages, &["pnpm", "pnpm-store"]),
    ("Yarn", PartKind::Packages, &["yarn"]),
    ("Bun", PartKind::Packages, &["bun"]),
    ("NuGet", PartKind::Packages, &["nuget"]),
    ("Gradle", PartKind::Packages, &["gradle"]),
    ("Maven", PartKind::Packages, &["m2"]),
    ("Cargo", PartKind::Packages, &["cargo"]),
    ("Go", PartKind::Packages, &["go", "go-build"]),
    ("pip", PartKind::Packages, &["pip"]),
    ("uv", PartKind::Packages, &["uv"]),
    (
        "Conda",
        PartKind::Packages,
        &["conda", "miniconda3", "anaconda3"],
    ),
    ("Rust", PartKind::DevTools, &["rustup"]),
    ("Android", PartKind::DevTools, &["android"]),
    ("Xcode", PartKind::DevTools, &["developer"]),
    ("JetBrains", PartKind::DevTools, &["jetbrains"]),
    (
        "Visual Studio Code",
        PartKind::DevTools,
        &["vscode", "code"],
    ),
    (
        "Playwright",
        PartKind::DevTools,
        &["ms-playwright", "ms-playwright-go"],
    ),
    ("Ollama", PartKind::AiModels, &["ollama"]),
    ("LM Studio", PartKind::AiModels, &["lmstudio", "lm-studio"]),
    ("Hugging Face", PartKind::AiModels, &["huggingface"]),
    ("iPhone and iPad", PartKind::PhoneBackups, &["mobilesync"]),
];

/// Where a folder was found, when its name isn't known.
fn part(folder: &Path, other: PartKind) -> Option<(String, PartKind)> {
    let name = folder.file_name()?.to_string_lossy();
    // In the home folder a plain name is the user's own, whatever it is: "go" can be a game.
    if other != PartKind::Folder {
        let plain = name.trim_start_matches('.').to_lowercase();
        if let Some((label, kind, _)) = KNOWN.iter().find(|k| k.2.contains(&plain.as_str())) {
            return Some(((*label).into(), *kind));
        }
    }
    Some((name.into_owned(), other))
}

/// The parts of the disk with `home`. Left out, because the system would ask the user first or
/// fetch files from the cloud: the folders in [`asks_first`], and on macOS what is in the
/// Library beside `LIBRARY`.
pub fn disk_parts(os: Os, home: &Path) -> Vec<DiskPart> {
    /// Each app has a folder in these.
    const MACOS: &[&str] = &["Library/Application Support", "Library/Caches", ".cache"];
    /// Contacts, calls, permissions and cloud files: guarded by macOS, and none of our business.
    const PRIVATE: &[&str] = &[
        "AddressBook",
        "CallHistoryDB",
        "CallHistoryTransactions",
        "CloudDocs",
        "FileProvider",
        "com.apple.TCC",
    ];
    const WINDOWS: &[&str] = &["AppData/Local", "AppData/LocalLow", "AppData/Roaming"];
    const LINUX: &[&str] = &[".cache", ".config", ".local/share", ".var/app"];
    const LIBRARY: &[&str] = &["Developer", "Android", "Logs", "pnpm", "Python", "Java"];

    let Ok(home) = super::canonical(home) else {
        return Vec::new();
    };
    let shared = match os {
        Os::MacOs => MACOS,
        Os::Windows => WINDOWS,
        Os::Linux => LINUX,
    };
    let mut found: Vec<(PathBuf, PartKind)> = Vec::new();
    for folder in subfolders(&home) {
        let Some(name) = folder.file_name().map(|n| n.to_string_lossy()) else {
            continue;
        };
        // Its insides come below.
        let split = shared.iter().any(|s| s.split('/').next() == Some(&*name));
        if name == "Applications" && os == Os::MacOs {
            found.push((folder, PartKind::Apps));
        } else if !split && !asks_first(os, &name) {
            let hidden = name.starts_with('.');
            let kind = if hidden {
                PartKind::Hidden
            } else {
                PartKind::Folder
            };
            found.push((folder, kind));
        }
    }
    for place in shared {
        let apps = subfolders(&home.join(place));
        // `.local/bin` and the like: small, but not nowhere.
        let apps = apps.into_iter().filter(|f| {
            f.file_name()
                .is_none_or(|n| !PRIVATE.contains(&&*n.to_string_lossy()))
        });
        found.extend(apps.map(|f| (f, PartKind::AppData)));
    }
    if os == Os::MacOs {
        let library = LIBRARY.iter().map(|name| home.join("Library").join(name));
        found.extend(
            library
                .filter(|f| f.is_dir())
                .map(|f| (f, PartKind::AppData)),
        );
    }
    let mut parts: Vec<DiskPart> = Vec::new();
    for (folder, other) in found {
        let Some((name, kind)) = part(&folder, other) else {
            continue;
        };
        add(&mut parts, name, kind, folder);
    }
    for (folder, kind) in everyones(os) {
        if folder.is_dir() && same_disk(&folder, &home) && !home.starts_with(&folder) {
            add(&mut parts, String::new(), kind, folder);
        }
    }
    parts
}

/// One app has a folder in several places: one part. The user's own folders are never merged.
fn add(parts: &mut Vec<DiskPart>, name: String, kind: PartKind, folder: PathBuf) {
    // The installed apps in the home folder go with the others.
    let name = if kind == PartKind::Apps {
        String::new()
    } else {
        name
    };
    let same = parts
        .iter_mut()
        .find(|p| kind != PartKind::Folder && p.kind == kind && p.name.eq_ignore_ascii_case(&name));
    match same {
        Some(part) => part.folders.push(folder),
        None => parts.push(DiskPart {
            name,
            kind,
            folders: vec![folder],
        }),
    }
}

/// Folders in the home folder that aren't read by walking: macOS asks the user for each, and
/// OneDrive's can be only in the cloud. As a Location their size is known all the same.
fn asks_first(os: Os, name: &str) -> bool {
    match os {
        Os::MacOs => [
            "Desktop",
            "Documents",
            "Downloads",
            "Movies",
            "Music",
            "Pictures",
            ".Trash",
        ]
        .contains(&name),
        Os::Windows => name.starts_with("OneDrive"),
        Os::Linux => false,
    }
}

fn everyones(os: Os) -> Vec<(PathBuf, PartKind)> {
    let unix = |apps: &[&str], system: &[&str]| {
        let of = |paths: &[&str], kind| -> Vec<_> {
            paths.iter().map(|p| (PathBuf::from(p), kind)).collect()
        };
        [of(apps, PartKind::Apps), of(system, PartKind::System)].concat()
    };
    match os {
        Os::MacOs => unix(
            &["/Applications"],
            &[
                "/Library",
                "/private/var",
                "/opt",
                "/usr/local",
                "/Users/Shared",
            ],
        ),
        Os::Linux => unix(&["/opt"], &["/usr", "/var"]),
        Os::Windows => [
            ("ProgramFiles", PartKind::Apps),
            ("ProgramFiles(x86)", PartKind::Apps),
            ("ProgramData", PartKind::System),
            ("SystemRoot", PartKind::System),
        ]
        .into_iter()
        .filter_map(|(name, kind)| Some((std::env::var_os(name)?.into(), kind)))
        .collect(),
    }
}

#[cfg(unix)]
fn same_disk(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    dev(a).is_some_and(|d| dev(b) == Some(d))
}
#[cfg(windows)]
fn same_disk(a: &Path, b: &Path) -> bool {
    use std::path::{Component, Prefix};
    let drive = |p: &Path| match p.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(d.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    };
    drive(a).is_some_and(|d| drive(b) == Some(d))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real folders
mod tests {
    use super::*;

    fn parts(os: Os, folders: &[&str]) -> Vec<(String, &'static str, usize)> {
        let dir = tempfile::tempdir().unwrap();
        for folder in folders {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        disk_parts(os, dir.path())
            .into_iter()
            .filter(|p| !p.name.is_empty())
            .map(|p| (p.name, p.kind.code(), p.folders.len()))
            .collect()
    }

    #[test]
    fn hidden_folders_show_and_an_apps_folders_are_one_part() {
        let found = parts(
            Os::MacOs,
            &[
                ".colima",
                ".superset",
                "go",
                "Library/Caches/JetBrains",
                "Library/Application Support/JetBrains",
                ".cache/huggingface",
            ],
        );
        for expected in [
            ("Colima", "containers", 1),
            (".superset", "hidden", 1),
            ("go", "folder", 1),
            ("JetBrains", "dev_tools", 2),
            ("Hugging Face", "ai_models", 1),
        ] {
            let (name, kind, folders) = expected;
            assert!(found.contains(&(name.into(), kind, folders)), "{found:?}");
        }
        assert_eq!(found.len(), 5);
    }

    #[test]
    fn what_macos_asks_about_first_is_left_out() {
        let asks = [
            "Documents",
            "Pictures",
            ".Trash",
            "Library/Containers/com.example",
            "Library/Mail",
            "Library/Application Support/AddressBook",
        ];
        assert_eq!(parts(Os::MacOs, &asks), []);
        assert_eq!(parts(Os::Windows, &["OneDrive - Work"]), []);
        assert_eq!(parts(Os::Linux, &["Documents"]).len(), 1);
    }

    #[test]
    fn every_name_is_known_once() {
        let mut names: Vec<_> = KNOWN.iter().flat_map(|k| k.2).collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
        assert!(names.iter().all(|n| **n == n.to_lowercase()));
    }
}
