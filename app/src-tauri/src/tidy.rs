// SPDX-License-Identifier: GPL-3.0-or-later
//! Tidy presets (K-7.3): `plans_tidy` turns a preset and a Location into a plan plus the preview
//! the Tidy screen shows (a folder tree and what was left out). The UI sends a Location ID, a
//! preset code and the folder names of its language, never a path (ADR-0007); the planners are
//! `kipple_core::tidy`, the plan store and the Validator do the rest. Nothing here changes a file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kipple_core::category::TypeCategory;
use kipple_core::item::{Item, ItemId, ItemKind};
use kipple_core::location::LocationId;
use kipple_core::plan::PlanKind;
use kipple_core::tidy::{
    Existing, FolderNode, Preset, SkipReason, Skipped, TidyContext, TidyItem, TidyTree, plan,
};
use kipple_core::time::Timestamp;
use kipple_engine::plans::source_of;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::ipc::Coded;
use crate::item_access::check_in_location;
use crate::items::{Browse, parse_meta, taken_at};
use crate::locations::LocationsState;
use crate::plans::{PlanView, PlansState, blocking};

/// How many file names one folder of the preview carries; the rest is only counted.
const FILES_PER_FOLDER: usize = 200;
/// How many names one "left out" group carries.
const NAMES_PER_SKIP: usize = 20;
/// Folder levels below the root that a preset writes into (`year/month`).
const DEPTH: usize = 2;

/// The folder name of one type category, in the user's language (`tidy.folder.<code>` in
/// `locales/`): text on disk, so it can't be a code. The planner checks it like any name.
#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
pub struct CategoryFolder {
    pub category: String,
    pub name: String,
}

/// One folder of the result, in tree order (a folder comes before what is in it).
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct TidyFolderView {
    pub depth: u32,
    pub name: String,
    /// The plan creates it.
    pub is_new: bool,
    /// Files that move into it and below it.
    pub total: u32,
    /// File names that move straight into it (the first ones only).
    pub files: Vec<String>,
    /// How many more than `files` there are.
    pub files_more: u32,
}

