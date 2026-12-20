// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::HashSet;
use std::ffi::OsString;

use proptest::prelude::*;

use super::*;
use crate::item::ItemKind;
use crate::names::name_key;

fn folder(rules: NameRules, case_sensitive: bool, siblings: &[&str]) -> FolderContext {
    FolderContext {
        path: "/dir".into(),
        rules,
        case_sensitive,
        normalises: false,
        siblings: siblings.iter().map(OsString::from).collect(),
    }
}

fn item(name: &str) -> RenameItem {
    RenameItem {
        name: name.into(),
        kind: ItemKind::File,
        folder: 0,
        created: None,
        modified: None,
        taken: None,
    }
}

fn context(rules: NameRules, case_sensitive: bool, siblings: &[&str]) -> RenameContext {
    RenameContext {
        folders: vec![folder(rules, case_sensitive, siblings)],
        utc_offset_secs: 0,
    }
}

/// Renames `names` (which are also all the siblings) on a case-sensitive Linux volume.
fn run(names: &[&str], steps: &[Step]) -> Vec<RenameRow> {
    run_in(names, names, steps, NameRules::Linux, true)
}

fn run_in(
    names: &[&str],
    siblings: &[&str],
    steps: &[Step],
    rules: NameRules,
    case_sensitive: bool,
) -> Vec<RenameRow> {
    let items: Vec<_> = names.iter().map(|n| item(n)).collect();
    let outcome = rename(&items, steps, &context(rules, case_sensitive, siblings));
    assert!(outcome.step_errors.is_empty(), "{:?}", outcome.step_errors);
    outcome.rows
}

fn new_names(rows: &[RenameRow]) -> Vec<&str> {
    rows.iter().map(|r| r.new_name.as_str()).collect()
}

fn replace(find: &str, with: &str) -> Step {
    Step::Replace {
        find: find.into(),
        with: with.into(),
        regex: false,
        match_case: false,
        scope: Scope::Stem,
    }
}

#[test]
fn replace_plain_is_literal_and_ignores_case_unless_asked() {
    let rows = run(&["Report.txt", "a.b$.txt"], &[replace("REPORT", "x")]);
    assert_eq!(new_names(&rows), ["x.txt", "a.b$.txt"]);
    let rows = run(&["a.b$.txt"], &[replace("b$", "$0")]);
    assert_eq!(new_names(&rows), ["a.$0.txt"], "no expansion in plain mode");
    let strict = Step::Replace {
        find: "REPORT".into(),
        with: "x".into(),
        regex: false,
        match_case: true,
        scope: Scope::Stem,
    };
    assert_eq!(new_names(&run(&["Report.txt"], &[strict])), ["Report.txt"]);
}

#[test]
fn replace_regex_uses_groups_and_leaves_the_extension_alone() {
    let step = Step::Replace {
        find: r"(\d+)-(\d+)".into(),
        with: "${2}_${1}".into(),
        regex: true,
        match_case: true,
        scope: Scope::Stem,
    };
    let rows = run(&["12-34.7z", "IMG 1-2.jpg"], &[step]);
    assert_eq!(new_names(&rows), ["34_12.7z", "IMG 2_1.jpg"]);
}

#[test]
fn a_bad_step_changes_nothing_and_is_reported() {
    let steps = [
        replace("", "x"),
        Step::Replace {
            find: "(".into(),
            with: String::new(),
            regex: true,
            match_case: false,
            scope: Scope::Stem,
        },
        Step::Date {
            source: DateSource::Created,
            format: "%Q".into(),
            position: Position::Start,
            separator: "_".into(),
        },
        Step::Extension { to: ".jpg".into() },
        Step::Trim,
    ];
    let outcome = rename(
        &[item("a.txt")],
        &steps,
        &context(NameRules::Linux, true, &["a.txt"]),
    );
    let problems: Vec<_> = outcome
        .step_errors
        .iter()
        .map(|e| (e.index, e.problem))
        .collect();
    assert_eq!(
        problems,
        [
            (0, StepProblem::EmptyFind),
            (1, StepProblem::BadRegex),
            (2, StepProblem::BadDateFormat),
            (3, StepProblem::BadExtension)
        ]
    );
    assert!(!outcome.rows[0].changed());
}

