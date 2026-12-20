// SPDX-License-Identifier: GPL-3.0-or-later
//! Batch rename preview (K-6.2): `rename_preview` turns Item IDs and rename steps into
//! before → after rows with the codes of what stops each one. The UI sends IDs and step
//! definitions, never a path (ADR-0007); the Rust engine is the single implementation, so the
//! preview and the plan (`plans.rename`, K-4.4) always agree. Nothing here changes a file.

use std::collections::HashSet;
use std::path::PathBuf;

use kipple_core::item::ItemId;
use kipple_core::location::Location;
use kipple_core::names::NameProblem;
use kipple_core::plan::{PlanKind, Source};
use kipple_core::rename::{
    CaseStyle, DateSource, NormaliseMode, Position, RenameIssue, RenameRow, Scope, Step,
};
use kipple_core::rename::{RenameOutcome, operations};
use kipple_engine::rename::{Error, Ports, PreviewItem, preview};
use kipple_platform::{NativeDirectories, NativeVolumes, Os};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::{Coded, Param};
use crate::item_access::checked_items;
use crate::items::{Browse, parse_meta, taken_at};
use crate::locations::LocationsState;
use crate::plans::{PlanView, PlansState, SkippedItem};

/// The most Items one preview takes: more is a mistake of the caller, not a folder.
const MAX_ITEMS: usize = 100_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ScopeView {
    #[default]
    Stem,
    Extension,
    Name,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PositionView {
    #[default]
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CaseStyleView {
    Lower,
    Upper,
    Title,
    Kebab,
    Snake,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DateSourceView {
    Created,
    Modified,
    ExifDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum NormaliseModeView {
    Nfc,
    StripAccents,
}

/// One rename step, as the UI writes it (the same shape as `kipple_core::rename::Step`, which
/// presets and plans store).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepView {
    Replace {
        find: String,
        with: String,
        #[serde(default)]
        regex: bool,
        #[serde(default)]
        match_case: bool,
        #[serde(default)]
        scope: ScopeView,
    },
    Set {
        text: String,
        #[serde(default)]
        scope: ScopeView,
    },
    Remove {
        chars: String,
        #[serde(default)]
        scope: ScopeView,
    },
    Prefix {
        text: String,
    },
    Suffix {
        text: String,
    },
    Sequence {
        start: u32,
        by: u32,
        digits: u8,
        #[serde(default)]
        position: PositionView,
        separator: String,
    },
    Case {
        style: CaseStyleView,
        #[serde(default)]
        scope: ScopeView,
    },
    Date {
        source: DateSourceView,
        format: String,
        #[serde(default)]
        position: PositionView,
        separator: String,
    },
    Trim,
    Normalise {
        mode: NormaliseModeView,
    },
    Extension {
        to: String,
    },
}

impl From<ScopeView> for Scope {
    fn from(v: ScopeView) -> Self {
        match v {
            ScopeView::Stem => Self::Stem,
            ScopeView::Extension => Self::Extension,
            ScopeView::Name => Self::Name,
        }
    }
}

impl From<PositionView> for Position {
    fn from(v: PositionView) -> Self {
        match v {
            PositionView::Start => Self::Start,
            PositionView::End => Self::End,
        }
    }
}

impl From<CaseStyleView> for CaseStyle {
    fn from(v: CaseStyleView) -> Self {
        match v {
            CaseStyleView::Lower => Self::Lower,
            CaseStyleView::Upper => Self::Upper,
            CaseStyleView::Title => Self::Title,
            CaseStyleView::Kebab => Self::Kebab,
            CaseStyleView::Snake => Self::Snake,
        }
    }
}

impl From<DateSourceView> for DateSource {
    fn from(v: DateSourceView) -> Self {
        match v {
            DateSourceView::Created => Self::Created,
            DateSourceView::Modified => Self::Modified,
            DateSourceView::ExifDate => Self::ExifDate,
        }
    }
}

impl From<NormaliseModeView> for NormaliseMode {
    fn from(v: NormaliseModeView) -> Self {
        match v {
            NormaliseModeView::Nfc => Self::Nfc,
            NormaliseModeView::StripAccents => Self::StripAccents,
        }
    }
}

impl From<StepView> for Step {
    fn from(step: StepView) -> Self {
        match step {
            StepView::Replace {
                find,
                with,
                regex,
                match_case,
                scope,
            } => Self::Replace {
                find,
                with,
                regex,
                match_case,
                scope: scope.into(),
            },
            StepView::Set { text, scope } => Self::Set {
                text,
                scope: scope.into(),
            },
            StepView::Remove { chars, scope } => Self::Remove {
                chars,
                scope: scope.into(),
            },
            StepView::Prefix { text } => Self::Prefix { text },
            StepView::Suffix { text } => Self::Suffix { text },
            StepView::Sequence {
                start,
                by,
                digits,
                position,
                separator,
            } => Self::Sequence {
                start,
                by,
                digits,
                position: position.into(),
                separator,
            },
            StepView::Case { style, scope } => Self::Case {
                style: style.into(),
                scope: scope.into(),
            },
            StepView::Date {
                source,
                format,
                position,
                separator,
            } => Self::Date {
                source: source.into(),
                format,
                position: position.into(),
                separator,
            },
            StepView::Trim => Self::Trim,
            StepView::Normalise { mode } => Self::Normalise { mode: mode.into() },
            StepView::Extension { to } => Self::Extension { to },
        }
    }
}

/// A step that can't run: its place in the list and a code (`empty_find`, `bad_regex`,
/// `bad_date_format`, `bad_extension`). While one exists, no row changes.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct StepErrorView {
    pub index: u32,
    pub code: String,
}

/// One Item of the preview.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct RenameRowView {
    pub item_id: u32,
    pub old_name: String,
    pub new_name: String,
    pub changed: bool,
    /// Only letter case (or Unicode form) changes, on a volume that ignores it.
    pub case_only: bool,
    /// What stops the row (`duplicate_in_batch`, `exists_in_folder`, `illegal_char`…). A row with
    /// any is skipped when the batch is applied.
    pub issues: Vec<Coded>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct RenamePreview {
    /// In the order the IDs came in.
    pub rows: Vec<RenameRowView>,
    pub step_errors: Vec<StepErrorView>,
    /// "Rename N": rows that change and have no issue.
    pub apply_count: u32,
    /// "skip M": rows that change but have an issue.
    pub skip_count: u32,
}

fn issue_code(issue: &RenameIssue) -> Coded {
    let mut coded = Coded::new(issue.code());
    if let RenameIssue::InvalidName { problem } = issue {
        match problem {
            NameProblem::IllegalChar(c) => {
                coded
                    .params
                    .insert("char".into(), Param::Text(c.to_string()));
            }
            NameProblem::ReservedName(name) => {
                coded
                    .params
                    .insert("name".into(), Param::Text(name.clone()));
            }
            NameProblem::TooLong(max) | NameProblem::PathTooLong(max) => {
                coded
                    .params
                    .insert("max".into(), Param::Number(*max as f64));
            }
            _ => {}
        }
    }
    coded
}

fn row_view(item_id: u32, row: RenameRow) -> RenameRowView {
    RenameRowView {
        item_id,
        changed: row.changed(),
        case_only: row.case_only,
        issues: row.issues.iter().map(issue_code).collect(),
        old_name: row.old_name,
        new_name: row.new_name,
    }
}

/// Logged, never shown: the codes are all the UI gets.
fn failed(error: &Error) -> Coded {
    tracing::error!(error = %error, "rename preview failed");
    match error {
        Error::FolderUnreadable(_) => Coded::new("rename_folder_unreadable"),
        Error::NoFolder => Coded::new("rename_failed"),
    }
}

/// The engine's preview over the real volumes and folders.
fn native_preview(
    items: &[PreviewItem],
    steps: &[Step],
    utc_offset_minutes: i32,
) -> Result<RenameOutcome, Coded> {
    let volumes = NativeVolumes::new(PathBuf::new());
    let directories = NativeDirectories;
    let ports = Ports {
        volumes: &volumes,
        directories: &directories,
        os: Os::current(),
    };
    preview(items, steps, ports, utc_offset_minutes.saturating_mul(60)).map_err(|e| failed(&e))
}

fn wants_exif(steps: &[Step]) -> bool {
    steps.iter().any(|s| {
        matches!(
            s,
            Step::Date {
                source: DateSource::ExifDate,
                ..
            }
        )
    })
}

/// The Item IDs without repeats, in order: the same Item twice would collide with itself.
fn unique(item_ids: &[u32]) -> Result<Vec<u32>, Coded> {
    if item_ids.len() > MAX_ITEMS {
        return Err(Coded::new("rename_too_many_items"));
    }
    let mut seen = HashSet::new();
    Ok(item_ids
        .iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .collect())
}

fn run(
    browse: &Browse,
    item_ids: &[u32],
    steps: &[Step],
    utc_offset_minutes: i32,
) -> Result<RenamePreview, Coded> {
    let ids = unique(item_ids)?;
    let wants_exif = wants_exif(steps);
    let items = browse.with(|db| {
        ids.iter()
            .map(|&id| db.item_detail(ItemId(i64::from(id))))
            .collect::<Result<Vec<_>, _>>()
    })?;
    let mut previews = Vec::with_capacity(items.len());
    for detail in items {
        let detail = detail.ok_or_else(|| Coded::new("item_not_found"))?;
        previews.push(PreviewItem {
            path: PathBuf::from(&detail.item.path),
            kind: detail.item.kind,
            created: detail.item.created,
            modified: Some(detail.item.modified),
            taken: wants_exif
                .then(|| taken_at(&parse_meta(detail.meta_json.as_deref())))
                .flatten(),
        });
    }
    let outcome = native_preview(&previews, steps, utc_offset_minutes)?;
    let mut apply_count = 0u32;
    let mut skip_count = 0u32;
    let rows = ids
        .iter()
        .zip(outcome.rows)
        .map(|(&id, row)| {
            match (row.changed(), row.applies()) {
                (true, true) => apply_count += 1,
                (true, false) => skip_count += 1,
                _ => {}
            }
            row_view(id, row)
        })
        .collect();
    Ok(RenamePreview {
        rows,
        step_errors: outcome
            .step_errors
            .iter()
            .map(|e| StepErrorView {
                index: u32::try_from(e.index).unwrap_or(u32::MAX),
                code: e.problem.code().into(),
            })
            .collect(),
        apply_count,
        skip_count,
    })
}

/// The plan of a batch rename (K-6.2): the same preview, then the rows that apply as Rename
/// operations in run order. An Item that can't be acted on (offline, gone) is left out and
/// reported in `skipped`; the Validator and Executor re-check everything at apply time.
fn plan(
    browse: &Browse,
    plans: &PlansState,
    locations: &[Location],
    item_ids: &[u32],
    steps: &[Step],
    utc_offset_minutes: i32,
) -> Result<PlanView, Coded> {
    let ids = unique(item_ids)?;
    let wants_exif = wants_exif(steps);
    let mut skipped = Vec::new();
    let mut previews = Vec::new();
    let mut sources = Vec::new();
    for (id, checked) in checked_items(browse, locations, &ids)? {
        let item = match checked {
            Ok(item) => item,
            Err(e) => {
                skipped.push(SkippedItem {
                    item_id: id,
                    code: e.code,
                });
                continue;
            }
        };
        let taken = if wants_exif {
            let detail = browse.with(|db| db.item_detail(ItemId(i64::from(id))))?;
            detail.and_then(|d| taken_at(&parse_meta(d.meta_json.as_deref())))
        } else {
            None
        };
        previews.push(PreviewItem {
            path: item.identity.path.clone(),
            kind: item.kind,
            created: item.created,
            modified: Some(item.content.modified),
            taken,
        });
        sources.push(Source {
            identity: item.identity,
            kind: item.kind,
            content: item.content,
        });
    }
    let outcome = native_preview(&previews, steps, utc_offset_minutes)?;
    if !outcome.step_errors.is_empty() {
        return Err(Coded::new("rename_steps_invalid"));
    }
    let operations = operations(&sources, &outcome.rows);
    if operations.is_empty() {
        return Err(Coded::new("plan_empty"));
    }
    plans.build(PlanKind::Rename, operations, locations, skipped)
}

/// The before → after names `steps` give the Items `item_ids`, with the codes of what stops
/// each. `utc_offset_minutes` is the UI's local time zone (minutes east of UTC), for date steps.
#[tauri::command]
#[specta::specta]
pub async fn rename_preview(
    app: AppHandle,
    item_ids: Vec<u32>,
    steps: Vec<StepView>,
    utc_offset_minutes: i32,
) -> Result<RenamePreview, Coded> {
    let steps: Vec<Step> = steps.into_iter().map(Step::from).collect();
    tauri::async_runtime::spawn_blocking(move || {
        run(
            &app.state::<Browse>(),
            &item_ids,
            &steps,
            utc_offset_minutes,
        )
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "rename preview task failed");
        Coded::new("rename_failed")
    })?
}

/// Makes a rename plan from the same steps the preview showed. The plan is stored in Rust; the UI
/// gets its summary and token (`plans_apply` runs it).
#[tauri::command]
#[specta::specta]
pub async fn plans_rename(
    app: AppHandle,
    item_ids: Vec<u32>,
    steps: Vec<StepView>,
    utc_offset_minutes: i32,
) -> Result<PlanView, Coded> {
    let steps: Vec<Step> = steps.into_iter().map(Step::from).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let locations = app.state::<LocationsState>().locations();
        plan(
            &app.state::<Browse>(),
            &app.state::<PlansState>(),
            &locations,
            &item_ids,
            &steps,
            utc_offset_minutes,
        )
    })
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "rename plan task failed");
        Coded::new("rename_failed")
    })?
}