/// Items left out for one reason (`tidy.skip.<code>` in `locales/`).
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct TidySkipView {
    pub code: String,
    pub count: u32,
    /// Some of their names.
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct TidyPreview {
    /// `None` when nothing would move.
    pub plan: Option<PlanView>,
    pub folders: Vec<TidyFolderView>,
    /// Files that would move.
    pub moves: u32,
    pub skipped: Vec<TidySkipView>,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The tree in tree order, flat: what a `role="tree"` list wants.
fn folder_views(tree: &TidyTree) -> Vec<TidyFolderView> {
    fn walk(nodes: &[FolderNode], depth: u32, out: &mut Vec<TidyFolderView>) {
        for node in nodes {
            out.push(TidyFolderView {
                depth,
                name: node.name.clone(),
                is_new: node.is_new,
                total: count(node.total),
                files: node.files.iter().take(FILES_PER_FOLDER).cloned().collect(),
                files_more: count(node.files.len().saturating_sub(FILES_PER_FOLDER)),
            });
            walk(&node.folders, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(&tree.folders, 0, &mut out);
    out
}

/// The left-out items grouped by reason, in the order of [`SkipReason::ALL`].
fn skip_views(skipped: &[Skipped], names: &[String]) -> Vec<TidySkipView> {
    SkipReason::ALL
        .iter()
        .filter_map(|reason| {
            let mine: Vec<&String> = skipped
                .iter()
                .filter(|s| s.reason == *reason)
                .map(|s| &names[s.item])
                .collect();
            (!mine.is_empty()).then(|| TidySkipView {
                code: reason.code().to_string(),
                count: count(mine.len()),
                names: mine.into_iter().take(NAMES_PER_SKIP).cloned().collect(),
            })
        })
        .collect()
}

/// What the index knows about an entry, as the planner wants it. The index kind comes from
/// `lstat`, so a link shows as a link.
fn existing_of(item: &Item, volume: &kipple_core::identity::VolumeId) -> Existing {
    Existing {
        path: item.identity.path.clone(),
        is_dir: item.kind == ItemKind::Dir || item.kind == ItemKind::Symlink,
        is_link: item.kind == ItemKind::Symlink,
        volume: (item.identity.volume != *volume).then(|| item.identity.volume.clone()),
    }
}

/// The loose files directly in the root, and every entry up to [`DEPTH`] levels below it (the
/// places a preset may write into).
fn read_index(
    browse: &Browse,
    location: LocationId,
    root: &Path,
    volume: &kipple_core::identity::VolumeId,
) -> Result<(Vec<Item>, Vec<Existing>), Coded> {
    browse.with(|db| {
        let top = db.items_in(location, root)?;
        let mut existing: Vec<Existing> = top.iter().map(|i| existing_of(i, volume)).collect();
        let dirs = |items: &[Item]| -> Vec<PathBuf> {
            items
                .iter()
                .filter(|i| i.kind == ItemKind::Dir)
                .map(|i| i.identity.path.clone())
                .collect()
        };
        let mut level = dirs(&top);
        for _ in 0..DEPTH {
            let mut below = Vec::new();
            for dir in &level {
                below.extend(db.items_in(location, dir)?);
            }
            existing.extend(below.iter().map(|i| existing_of(i, volume)));
            level = dirs(&below);
        }
        Ok((top, existing))
    })
}

fn taken_of(browse: &Browse, id: ItemId) -> Result<Option<Timestamp>, Coded> {
    browse.with(|db| {
        Ok(db
            .item_detail(id)?
            .and_then(|detail| taken_at(&parse_meta(detail.meta_json.as_deref()))))
    })
}

fn run(
    app: &AppHandle,
    location_id: u32,
    preset: &str,
    folders: &[CategoryFolder],
    utc_offset_minutes: i32,
) -> Result<TidyPreview, Coded> {
    let preset = Preset::from_code(preset).ok_or_else(|| Coded::new("tidy_unknown_preset"))?;
    let id = LocationId(i64::from(location_id));
    let locations = app.state::<LocationsState>().locations();
    let location = locations
        .iter()
        .find(|l| l.id == id)
        .ok_or_else(|| Coded::new("item_not_found"))?;
    check_in_location(&locations, id, &location.path)?;
    let plans = app.state::<PlansState>();
    let browse = app.state::<Browse>();
    let volume = plans.volume_view(&location.path);
    let (top, existing) = read_index(&browse, id, &location.path, &location.volume)?;

    let mut names = Vec::with_capacity(top.len());
    let mut items = Vec::with_capacity(top.len());
    for item in &top {
        names.push(
            item.identity
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
        let taken = match item.id {
            Some(item_id)
                if preset == Preset::PhotosByDateTaken && item.category == TypeCategory::Images =>
            {
                taken_of(&browse, item_id)?
            }
            _ => None,
        };
        items.push(TidyItem {
            source: source_of(item),
            category: item.category,
            is_hidden: item.is_hidden,
            is_placeholder: item.is_placeholder,
            is_os_metadata: item.is_os_metadata,
            in_use: false,
            taken,
        });
    }
    let context = TidyContext {
        root: location.path.clone(),
        volume: location.volume.clone(),
        rules: volume.rules,
        case_sensitive: volume.case_sensitive,
        normalises: volume.normalises,
        utc_offset_secs: utc_offset_minutes.saturating_mul(60),
        existing,
        category_folders: folders
            .iter()
            .filter_map(|f| Some((TypeCategory::from_code(&f.category)?, f.name.clone())))
            .collect::<BTreeMap<_, _>>(),
    };
    let result = plan(preset, &items, &context, &|p| plans.is_protected(p));
    let plan = if result.operations.is_empty() {
        None
    } else {
        Some(plans.build(PlanKind::Tidy, result.operations, &locations, Vec::new())?)
    };
    Ok(TidyPreview {
        plan,
        folders: folder_views(&result.preview),
        moves: count(result.preview.total),
        skipped: skip_views(&result.skipped, &names),
    })
}

/// Plans a tidy preset for a Location and returns what it would do. The plan waits in the plan
/// store: apply it with `plans_apply`, or discard it with `plans_discard`.
#[tauri::command]
#[specta::specta]
pub async fn plans_tidy(
    app: AppHandle,
    location_id: u32,
    preset: String,
    folders: Vec<CategoryFolder>,
    utc_offset_minutes: i32,
) -> Result<TidyPreview, Coded> {
    blocking(move || run(&app, location_id, &preset, &folders, utc_offset_minutes)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_are_grouped_by_reason_in_a_fixed_order() {
        let names: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let skipped = [
            Skipped {
                item: 0,
                reason: SkipReason::MissingDate,
            },
            Skipped {
                item: 1,
                reason: SkipReason::Hidden,
            },
            Skipped {
                item: 2,
                reason: SkipReason::MissingDate,
            },
        ];
        let views = skip_views(&skipped, &names);
        let codes: Vec<_> = views.iter().map(|v| (v.code.as_str(), v.count)).collect();
        assert_eq!(codes, [("hidden", 1), ("missing_date", 2)]);
        assert_eq!(views[1].names, ["a", "c"]);
    }

    #[test]
    fn the_tree_is_flattened_in_tree_order_and_long_folders_are_cut() {
        let files: Vec<String> = (0..FILES_PER_FOLDER + 5).map(|i| format!("f{i}")).collect();
        let tree = TidyTree {
            total: files.len(),
            folders: vec![FolderNode {
                name: "2026".into(),
                is_new: true,
                files: Vec::new(),
                total: files.len(),
                folders: vec![FolderNode {
                    name: "03".into(),
                    is_new: true,
                    total: files.len(),
                    files,
                    folders: Vec::new(),
                }],
            }],
        };
        let views = folder_views(&tree);
        let shape: Vec<_> = views.iter().map(|v| (v.depth, v.name.as_str())).collect();
        assert_eq!(shape, [(0, "2026"), (1, "03")]);
        assert_eq!(views[1].files.len(), FILES_PER_FOLDER);
        assert_eq!(views[1].files_more, 5);
    }
}
