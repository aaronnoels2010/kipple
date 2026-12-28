// SPDX-License-Identifier: GPL-3.0-or-later
//! Asking a system tool something, without waiting for one that hangs.

/// The most of its output read: a few thousand packages take well under this.
const OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;

/// What the program answers, and whether it succeeded; `None` if it can't run. It is stopped after
/// `timeout`.
pub(super) fn output(
    program: &str,
    args: &[impl AsRef<std::ffi::OsStr>],
    timeout: std::time::Duration,
) -> Option<(bool, String)> {
    use std::io::Read;
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // Read while it runs: a full pipe would make it wait for us forever.
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(out) = stdout {
            let _ = out.take(OUTPUT_LIMIT).read_to_end(&mut bytes);
        }
        bytes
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
    let bytes = reader.join().unwrap_or_default();
    Some((succeeded, String::from_utf8_lossy(&bytes).into_owned()))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let started = Instant::now();
        let (succeeded, _) = output("sleep", &["30"], Duration::from_millis(100)).unwrap();
        assert!(!succeeded && started.elapsed() < Duration::from_secs(10));
        let said = output("echo", &["hi"], Duration::from_secs(10));
        assert_eq!(said, Some((true, "hi\n".into())));
        assert_eq!(output("no-such-program", &[""; 0], Duration::ZERO), None);
    }
}
