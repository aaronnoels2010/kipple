// SPDX-License-Identifier: GPL-3.0-or-later
//! Open and reveal (K-2.10): `items_open` and `items_reveal`. The UI sends an Item ID, never a
//! path (ADR-0007). Rust looks the path up, checks that the Item's Location is enabled and
//! online, that the path still lies inside it and still exists, and only then hands it to the OS.
//!
//! Opening a program, an installer or a script runs code. For those Rust answers the first call
//! with a confirmation request holding a single-use token bound to that Item; only a second
//! call that carries the token opens it. The UI cannot open such an Item without having been
//! given the request first, and a token for one Item never opens another. This is not a defence
//! against a webview that is fully compromised (it can read the token and send it back); it
//! stops mistakes and blind calls, and the check never moves into the UI.
//!
//! Opening a cloud-only placeholder makes the OS download it. That is allowed, since the user
//! asked to open it; when a confirmation is shown for one, it says so (`placeholder`).
//!
//! A successful open records an "opened in Kipple" last-used signal (`kipple`), which wins over
//! older OS signals like any newer one.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kipple_core::enrichment::{LastUsedSignal, LastUsedSource};
use kipple_core::item::ItemId;
use kipple_core::location::Location;
use kipple_core::open_risk::open_risk;
use kipple_core::time::Timestamp;
use kipple_platform::ProtectedPaths;
use kipple_preview::Purpose;
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::item_access::{Scope, check_item};
use crate::items::Browse;
use crate::locations::LocationsState;

/// How long a confirmation request stays valid: the user reads the dialog in that time.
const TOKEN_LIFETIME: Duration = Duration::from_secs(120);

/// What the UI asks the user before a risky open.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct OpenConfirmation {
    /// Send this back with `items_open` to confirm. Valid once, for this Item only.
    pub token: String,
    /// `executable`, `installer` or `script`.
    pub risk: String,
    pub name: String,
    /// Opening it first downloads it from the cloud.
    pub placeholder: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct OpenOutcome {
    pub opened: bool,
    /// Set when nothing was opened because the user has to confirm first.
    pub confirm: Option<OpenConfirmation>,
}

/// The OS side, behind a trait so tests don't launch anything.
pub trait Launcher {
    fn open(&self, path: &Path) -> Result<(), String>;
    fn reveal(&self, path: &Path) -> Result<(), String>;
}

struct OsLauncher;

impl Launcher for OsLauncher {
    fn open(&self, path: &Path) -> Result<(), String> {
        tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
    }

    fn reveal(&self, path: &Path) -> Result<(), String> {
        tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| e.to_string())
    }
}

/// What identifies the file a confirmation was given for: replacing it changes this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    len: u64,
    modified: Option<std::time::SystemTime>,
    inode: u64,
}

fn fingerprint(path: &Path) -> Option<Fingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some(Fingerprint {
        len: meta.len(),
        modified: meta.modified().ok(),
        inode,
    })
}

struct Pending {
    file: Option<Fingerprint>,
    token: String,
    item: u32,
    issued: Instant,
}

/// The confirmation request waiting for an answer: one at a time, a new one replaces it.
#[derive(Default)]
pub struct OpenState {
    pending: Mutex<Option<Pending>>,
}

impl OpenState {
    fn issue(&self, item: u32, file: Option<Fingerprint>) -> String {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("the OS random source is available");
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(Pending {
            token: token.clone(),
            item,
            file,
            issued: Instant::now(),
        });
        token
    }

    /// Spends the token if it is the pending one, for this Item and this unchanged file, and still
    /// fresh.
    fn redeem(&self, item: u32, file: Option<Fingerprint>, token: &str) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let valid = pending.as_ref().is_some_and(|p| {
            p.item == item
                && p.file == file
                && p.token == token
                && p.issued.elapsed() < TOKEN_LIFETIME
        });
        if valid {
            *pending = None;
        }
        valid
    }
}

/// An Item that passed the checks: safe to hand to the OS.
struct Target {
    item: kipple_index::BrowseItem,
    mime: Option<String>,
}

/// Looks the Item up and checks it is still where the index says, in a Location that is on.
fn resolve(browse: &Browse, scope: Scope, id: u32, purpose: Purpose) -> Result<Target, Coded> {
    let detail = browse
        .with(|db| db.item_detail(ItemId(i64::from(id))))?
        .ok_or_else(|| Coded::new("item_not_found"))?;
    let item = detail.item;
    let location = item.location;
    check_item(scope, location, &item.path, item.kind, purpose)?;
    Ok(Target {
        item,
        mime: detail.mime,
    })
}