#[cfg(test)]
mod tests {
    use kipple_core::category::TypeCategory;
    use kipple_core::identity::{ContentStamp, Identity, VolumeId};
    use kipple_core::item::{Item, ItemKind};
    use kipple_core::location::{
        Location, LocationId, LocationKind, StorageKind, TrashSupport, UserFolder, VolumeCaps,
    };
    use kipple_core::time::Timestamp;
    use kipple_index::IndexDb;

    use super::*;

    #[allow(clippy::disallowed_methods)] // test fixture
    /// A real folder holding `names`, all of them indexed. `extra` are files that exist in the
    /// folder but aren't in the index.
    fn setup(names: &[&str], extra: &[&str]) -> (tempfile::TempDir, Browse, Vec<u32>) {
        let dir = tempfile::tempdir().unwrap();
        let root = kipple_platform::canonical(dir.path()).unwrap();
        let folder = root.join("files");
        std::fs::create_dir(&folder).unwrap();
        for name in names.iter().chain(extra) {
            std::fs::write(folder.join(name), b"x").unwrap();
        }
        let index = root.join("index.db");
        let mut db = IndexDb::open(&index).unwrap();
        db.put_location(&Location {
            id: LocationId(1),
            path: folder.clone(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
            enabled: true,
            volume: VolumeId("v".into()),
            online: true,
            last_seen_online: None,
            caps: VolumeCaps {
                trash: TrashSupport::Yes,
                case_sensitive: false,
                stable_file_ids: true,
                storage: StorageKind::Ssd,
            },
            in_sync_root: false,
        })
        .unwrap();
        let items: Vec<_> = names
            .iter()
            .map(|name| {
                use kipple_platform::FileOps;
                let stat = kipple_platform::NativeFileOps
                    .stat(&folder.join(name))
                    .unwrap();
                Item {
                    id: None,
                    location: LocationId(1),
                    kind: ItemKind::File,
                    category: TypeCategory::of(ItemKind::File, name, false),
                    identity: Identity {
                        volume: VolumeId("v".into()),
                        file: stat.file_id,
                        path: folder.join(name),
                    },
                    content: ContentStamp {
                        size: stat.size,
                        modified: stat.modified,
                        changed: stat.changed,
                        hash: None,
                    },
                    created: None,
                    is_hidden: false,
                    is_placeholder: false,
                    is_screenshot: false,
                    is_os_metadata: false,
                }
            })
            .collect();
        let ids = db.upsert_items(&items, Timestamp(1)).unwrap();
        let ids = ids.iter().map(|id| id.0 as u32).collect();
        (dir, Browse::new(index), ids)
    }

    fn prefix(text: &str) -> Step {
        Step::Prefix { text: text.into() }
    }

    #[test]
    fn rows_come_back_in_the_order_of_the_ids_with_counts() {
        let (_dir, browse, ids) = setup(&["a.txt", "b.txt"], &["x_b.txt"]);
        let reversed = [ids[1], ids[0]];
        let preview = run(&browse, &reversed, &[prefix("x_")], 0).unwrap();
        let names: Vec<_> = preview.rows.iter().map(|r| r.old_name.as_str()).collect();
        assert_eq!(names, ["b.txt", "a.txt"]);
        assert_eq!(preview.rows[0].item_id, ids[1]);
        // `x_b.txt` exists in the folder and isn't part of the batch.
        let codes: Vec<_> = preview.rows[0]
            .issues
            .iter()
            .map(|c| c.code.as_str())
            .collect();
        assert_eq!(codes, ["exists_in_folder"]);
        assert_eq!(preview.rows[1].new_name, "x_a.txt");
        assert_eq!((preview.apply_count, preview.skip_count), (1, 1));
    }

    #[test]
    fn a_repeated_id_is_one_row_and_an_unknown_one_an_error() {
        let (_dir, browse, ids) = setup(&["a.txt"], &[]);
        let preview = run(&browse, &[ids[0], ids[0]], &[prefix("x_")], 0).unwrap();
        assert_eq!(preview.rows.len(), 1);
        assert!(preview.rows[0].issues.is_empty());
        let error = run(&browse, &[ids[0], 9_999], &[prefix("x_")], 0).unwrap_err();
        assert_eq!(error.code, "item_not_found");
    }

    #[test]
    fn invalid_names_carry_their_parameters_and_bad_steps_their_index() {
        let (_dir, browse, ids) = setup(&["a.txt"], &[]);
        let slash = Step::Replace {
            find: "a".into(),
            with: "b/c".into(),
            regex: false,
            match_case: false,
            scope: Scope::Stem,
        };
        let preview = run(&browse, &ids, &[slash], 0).unwrap();
        let issue = &preview.rows[0].issues[0];
        assert_eq!(issue.code, "illegal_char");
        assert_eq!(issue.params["char"], Param::Text("/".into()));
        assert_eq!(preview.skip_count, 1);

        let bad = Step::Replace {
            find: "(".into(),
            with: String::new(),
            regex: true,
            match_case: false,
            scope: Scope::Stem,
        };
        let preview = run(&browse, &ids, &[prefix("p"), bad], 0).unwrap();
        assert_eq!(
            preview.step_errors,
            [StepErrorView {
                index: 1,
                code: "bad_regex".into()
            }]
        );
        assert_eq!(preview.apply_count, 0);
    }

    #[test]
    fn dates_use_the_offset_the_ui_sends() {
        let (_dir, browse, ids) = setup(&["a.txt"], &[]);
        let date = Step::Date {
            source: DateSource::Modified,
            format: "%H:%M".into(),
            position: Position::Start,
            separator: "-".into(),
        };
        // The clock time of the file's mtime, as `HH:MM-a.txt`, in minutes since midnight.
        let minutes = |offset: i32| {
            let preview = run(&browse, &ids, std::slice::from_ref(&date), offset).unwrap();
            let name = &preview.rows[0].new_name;
            let (h, m) = name[..5].split_once(':').unwrap();
            h.parse::<i32>().unwrap() * 60 + m.parse::<i32>().unwrap()
        };
        assert_eq!((minutes(0) + 330).rem_euclid(1440), minutes(330));
        assert_eq!((minutes(0) - 90).rem_euclid(1440), minutes(-90));
    }

    /// Every shape core accepts must reach the engine: step JSON written for core parses as a
    /// `StepView` and converts back to the same `Step`.
    #[test]
    fn every_core_step_json_parses_as_a_step_view() {
        let minimal = [
            r#"{"type":"replace","find":"a","with":"b"}"#,
            r#"{"type":"set","text":"a"}"#,
            r#"{"type":"remove","chars":"a"}"#,
            r#"{"type":"prefix","text":"a"}"#,
            r#"{"type":"suffix","text":"a"}"#,
            r#"{"type":"sequence","start":1,"by":1,"digits":2,"separator":"_"}"#,
            r#"{"type":"case","style":"title"}"#,
            r#"{"type":"date","source":"exif_date","format":"%Y","separator":"_"}"#,
            r#"{"type":"trim"}"#,
            r#"{"type":"normalise","mode":"strip_accents"}"#,
            r#"{"type":"extension","to":"md"}"#,
        ];
        for json in minimal {
            let core: Step = serde_json::from_str(json).expect(json);
            let view: StepView = serde_json::from_str(json).expect(json);
            assert_eq!(Step::from(view), core, "{json}");
        }
    }

    #[test]
    fn oversized_requests_get_a_code_before_any_work() {
        let (_dir, browse, ids) = setup(&["a.txt"], &[]);
        let many: Vec<u32> = (0..=MAX_ITEMS as u32).collect();
        assert_eq!(
            run(&browse, &many, &[prefix("x")], 0).unwrap_err().code,
            "rename_too_many_items"
        );
        let big = Step::Prefix {
            text: "x".repeat(2000),
        };
        let preview = run(&browse, &ids, &[big], 0).unwrap();
        assert_eq!(preview.step_errors[0].code, "step_too_large");
        assert_eq!(preview.rows[0].new_name, "a.txt");
    }

    #[test]
    fn step_views_convert_and_read_the_ui_json() {
        let json = r#"[{"type":"replace","find":"a","with":"b","scope":"stem"},
                       {"type":"sequence","start":1,"by":1,"digits":3,"position":"end","separator":"_"},
                       {"type":"trim"}]"#;
        let views: Vec<StepView> = serde_json::from_str(json).unwrap();
        let steps: Vec<Step> = views.into_iter().map(Step::from).collect();
        assert_eq!(steps.len(), 3);
        assert!(matches!(
            steps[1],
            Step::Sequence {
                digits: 3,
                position: Position::End,
                ..
            }
        ));
    }

