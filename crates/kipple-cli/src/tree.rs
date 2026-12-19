// SPDX-License-Identifier: GPL-3.0-or-later
//! `gen-tree`: a deterministic file tree in a realistic shape (spike S4, K-0.5) for tests and
//! benchmarks.
// It builds throwaway test trees, never touches the user's files, and refuses a folder that
// already holds something (ADR-0002 is about the user's files).
#![allow(clippy::disallowed_methods)]

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::path::Path;

use crate::CliError;

/// What [`gen_tree`] made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tree {
    pub files: u64,
    pub folders: u64,
}

/// A deterministic pseudo-random sequence (no extra crates).
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

const NAMES: [(&str, &str); 8] = [
    ("IMG_", "JPG"),
    ("Schermafbeelding 2026-04-", "png"),
    ("invoice-2025-", "pdf"),
    ("report_v", "docx"),
    ("budget ", "xlsx"),
    ("setup-", "dmg"),
    ("archive-", "zip"),
    ("clip_", "mp4"),
];

/// Refuses a folder that holds anything: generated trees only go where nothing is.
pub fn ensure_missing_or_empty(dir: &Path) -> Result<(), CliError> {
    if dir.exists() && fs::read_dir(dir)?.next().is_some() {
        return Err(CliError::FolderNotEmpty);
    }
    Ok(())
}

/// `files` empty files under `root`: mostly small folders, some Downloads-like ones with
/// hundreds of files, up to 10 levels deep, plus a `.git` folder. The same `files` always gives
/// the same tree. `root` must be missing or empty, and no file is ever overwritten (a file or
/// link that appears meanwhile stops it).
pub fn gen_tree(root: &Path, files: u64) -> Result<Tree, CliError> {
    ensure_missing_or_empty(root)?;
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    let mut made = 0u64;
    let mut folders = 0u64;
    fs::create_dir_all(root.join("repo/.git/objects"))?;
    let mut queue = VecDeque::from([(root.to_path_buf(), 0u32)]);
    while made < files {
        let (dir, depth) = queue.pop_front().unwrap_or_else(|| (root.to_path_buf(), 0));
        let here = if next(&mut seed).is_multiple_of(20) {
            200 + next(&mut seed) % 400
        } else {
            next(&mut seed) % 40
        };
        for _ in 0..here.min(files - made) {
            let (prefix, ext) = NAMES[(next(&mut seed) % NAMES.len() as u64) as usize];
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join(format!("{prefix}{made:07}.{ext}")))?;
            made += 1;
        }
        if depth < 9 {
            for _ in 0..1 + next(&mut seed) % 5 {
                folders += 1;
                let sub = dir.join(format!("folder {folders}"));
                fs::create_dir(&sub)?;
                queue.push_back((sub, depth + 1));
            }
        }
    }
    Ok(Tree {
        files: made,
        folders,
    })
}

/// Changes about one file in `every` under `root` (it gets one byte, so its size changes), and
/// returns how many changed. Only regular files: links aren't followed, and opaque folders
/// (`.git`) are left alone.
pub fn touch_some(root: &Path, every: u64) -> Result<u64, CliError> {
    let mut seen = 0u64;
    let mut changed = 0u64;
    let mut folders = vec![root.to_path_buf()];
    while let Some(dir) = folders.pop() {
        let mut entries = fs::read_dir(&dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            // Not followed: a link is neither a folder nor a file here.
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if entry.file_name() != ".git" {
                    folders.push(entry.path());
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            seen += 1;
            if seen.is_multiple_of(every) {
                fs::write(entry.path(), "x")?;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// Gives about one file in `every` under `root` some content (2 KiB and more, `variants`
/// different ones, so groups of identical files form for the duplicate detector), and returns
/// how many got some. Only regular files; opaque folders (`.git`) are left alone.
pub fn fill_some(root: &Path, every: u64, variants: u64) -> Result<u64, CliError> {
    let mut seen = 0u64;
    let mut filled = 0u64;
    let mut folders = vec![root.to_path_buf()];
    while let Some(dir) = folders.pop() {
        let mut entries = fs::read_dir(&dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if entry.file_name() != ".git" {
                    folders.push(entry.path());
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            seen += 1;
            if seen.is_multiple_of(every) {
                let variant = filled % variants;
                let len = 2048 + usize::try_from(variant).unwrap_or(0) * 16;
                fs::write(
                    entry.path(),
                    vec![u8::try_from(variant % 251).unwrap_or(0); len],
                )?;
                filled += 1;
            }
        }
    }
    Ok(filled)
}