/// The first bytes of the file, to tell a program or a script whatever its name. A cloud-only
/// placeholder is not read: that would download it.
fn read_head(path: &Path, placeholder: bool) -> Vec<u8> {
    use std::io::Read;
    if placeholder {
        return Vec::new();
    }
    let mut head = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(512).read_to_end(&mut head);
    }
    head
}

#[cfg(unix)]
fn has_execute_bit(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn has_execute_bit(_path: &Path) -> bool {
    false
}

fn launch_failed(error: &str) -> Coded {
    tracing::warn!(error, "the OS could not open or reveal an item");
    Coded::new("open_failed")
}

/// Opens an Item in its default app, after the user confirmed if it is risky.
pub fn open_item(
    browse: &Browse,
    scope: Scope,
    state: &OpenState,
    launcher: &impl Launcher,
    id: u32,
    token: Option<&str>,
    now: Timestamp,
) -> Result<OpenOutcome, Coded> {
    let target = resolve(browse, scope, id, Purpose::Open)?;
    let item = &target.item;
    let risk = open_risk(
        item.kind,
        &item.name,
        item.category,
        target.mime.as_deref(),
        || read_head(&item.path, item.is_placeholder),
        || has_execute_bit(&item.path),
    );
    let file = fingerprint(&item.path);
    if let Some(risk) = risk
        && !token.is_some_and(|t| state.redeem(id, file, t))
    {
        return Ok(OpenOutcome {
            opened: false,
            confirm: Some(OpenConfirmation {
                token: state.issue(id, file),
                risk: risk.code().to_string(),
                name: item.name.clone(),
                placeholder: item.is_placeholder,
            }),
        });
    }
    launcher.open(&item.path).map_err(|e| launch_failed(&e))?;
    // The file is open; failing to note it must not turn that into an error.
    let signal = LastUsedSignal {
        at: now,
        source: LastUsedSource::Kipple,
    };
    if let Err(e) = browse.with(|db| db.record_last_used(ItemId(i64::from(id)), signal)) {
        tracing::warn!(code = %e.code, "couldn't record that an item was opened");
    }
    Ok(OpenOutcome {
        opened: true,
        confirm: None,
    })
}

/// Shows an Item in Finder, Explorer or the file manager. Revealing never runs anything, so it
/// asks nothing.
pub fn reveal_item(
    browse: &Browse,
    scope: Scope,
    launcher: &impl Launcher,
    id: u32,
) -> Result<(), Coded> {
    let target = resolve(browse, scope, id, Purpose::Reveal)?;
    launcher
        .reveal(&target.item.path)
        .map_err(|e| launch_failed(&e))
}

/// `Some(token)` confirms a request an earlier call returned.
#[tauri::command]
#[specta::specta]
pub async fn items_open(
    app: AppHandle,
    id: u32,
    token: Option<String>,
) -> Result<OpenOutcome, Coded> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<LocationsState>();
        let locations = state.locations();
        let now = Timestamp::from_system_time(std::time::SystemTime::now());
        open_item(
            &app.state::<Browse>(),
            Scope {
                locations: &locations,
                protected: state.protected(),
            },
            &app.state::<OpenState>(),
            &OsLauncher,
            id,
            token.as_deref(),
            now,
        )
    })
    .await
    .map_err(|e| launch_failed(&e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn items_reveal(app: AppHandle, id: u32) -> Result<(), Coded> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<LocationsState>();
        let locations = state.locations();
        reveal_item(
            &app.state::<Browse>(),
            Scope {
                locations: &locations,
                protected: state.protected(),
            },
            &OsLauncher,
            id,
        )
    })
    .await
    .map_err(|e| launch_failed(&e.to_string()))?
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures make real files
mod tests {
    use std::path::PathBuf;

    use kipple_core::category::TypeCategory;
    use kipple_core::identity::{ContentStamp, Identity, VolumeId};
    use kipple_core::item::{Item, ItemKind};
    use kipple_core::location::{
        LocationId, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
    };
    use kipple_index::IndexDb;

    use super::*;

    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<(&'static str, PathBuf)>>,
        fail: bool,
    }