#[test]
fn a_hostile_pattern_is_refused_not_run() {
    let step = Step::Replace {
        find: "(a{1000}){1000}{1000}".into(),
        with: String::new(),
        regex: true,
        match_case: true,
        scope: Scope::Stem,
    };
    assert_eq!(check_steps(&[step])[0].problem, StepProblem::BadRegex);
}

#[test]
fn title_case_keeps_an_apostrophe_inside_a_word() {
    let step = Step::Case {
        style: CaseStyle::Title,
        scope: Scope::Stem,
    };
    let rows = run(&["don't stop\u{2019}n go 'quoted'.txt"], &[step]);
    assert_eq!(rows[0].new_name, "Don't Stop\u{2019}n Go 'Quoted'.txt");
}

#[test]
fn steps_and_texts_have_limits() {
    let many = vec![Step::Trim; MAX_STEPS + 1];
    assert_eq!(
        check_steps(&many),
        [StepError {
            index: MAX_STEPS,
            problem: StepProblem::TooLarge
        }]
    );
    assert!(check_steps(&many[..MAX_STEPS]).is_empty());
    let big = "x".repeat(MAX_TEXT_BYTES + 1);
    let steps = [
        Step::Prefix { text: big.clone() },
        replace(&big, "y"),
        replace("a", &big),
        Step::Extension { to: "x".into() },
    ];
    let problems: Vec<_> = check_steps(&steps)
        .iter()
        .map(|e| (e.index, e.problem))
        .collect();
    assert_eq!(
        problems,
        [
            (0, StepProblem::TooLarge),
            (1, StepProblem::TooLarge),
            (2, StepProblem::TooLarge)
        ]
    );
    assert!(
        check_steps(&[Step::Prefix {
            text: "x".repeat(MAX_TEXT_BYTES)
        }])
        .is_empty()
    );
}

#[test]
fn a_name_that_explodes_stops_growing_and_is_refused() {
    // `x*` matches the empty string between every character: 1 KiB of replacement each.
    let boom = Step::Replace {
        find: "x*".into(),
        with: "y".repeat(MAX_TEXT_BYTES),
        regex: true,
        match_case: true,
        scope: Scope::Name,
    };
    let steps = [boom.clone(), boom.clone(), boom];
    let rows = run(&["abcdef.txt"], &steps);
    assert!(rows[0].new_name.len() <= 1024, "{}", rows[0].new_name.len());
    assert_eq!(rows[0].issues[0].code(), "too_long");
    assert!(!rows[0].applies());
}

#[test]
fn prefix_and_suffix_go_around_the_stem() {
    let rows = run(
        &["a.tar.gz", "noext", ".hidden"],
        &[
            Step::Prefix { text: "P_".into() },
            Step::Suffix { text: "_S".into() },
        ],
    );
    assert_eq!(
        new_names(&rows),
        ["P_a.tar_S.gz", "P_noext_S", "P_.hidden_S"]
    );
}

#[test]
fn sequence_counts_in_batch_order_and_pads() {
    let step = Step::Sequence {
        start: 8,
        by: 2,
        digits: 3,
        position: Position::End,
        separator: "-".into(),
    };
    let rows = run(&["a.txt", "b.txt", "c.txt"], &[step]);
    assert_eq!(new_names(&rows), ["a-008.txt", "b-010.txt", "c-012.txt"]);
}

