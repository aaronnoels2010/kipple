// SPDX-License-Identifier: GPL-3.0-or-later
//! Property tests of the Validator (K-4.2): it must hold for any plan, not only the ones we
//! thought of.

use kipple_core::names::{NameRules, name_key};
use kipple_core::plan::{ConflictWith, IssueKind, Operation};
use kipple_platform::Os;
use proptest::prelude::*;

use super::*;
use crate::validator::fake::FakeFacts;

const DESKTOP: &str = "/Users/zoe/Desktop";
const DOWNLOADS: &str = "/Users/zoe/Downloads";

/// Names over a small alphabet, so collisions (and case or form variants) actually happen.
fn name() -> impl Strategy<Value = String> {
    "[a-cA-C]{1,3}(\\.[tT]xt)?|caf\u{e9}|cafe\u{301}|CON|a:b|x "
}

/// Any place in the pretend machine: inside a Location, a protected folder, outside, on another
/// volume.
fn folder() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        DESKTOP,
        DOWNLOADS,
        "/Users/zoe/Documents",
        "/Users/zoe/Downloads/proj/.git",
        "/Volumes/USB/Photos",
        "/Volumes/nas/Share",
        "/Volumes/ext/Data",
        "/Volumes/Old/Stuff",
    ])
}

fn path() -> impl Strategy<Value = String> {
    (folder(), name()).prop_map(|(dir, n)| format!("{dir}/{n}"))
}

fn operation() -> impl Strategy<Value = Operation> {
    prop_oneof![
        (path(), path()).prop_map(|(a, b)| mv(&a, &b)),
        (path(), name()).prop_map(|(a, n)| rename(&a, &n)),
        path().prop_map(|a| trash(&a)),
        path().prop_map(|a| Operation::CreateDir { path: p(&a) }),
        path().prop_map(|a| Operation::RemoveEmptyDir { path: p(&a) }),
    ]
}

