// SPDX-License-Identifier: GPL-3.0-or-later
//! The caches Kipple knows (FUNCTIONAL_PLAN §9a, ADR-0009): what they are for, and which exact
//! folders may go. An app keeps the user's own data beside its cache (JetBrains: the local
//! history), so a rule names the parts that are rebuilt, never the app's whole folder. What no
//! rule names is only shown. The rules are data, tested on every OS.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::{Os, PortError, PortResult};

/// What happens when the folder is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheEffect {
    /// The app builds it again from what is on the computer.
    Rebuilt,
    /// The app downloads it again when it needs it.
    Downloaded,
    /// It holds more than a cache: only its own app can clean it up. Never offered.
    OwnTool,
}

impl CacheEffect {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Rebuilt => "rebuilt",
            Self::Downloaded => "downloaded",
            Self::OwnTool => "own_tool",
        }
    }
}

struct Rule {
    id: &'static str,
    /// A product name: the same in every language.
    name: &'static str,
    effect: CacheEffect,
    /// Its programs, lower case: the cache stays while one runs. Command-line tools that run
    /// inside another program (npm in Node) can't be told apart and aren't listed.
    programs: &'static [&'static str],
    /// Folders under the home folder; `*` is any one folder.
    macos: &'static [&'static str],
    windows: &'static [&'static str],
    linux: &'static [&'static str],
}

const NONE: &[&str] = &[];