    fn plans_for(dir: &tempfile::TempDir) -> (PlansState, Vec<Location>) {
        use kipple_platform::fake::{FakePlaceholders, FakeSyncRoots, FakeVolumes};
        use kipple_platform::{FakeTrash, NativeFileOps, ProtectedPaths};
        use std::sync::Arc;
        let base = kipple_platform::canonical(dir.path()).unwrap();
        let root = base.join("files");
        let caps = VolumeCaps {
            trash: TrashSupport::Yes,
            case_sensitive: true,
            stable_file_ids: true,
            storage: StorageKind::Ssd,
        };
        let location = Location {
            id: LocationId(1),
            path: root.clone(),
            kind: LocationKind::UserFolder(UserFolder::Downloads),
            enabled: true,
            volume: VolumeId("v".into()),
            online: true,
            last_seen_online: None,
            caps,
            in_sync_root: false,
        };
        let volumes = Arc::new(FakeVolumes::single("v", root, caps));
        let machine = crate::plans::Machine {
            os: Os::current(),
            protected: ProtectedPaths::for_os(Os::Linux, &base, std::path::Path::new("/"), &[]),
            volumes: Box::new((*volumes).clone()),
            files: Box::new(NativeFileOps),
            placeholders: Box::new(FakePlaceholders::default()),
            sync_roots: Box::new(FakeSyncRoots::default()),
            trash: Box::new(FakeTrash::in_dir(
                base.join("trash"),
                volumes,
                Os::current(),
            )),
        };
        (
            PlansState::new(base.join("state.db"), machine),
            vec![location],
        )
    }

