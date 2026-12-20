// SPDX-License-Identifier: GPL-3.0-or-later
//! Background I/O priority for the calling thread: reads Kipple does on its own (hashing) give
//! way to the user's. macOS throttles the thread's disk I/O (`IOPOL_THROTTLE`), Linux puts it in
//! the idle I/O class, Windows in background mode (lower CPU, I/O and memory priority). Best
//! effort: where the OS refuses, the work runs at normal priority.

/// While this lives, the thread that made it does background I/O; dropping it restores what the
/// thread had. Keep it on that thread (it is neither `Send` nor `Sync`).
#[derive(Debug)]
pub struct BackgroundIo {
    /// What to restore, if the switch took.
    previous: Option<i32>,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl BackgroundIo {
    /// Switches the calling thread to background I/O.
    pub fn begin() -> Self {
        Self {
            previous: imp::begin(),
            _not_send: std::marker::PhantomData,
        }
    }

    /// Whether the switch took.
    pub fn is_active(&self) -> bool {
        self.previous.is_some()
    }
}

impl Drop for BackgroundIo {
    fn drop(&mut self) {
        if let Some(previous) = self.previous {
            imp::end(previous);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_int;

    const IOPOL_TYPE_DISK: c_int = 0;
    const IOPOL_SCOPE_THREAD: c_int = 1;
    const IOPOL_THROTTLE: c_int = 3;

    unsafe extern "C" {
        fn getiopolicy_np(iotype: c_int, scope: c_int) -> c_int;
        fn setiopolicy_np(iotype: c_int, scope: c_int, policy: c_int) -> c_int;
    }

    pub(super) fn begin() -> Option<i32> {
        // SAFETY: plain calls on the current thread's policy; no pointers.
        let previous = unsafe { getiopolicy_np(IOPOL_TYPE_DISK, IOPOL_SCOPE_THREAD) };
        if previous < 0 {
            return None;
        }
        // SAFETY: as above.
        let set = unsafe { setiopolicy_np(IOPOL_TYPE_DISK, IOPOL_SCOPE_THREAD, IOPOL_THROTTLE) };
        (set == 0).then_some(previous)
    }

    pub(super) fn end(previous: i32) {
        // SAFETY: as above; `previous` is what getiopolicy_np returned for this thread.
        unsafe { setiopolicy_np(IOPOL_TYPE_DISK, IOPOL_SCOPE_THREAD, previous) };
    }
}

#[cfg(target_os = "linux")]
mod imp {
    const IOPRIO_WHO_PROCESS: libc::c_long = 1;
    const IOPRIO_CLASS_IDLE: libc::c_long = 3;
    const IOPRIO_CLASS_SHIFT: libc::c_long = 13;

    pub(super) fn begin() -> Option<i32> {
        // SAFETY: ioprio_get/ioprio_set take plain integers; `0` is the calling thread.
        let previous = unsafe { libc::syscall(libc::SYS_ioprio_get, IOPRIO_WHO_PROCESS, 0) };
        if previous < 0 {
            return None;
        }
        let idle = IOPRIO_CLASS_IDLE << IOPRIO_CLASS_SHIFT;
        // SAFETY: as above.
        let set = unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, idle) };
        (set == 0).then(|| i32::try_from(previous).unwrap_or(0))
    }

    pub(super) fn end(previous: i32) {
        // SAFETY: as above; `previous` is what ioprio_get returned for this thread.
        unsafe {
            libc::syscall(
                libc::SYS_ioprio_set,
                IOPRIO_WHO_PROCESS,
                0,
                libc::c_long::from(previous),
            )
        };
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
        THREAD_MODE_BACKGROUND_END,
    };

    pub(super) fn begin() -> Option<i32> {
        // SAFETY: GetCurrentThread returns a pseudo-handle for this thread; nothing to free.
        let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        (ok != 0).then_some(0)
    }

    pub(super) fn end(_previous: i32) {
        // SAFETY: as above; ends the background mode `begin` started on this thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod imp {
    pub(super) fn begin() -> Option<i32> {
        None
    }

    pub(super) fn end(_previous: i32) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_io_is_switched_on_and_back_on_this_thread() {
        let io = BackgroundIo::begin();
        // Containers may refuse the idle class; where it took, dropping restores it.
        if cfg!(any(target_os = "macos", windows)) {
            assert!(io.is_active());
        }
        drop(io);
        let again = BackgroundIo::begin();
        drop(again);
    }
}