#[rustfmt::skip]
const RULES: &[Rule] = &[
    Rule {
        id: "jetbrains", name: "JetBrains IDEs", effect: CacheEffect::Rebuilt,
        programs: &["intellij idea", "idea", "rider", "pycharm", "webstorm", "datagrip", "goland", "clion",
            "phpstorm", "rubymine", "rustrover", "dataspell", "aqua", "fleet", "writerside", "jbr"],
        // Not `LocalHistory`, `fileHistory`, `projects`…: the user's own, or not known.
        macos: &["Library/Caches/JetBrains/*/caches", "Library/Caches/JetBrains/*/index"],
        windows: &["AppData/Local/JetBrains/*/caches", "AppData/Local/JetBrains/*/index"],
        linux: &[".cache/JetBrains/*/caches", ".cache/JetBrains/*/index"],
    },
    Rule {
        id: "xcode", name: "Xcode", effect: CacheEffect::Rebuilt, programs: &["xcode", "xcodebuild"],
        macos: &["Library/Developer/Xcode/DerivedData"], windows: NONE, linux: NONE,
    },
    Rule {
        id: "chrome", name: "Google Chrome", effect: CacheEffect::Downloaded, programs: &["google chrome", "chrome"],
        macos: &["Library/Caches/Google/Chrome/*/Cache", "Library/Caches/Google/Chrome/*/Code Cache"],
        windows: &["AppData/Local/Google/Chrome/User Data/*/Cache", "AppData/Local/Google/Chrome/User Data/*/Code Cache"],
        linux: &[".cache/google-chrome/*/Cache", ".cache/google-chrome/*/Code Cache"],
    },
    Rule {
        id: "edge", name: "Microsoft Edge", effect: CacheEffect::Downloaded, programs: &["microsoft edge", "msedge"],
        macos: &["Library/Caches/Microsoft Edge/*/Cache", "Library/Caches/Microsoft Edge/*/Code Cache"],
        windows: &["AppData/Local/Microsoft/Edge/User Data/*/Cache", "AppData/Local/Microsoft/Edge/User Data/*/Code Cache"],
        linux: &[".cache/microsoft-edge/*/Cache", ".cache/microsoft-edge/*/Code Cache"],
    },
    Rule {
        id: "brave", name: "Brave", effect: CacheEffect::Downloaded, programs: &["brave browser", "brave"],
        macos: &["Library/Caches/BraveSoftware/Brave-Browser/*/Cache", "Library/Caches/BraveSoftware/Brave-Browser/*/Code Cache"],
        windows: &["AppData/Local/BraveSoftware/Brave-Browser/User Data/*/Cache", "AppData/Local/BraveSoftware/Brave-Browser/User Data/*/Code Cache"],
        linux: &[".cache/BraveSoftware/Brave-Browser/*/Cache", ".cache/BraveSoftware/Brave-Browser/*/Code Cache"],
    },
    Rule {
        id: "vivaldi", name: "Vivaldi", effect: CacheEffect::Downloaded, programs: &["vivaldi"],
        macos: &["Library/Caches/Vivaldi/*/Cache", "Library/Caches/Vivaldi/*/Code Cache"],
        windows: &["AppData/Local/Vivaldi/User Data/*/Cache", "AppData/Local/Vivaldi/User Data/*/Code Cache"],
        linux: &[".cache/vivaldi/*/Cache", ".cache/vivaldi/*/Code Cache"],
    },
    Rule {
        id: "opera", name: "Opera", effect: CacheEffect::Downloaded, programs: &["opera"],
        macos: &["Library/Caches/com.operasoftware.Opera/*/Cache", "Library/Caches/com.operasoftware.Opera/*/Code Cache"],
        windows: NONE, linux: NONE,
    },
    Rule {
        id: "arc", name: "Arc", effect: CacheEffect::Downloaded, programs: &["arc"],
        macos: &["Library/Caches/Arc/User Data/*/Cache", "Library/Caches/Arc/User Data/*/Code Cache"],
        windows: NONE, linux: NONE,
    },
    Rule {
        id: "dia", name: "Dia", effect: CacheEffect::Downloaded, programs: &["dia"],
        macos: &["Library/Caches/Dia/User Data/*/Cache", "Library/Caches/Dia/User Data/*/Code Cache"],
        windows: NONE, linux: NONE,
    },
    Rule {
        id: "firefox", name: "Firefox", effect: CacheEffect::Downloaded, programs: &["firefox"],
        macos: &["Library/Caches/Firefox/Profiles/*/cache2"],
        windows: &["AppData/Local/Mozilla/Firefox/Profiles/*/cache2"],
        linux: &[".cache/mozilla/firefox/*/cache2"],
    },
    Rule {
        id: "zen", name: "Zen Browser", effect: CacheEffect::Downloaded, programs: &["zen", "zen browser"],
        macos: &["Library/Caches/zen/Profiles/*/cache2"],
        windows: &["AppData/Local/zen/Profiles/*/cache2"],
        linux: &[".cache/zen/*/cache2"],
    },
    Rule {
        // Not `_npx`: tools can be running from there.
        id: "npm", name: "npm", effect: CacheEffect::Downloaded, programs: NONE,
        macos: &[".npm/_cacache"], windows: &["AppData/Local/npm-cache/_cacache"], linux: &[".npm/_cacache"],
    },
    Rule {
        id: "yarn", name: "Yarn", effect: CacheEffect::Downloaded, programs: NONE,
        macos: &["Library/Caches/Yarn"], windows: &["AppData/Local/Yarn/Cache"], linux: &[".cache/yarn"],
    },
    Rule {
        id: "pip", name: "pip", effect: CacheEffect::Downloaded, programs: NONE,
        macos: &["Library/Caches/pip"], windows: &["AppData/Local/pip/Cache"], linux: &[".cache/pip"],
    },
    Rule {
        id: "cargo", name: "Cargo", effect: CacheEffect::Downloaded, programs: &["cargo", "rustc", "rust-analyzer"],
        macos: &[".cargo/registry/cache", ".cargo/registry/src"],
        windows: &[".cargo/registry/cache", ".cargo/registry/src"],
        linux: &[".cargo/registry/cache", ".cargo/registry/src"],
    },
    Rule {
        id: "homebrew", name: "Homebrew", effect: CacheEffect::Downloaded, programs: NONE,
        macos: &["Library/Caches/Homebrew/downloads"], windows: NONE, linux: &[".cache/Homebrew/downloads"],
    },
    // Images, containers and the volumes with the user's databases.
    Rule {
        id: "docker", name: "Docker", effect: CacheEffect::OwnTool, programs: NONE,
        // macOS asks the user before an app may look in another app's container: not measured.
        macos: NONE, windows: &["AppData/Local/Docker/wsl"], linux: NONE,
    },
    // Links from projects can point into these, or a command has to fetch them again.
    Rule {
        id: "pnpm", name: "pnpm", effect: CacheEffect::OwnTool, programs: NONE,
        macos: &["Library/pnpm/store"], windows: &["AppData/Local/pnpm/store"], linux: &[".local/share/pnpm/store"],
    },
    Rule {
        id: "uv", name: "uv", effect: CacheEffect::OwnTool, programs: NONE,
        macos: &[".cache/uv"], windows: &["AppData/Local/uv/cache"], linux: &[".cache/uv"],
    },
    Rule {
        id: "huggingface", name: "Hugging Face", effect: CacheEffect::OwnTool, programs: NONE,
        macos: &[".cache/huggingface"], windows: &[".cache/huggingface"], linux: &[".cache/huggingface"],
    },
    Rule {
        id: "playwright", name: "Playwright", effect: CacheEffect::OwnTool, programs: NONE,
        macos: &["Library/Caches/ms-playwright"], windows: &["AppData/Local/ms-playwright"], linux: &[".cache/ms-playwright"],
    },
];

