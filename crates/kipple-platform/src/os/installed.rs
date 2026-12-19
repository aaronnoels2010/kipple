// SPDX-License-Identifier: GPL-3.0-or-later
//! Parsers for what each OS keeps about installed apps (the `InstalledApps` port, ARCHITECTURE
//! §8). They are plain functions over text, compiled and tested on every OS; each adapter feeds
//! them what it reads. Which parsers an OS uses is that adapter's business, hence `dead_code`.
#![allow(dead_code)]

use std::collections::HashSet;

use kipple_core::detect::InstalledApp;

/// The installed packages in a dpkg `status` file: paragraphs of `Field: value` lines. Only
/// packages whose `Status` ends in `installed` count (not `config-files` or `not-installed`).
pub(crate) fn parse_dpkg_status(text: &str) -> Vec<InstalledApp> {
    text.split("\n\n")
        .filter_map(|paragraph| {
            let (mut name, mut version, mut installed) = (None, None, false);
            for line in paragraph.lines() {
                // Continuation lines (descriptions) start with a space.
                if line.starts_with([' ', '\t']) {
                    continue;
                }
                match line.split_once(':') {
                    Some(("Package", v)) => name = Some(v.trim()),
                    Some(("Version", v)) => version = Some(v.trim()),
                    Some(("Status", v)) => {
                        installed = v.split_whitespace().last() == Some("installed");
                    }
                    _ => {}
                }
            }
            let name = name.filter(|n| !n.is_empty())?;
            installed.then(|| InstalledApp {
                id: name.to_owned(),
                name: name.to_owned(),
                version: version.map(str::to_owned),
            })
        })
        .collect()
}

/// `rpm -qa --qf '%{NAME}\t%{VERSION}\n'` output.
pub(crate) fn parse_rpm_list(text: &str) -> Vec<InstalledApp> {
    text.lines()
        .filter_map(|line| {
            let (name, version) = line.split_once('\t')?;
            (!name.is_empty()).then(|| InstalledApp {
                id: name.to_owned(),
                name: name.to_owned(),
                version: Some(version.to_owned()).filter(|v| !v.is_empty()),
            })
        })
        .collect()
}

/// An application's `.desktop` file (`file_stem` is its name without `.desktop`, which is the
/// application ID). Only `Type=Application` entries count; the name is the plain `Name=` of the
/// `[Desktop Entry]` group, not a translated `Name[nl]=`.
pub(crate) fn parse_desktop_entry(file_stem: &str, text: &str) -> Option<InstalledApp> {
    let (mut in_entry, mut name, mut is_app) = (false, None, false);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Name" => name = Some(value.trim()),
                "Type" => is_app = value.trim() == "Application",
                _ => {}
            }
        }
    }
    let name = name.filter(|n| !n.is_empty())?;
    (is_app && !file_stem.is_empty()).then(|| InstalledApp {
        id: file_stem.to_owned(),
        name: name.to_owned(),
        version: None,
    })
}

/// One `Uninstall` registry key of Windows (`id` is the key's name). Entries without a display
/// name, system components and updates (which name a parent) are not apps a user installed.
pub(crate) fn uninstall_entry(
    id: &str,
    display_name: Option<String>,
    display_version: Option<String>,
    system_component: bool,
    has_parent: bool,
) -> Option<InstalledApp> {
    let name = display_name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())?;
    (!system_component && !has_parent).then(|| InstalledApp {
        id: id.to_owned(),
        name,
        version: display_version.filter(|v| !v.is_empty()),
    })
}

/// The apps with the first occurrence of each ID kept (a later source repeats what an earlier
/// one said: the same app in `/Applications` and the registry, or the package and its desktop file).
pub(crate) fn unique(apps: impl IntoIterator<Item = InstalledApp>) -> Vec<InstalledApp> {
    let mut seen = HashSet::new();
    apps.into_iter()
        .filter(|a| seen.insert(a.id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpkg_status_lists_installed_packages_only() {
        let status = "Package: firefox\nStatus: install ok installed\nVersion: 120.0\nDescription: Web\n browser\n\n\
                      Package: old\nStatus: deinstall ok config-files\nVersion: 1\n\n\
                      Package: want\nStatus: install ok not-installed\n\n\
                      Package: vlc\nStatus: install ok installed\nVersion: 3.0.20-1\n";
        let apps = parse_dpkg_status(status);
        assert_eq!(
            apps.iter()
                .map(|a| (a.id.as_str(), a.version.as_deref()))
                .collect::<Vec<_>>(),
            [("firefox", Some("120.0")), ("vlc", Some("3.0.20-1"))]
        );
    }

    #[test]
    fn rpm_lists_name_and_version() {
        let apps = parse_rpm_list("bash\t5.2\nnoversion\t\n\nbroken line\n");
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].version.as_deref(), Some("5.2"));
        assert_eq!(apps[1].version, None);
    }

    #[test]
    fn desktop_entries_give_the_plain_name_of_an_application() {
        let text = "[Desktop Entry]\nType=Application\nName[nl]=Rekenmachine\nName=Calculator\n\
                    [Desktop Action new]\nName=Other\n";
        let app = parse_desktop_entry("org.gnome.Calculator", text).unwrap();
        assert_eq!(
            (app.id.as_str(), app.name.as_str()),
            ("org.gnome.Calculator", "Calculator")
        );
        assert_eq!(
            parse_desktop_entry("x", "[Desktop Entry]\nType=Link\nName=X\n"),
            None
        );
        assert_eq!(
            parse_desktop_entry("x", "[Desktop Entry]\nType=Application\n"),
            None
        );
        assert_eq!(
            parse_desktop_entry("", "[Desktop Entry]\nType=Application\nName=X\n"),
            None
        );
    }

    #[test]
    fn uninstall_entries_skip_components_and_updates() {
        let entry = |name: Option<&str>, system, parent| {
            uninstall_entry(
                "k",
                name.map(str::to_owned),
                Some("1.0".into()),
                system,
                parent,
            )
        };
        assert_eq!(entry(Some(" Slack "), false, false).unwrap().name, "Slack");
        assert_eq!(entry(None, false, false), None);
        assert_eq!(entry(Some("Hidden"), true, false), None);
        assert_eq!(entry(Some("KB123 Update"), false, true), None);
    }

    #[test]
    fn the_first_source_of_an_id_wins() {
        let app = |id: &str, name: &str| InstalledApp {
            id: id.into(),
            name: name.into(),
            version: None,
        };
        let apps = unique([app("a", "first"), app("b", "x"), app("a", "second")]);
        assert_eq!(
            apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["first", "x"]
        );
    }
}
