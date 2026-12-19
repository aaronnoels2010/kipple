// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::HashSet;

use proptest::prelude::*;

use super::*;
use crate::identity::{ContentStamp, FileId, Identity};

fn root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\loc")
    } else {
        PathBuf::from("/loc")
    }
}

fn at(parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(root(), |dir, part| paths::child(&dir, part.as_ref()))
}

fn volume() -> VolumeId {
    VolumeId("vol".into())
}

/// 2026-03-05 12:00:00 UTC.
const MARCH_2026: i64 = 1_772_712_000;
/// 2024-11-30 19:30:00 UTC.
const NOV_2024: i64 = 1_732_995_000;

fn file(name: &str, category: TypeCategory, modified: i64) -> TidyItem {
    TidyItem {
        source: Source {
            identity: Identity {
                volume: volume(),
                file: Some(FileId(7)),
                path: at(&[name]),
            },
            kind: ItemKind::File,
            content: ContentStamp {
                size: 1,
                modified: Timestamp::from_secs(modified),
                changed: None,
                hash: None,
            },
        },
        category,
        is_hidden: false,
        is_placeholder: false,
        is_os_metadata: false,
        in_use: false,
        taken: None,
    }
}

fn context() -> TidyContext {
    TidyContext {
        root: root(),
        volume: volume(),
        rules: NameRules::Linux,
        case_sensitive: true,
        normalises: false,
        utc_offset_secs: 0,
        existing: Vec::new(),
        // Not English on purpose: core must take whatever the locale says.
        category_folders: TypeCategory::ALL
            .into_iter()
            .map(|c| (c, format!("map-{}", c.code())))
            .collect(),
    }
}

fn plan(preset: Preset, items: &[TidyItem], ctx: &TidyContext) -> TidyPlan {
    super::plan(preset, items, ctx, &|_| false)
}

fn moves(plan: &TidyPlan) -> Vec<(String, PathBuf)> {
    plan.operations
        .iter()
        .filter_map(|op| match op {
            Operation::Move { from, to } => Some((
                from.path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                to.clone(),
            )),
            _ => None,
        })
        .collect()
}