/// A known cache that is on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownCache {
    pub id: &'static str,
    pub name: &'static str,
    pub effect: CacheEffect,
    programs: &'static [&'static str],
    /// Real folders, no links: what goes, and nothing else.
    pub folders: Vec<PathBuf>,
}

impl KnownCache {
    /// Kipple may offer to remove it.
    pub fn removable(&self) -> bool {
        self.effect != CacheEffect::OwnTool
    }

    /// One of its programs is in `programs` ([`running_programs`]).
    pub fn in_use(&self, programs: &[PathBuf]) -> bool {
        programs.iter().any(|p| runs(self.programs, p))
    }
}

/// The known caches in the home folder `home`.
pub fn known_caches(os: Os, home: &Path) -> Vec<KnownCache> {
    // The Validator compares real paths.
    let Ok(home) = super::canonical(home) else {
        return Vec::new();
    };
    RULES
        .iter()
        .filter_map(|rule| {
            let patterns = match os {
                Os::MacOs => rule.macos,
                Os::Windows => rule.windows,
                Os::Linux => rule.linux,
            };
            let folders: Vec<_> = patterns.iter().flat_map(|p| expand(&home, p)).collect();
            (!folders.is_empty()).then_some(KnownCache {
                id: rule.id,
                name: rule.name,
                effect: rule.effect,
                programs: rule.programs,
                folders,
            })
        })
        .collect()
}

/// The folders `pattern` stands for. A link on the way ends the search: the cache is elsewhere,
/// where the rules say nothing.
fn expand(home: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut found = vec![home.to_path_buf()];
    for part in pattern.split('/') {
        found = found
            .into_iter()
            .flat_map(|dir| match part {
                "*" => subfolders(&dir),
                name => vec![dir.join(name)],
            })
            .filter(|dir| std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()))
            .collect();
    }
    found
}

pub(super) fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    folders.sort();
    folders
}

/// The other folders in the system's cache folder, to show and never to offer. Windows has no
/// such folder: apps keep caches and data together there.
pub fn cache_folders(os: Os, home: &Path) -> Vec<PathBuf> {
    match os {
        Os::MacOs => subfolders(&home.join("Library/Caches")),
        Os::Linux => subfolders(&home.join(".cache")),
        Os::Windows => Vec::new(),
    }
}

/// The programs that run now, never an empty list: that would mean that nothing runs. One whose file the system doesn't tell is there by its name.
pub fn running_programs() -> PortResult<Vec<PathBuf>> {
    let mut system = System::new().map_err(|_| PortError::Unsupported)?;
    let what = ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::OnlyIfNotSet)
        .without_tasks();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    let programs: Vec<PathBuf> = system
        .processes()
        .values()
        .map(|p| p.exe().map_or_else(|| p.name().into(), Path::to_path_buf))
        .collect();
    if programs.is_empty() {
        return Err(PortError::Unsupported);
    }
    Ok(programs)
}

