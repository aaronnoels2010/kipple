// SPDX-License-Identifier: GPL-3.0-or-later
//! The folder-tree preview of a tidy plan (DESIGN: Tidy screen). Only names and counts, never
//! paths (ADR-0007); the folder names are the ones that will be on disk.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What the Location's root looks like afterwards, as far as the plan changes it: the folders
/// that receive files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TidyTree {
    pub folders: Vec<FolderNode>,
    /// Files that move, in all folders.
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderNode {
    pub name: String,
    /// The plan creates this folder.
    pub is_new: bool,
    /// Files that move into this folder (not its sub-folders), by name.
    pub files: Vec<String>,
    pub folders: Vec<FolderNode>,
    /// Files that move into this folder and below it.
    pub total: usize,
}

pub(super) struct Placement {
    pub name: String,
    /// The folder names below the root, and whether each is new.
    pub chain: Vec<(String, bool)>,
}

#[derive(Default)]
struct Builder {
    is_new: bool,
    files: Vec<String>,
    folders: BTreeMap<String, Builder>,
}

pub(super) fn build(placements: impl Iterator<Item = Placement>) -> TidyTree {
    let mut root = Builder::default();
    let mut total = 0;
    for placement in placements {
        let mut node = &mut root;
        for (name, is_new) in placement.chain {
            node = node.folders.entry(name).or_default();
            node.is_new = is_new;
        }
        node.files.push(placement.name);
        total += 1;
    }
    TidyTree {
        folders: finish(root.folders),
        total,
    }
}

fn finish(folders: BTreeMap<String, Builder>) -> Vec<FolderNode> {
    folders
        .into_iter()
        .map(|(name, node)| {
            let children = finish(node.folders);
            let total = node.files.len() + children.iter().map(|c| c.total).sum::<usize>();
            FolderNode {
                name,
                is_new: node.is_new,
                files: node.files,
                folders: children,
                total,
            }
        })
        .collect()
}