fn dirs(plan: &TidyPlan) -> Vec<PathBuf> {
    plan.operations
        .iter()
        .filter_map(|op| match op {
            Operation::CreateDir { path } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

fn reasons(plan: &TidyPlan) -> Vec<&'static str> {
    plan.skipped.iter().map(|s| s.reason.code()).collect()
}

#[test]
fn sort_by_type_uses_the_names_it_is_given() {
    let items = [
        file("a.pdf", TypeCategory::Pdfs, 0),
        file("b.png", TypeCategory::Images, 0),
        file("c.pdf", TypeCategory::Pdfs, 0),
    ];
    let plan = plan(Preset::SortByType, &items, &context());
    assert_eq!(
        dirs(&plan),
        [at(&["map-images"]), at(&["map-pdfs"])],
        "each folder once"
    );
    assert_eq!(
        moves(&plan),
        [
            ("a.pdf".to_string(), at(&["map-pdfs", "a.pdf"])),
            ("b.png".to_string(), at(&["map-images", "b.png"])),
            ("c.pdf".to_string(), at(&["map-pdfs", "c.pdf"])),
        ]
    );
    assert_eq!(plan.preview.total, 3);
    let names: Vec<_> = plan
        .preview
        .folders
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names, ["map-images", "map-pdfs"]);
    assert_eq!(plan.preview.folders[1].files, ["a.pdf", "c.pdf"]);
    assert!(plan.preview.folders[1].is_new);
}

#[test]
fn a_category_without_a_name_is_skipped() {
    let mut ctx = context();
    ctx.category_folders.remove(&TypeCategory::Pdfs);
    let items = [file("a.pdf", TypeCategory::Pdfs, 0)];
    let plan = plan(Preset::SortByType, &items, &ctx);
    assert!(plan.operations.is_empty());
    assert_eq!(reasons(&plan), ["no_folder_name"]);
}

#[test]
fn an_invalid_folder_name_is_skipped() {
    let mut ctx = context();
    ctx.rules = NameRules::Windows;
    ctx.category_folders
        .insert(TypeCategory::Pdfs, "a:b".to_string());
    let items = [file("a.pdf", TypeCategory::Pdfs, 0)];
    assert_eq!(
        reasons(&plan(Preset::SortByType, &items, &ctx)),
        ["no_folder_name"]
    );
}

#[test]
fn archive_files_by_modified_year_and_month() {
    let items = [
        file("new.zip", TypeCategory::Archives, MARCH_2026),
        file("old.zip", TypeCategory::Archives, NOV_2024),
        file("old2.txt", TypeCategory::Documents, NOV_2024),
    ];
    let plan = plan(Preset::ArchiveByDate, &items, &context());
    assert_eq!(
        dirs(&plan),
        [
            at(&["2024"]),
            at(&["2026"]),
            at(&["2024", "11"]),
            at(&["2026", "03"]),
        ],
        "parents before children"
    );
    assert_eq!(
        moves(&plan)[0],
        ("new.zip".into(), at(&["2026", "03", "new.zip"]))
    );
    assert_eq!(plan.preview.folders[0].name, "2024");
    assert_eq!(plan.preview.folders[0].folders[0].name, "11");
    assert_eq!(plan.preview.folders[0].folders[0].total, 2);
    assert_eq!(plan.preview.folders[0].total, 2);
}

#[test]
fn the_date_is_local_time() {
    let items = [file("x.zip", TypeCategory::Archives, NOV_2024)];
    let mut ctx = context();
    ctx.utc_offset_secs = 5 * 3600; // 19:30 UTC is 00:30 on 1 December
    let plan = plan(Preset::ArchiveByDate, &items, &ctx);
    assert_eq!(moves(&plan)[0].1, at(&["2024", "12", "x.zip"]));
}

#[test]
fn photos_use_the_date_taken_and_skip_the_rest() {
    let mut photo = file("p.jpg", TypeCategory::Images, MARCH_2026);
    photo.taken = Some(Timestamp::from_secs(NOV_2024));
    let mut undated = file("q.jpg", TypeCategory::Images, MARCH_2026);
    undated.taken = None;
    let pdf = file("r.pdf", TypeCategory::Pdfs, MARCH_2026);
    let mut shot = file("s.png", TypeCategory::Screenshots, MARCH_2026);
    shot.taken = Some(Timestamp::from_secs(NOV_2024));
    let plan = plan(
        Preset::PhotosByDateTaken,
        &[photo, undated, pdf, shot],
        &context(),
    );
    assert_eq!(
        moves(&plan),
        [("p.jpg".into(), at(&["2024", "11", "p.jpg"]))]
    );
    assert_eq!(reasons(&plan), ["missing_date", "wrong_type", "wrong_type"]);
}

#[test]
fn skips_what_is_not_tidied() {
    let mut folder = file("dir", TypeCategory::Other, 0);
    folder.source.kind = ItemKind::Dir;
    let mut hidden = file(".h", TypeCategory::Other, 0);
    hidden.is_hidden = true;
    let mut cloud = file("c", TypeCategory::Other, 0);
    cloud.is_placeholder = true;
    let mut meta = file(".DS_Store", TypeCategory::Other, 0);
    meta.is_os_metadata = true;
    let mut busy = file("busy", TypeCategory::Other, 0);
    busy.in_use = true;
    let mut deep = file("deep", TypeCategory::Other, 0);
    deep.source.identity.path = at(&["sub", "deep"]);
    let mut away = file("away", TypeCategory::Other, 0);
    away.source.identity.volume = VolumeId("other".into());
    let mut kept = file("kept", TypeCategory::Other, 0);
    kept.source.identity.path = at(&["kept"]);
    let items = [folder, hidden, cloud, meta, busy, deep, away, kept];
    let kept_path = at(&["kept"]);
    let plan = super::plan(Preset::SortByType, &items, &context(), &|p| p == kept_path);
    assert!(plan.operations.is_empty());
    assert_eq!(
        reasons(&plan),
        [
            "not_a_file",
            "hidden",
            "placeholder",
            "os_metadata",
            "in_use",
            "not_in_root",
            "other_volume",
            "protected"
        ]
    );
}

#[test]
fn uses_an_existing_folder_and_never_overwrites() {
    let mut ctx = context();
    ctx.existing = vec![
        Existing::plain(at(&["map-pdfs"]), true),
        Existing::plain(at(&["map-pdfs", "b.pdf"]), false),
        Existing::plain(at(&["map-images"]), false),
    ];
    let items = [
        file("a.pdf", TypeCategory::Pdfs, 0),
        file("b.pdf", TypeCategory::Pdfs, 0),
        file("c.png", TypeCategory::Images, 0),
    ];
    let plan = plan(Preset::SortByType, &items, &ctx);
    assert!(dirs(&plan).is_empty());
    assert_eq!(moves(&plan), [("a.pdf".into(), at(&["map-pdfs", "a.pdf"]))]);
    assert_eq!(reasons(&plan), ["destination_taken", "destination_taken"]);
    assert!(!plan.preview.folders[0].is_new);
}

#[test]
fn an_existing_folder_keeps_its_spelling_on_a_case_blind_volume() {
    let mut ctx = context();
    ctx.case_sensitive = false;
    ctx.existing = vec![Existing::plain(at(&["MAP-PDFS"]), true)];
    let plan = plan(
        Preset::SortByType,
        &[file("a.pdf", TypeCategory::Pdfs, 0)],
        &ctx,
    );
    assert_eq!(moves(&plan)[0].1, at(&["MAP-PDFS", "a.pdf"]));
    assert!(dirs(&plan).is_empty());
}

#[test]
fn preset_codes_round_trip() {
    for preset in Preset::ALL {
        assert_eq!(Preset::from_code(preset.code()), Some(preset));
    }
    assert_eq!(Preset::from_code("nope"), None);
}

#[test]
fn nothing_goes_into_a_protected_folder() {
    let mut ctx = context();
    ctx.existing = vec![Existing::plain(at(&["map-pdfs"]), true)];
    let items = [
        file("a.pdf", TypeCategory::Pdfs, 0),
        file("b.png", TypeCategory::Images, 0),
    ];
    let guarded = at(&["map-pdfs"]);
    let plan = super::plan(Preset::SortByType, &items, &ctx, &|p| {
        p.starts_with(&guarded)
    });
    assert_eq!(reasons(&plan), ["protected"]);
    assert_eq!(moves(&plan).len(), 1);
    // A folder the plan would make, inside a protected place.
    let year = at(&["2024"]);
    let items = [file("x.zip", TypeCategory::Archives, NOV_2024)];
    let plan = super::plan(Preset::ArchiveByDate, &items, &context(), &|p| p == year);
    assert!(plan.operations.is_empty());
    assert_eq!(reasons(&plan), ["protected"]);
}

#[test]
fn a_link_or_a_mount_point_is_not_a_destination() {
    let mut ctx = context();
    let mut link = Existing::plain(at(&["map-pdfs"]), true);
    link.is_link = true;
    let mut mount = Existing::plain(at(&["map-images"]), true);
    mount.volume = Some(VolumeId("other".into()));
    ctx.existing = vec![link, mount];
    let items = [
        file("a.pdf", TypeCategory::Pdfs, 0),
        file("b.png", TypeCategory::Images, 0),
    ];
    let plan = plan(Preset::SortByType, &items, &ctx);
    assert!(plan.operations.is_empty());
    assert_eq!(
        reasons(&plan),
        ["destination_redirected", "destination_redirected"]
    );
}

#[test]
fn a_case_blind_volume_moves_one_of_a_and_a() {
    let mut ctx = context();
    ctx.case_sensitive = false;
    // Two names of one entry can't be in a real folder, but a stale index can say so.
    let items = [
        file("a.JPG", TypeCategory::Images, 0),
        file("a.jpg", TypeCategory::Images, 0),
    ];
    let plan = plan(Preset::SortByType, &items, &ctx);
    assert_eq!(moves(&plan).len(), 1);
    assert_eq!(reasons(&plan), ["destination_taken"]);
}

#[test]
fn two_spellings_of_a_folder_on_a_case_blind_volume_make_one() {
    let mut ctx = context();
    ctx.case_sensitive = false;
    ctx.category_folders
        .insert(TypeCategory::Documents, "Docs".into());
    ctx.category_folders
        .insert(TypeCategory::Spreadsheets, "docs".into());
    let items = [
        file("a.txt", TypeCategory::Documents, 0),
        file("b.csv", TypeCategory::Spreadsheets, 0),
    ];
    let plan = plan(Preset::SortByType, &items, &ctx);
    assert_eq!(dirs(&plan), [at(&["Docs"])]);
    assert_eq!(moves(&plan)[1].1, at(&["Docs", "b.csv"]));
    assert_eq!(plan.preview.folders.len(), 1);
}

#[test]
fn a_path_that_is_too_long_is_its_own_reason() {
    let mut ctx = context();
    ctx.rules = NameRules::Windows;
    ctx.category_folders
        .insert(TypeCategory::Pdfs, "p".repeat(250));
    let items = [file("a.pdf", TypeCategory::Pdfs, 0)];
    assert_eq!(
        reasons(&plan(Preset::SortByType, &items, &ctx)),
        ["path_too_long"]
    );
}

// --- properties ---

fn arb_items() -> impl Strategy<Value = Vec<TidyItem>> {
    let name = "[a-cA-C]{1,2}(\\.(jpg|pdf|zip))?";
    let one = (
        name,
        0usize..TypeCategory::ALL.len(),
        -3_000_000_000i64..3_000_000_000,
        proptest::option::of(0i64..2_000_000_000),
        (any::<bool>(), any::<bool>(), 0u8..8),
    )
        .prop_map(
            |(name, category, modified, taken, (hidden, in_use, kind))| {
                let mut item = file(&name, TypeCategory::ALL[category], modified);
                item.taken = taken.map(Timestamp::from_secs);
                item.is_hidden = hidden && kind == 0;
                item.in_use = in_use && kind == 1;
                if kind == 2 {
                    item.source.kind = ItemKind::Dir;
                }
                item
            },
        );
    proptest::collection::vec(one, 0..14).prop_map(|mut items| {
        // One item per name, like a folder listing.
        let mut seen = HashSet::new();
        items.retain(|i| seen.insert(i.source.path().to_owned()));
        items
    })
}

fn arb_existing() -> impl Strategy<Value = Vec<Existing>> {
    let part = prop_oneof![
        Just("map-pdfs".to_string()),
        Just("map-images".to_string()),
        Just("2024".to_string()),
        Just("2026".to_string()),
        Just("MAP-PDFS".to_string()),
        "[a-c]{1,2}",
    ];
    proptest::collection::vec((proptest::collection::vec(part, 1..4), any::<bool>()), 0..6)
        .prop_map(|entries| {
            entries
                .into_iter()
                .map(|(parts, is_dir)| {
                    Existing::plain(
                        parts
                            .iter()
                            .fold(root(), |dir, part| paths::child(&dir, part.as_ref())),
                        is_dir,
                    )
                })
                .collect()
        })
}

/// Case-blind and normalising volumes too, not only a plain Linux one.
fn arb_context() -> impl Strategy<Value = TidyContext> {
    (any::<bool>(), any::<bool>(), arb_existing()).prop_map(
        |(case_sensitive, normalises, existing)| {
            let mut ctx = context();
            ctx.case_sensitive = case_sensitive;
            ctx.normalises = normalises;
            ctx.existing = existing;
            ctx
        },
    )
}

fn arb_preset() -> impl Strategy<Value = Preset> {
    prop_oneof![
        Just(Preset::SortByType),
        Just(Preset::ArchiveByDate),
        Just(Preset::PhotosByDateTaken),
    ]
}

proptest! {
    #[test]
    fn deterministic_and_independent_of_the_input_order(
        preset in arb_preset(), items in arb_items(), ctx in arb_context(),
    ) {
        let first = plan(preset, &items, &ctx);
        prop_assert_eq!(&first, &plan(preset, &items, &ctx));
        let mut reversed = items.clone();
        reversed.reverse();
        prop_assert_eq!(&first.operations, &plan(preset, &reversed, &ctx).operations);
        prop_assert_eq!(&first.preview, &plan(preset, &reversed, &ctx).preview);
    }

    #[test]
    fn never_two_items_to_one_place_nor_onto_something_there(
        preset in arb_preset(), items in arb_items(), ctx in arb_context(),
    ) {
        let plan = plan(preset, &items, &ctx);
        let key = |p: &Path| path_key(p, ctx.case_sensitive, ctx.normalises);
        let mut places = HashSet::new();
        for op in &plan.operations {
            let to = op.destination().unwrap();
            prop_assert!(places.insert(key(&to)), "twice: {to:?}");
            prop_assert!(
                !ctx.existing.iter().any(|e| key(&e.path) == key(&to)),
                "{to:?} is there already"
            );
        }
    }

    #[test]
    fn stays_inside_the_location_and_moves_only_its_loose_files(
        preset in arb_preset(), items in arb_items(), ctx in arb_context(),
    ) {
        let plan = plan(preset, &items, &ctx);
        for op in &plan.operations {
            let to = op.destination().unwrap();
            prop_assert!(paths::is_within(&ctx.root, &to, true) && to != ctx.root);
            if let Operation::Move { from, .. } = op {
                prop_assert_eq!(from.path().parent(), Some(ctx.root.as_path()));
                prop_assert_eq!(from.kind, ItemKind::File);
            }
        }
        // Every folder is made before a file goes into it, and its parent before it.
        let mut made: Vec<PathBuf> = Vec::new();
        for op in &plan.operations {
            match op {
                Operation::CreateDir { path } => {
                    let parent = path.parent().unwrap();
                    prop_assert!(
                        parent == ctx.root
                            || made.iter().any(|m| m == parent)
                            || ctx.existing.iter().any(|e| e.is_dir && e.path == parent)
                    );
                    made.push(path.clone());
                }
                Operation::Move { to, .. } => {
                    let parent = to.parent().unwrap();
                    prop_assert!(
                        parent == ctx.root
                            || made.iter().any(|m| m == parent)
                            || ctx.existing.iter().any(|e| e.is_dir && e.path == parent)
                    );
                }
                _ => prop_assert!(false),
            }
        }
        prop_assert_eq!(plan.preview.total, plan.operations.iter().filter(|o| matches!(o, Operation::Move { .. })).count());
    }

    #[test]
    fn running_it_on_its_own_result_plans_nothing(
        preset in arb_preset(), items in arb_items(), ctx in arb_context(),
    ) {
        let mut ctx = ctx;
        let first = plan(preset, &items, &ctx);
        // Apply it to the model: moved files leave the root, folders and files appear.
        let moved: HashSet<PathBuf> = first
            .operations
            .iter()
            .filter_map(|op| op.source().map(|s| s.path().to_owned()))
            .collect();
        for op in &first.operations {
            match op {
                Operation::CreateDir { path } => {
                    ctx.existing.push(Existing::plain(path.clone(), true));
                }
                Operation::Move { to, .. } => {
                    ctx.existing.push(Existing::plain(to.clone(), false));
                }
                _ => {}
            }
        }
        let rest: Vec<TidyItem> = items
            .into_iter()
            .filter(|i| !moved.contains(i.source.path()))
            .collect();
        let again = plan(preset, &rest, &ctx);
        prop_assert!(again.operations.is_empty(), "{:?}", again.operations);
    }
}
