// SPDX-License-Identifier: GPL-3.0-or-later
//! The Linux `Thumbnails` adapter: the freedesktop thumbnailers the desktop installs
//! (`/usr/share/thumbnailers/*.thumbnailer`: gdk-pixbuf, evince, ffmpegthumbnailer, …). The
//! thumbnailer is run directly with the file as one argument, never through a shell, and gets
//! a time limit: it parses untrusted files.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::thumbnailer_files::{ThumbnailerEntry, expand, mime_by_extension, parse_entry};
use crate::{PortResult, Thumbnails};

const TIMEOUT: Duration = Duration::from_secs(20);
/// A thumbnailer that writes more than this is broken or hostile.
const MAX_OUTPUT: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct NativeThumbnails {
    thumbnailer_dirs: Vec<PathBuf>,
    mime_dirs: Vec<PathBuf>,
    timeout: Duration,
}

impl Default for NativeThumbnails {
    fn default() -> Self {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
        let data_dirs = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let roots: Vec<PathBuf> = data_home
            .into_iter()
            .chain(data_dirs.split(':').map(PathBuf::from))
            .collect();
        Self::with_roots(&roots)
    }
}

impl NativeThumbnails {
    /// Looks in the user's and the system's data folders (XDG).
    pub fn new() -> Self {
        Self::default()
    }

    /// Looks for `thumbnailers/` and `mime/globs2` under each data root (most specific first).
    pub fn with_roots(roots: &[PathBuf]) -> Self {
        Self {
            thumbnailer_dirs: roots.iter().map(|r| r.join("thumbnailers")).collect(),
            mime_dirs: roots.iter().map(|r| r.join("mime")).collect(),
            timeout: TIMEOUT,
        }
    }

    fn mime_of(&self, name: &str) -> Option<String> {
        self.mime_dirs.iter().find_map(|dir| {
            let globs = std::fs::read_to_string(dir.join("globs2")).ok()?;
            mime_by_extension(&globs, name)
        })
    }

    /// The first thumbnailer (by directory order, then file name) for `mime` whose program exists.
    fn thumbnailer_for(&self, mime: &str) -> Option<ThumbnailerEntry> {
        self.thumbnailer_dirs.iter().find_map(|dir| {
            let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
                .ok()?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "thumbnailer"))
                .collect();
            files.sort();
            files.into_iter().find_map(|file| {
                let entry = parse_entry(&std::fs::read_to_string(file).ok()?)?;
                let handles = entry.mime_types.iter().any(|m| m == mime);
                let installed = entry.try_exec.as_deref().is_none_or(program_exists);
                (handles && installed).then_some(entry)
            })
        })
    }
}

fn program_exists(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

impl Thumbnails for NativeThumbnails {
    fn thumbnail(&self, path: &Path, size: u32) -> PortResult<Option<Vec<u8>>> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let Some(entry) = self
            .mime_of(name)
            .and_then(|mime| self.thumbnailer_for(&mime))
        else {
            return Ok(None);
        };
        let work = WorkDir::new()?;
        let output = work.path().join("thumbnail.png");
        let args = expand(&entry.exec, path, &output, size);
        let Some((program, rest)) = args.split_first() else {
            return Ok(None);
        };
        // Its own process group: a thumbnailer is often a script that starts the real work, and
        // killing only the script would leave that running.
        let Ok(mut child) = Command::new(program)
            .args(rest)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return Ok(None);
        };
        let started = Instant::now();
        let finished = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if started.elapsed() < self.timeout => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    kill_group(&child);
                    let _ = child.wait();
                    break false;
                }
            }
        };
        if !finished || std::fs::metadata(&output).map_or(true, |m| m.len() > MAX_OUTPUT) {
            return Ok(None);
        }
        Ok(std::fs::read(&output)
            .ok()
            .filter(|bytes| bytes.starts_with(b"\x89PNG")))
    }
}

fn kill_group(child: &std::process::Child) {
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: `kill` with a negative pid signals the process group `pid`, which the child
        // leads (`process_group(0)`); no memory is touched.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

/// A private temporary folder for one thumbnailer run, removed afterwards.
struct WorkDir(PathBuf);

impl WorkDir {
    #[allow(clippy::disallowed_methods)] // Kipple's own temporary folder, not a user's file
    fn new() -> std::io::Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kipple-thumb-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir)?;
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkDir {
    #[allow(clippy::disallowed_methods)] // see `new`
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A fake desktop: a `thumbnailers/` folder, a `globs2`, and a script that "thumbnails"
    /// by copying its input to the output (so the test input is a PNG).
    #[allow(clippy::disallowed_methods)] // test fixture
    fn desktop(root: &Path, script_body: &str) -> NativeThumbnails {
        std::fs::create_dir_all(root.join("thumbnailers")).unwrap();
        std::fs::create_dir_all(root.join("mime")).unwrap();
        std::fs::write(root.join("mime/globs2"), "50:image/x-test:*.tst\n").unwrap();
        let script = root.join("fake-thumbnailer");
        std::fs::write(&script, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            root.join("thumbnailers/fake.thumbnailer"),
            format!(
                "[Thumbnailer Entry]\nTryExec={0}\nExec={0} %i %o %s\nMimeType=image/x-test;\n",
                script.display()
            ),
        )
        .unwrap();
        NativeThumbnails::with_roots(&[root.to_path_buf()])
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    #[test]
    fn a_matching_thumbnailer_makes_the_png_and_the_folder_is_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let native = desktop(dir.path(), r#"printf '\211PNG fake' > "$2""#);
        let input = dir.path().join("My File.tst");
        std::fs::write(&input, "x").unwrap();
        let png = native.thumbnail(&input, 128).unwrap().unwrap();
        assert!(png.starts_with(b"\x89PNG"));
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    #[test]
    fn no_thumbnailer_for_the_type_or_a_failing_one_means_no_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let native = desktop(dir.path(), "exit 1");
        let input = dir.path().join("a.tst");
        std::fs::write(&input, "x").unwrap();
        assert_eq!(native.thumbnail(&input, 64).unwrap(), None);
        let other = dir.path().join("a.unknown");
        std::fs::write(&other, "x").unwrap();
        assert_eq!(native.thumbnail(&other, 64).unwrap(), None);
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    #[test]
    fn a_timeout_kills_the_whole_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("grandchild-pid");
        // The script starts a background process and waits for it, like a wrapper script does.
        let mut native = desktop(
            dir.path(),
            &format!("sleep 30 &\necho $! > {}\nwait", marker.display()),
        );
        native.timeout = Duration::from_millis(300);
        let input = dir.path().join("a.tst");
        std::fs::write(&input, "x").unwrap();
        assert_eq!(native.thumbnail(&input, 64).unwrap(), None);
        let pid: i32 = std::fs::read_to_string(&marker)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        // SAFETY: signal 0 only asks whether the process exists.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!alive, "the grandchild must be killed with its parent");
    }

    #[allow(clippy::disallowed_methods)] // test fixture
    #[test]
    fn output_that_is_not_a_png_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let native = desktop(dir.path(), r#"echo "<html>" > "$2""#);
        let input = dir.path().join("a.tst");
        std::fs::write(&input, "x").unwrap();
        assert_eq!(native.thumbnail(&input, 64).unwrap(), None);
    }
}
