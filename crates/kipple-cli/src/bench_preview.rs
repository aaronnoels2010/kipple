// SPDX-License-Identifier: GPL-3.0-or-later
//! Opening a quick preview (K-8.4, target < 300 ms for common types): the backend half of it,
//! `preview.open` (every check, then a token) and the first request of `kipple-preview://`
//! (every check again, then the bytes), through the app's `Previewer`. What the webview does
//! with the bytes (decode, lay out, pdf.js, a video player) is not in it: that needs the real
//! app and is left out of a headless benchmark.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kipple_core::item::{ItemId, ItemKind};
use kipple_platform::{NativePlaceholders, ProtectedPaths};
use kipple_preview::{Catalog, Previewer, Target};

use crate::CliError;
use crate::bench_more::png;

/// Runs per file; the slowest counts.
const RUNS: usize = 3;

#[derive(Debug, Clone, Copy, Default)]
pub struct PreviewReport {
    /// A 200 KB text file, a 3 MB picture, an 8 MB PDF, and a 64 MB video (its first 16 MB
    /// chunk, as a player asks for it).
    pub text: Duration,
    pub image: Duration,
    pub pdf: Duration,
    pub video: Duration,
}

impl PreviewReport {
    /// The slowest of them.
    pub fn worst(&self) -> Duration {
        self.text.max(self.image).max(self.pdf).max(self.video)
    }
}

/// The generated files, as Items of one Location.
struct Files {
    root: PathBuf,
    paths: Vec<PathBuf>,
}

impl Catalog for Files {
    fn target(&self, id: ItemId) -> Option<Target> {
        let path = self.paths.get(usize::try_from(id.0).ok()?)?.clone();
        Some(Target {
            path,
            kind: ItemKind::File,
            is_placeholder: false,
            location_root: self.root.clone(),
            case_sensitive: false,
            location_enabled: true,
            location_online: true,
            excluded: false,
        })
    }
}

#[allow(clippy::disallowed_methods)] // the benchmark writes its own files into a temp folder
pub fn run(scratch: &Path, protected: &ProtectedPaths) -> Result<PreviewReport, CliError> {
    let root = kipple_platform::canonical(&{
        let dir = scratch.join("previews");
        std::fs::create_dir_all(&dir)?;
        dir
    })?;
    let text: Vec<u8> = "The quick brown fox jumps over the lazy dog.\n"
        .bytes()
        .cycle()
        .take(200 * 1024)
        .collect();
    // The big ones are a header and then a hole: holding them in memory would put 72 MB into
    // the benchmark's own peak memory.
    let files: [(&str, Vec<u8>, u64); 4] = [
        ("notes.txt", text, 0),
        ("photo.png", png(1024), 0),
        ("report.pdf", b"%PDF-1.7\n".to_vec(), 8 << 20),
        ("clip.mp4", b"\0\0\0\x20ftypisom".to_vec(), 64 << 20),
    ];
    let mut paths = Vec::new();
    for (name, bytes, len) in files {
        let path = root.join(name);
        let mut file = std::fs::File::create(&path)?;
        file.write_all(&bytes)?;
        if len > 0 {
            file.set_len(len)?;
        }
        paths.push(path);
    }
    let previewer = Previewer::new(
        Arc::new(Files { root, paths }),
        Arc::new(NativePlaceholders),
        protected.clone(),
    );
    let open = |id: i64, range: Option<&str>| -> Result<Duration, CliError> {
        let mut worst = Duration::ZERO;
        for _ in 0..RUNS {
            let started = Instant::now();
            let opened = previewer
                .open(ItemId(id))
                .map_err(|_| CliError::PreviewRefused)?;
            let response = previewer.respond("GET", &opened.token, range);
            if !matches!(response.status, 200 | 206) || response.body.is_empty() {
                return Err(CliError::PreviewRefused);
            }
            worst = worst.max(started.elapsed());
        }
        Ok(worst)
    };
    Ok(PreviewReport {
        text: open(0, None)?,
        image: open(1, None)?,
        pdf: open(2, None)?,
        video: open(3, Some("bytes=0-"))?,
    })
}