    #[test]
    fn a_rename_plan_has_the_rows_that_apply_in_run_order_and_applying_it_renames() {
        let (dir, browse, ids) = setup(&["a.txt", "b.txt", "c.txt"], &["x_c.txt"]);
        let (plans, locations) = plans_for(&dir);
        // `x_c.txt` is in the folder already: `c.txt` is skipped, the others go.
        let view = plan(&browse, &plans, &locations, &ids, &[prefix("x_")], 0).unwrap();
        assert_eq!(view.kind, "rename");
        let names: Vec<_> = view
            .operations
            .iter()
            .map(|o| (o.name.as_str(), o.new_name.as_deref().unwrap()))
            .collect();
        assert_eq!(names, [("a.txt", "x_a.txt"), ("b.txt", "x_b.txt")]);
        let (report, _) = plans
            .apply(
                &view.id,
                &[],
                &crate::plans::ConsentChoice::default(),
                &locations,
                |_| {},
            )
            .unwrap();
        assert_eq!(report.done, 2.0);
        let folder = dir.path().join("files");
        let folder = kipple_platform::canonical(&folder).unwrap();
        assert!(folder.join("x_a.txt").exists() && folder.join("x_b.txt").exists());
        assert!(folder.join("c.txt").exists());
    }

    #[test]
    fn a_rename_plan_is_refused_for_a_bad_step_or_when_nothing_would_change() {
        let (dir, browse, ids) = setup(&["a.txt"], &[]);
        let (plans, locations) = plans_for(&dir);
        let bad = Step::Replace {
            find: "(".into(),
            with: String::new(),
            regex: true,
            match_case: false,
            scope: Scope::Stem,
        };
        let error = |steps: &[Step]| {
            plan(&browse, &plans, &locations, &ids, steps, 0)
                .unwrap_err()
                .code
        };
        assert_eq!(error(&[prefix("x"), bad]), "rename_steps_invalid");
        assert_eq!(error(&[Step::Trim]), "plan_empty");
    }
}
