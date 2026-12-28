// SPDX-License-Identifier: GPL-3.0-or-later
//! Asking a system tool something, without waiting for one that hangs.

/// How long the output may still come after the program ended.
const LAST_WORDS: std::time::Duration = std::time::Duration::from_secs(5);

/// The most of its output read: a few thousand packages take well under this.
const OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;

/// What the program answers, and whether it succeeded; `None` if it can't run. It is stopped after
/// `timeout`.
#[cfg(unix)]
pub(super) fn output(
    program: &str,
    args: &[impl AsRef<std::ffi::OsStr>],
    timeout: std::time::Duration,
) -> Option<(bool, String)> {
    run(std::process::Command::new(program).args(args), timeout)
}

/// What the command answers, and whether it succeeded; `None` if it can't run. It is stopped
/// after `timeout`.
pub(super) fn run(
    command: &mut std::process::Command,
    timeout: std::time::Duration,
) -> Option<(bool, String)> {
    use std::io::Read;
    // CREATE_NO_WINDOW: no console window flashes up behind the app.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000);
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // Read while it runs: a full pipe would make it wait for us forever.
    let stdout = child.stdout.take();
    let (read, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(out) = stdout {
            let _ = out.take(OUTPUT_LIMIT).read_to_end(&mut bytes);
        }
        let _ = read.send(bytes);
    });
    let started = std::time::Instant::now();
    let succeeded = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    // Not forever: a helper it started can outlive it and keep the pipe open.
    let bytes = answer.recv_timeout(LAST_WORDS).unwrap_or_default();
    Some((succeeded, String::from_utf8_lossy(&bytes).into_owned()))
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let started = Instant::now();
        let (succeeded, _) = output("sleep", &["30"], Duration::from_millis(100)).unwrap();
        assert!(!succeeded && started.elapsed() < Duration::from_secs(10));
        // One that leaves a helper behind with its output still open.
        let (succeeded, _) = output("sh", &["-c", "sleep 30 &"], Duration::from_secs(5)).unwrap();
        assert!(succeeded && started.elapsed() < Duration::from_secs(20));
        let said = output("echo", &["hi"], Duration::from_secs(10));
        assert_eq!(said, Some((true, "hi\n".into())));
        assert_eq!(output("no-such-program", &[""; 0], Duration::ZERO), None);
    }
}