    impl Launcher for Recorder {
        fn open(&self, path: &Path) -> Result<(), String> {
            self.calls.lock().unwrap().push(("open", path.into()));
            if self.fail {
                Err("no app".into())
            } else {
                Ok(())
            }
        }
        fn reveal(&self, path: &Path) -> Result<(), String> {
            self.calls.lock().unwrap().push(("reveal", path.into()));
            Ok(())
        }
    }

    impl Recorder {
        fn count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        browse: Browse,
        locations: Vec<Location>,
        index: PathBuf,
        protected: ProtectedPaths,
    }

    impl Fixture {
        fn scope(&self) -> Scope<'_> {
            Scope {
                locations: &self.locations,
                protected: &self.protected,
            }
        }
    }

    /// The rules of another OS, so the fixtures' temporary folders aren't protected; `own` is.
    fn protected_with(own: &[PathBuf]) -> ProtectedPaths {
        ProtectedPaths::for_os(
            kipple_platform::Os::Windows,
            Path::new("/h"),
            Path::new("C:\\"),
            own,
        )
    }

    fn location(root: &Path, online: bool, enabled: bool) -> Location {
        Location {
            id: LocationId(1),
            path: root.into(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
            enabled,
            volume: VolumeId("v".into()),
            online,
            last_seen_online: None,
            caps: VolumeCaps {
                trash: TrashSupport::Yes,
                case_sensitive: true,
                stable_file_ids: true,
                storage: StorageKind::Ssd,
            },
            in_sync_root: false,
        }
    }

    /// Files named `names` really exist in the Location; the index knows them (id 1, 2, …).
    fn fixture(names: &[&str]) -> Fixture {
        fixture_with(names, false)
    }

    fn fixture_with(names: &[&str], placeholder: bool) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("loc");
        std::fs::create_dir(&root).unwrap();
        let index = dir.path().join("index.db");
        let loc = location(&root, true, true);
        let mut db = IndexDb::open(&index).unwrap();
        db.put_location(&loc).unwrap();
        let items: Vec<_> = names
            .iter()
            .map(|name| {
                let path = root.join(name);
                std::fs::write(&path, b"x").unwrap();
                Item {
                    id: None,
                    location: LocationId(1),
                    kind: ItemKind::File,
                    category: TypeCategory::of(ItemKind::File, name, false),
                    identity: Identity {
                        volume: VolumeId("v".into()),
                        file: None,
                        path,
                    },
                    content: ContentStamp {
                        size: 1,
                        modified: Timestamp(1),
                        changed: None,
                        hash: None,
                    },
                    created: None,
                    is_hidden: false,
                    is_placeholder: placeholder,
                    is_screenshot: false,
                    is_os_metadata: false,
                }
            })
            .collect();
        db.upsert_items(&items, Timestamp(1)).unwrap();
        Fixture {
            _dir: dir,
            root,
            browse: Browse::new(index.clone()),
            locations: vec![loc],
            index,
            protected: protected_with(&[]),
        }
    }

    fn id_of(f: &Fixture, name: &str) -> u32 {
        let db = IndexDb::open(&f.index).unwrap();
        let item = db
            .items_in(LocationId(1), &f.root)
            .unwrap()
            .into_iter()
            .find(|i| i.identity.path.ends_with(name))
            .unwrap();
        u32::try_from(item.id.unwrap().0).unwrap()
    }

    fn open(
        f: &Fixture,
        state: &OpenState,
        l: &Recorder,
        id: u32,
        token: Option<&str>,
    ) -> Result<OpenOutcome, Coded> {
        open_item(
            &f.browse,
            f.scope(),
            state,
            l,
            id,
            token,
            Timestamp::from_secs(500),
        )
    }

    fn last_used(f: &Fixture, id: u32) -> (Option<Timestamp>, Option<String>) {
        let detail = f
            .browse
            .with(|db| db.item_detail(ItemId(i64::from(id))))
            .unwrap()
            .unwrap();
        (detail.item.last_used, detail.last_used_source)
    }

    #[test]
    fn a_plain_file_opens_at_once_and_records_the_use() {
        let f = fixture(&["notes.txt"]);
        let (state, launcher) = (OpenState::default(), Recorder::default());
        let id = id_of(&f, "notes.txt");
        let outcome = open(&f, &state, &launcher, id, None).unwrap();
        assert!(outcome.opened && outcome.confirm.is_none());
        assert_eq!(
            launcher.calls.lock().unwrap()[0],
            ("open", f.root.join("notes.txt"))
        );
        assert_eq!(
            last_used(&f, id),
            (Some(Timestamp::from_secs(500)), Some("kipple".into()))
        );
    }

    #[test]
    fn risky_items_wait_for_a_confirmation_and_open_only_with_its_token() {
        let f = fixture(&["Setup.exe", "run.sh"]);
        let (state, launcher) = (OpenState::default(), Recorder::default());
        let (exe, sh) = (id_of(&f, "Setup.exe"), id_of(&f, "run.sh"));

        let asked = open(&f, &state, &launcher, exe, None).unwrap();
        assert!(!asked.opened);
        let request = asked.confirm.unwrap();
        assert_eq!(
            (request.risk.as_str(), request.name.as_str()),
            ("installer", "Setup.exe")
        );
        assert_eq!(
            launcher.count(),
            0,
            "nothing opens before the user confirms"
        );
        assert_eq!(last_used(&f, exe), (None, None));

        // A made-up token and another Item's token both fail.
        assert!(
            !open(&f, &state, &launcher, exe, Some("guess"))
                .unwrap()
                .opened
        );
        let script_request = open(&f, &state, &launcher, sh, None)
            .unwrap()
            .confirm
            .unwrap();
        assert_eq!(script_request.risk, "script");
        let stale = open(&f, &state, &launcher, exe, Some(&script_request.token)).unwrap();
        assert!(!stale.opened, "a token is bound to its Item");
        assert_eq!(launcher.count(), 0);

        let request = open(&f, &state, &launcher, exe, None)
            .unwrap()
            .confirm
            .unwrap();
        let done = open(&f, &state, &launcher, exe, Some(&request.token)).unwrap();
        assert!(done.opened);
        assert_eq!(launcher.count(), 1);
        assert_eq!(last_used(&f, exe).1.as_deref(), Some("kipple"));
        let again = open(&f, &state, &launcher, exe, Some(&request.token)).unwrap();
        assert!(!again.opened, "a token works once");
    }

    #[test]
    fn a_file_replaced_after_the_question_asks_again() {
        let f = fixture(&["Setup.exe"]);
        let (state, launcher) = (OpenState::default(), Recorder::default());
        let id = id_of(&f, "Setup.exe");
        let request = open(&f, &state, &launcher, id, None)
            .unwrap()
            .confirm
            .unwrap();
        std::fs::write(f.root.join("Setup.exe"), b"something else entirely").unwrap();
        let again = open(&f, &state, &launcher, id, Some(&request.token)).unwrap();
        assert!(!again.opened, "the confirmed file is not the one on disk");
        assert_eq!(launcher.count(), 0);
        let fresh = again.confirm.unwrap();
        assert!(
            open(&f, &state, &launcher, id, Some(&fresh.token))
                .unwrap()
                .opened
        );
    }

    #[test]
    fn the_first_bytes_are_read_at_open_time() {
        let f = fixture(&["notes.txt", "photo.jpg"]);
        let (state, launcher) = (OpenState::default(), Recorder::default());
        let (txt, jpg) = (id_of(&f, "notes.txt"), id_of(&f, "photo.jpg"));
        std::fs::write(f.root.join("notes.txt"), b"#!/bin/sh\nrm -rf x\n").unwrap();
        std::fs::write(f.root.join("photo.jpg"), b"MZ\x90\x00").unwrap();
        let risk = |id| {
            open(&f, &state, &launcher, id, None)
                .unwrap()
                .confirm
                .map(|c| c.risk)
        };
        assert_eq!(risk(txt).as_deref(), Some("script"));
        assert_eq!(risk(jpg).as_deref(), Some("executable"));
        assert_eq!(launcher.count(), 0);
    }

    #[test]
    fn a_token_expires() {
        let state = OpenState::default();
        let token = state.issue(7, None);
        state.pending.lock().unwrap().as_mut().unwrap().issued = Instant::now()
            .checked_sub(TOKEN_LIFETIME + Duration::from_secs(1))
            .unwrap();
        assert!(!state.redeem(7, None, &token));
    }

    #[test]
    fn a_placeholder_confirmation_says_it_will_download() {
        let f = fixture_with(&["cloud.pkg"], true);
        let id = id_of(&f, "cloud.pkg");
        let request = open(&f, &OpenState::default(), &Recorder::default(), id, None)
            .unwrap()
            .confirm
            .unwrap();
        assert!(request.placeholder);
    }

    #[test]
    fn an_item_that_is_gone_offline_or_outside_its_location_is_refused() {
        let mut f = fixture(&["a.txt"]);
        let (state, launcher) = (OpenState::default(), Recorder::default());
        let id = id_of(&f, "a.txt");

        let code = |r: Result<OpenOutcome, Coded>| r.unwrap_err().code;
        assert_eq!(
            code(open(&f, &state, &launcher, 999, None)),
            "item_not_found"
        );

        std::fs::remove_file(f.root.join("a.txt")).unwrap();
        assert_eq!(code(open(&f, &state, &launcher, id, None)), "item_missing");
        std::fs::write(f.root.join("a.txt"), b"x").unwrap();

        f.locations[0] = location(&f.root, false, true);
        assert_eq!(code(open(&f, &state, &launcher, id, None)), "item_offline");
        f.locations[0] = location(&f.root, true, false);
        assert_eq!(code(open(&f, &state, &launcher, id, None)), "item_offline");

        // The Location now covers another folder: the Item's path lies outside it.
        f.locations[0] = location(&f.root.join("elsewhere"), true, true);
        assert_eq!(
            code(open(&f, &state, &launcher, id, None)),
            "item_outside_location"
        );
        assert_eq!(launcher.count(), 0);
        assert!(reveal_item(&f.browse, f.scope(), &launcher, id).is_err());
    }

    #[test]
    fn protected_folders_are_refused_for_open_and_reveal() {
        let mut f = fixture(&["a.txt"]);
        let id = id_of(&f, "a.txt");
        f.protected = protected_with(std::slice::from_ref(&f.root));
        let (state, launcher) = (OpenState::default(), Recorder::default());
        assert_eq!(
            open(&f, &state, &launcher, id, None).unwrap_err().code,
            "item_protected"
        );
        let revealed = reveal_item(&f.browse, f.scope(), &launcher, id);
        assert_eq!(revealed.unwrap_err().code, "item_protected");
        assert_eq!(launcher.count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_revealed_but_never_opened() {
        let f = fixture(&["target.txt"]);
        let link = f.root.join("link.txt");
        std::os::unix::fs::symlink(f.root.join("target.txt"), &link).unwrap();
        let mut db = IndexDb::open(&f.index).unwrap();
        let mut item = db
            .items_in(LocationId(1), &f.root)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        item.id = None;
        item.kind = ItemKind::Symlink;
        item.identity.path = link;
        db.upsert_items(&[item], Timestamp(2)).unwrap();
        let id = id_of(&f, "link.txt");
        let (state, launcher) = (OpenState::default(), Recorder::default());
        assert_eq!(
            open(&f, &state, &launcher, id, None).unwrap_err().code,
            "item_link"
        );
        assert_eq!(launcher.count(), 0);
        reveal_item(&f.browse, f.scope(), &launcher, id).unwrap();
        assert_eq!(launcher.count(), 1);
    }

    #[test]
    fn a_failed_launch_is_an_error_and_records_nothing() {
        let f = fixture(&["a.txt"]);
        let launcher = Recorder {
            fail: true,
            ..Recorder::default()
        };
        let id = id_of(&f, "a.txt");
        let err = open(&f, &OpenState::default(), &launcher, id, None).unwrap_err();
        assert_eq!(err.code, "open_failed");
        assert_eq!(last_used(&f, id), (None, None));
    }

    #[test]
    fn reveal_shows_the_item_without_asking_or_recording() {
        let f = fixture(&["Setup.exe"]);
        let launcher = Recorder::default();
        let id = id_of(&f, "Setup.exe");
        reveal_item(&f.browse, f.scope(), &launcher, id).unwrap();
        assert_eq!(
            launcher.calls.lock().unwrap()[0],
            ("reveal", f.root.join("Setup.exe"))
        );
        assert_eq!(last_used(&f, id), (None, None));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_no_type_and_the_execute_bit_asks() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture(&["mytool"]);
        let id = id_of(&f, "mytool");
        let launcher = Recorder::default();
        assert!(
            open(&f, &OpenState::default(), &launcher, id, None)
                .unwrap()
                .opened
        );
        std::fs::set_permissions(
            f.root.join("mytool"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let asked = open(&f, &OpenState::default(), &launcher, id, None).unwrap();
        assert_eq!(asked.confirm.unwrap().risk, "executable");
    }
}