fn machine(existing: &[String]) -> FakeFacts {
    let mut facts = mac();
    for path in existing {
        exists(&mut facts, path);
    }
    facts
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn validation_is_total_deterministic_and_points_at_real_operations(
        ops in prop::collection::vec(operation(), 0..10),
        existing in prop::collection::vec(path(), 0..6),
    ) {
        let facts = machine(&existing);
        let first = validate(&ops, &facts);
        prop_assert_eq!(&first, &validate(&ops, &facts));
        for issue in &first {
            if let Some(index) = issue.operation {
                prop_assert!(index < ops.len());
            }
            if let IssueKind::Conflict { with: ConflictWith::Operation { index } } = issue.kind {
                prop_assert!(Some(index) < issue.operation, "a plan conflict points back");
            }
        }
    }

    /// Appending operations never changes what was found for the earlier ones: the Validator
    /// reads the plan in order, as the Executor runs it.
    #[test]
    fn a_prefix_of_a_plan_is_validated_the_same_as_the_whole(
        ops in prop::collection::vec(operation(), 1..10),
        cut in 0usize..10,
        existing in prop::collection::vec(path(), 0..6),
    ) {
        let facts = machine(&existing);
        let cut = cut.min(ops.len());
        let per_op = |found: Vec<Issue>, limit: usize| -> Vec<Issue> {
            found.into_iter().filter(|i| i.operation.is_some_and(|o| o < limit)).collect()
        };
        prop_assert_eq!(
            per_op(validate(&ops[..cut], &facts), cut),
            per_op(validate(&ops, &facts), cut)
        );
    }

    #[test]
    fn distinct_valid_destinations_never_conflict(
        names in prop::collection::hash_set("[a-z]{3,8}", 1..8),
    ) {
        let facts = mac();
        let ops: Vec<_> = names
            .iter()
            .map(|n| mv(&format!("{DOWNLOADS}/{n}.src"), &format!("{DESKTOP}/{n}.txt")))
            .collect();
        prop_assert_eq!(validate(&ops, &facts), vec![]);
    }

    #[test]
    fn two_names_one_entry_conflict_on_the_first_claimant(
        base in "[a-z]{3,8}", upper in any::<bool>(), nfd in any::<bool>(),
    ) {
        let facts = mac();
        let first = format!("{DESKTOP}/{base}\u{e9}");
        let mut second = format!("{DESKTOP}/{base}\u{e9}");
        if upper { second = second.to_uppercase(); }
        if nfd { second = second.replace('\u{c9}', "E\u{301}").replace('\u{e9}', "e\u{301}"); }
        let found = validate(&[mv(&format!("{DOWNLOADS}/a"), &first), mv(&format!("{DOWNLOADS}/b"), &second)], &facts);
        // APFS: the same name whatever the case or form.
        prop_assert_eq!(
            found.iter().map(|i| (i.operation, i.kind.clone())).collect::<Vec<_>>(),
            vec![(Some(1), IssueKind::Conflict { with: ConflictWith::Operation { index: 0 } })]
        );
    }

    #[test]
    fn a_case_only_rename_is_a_conflict_nowhere_on_a_case_insensitive_volume(base in "[a-z]{1,8}") {
        let mut facts = mac();
        let old = format!("{DESKTOP}/{base}.txt");
        exists(&mut facts, &old);
        let flipped = format!("{}.txt", base.to_uppercase());
        prop_assert_eq!(validate(&[rename(&old, &flipped)], &facts), vec![]);
    }

    #[test]
    fn trash_is_blocked_exactly_where_the_volume_has_no_trash(
        dir in folder(), n in "[a-z]{1,6}",
    ) {
        let facts = mac();
        let path = format!("{dir}/{n}");
        let found = validate(&[trash(&path)], &facts);
        let blocked = found.iter().any(|i| i.kind == IssueKind::NoTrashOnVolume);
        let no_trash_volume = dir.starts_with("/Volumes/USB") || dir.starts_with("/Volumes/nas");
        prop_assert_eq!(blocked, no_trash_volume, "{}", path);
    }

    #[test]
    fn a_move_is_cross_volume_exactly_when_the_volumes_differ(
        from in folder(), to in folder(), n in "[a-z]{1,6}",
    ) {
        let facts = mac();
        let found = validate(&[mv(&format!("{from}/{n}.a"), &format!("{to}/{n}.b"))], &facts);
        let refused = found.iter().any(|i| i.kind == IssueKind::CrossVolumeNotSupported);
        let volume_of = |dir: &str| -> Option<&'static str> {
            // The unplugged drive's folder isn't on any known volume: it falls under `/`.
            ["/Volumes/USB", "/Volumes/nas", "/Volumes/ext"]
                .into_iter()
                .find(|root| dir.starts_with(root))
                .or(Some("data"))
        };
        let same = volume_of(from) == volume_of(to);
        prop_assert_eq!(refused, !same, "{} -> {}", from, to);
    }

    /// Whatever the host, a new name is refused by exactly the rules of its target volume: the
    /// Windows rules on exFAT and SMB (and on a Windows host), ext4's only where Linux is the host.
    #[test]
    fn rename_validity_follows_the_target_rules_on_any_host(
        host in prop::sample::select(vec![Os::MacOs, Os::Windows, Os::Linux]),
        target in prop::sample::select(vec!["/Volumes/USB/Photos", "/Volumes/nas/Share", "/Volumes/ext/Data"]),
        new_name in "[ -~é]{1,12}",
    ) {
        let mut facts = mac();
        facts.os = host;
        let rules = match (host, target) {
            (Os::Windows, _) | (_, "/Volumes/USB/Photos" | "/Volumes/nas/Share") => NameRules::Windows,
            (Os::MacOs, _) => NameRules::MacOs,
            (Os::Linux, _) => NameRules::Linux,
        };
        let found = validate(&[rename(&format!("{target}/old.txt"), &new_name)], &facts);
        let reported = found.iter().find_map(|i| match &i.kind {
            IssueKind::InvalidName { problem, rules, .. } => Some((problem.clone(), *rules)),
            _ => None,
        });
        let expected = rules.check_new_name(new_name.as_ref()).err().map(|problem| (problem, rules));
        prop_assert_eq!(reported, expected);
    }

    #[test]
    fn at_most_one_sync_notice_per_provider_and_none_for_unsynced_plans(
        ops in prop::collection::vec(operation(), 0..8),
    ) {
        let mut facts = mac();
        facts.sync_roots = vec![SyncRoot { path: p(DESKTOP), provider: SyncProvider::OneDrive }];
        let found = validate(&ops, &facts);
        let notices = found.iter().filter(|i| matches!(i.kind, IssueKind::SyncRootNotice { .. })).count();
        prop_assert!(notices <= 1);
        let touches = ops.iter().any(|op| {
            op.vacates().into_iter().map(Path::to_path_buf).chain(op.destination())
                .any(|path| path.starts_with(p(DESKTOP)))
        });
        prop_assert_eq!(notices == 1, touches);
    }

    #[test]
    fn name_keys_agree_with_what_the_validator_calls_a_collision(a in name(), b in name()) {
        // An invalid name is reported as that, and has no place to collide in.
        prop_assume!(NameRules::MacOs.check_name(b.as_ref()).is_ok());
        let mut facts = mac();
        exists(&mut facts, &format!("{DESKTOP}/{a}"));
        let found = validate(&[mv(&format!("{DOWNLOADS}/src"), &format!("{DESKTOP}/{b}"))], &facts);
        let conflict = found.iter().any(|i| matches!(i.kind, IssueKind::Conflict { .. }));
        let same = name_key(a.as_ref(), false, true) == name_key(b.as_ref(), false, true);
        prop_assert_eq!(conflict, same);
    }
}
