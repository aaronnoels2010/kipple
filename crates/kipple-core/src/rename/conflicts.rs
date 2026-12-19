// SPDX-License-Identifier: GPL-3.0-or-later
//! Conflicts between the new names of a batch, and with what else is in the folder.
//!
//! A row that can't be applied keeps its old name, which another row may be after, so settling
//! one conflict can start another: this runs until nothing changes (each pass only ever turns a
//! row off, so it ends).

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};

use super::{RenameContext, RenameIssue};
use crate::names::name_key;

pub(super) struct Draft {
    pub folder: usize,
    pub old_name: String,
    pub new_name: String,
    pub issues: Vec<RenameIssue>,
}

type Key = (usize, OsString);

/// Marks conflicting rows with an issue and returns, per row, the place the rows that still apply
/// must run in (meaningless for the others) and whether only letter case or Unicode form changes
/// (on a volume that ignores that).
pub(super) fn settle(drafts: &mut [Draft], context: &RenameContext) -> Vec<(usize, bool)> {
    let key_of = |folder: usize, name: &str| -> Key {
        let f = &context.folders[folder];
        (
            folder,
            name_key(OsStr::new(name), f.case_sensitive, f.normalises),
        )
    };
    let old_keys: Vec<Key> = drafts
        .iter()
        .map(|d| key_of(d.folder, &d.old_name))
        .collect();
    let new_keys: Vec<Key> = drafts
        .iter()
        .map(|d| key_of(d.folder, &d.new_name))
        .collect();

    let mut active: Vec<bool> = drafts
        .iter()
        .map(|d| d.new_name != d.old_name && d.issues.is_empty())
        .collect();

    // What stays in a folder that the batch doesn't touch: every sibling except batch items.
    let mut outside: HashSet<Key> = HashSet::new();
    for (folder, f) in context.folders.iter().enumerate() {
        for sibling in &f.siblings {
            outside.insert((folder, name_key(sibling, f.case_sensitive, f.normalises)));
        }
    }
    for key in &old_keys {
        outside.remove(key);
    }

    let mut by_target: HashMap<&Key, Vec<usize>> = HashMap::new();
    for (row, on) in active.iter().enumerate() {
        if *on {
            by_target.entry(&new_keys[row]).or_default().push(row);
        }
    }
    let by_old: HashMap<&Key, usize> = old_keys.iter().enumerate().map(|(i, k)| (k, i)).collect();

    let mut queue: Vec<usize> = Vec::new();
    // Rows that were never going to move keep their names, so others can't take them.
    for (row, on) in active.iter().enumerate() {
        if !*on {
            queue.push(row);
        }
    }

    let turn_off = |row: usize,
                    issue: RenameIssue,
                    active: &mut Vec<bool>,
                    queue: &mut Vec<usize>,
                    drafts: &mut [Draft]| {
        active[row] = false;
        drafts[row].issues.push(issue);
        queue.push(row);
    };

    // Two rows ending up with one name: both are at fault.
    for rows in by_target.values().filter(|rows| rows.len() > 1) {
        for &row in rows {
            turn_off(
                row,
                RenameIssue::DuplicateInBatch,
                &mut active,
                &mut queue,
                drafts,
            );
        }
    }
    for row in 0..drafts.len() {
        if active[row] && outside.contains(&new_keys[row]) {
            turn_off(
                row,
                RenameIssue::ExistsInFolder,
                &mut active,
                &mut queue,
                drafts,
            );
        }
    }

    let drain = |active: &mut Vec<bool>, queue: &mut Vec<usize>, drafts: &mut [Draft]| {
        while let Some(row) = queue.pop() {
            // `row` keeps its old name; whoever wanted that name can't have it.
            for &other in by_target.get(&old_keys[row]).into_iter().flatten() {
                if other != row && active[other] {
                    active[other] = false;
                    drafts[other].issues.push(RenameIssue::DuplicateInBatch);
                    queue.push(other);
                }
            }
        }
    };
    drain(&mut active, &mut queue, drafts);

    // `next[r]` is the row whose old name `r` takes, which must move first.
    let next = |active: &[bool], row: usize| -> Option<usize> {
        by_old
            .get(&new_keys[row])
            .copied()
            .filter(|&other| other != row && active[other])
    };
    let mut cycle_rows = Vec::new();
    let mut seen = vec![0usize; drafts.len()];
    for start in 0..drafts.len() {
        if !active[start] || seen[start] != 0 {
            continue;
        }
        let mark = start + 1;
        let mut at = start;
        loop {
            seen[at] = mark;
            match next(&active, at) {
                Some(n) if seen[n] == 0 => at = n,
                Some(n) if seen[n] == mark => {
                    // Walked into this very walk: `n` and everything after it is a loop.
                    let mut member = n;
                    loop {
                        cycle_rows.push(member);
                        member = next(&active, member).unwrap_or(n);
                        if member == n {
                            break;
                        }
                    }
                    break;
                }
                _ => break,
            }
        }
    }
    for row in cycle_rows {
        turn_off(row, RenameIssue::Cycle, &mut active, &mut queue, drafts);
    }
    drain(&mut active, &mut queue, drafts);

    // Run a row after the one whose old name it takes.
    let mut order = vec![0usize; drafts.len()];
    let mut placed = vec![false; drafts.len()];
    let mut next_place = 0;
    for start in 0..drafts.len() {
        if !active[start] || placed[start] {
            continue;
        }
        let mut chain = vec![start];
        while let Some(n) = next(&active, *chain.last().expect("never empty")) {
            if placed[n] {
                break;
            }
            chain.push(n);
        }
        for row in chain.into_iter().rev() {
            placed[row] = true;
            order[row] = next_place;
            next_place += 1;
        }
    }
    drafts
        .iter()
        .enumerate()
        .map(|(row, d)| {
            let case_only = d.new_name != d.old_name && new_keys[row] == old_keys[row];
            (order[row], case_only)
        })
        .collect()
}