#[test]
fn case_styles() {
    let case = |style, name: &str| {
        let step = Step::Case {
            style,
            scope: Scope::Stem,
        };
        run(&[name], &[step])[0].new_name.clone()
    };
    assert_eq!(case(CaseStyle::Lower, "My FILE.TXT"), "my file.TXT");
    assert_eq!(case(CaseStyle::Upper, "my file.txt"), "MY FILE.txt");
    assert_eq!(
        case(CaseStyle::Title, "my fILE-name_x.txt"),
        "My File-Name_X.txt"
    );
    assert_eq!(
        case(CaseStyle::Kebab, "My fileName_v2.txt"),
        "my-file-name-v2.txt"
    );
    assert_eq!(
        case(CaseStyle::Snake, "My fileName.txt"),
        "my_file_name.txt"
    );
    let ext = Step::Case {
        style: CaseStyle::Lower,
        scope: Scope::Extension,
    };
    assert_eq!(run(&["A.JPG"], &[ext])[0].new_name, "A.jpg");
    let whole = Step::Case {
        style: CaseStyle::Lower,
        scope: Scope::Name,
    };
    assert_eq!(run(&["A.JPG"], &[whole])[0].new_name, "a.jpg");
}

#[test]
fn dates_use_the_offset_and_a_missing_one_blocks_the_row() {
    let step = Step::Date {
        source: DateSource::ExifDate,
        format: "%Y-%m-%d".into(),
        position: Position::Start,
        separator: "_".into(),
    };
    let mut with = item("a.jpg");
    with.taken = Some(Timestamp::from_secs(1_792_578_030 + 20 * 3600));
    let without = item("b.jpg");
    let mut context = context(NameRules::Linux, true, &["a.jpg", "b.jpg"]);
    context.utc_offset_secs = 4 * 3600;
    let rows = rename(&[with, without], &[step], &context).rows;
    assert_eq!(rows[0].new_name, "2026-10-22_a.jpg");
    assert!(rows[0].issues.is_empty());
    assert_eq!(rows[1].issues, [RenameIssue::MissingDate]);
    assert!(!rows[1].applies());
}

/// The inline rename (K-6.5) edits the stem in the UI and shows the extension it keeps; its
/// `splitName` (app/src/features/rename) has the same cases: keep the two in step.
#[test]
fn the_extension_rule_the_inline_rename_mirrors() {
    let cases = [
        ("photo.jpg", ItemKind::File, "S.jpg"),
        ("a.tar.gz", ItemKind::File, "S.gz"),
        (".bashrc", ItemKind::File, "S"),
        ("a.", ItemKind::File, "S"),
        ("noext", ItemKind::File, "S"),
        ("l.txt", ItemKind::Symlink, "S.txt"),
        ("v1.2", ItemKind::Dir, "S"),
        ("App.app", ItemKind::Bundle, "S"),
    ];
    let set = Step::Set {
        text: "S".into(),
        scope: Scope::Stem,
    };
    for (name, kind, new_name) in cases {
        let item = RenameItem { kind, ..item(name) };
        let context = context(NameRules::Linux, true, &[name]);
        let rows = rename(&[item], std::slice::from_ref(&set), &context).rows;
        assert_eq!(rows[0].new_name, new_name, "{name}");
    }
}

#[test]
fn set_replaces_one_part_and_keeps_the_rest() {
    let set = |text: &str, scope| Step::Set {
        text: text.into(),
        scope,
    };
    assert_eq!(
        run(&["a.tar.gz"], &[set("b", Scope::Stem)])[0].new_name,
        "b.gz"
    );
    assert_eq!(
        run(&["a.txt"], &[set("md", Scope::Extension)])[0].new_name,
        "a.md"
    );
    assert_eq!(
        run(&["a.txt"], &[set("x.y", Scope::Name)])[0].new_name,
        "x.y"
    );
    // The text is taken as it is: no `$` expansion, no pattern.
    assert_eq!(
        run(&["a.txt"], &[set("$1*", Scope::Stem)])[0].new_name,
        "$1*.txt"
    );
}

