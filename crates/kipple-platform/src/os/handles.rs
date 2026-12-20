// SPDX-License-Identifier: GPL-3.0-or-later
//! Opening a file for reading without following a link at its last component, and asking the
//! OS where an open file really is. A check on a path is not a check on what gets opened: a
//! parent folder can be swapped for a link between the two. Callers open first, then check the
//! handle's real path ([`path_of_open_file`]).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// Opens `path` for reading. A link as the last component is not followed (Unix `O_NOFOLLOW`;
/// Windows opens the reparse point itself, so the result is not a plain file), and on Windows a
/// cloud file fails instead of being downloaded (`FILE_FLAG_OPEN_NO_RECALL`).
pub fn open_for_read(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0010_0000 | 0x0020_0000);
    options.open(path)
}

/// Where an open file really is, links resolved, in the form [`crate::canonical`] gives.
pub fn path_of_open_file(file: &File) -> io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let mut buf = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: F_GETPATH writes a NUL-terminated path of at most PATH_MAX bytes into `buf`.
        let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Ok(PathBuf::from(
            <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&buf[..len]),
        ))
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
        let handle = file.as_raw_handle();
        let mut buf = vec![0u16; 1024];
        loop {
            // SAFETY: `buf` is valid for `buf.len()` u16s, which is what we say.
            let len = unsafe {
                GetFinalPathNameByHandleW(handle.cast(), buf.as_mut_ptr(), buf.len() as u32, 0)
            } as usize;
            if len == 0 {
                return Err(io::Error::last_os_error());
            }
            if len > buf.len() {
                buf.resize(len, 0);
                continue;
            }
            // `\\?\` off as UTF-16, not through a lossy string: a name that isn't valid UTF-16
            // must stay the name it is.
            let wide = &buf[..len];
            let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
            let plain: Vec<u16> = if let Some(rest) = wide.strip_prefix(&units(r"\\?\UNC\")[..]) {
                units(r"\\")
                    .into_iter()
                    .chain(rest.iter().copied())
                    .collect()
            } else {
                wide.strip_prefix(&units(r"\\?\")[..])
                    .unwrap_or(wide)
                    .to_vec()
            };
            return Ok(std::ffi::OsString::from_wide(&plain).into());
        }
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // test fixtures
mod tests {
    use super::*;

    #[test]
    fn the_real_path_of_an_open_file_has_links_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let real = crate::canonical(dir.path()).unwrap();
        std::fs::create_dir(real.join("a")).unwrap();
        std::fs::write(real.join("a/f.txt"), "x").unwrap();
        let file = open_for_read(&real.join("a/f.txt")).unwrap();
        assert_eq!(path_of_open_file(&file).unwrap(), real.join("a/f.txt"));
    }

    #[cfg(unix)]
    #[test]
    fn a_swapped_parent_folder_shows_in_the_real_path() {
        let dir = tempfile::tempdir().unwrap();
        let real = crate::canonical(dir.path()).unwrap();
        std::fs::create_dir_all(real.join("inside")).unwrap();
        std::fs::create_dir_all(real.join("outside")).unwrap();
        std::fs::write(real.join("outside/f.txt"), "x").unwrap();
        std::os::unix::fs::symlink(real.join("outside"), real.join("inside/sub")).unwrap();
        let file = open_for_read(&real.join("inside/sub/f.txt")).unwrap();
        assert_eq!(
            path_of_open_file(&file).unwrap(),
            real.join("outside/f.txt")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_as_the_last_component_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), "x").unwrap();
        std::os::unix::fs::symlink(dir.path().join("f"), dir.path().join("l")).unwrap();
        assert!(open_for_read(&dir.path().join("l")).is_err());
    }
}