/// Whether `program` is one of `names`: a part of its path is that name, or starts with it and
/// goes on with something else than a letter (`idea64.exe`, `Google Chrome Helper`).
fn runs(names: &[&str], program: &Path) -> bool {
    let is = |part: &OsStr| {
        let part = part.to_string_lossy().to_lowercase();
        names.iter().any(|name| {
            part.strip_prefix(name)
                .is_some_and(|rest| !rest.starts_with(char::is_alphabetic))
        })
    };
    program.components().any(|c| match c {
        Component::Normal(part) => is(part),
        _ => false,
    })
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real folders
mod tests {
    use super::*;

    fn home(folders: &[&str]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = super::super::canonical(dir.path()).unwrap();
        for folder in folders {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        (dir, home)
    }

    #[test]
    fn only_the_parts_an_app_rebuilds_are_found() {
        let (_dir, home) = home(&[
            "Library/Caches/JetBrains/Rider2025.1/caches",
            "Library/Caches/JetBrains/Rider2025.1/index",
            "Library/Caches/JetBrains/Rider2025.1/LocalHistory",
            "Library/Caches/JetBrains/Toolbox",
            "Library/Caches/Unknown",
            ".npm/_npx",
        ]);
        let known = known_caches(Os::MacOs, &home);
        assert_eq!(known.len(), 1);
        let rider = home.join("Library/Caches/JetBrains/Rider2025.1");
        assert_eq!(known[0].id, "jetbrains");
        assert_eq!(
            known[0].folders,
            [rider.join("caches"), rider.join("index")]
        );
        assert_eq!(cache_folders(Os::MacOs, &home).len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_on_the_way_is_not_followed() {
        let (_dir, home) = home(&["elsewhere/_cacache", "elsewhere/pip", ".cache"]);
        std::os::unix::fs::symlink(home.join("elsewhere"), home.join(".npm")).unwrap();
        std::os::unix::fs::symlink(home.join("elsewhere/pip"), home.join(".cache/pip")).unwrap();
        assert_eq!(known_caches(Os::Linux, &home), []);
        assert!(cache_folders(Os::Linux, &home).is_empty());
    }

    /// The rules decide what may be deleted: each must name a folder of one app, deep enough to
    /// hold nothing else, and never one that is known to hold the user's own data.
    #[test]
    fn every_rule_is_narrow() {
        let mut ids: Vec<_> = RULES.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), RULES.len());
        for rule in RULES {
            for pattern in [rule.macos, rule.windows, rule.linux].concat() {
                let parts: Vec<_> = pattern.split('/').collect();
                assert!(parts.len() >= 2, "{pattern}");
                assert!(!parts.contains(&"..") && !parts.contains(&""), "{pattern}");
                let last = *parts.last().unwrap();
                assert!(
                    !last.contains('*'),
                    "{pattern} would take whatever is there"
                );
                if rule.effect != CacheEffect::OwnTool {
                    let general = [
                        "Library",
                        "Caches",
                        ".cache",
                        "Local",
                        "User Data",
                        "JetBrains",
                    ];
                    assert!(!general.contains(&last), "{pattern}");
                }
            }
        }
    }

    #[test]
    fn a_running_app_keeps_its_cache() {
        let runs = |names: &[&str], path: &str| runs(names, Path::new(path));
        let idea = &["idea", "intellij idea", "jbr"][..];
        assert!(runs(
            idea,
            "/Applications/IntelliJ IDEA.app/Contents/MacOS/idea"
        ));
        assert!(runs(idea, "/opt/idea/jbr/bin/java"));
        assert!(runs(idea, "idea64.exe"));
        assert!(!runs(idea, "/usr/bin/java"));
        assert!(!runs(
            &["arc"],
            "/System/Applications/Utilities/Archive Utility.app"
        ));
        assert!(runs(&["arc"], "/Applications/Arc.app/Contents/MacOS/Arc"));
        assert!(!running_programs().unwrap().is_empty());
    }
}