#[test]
fn trim_normalise_remove_and_extension() {
    let rows = run(
        &["  a   b  .txt"],
        &[
            Step::Trim,
            Step::Remove {
                chars: "b".into(),
                scope: Scope::Stem,
            },
        ],
    );
    assert_eq!(new_names(&rows), ["a .txt"]);
    let strip = Step::Normalise {
        mode: NormaliseMode::StripAccents,
    };
    assert_eq!(
        run(&["Caf\u{e9} cr\u{e8}me.txt"], &[strip])[0].new_name,
        "Cafe creme.txt"
    );
    let swap = Step::Extension { to: "md".into() };
    assert_eq!(
        new_names(&run(&["a.txt", "b", ".c"], &[swap])),
        ["a.md", "b.md", ".c.md"]
    );
    let drop = Step::Extension { to: String::new() };
    assert_eq!(run(&["a.txt"], &[drop])[0].new_name, "a");
}

#[test]
fn folders_have_no_extension() {
    let mut dir = item("v1.2");
    dir.kind = ItemKind::Dir;
    let steps = [
        Step::Suffix { text: "x".into() },
        Step::Extension { to: "zip".into() },
    ];
    let rows = rename(&[dir], &steps, &context(NameRules::Linux, true, &["v1.2"])).rows;
    assert_eq!(rows[0].new_name, "v1.2x");
}

#[test]
fn a_name_nobody_changes_stays_nfd_and_a_changed_one_is_nfc() {
    let nfd = "e\u{301}.txt";
    let same = run(&[nfd], &[replace("zzz", "y")]);
    assert_eq!(same[0].new_name, nfd);
    assert!(!same[0].changed());
    let changed = run(&[nfd], &[Step::Prefix { text: "a".into() }]);
    assert_eq!(changed[0].new_name, "a\u{e9}.txt");
    assert!(crate::names::is_nfc(&changed[0].new_name));
}

#[test]
fn names_follow_the_rules_of_the_volume() {
    let step = replace("x", "CON");
    let linux = run_in(
        &["x.txt"],
        &["x.txt"],
        std::slice::from_ref(&step),
        NameRules::Linux,
        true,
    );
    assert!(linux[0].issues.is_empty());
    let windows = run_in(&["x.txt"], &["x.txt"], &[step], NameRules::Windows, false);
    assert_eq!(
        windows[0].issues,
        [RenameIssue::InvalidName {
            problem: NameProblem::ReservedName("CON".into())
        }]
    );
    assert_eq!(windows[0].issues[0].code(), "reserved_name");
    let slash = run(&["a.txt"], &[replace("a", "b/c")]);
    assert_eq!(slash[0].issues[0].code(), "illegal_char");
    let empty = run(
        &["a"],
        &[Step::Remove {
            chars: "a".into(),
            scope: Scope::Stem,
        }],
    );
    assert_eq!(empty[0].issues[0].code(), "empty");
}

#[test]
fn two_items_with_one_new_name_both_stop() {
    let rows = run(
        &["a1.txt", "a2.txt", "b.txt"],
        &[replace("a1", "z"), replace("a2", "z")],
    );
    assert_eq!(rows[0].issues, [RenameIssue::DuplicateInBatch]);
    assert_eq!(rows[1].issues, [RenameIssue::DuplicateInBatch]);
    assert!(rows[2].issues.is_empty());
}

#[test]
fn case_insensitive_volumes_see_through_letter_case() {
    let steps = [replace("a", "B")];
    let rows = run_in(
        &["a.txt", "b.txt"],
        &["a.txt", "b.txt"],
        &steps,
        NameRules::MacOs,
        false,
    );
    // `a.txt` -> `B.txt`, but `b.txt` stays: the same name on this volume.
    assert_eq!(rows[0].issues, [RenameIssue::DuplicateInBatch]);
    let rows = run_in(
        &["a.txt", "b.txt"],
        &["a.txt", "b.txt"],
        &steps,
        NameRules::Linux,
        true,
    );
    assert!(rows[0].issues.is_empty());
}

#[test]
fn an_entry_outside_the_batch_blocks_the_name() {
    let rows = run_in(
        &["a.txt"],
        &["a.txt", "Z.txt"],
        &[replace("a", "z")],
        NameRules::MacOs,
        false,
    );
    assert_eq!(rows[0].issues, [RenameIssue::ExistsInFolder]);
    let rows = run_in(
        &["a.txt"],
        &["a.txt", "Z.txt"],
        &[replace("a", "z")],
        NameRules::Linux,
        true,
    );
    assert!(rows[0].issues.is_empty());
}

#[test]
fn a_name_a_batch_item_leaves_is_free_and_the_order_follows() {
    // a -> b, b -> c: `b` moves out first, then `a` may take its name.
    let items = [item("a.txt"), item("b.txt")];
    let steps = [replace("b", "c"), replace("a", "b")];
    let rows = rename(
        &items,
        &steps,
        &context(NameRules::Linux, true, &["a.txt", "b.txt"]),
    )
    .rows;
    assert_eq!(new_names(&rows), ["b.txt", "c.txt"]);
    assert!(rows.iter().all(|r| r.applies()));
    assert!(
        rows[1].order < rows[0].order,
        "b.txt must move before a.txt takes its name"
    );
}

#[test]
fn a_swap_needs_a_temporary_name_and_is_refused() {
    // `ab` and `ba` trade names.
    let swap = Step::Replace {
        find: "^(a)(b)$|^(b)(a)$".into(),
        with: "${2}${1}${4}${3}".into(),
        regex: true,
        match_case: true,
        scope: Scope::Stem,
    };
    let rows = run(&["ab.txt", "ba.txt"], &[swap]);
    assert_eq!(new_names(&rows), ["ba.txt", "ab.txt"]);
    assert_eq!(rows[0].issues, [RenameIssue::Cycle]);
    assert_eq!(rows[1].issues, [RenameIssue::Cycle]);
}

#[test]
fn stopping_one_row_stops_the_row_that_wanted_its_name() {
    // `a` -> `b.` is invalid on Windows, so `a` stays and `c` -> `a` collides with it.
    let to_dotted = Step::Replace {
        find: "a.x".into(),
        with: "b.".into(),
        regex: false,
        match_case: true,
        scope: Scope::Name,
    };
    let steps = [to_dotted, replace("c", "a")];
    let rows = run_in(
        &["a.x", "c.x"],
        &["a.x", "c.x"],
        &steps,
        NameRules::Windows,
        false,
    );
    assert_eq!(rows[0].issues[0].code(), "trailing_dot");
    assert_eq!(rows[1].issues, [RenameIssue::DuplicateInBatch]);
}

#[test]
fn case_only_change_is_flagged_where_the_volume_ignores_case() {
    let rows = run_in(
        &["a.txt"],
        &["a.txt"],
        &[replace("a", "A")],
        NameRules::MacOs,
        false,
    );
    assert!(rows[0].case_only);
    assert!(rows[0].applies());
    let rows = run_in(
        &["a.txt"],
        &["a.txt"],
        &[replace("a", "A")],
        NameRules::Linux,
        true,
    );
    assert!(!rows[0].case_only);
}

#[test]
fn rows_of_different_folders_do_not_collide() {
    let mut context = context(NameRules::Linux, true, &["a.txt"]);
    context
        .folders
        .push(folder(NameRules::Linux, true, &["b.txt"]));
    let mut second = item("b.txt");
    second.folder = 1;
    let rows = rename(&[item("a.txt"), second], &[replace("b", "a")], &context).rows;
    assert_eq!(new_names(&rows), ["a.txt", "a.txt"]);
    assert!(rows[1].applies());
}

#[test]
fn operations_are_ordered_and_skip_what_does_not_apply() {
    use crate::identity::{ContentStamp, Identity, VolumeId};
    use crate::plan::Operation;
    let source = |name: &str| Source {
        identity: Identity {
            volume: VolumeId("v".into()),
            file: None,
            path: format!("/dir/{name}").into(),
        },
        kind: ItemKind::File,
        content: ContentStamp {
            size: 1,
            modified: Timestamp(0),
            changed: None,
            hash: None,
        },
    };
    let steps = [replace("b", "c"), replace("a", "b")];
    let items = [item("a.txt"), item("b.txt"), item("keep.txt")];
    let rows = rename(
        &items,
        &steps,
        &context(NameRules::Linux, true, &["a.txt", "b.txt", "keep.txt"]),
    )
    .rows;
    let sources: Vec<_> = items.iter().map(|i| source(&i.name)).collect();
    let ops = operations(&sources, &rows);
    let names: Vec<_> = ops
        .iter()
        .map(|op| match op {
            Operation::Rename { new_name, .. } => new_name.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(names, ["c.txt", "b.txt"]);
}

#[test]
fn steps_survive_json() {
    let steps = vec![
        replace("a", "b"),
        Step::Sequence {
            start: 1,
            by: 1,
            digits: 3,
            position: Position::End,
            separator: "_".into(),
        },
        Step::Case {
            style: CaseStyle::Kebab,
            scope: Scope::Name,
        },
    ];
    let json = serde_json::to_string(&steps).unwrap();
    assert!(json.contains(r#""type":"replace""#));
    assert_eq!(serde_json::from_str::<Vec<Step>>(&json).unwrap(), steps);
    let minimal: Step =
        serde_json::from_str(r#"{"type":"replace","find":"a","with":"b"}"#).unwrap();
    assert_eq!(minimal, replace("a", "b"));
}

// ---- properties ----

/// Stems with accents (composed and decomposed), a case-folding trap, multi-dot names, dotfiles
/// and names with no extension.
fn arb_name() -> impl Strategy<Value = String> {
    let stem = prop::sample::select(vec![
        "a",
        "A",
        "b c",
        " b ",
        "caf\u{e9}",
        "cafe\u{301}",
        "\u{df}",
        "\u{130}x",
        "don't",
        "x-y_z",
        "IMG 1",
        "v1.2",
        "a.b",
        ".hidden",
        "..",
        "n\u{fc}",
        "\u{3a3}\u{3a3}",
        "tab\tx",
        "CON",
        "end.",
    ]);
    let ext = prop::sample::select(vec!["", ".txt", ".JPG", ".tar.gz", ".md", ".", ".e\u{301}"]);
    (stem, ext).prop_map(|(s, e)| format!("{s}{e}"))
}

fn arb_scope() -> impl Strategy<Value = Scope> {
    prop::sample::select(vec![Scope::Stem, Scope::Extension, Scope::Name])
}

/// Every kind of step, with a valid or invalid body.
fn arb_step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (
            "[a-c\u{e9}.]{1,2}",
            "[a-c_/ .]{0,3}",
            arb_scope(),
            any::<bool>()
        )
            .prop_map(|(find, with, scope, match_case)| Step::Replace {
                find,
                with,
                regex: false,
                match_case,
                scope
            }),
        (
            prop::sample::select(vec![
                r"(\w)(\w)",
                r"^.",
                r"\s+",
                r"x*",
                r"(?i)A",
                r"[.]",
                r"$"
            ]),
            prop::sample::select(vec!["$2$1", "", "_", "${1}${1}", "."]),
            arb_scope()
        )
            .prop_map(|(find, with, scope)| Step::Replace {
                find: find.into(),
                with: with.into(),
                regex: true,
                match_case: false,
                scope
            }),
        ("[a-c\u{e9}. ]{0,3}", arb_scope())
            .prop_map(|(chars, scope)| Step::Remove { chars, scope }),
        "[a-c _.\u{e9}]{0,3}".prop_map(|text| Step::Prefix { text }),
        "[a-c _.\u{e9}]{0,3}".prop_map(|text| Step::Suffix { text }),
        Just(Step::Trim),
        ("[a-c\\u{e9}. ]{0,3}", arb_scope()).prop_map(|(text, scope)| Step::Set { text, scope }),
        (0u32..5, 0u32..3, 0u8..4, any::<bool>()).prop_map(|(start, by, digits, end)| {
            Step::Sequence {
                start,
                by,
                digits,
                position: if end { Position::End } else { Position::Start },
                separator: "_".into(),
            }
        }),
        (
            prop::sample::select(vec![
                CaseStyle::Lower,
                CaseStyle::Upper,
                CaseStyle::Title,
                CaseStyle::Kebab,
                CaseStyle::Snake,
            ]),
            arb_scope()
        )
            .prop_map(|(style, scope)| Step::Case { style, scope }),
        (
            prop::sample::select(vec![
                DateSource::Created,
                DateSource::Modified,
                DateSource::ExifDate
            ]),
            prop::sample::select(vec!["%Y-%m-%d", "%H:%M", "%y", "%Q", "%"]),
            any::<bool>()
        )
            .prop_map(|(source, format, end)| Step::Date {
                source,
                format: format.into(),
                position: if end { Position::End } else { Position::Start },
                separator: "-".into(),
            }),
        prop::sample::select(vec![NormaliseMode::Nfc, NormaliseMode::StripAccents])
            .prop_map(|mode| Step::Normalise { mode }),
        prop::sample::select(vec!["", "md", "JPG", "a.b", "x/y"])
            .prop_map(|to| Step::Extension { to: to.into() }),
    ]
}

/// Steps that only touch the stem, so a file's extension must come through them.
fn arb_stem_step() -> impl Strategy<Value = Step> {
    arb_step().prop_filter("stem only", |step| match step {
        Step::Replace { scope, .. }
        | Step::Set { scope, .. }
        | Step::Remove { scope, .. }
        | Step::Case { scope, .. } => *scope == Scope::Stem,
        Step::Normalise { .. } | Step::Extension { .. } => false,
        _ => true,
    })
}

#[derive(Debug)]
struct Setup {
    items: Vec<RenameItem>,
    context: RenameContext,
}

fn arb_setup(steps: impl Strategy<Value = Step>) -> impl Strategy<Value = (Setup, Vec<Step>)> {
    (
        prop::collection::vec((arb_name(), any::<bool>(), any::<bool>()), 1..8),
        prop::collection::vec(arb_name(), 0..4),
        prop::collection::vec(steps, 1..5),
        any::<bool>(),
        prop::sample::select(vec![NameRules::Windows, NameRules::MacOs, NameRules::Linux]),
        any::<bool>(),
    )
        .prop_map(
            |(batch, others, steps, case_sensitive, rules, normalises)| {
                // A folder lists each name once; two names equal on this volume are one entry.
                let mut seen = HashSet::new();
                let mut items = Vec::new();
                let mut siblings = Vec::new();
                for (name, dir, dated) in &batch {
                    if seen.insert(name_key(name.as_ref(), case_sensitive, normalises)) {
                        let mut it = item(name);
                        if *dir {
                            it.kind = ItemKind::Dir;
                        }
                        if *dated {
                            it.created = Some(Timestamp::from_secs(1_700_000_000));
                            it.modified = Some(Timestamp::from_secs(1_600_000_000));
                        }
                        items.push(it);
                        siblings.push(OsString::from(name));
                    }
                }
                for name in &others {
                    if seen.insert(name_key(name.as_ref(), case_sensitive, normalises)) {
                        siblings.push(OsString::from(name));
                    }
                }
                let folder = FolderContext {
                    path: "/dir".into(),
                    rules,
                    case_sensitive,
                    normalises,
                    siblings,
                };
                (
                    Setup {
                        items,
                        context: RenameContext {
                            folders: vec![folder],
                            utc_offset_secs: 3600,
                        },
                    },
                    steps,
                )
            },
        )
}

proptest! {
    #[test]
    fn same_input_same_output((s, steps) in arb_setup(arb_step())) {
        prop_assert_eq!(rename(&s.items, &steps, &s.context), rename(&s.items, &steps, &s.context));
    }

    #[test]
    fn rows_that_apply_never_collide((s, steps) in arb_setup(arb_step())) {
        let rows = rename(&s.items, &steps, &s.context).rows;
        prop_assert_eq!(rows.len(), s.items.len());
        let f = &s.context.folders[0];
        let key = |n: &str| name_key(n.as_ref(), f.case_sensitive, f.normalises);
        // What is in the folder after the batch: the new names of rows that apply, the old
        // names of every other batch row, and everything the batch doesn't hold.
        let batch_old: HashSet<_> = s.items.iter().map(|i| key(&i.name)).collect();
        let mut taken: HashSet<_> = f
            .siblings
            .iter()
            .map(|n| name_key(n, f.case_sensitive, f.normalises))
            .filter(|k| !batch_old.contains(k))
            .collect();
        for row in &rows {
            let name = if row.applies() { &row.new_name } else { &row.old_name };
            prop_assert!(taken.insert(key(name)), "{} collides in {:?}", name, rows);
        }
    }

    #[test]
    fn applied_names_are_valid_and_nfc((s, steps) in arb_setup(arb_step())) {
        let f = &s.context.folders[0];
        for row in rename(&s.items, &steps, &s.context).rows.iter().filter(|r| r.applies()) {
            prop_assert!(f.rules.check_new_name(row.new_name.as_ref()).is_ok(), "{}", row.new_name);
            prop_assert!(crate::names::is_nfc(&row.new_name));
            prop_assert!(row.new_name.len() <= 1024);
        }
    }

    #[test]
    fn a_bad_step_changes_nothing((s, steps) in arb_setup(arb_step())) {
        let outcome = rename(&s.items, &steps, &s.context);
        if !outcome.step_errors.is_empty() {
            prop_assert!(outcome.rows.iter().all(|r| !r.changed() && r.issues.is_empty()));
        }
    }

    #[test]
    fn the_extension_survives_stem_steps((s, steps) in arb_setup(arb_stem_step())) {
        for (item, row) in s.items.iter().zip(rename(&s.items, &steps, &s.context).rows) {
            let dot = item.name.rfind('.').filter(|&i| i > 0 && i + 1 < item.name.len());
            if let (ItemKind::File, Some(i)) = (item.kind, dot) {
                // Past the NFC pass: a changed name is written composed.
                let ext = &item.name[i..];
                let composed: String = unicode_normalization::UnicodeNormalization::nfc(ext).collect();
                prop_assert!(
                    row.new_name.ends_with(ext) || row.new_name.ends_with(&composed),
                    "{} -> {}", item.name, row.new_name
                );
            }
        }
    }

    #[test]
    fn an_order_never_puts_a_row_before_the_one_it_waits_for((s, steps) in arb_setup(arb_step())) {
        let f = &s.context.folders[0];
        let key = |n: &str| name_key(n.as_ref(), f.case_sensitive, f.normalises);
        let rows = rename(&s.items, &steps, &s.context).rows;
        for (i, row) in rows.iter().enumerate().filter(|(_, r)| r.applies()) {
            let wanted = key(&row.new_name);
            if let Some((j, other)) = rows.iter().enumerate().find(|(j, o)| {
                *j != i && o.applies() && key(&o.old_name) == wanted
            }) {
                prop_assert!(other.order < row.order, "row {i} runs before row {j}");
            }
        }
    }
}
