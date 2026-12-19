// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading the freedesktop thumbnailer files (`*.thumbnailer`) and shared-mime-info's `globs2`:
//! pure text handling for the Linux `Thumbnails` adapter, kept apart so it is tested everywhere.

use std::ffi::OsString;
use std::path::Path;

/// One `[Thumbnailer Entry]`: which MIME types it handles and the command that makes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThumbnailerEntry {
    pub try_exec: Option<String>,
    /// The `Exec=` line split into arguments (placeholders not yet filled in).
    pub exec: Vec<String>,
    pub mime_types: Vec<String>,
}

pub(crate) fn parse_entry(text: &str) -> Option<ThumbnailerEntry> {
    let mut in_entry = false;
    let (mut try_exec, mut exec, mut mimes) = (None, None, Vec::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Thumbnailer Entry]";
        } else if in_entry && let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "TryExec" => try_exec = Some(value.trim().to_string()),
                "Exec" => exec = Some(split_exec(value.trim())),
                "MimeType" => {
                    mimes = value
                        .split(';')
                        .map(str::trim)
                        .filter(|m| !m.is_empty())
                        .map(str::to_string)
                        .collect()
                }
                _ => {}
            }
        }
    }
    let exec = exec.filter(|e| !e.is_empty())?;
    (!mimes.is_empty()).then_some(ThumbnailerEntry {
        try_exec,
        exec,
        mime_types: mimes,
    })
}

/// Splits an `Exec` line like the Desktop Entry spec says: spaces separate arguments, double
/// quotes group them, a backslash escapes inside quotes. No shell is involved, ever.
fn split_exec(line: &str) -> Vec<String> {
    let (mut args, mut current, mut quoted, mut started) =
        (Vec::new(), String::new(), false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// The arguments with `%s` (size), `%i` (input path), `%u` (input URI), `%o` (output path) and
/// `%%` filled in. Each argument stays one argument: a path with spaces is never split.
pub(crate) fn expand(args: &[String], input: &Path, output: &Path, size: u32) -> Vec<OsString> {
    args.iter()
        .map(|arg| {
            let mut out = OsString::new();
            let mut chars = arg.chars().peekable();
            let mut literal = String::new();
            let flush = |out: &mut OsString, literal: &mut String| {
                out.push(std::mem::take(literal));
            };
            while let Some(c) = chars.next() {
                if c != '%' {
                    literal.push(c);
                    continue;
                }
                match chars.next() {
                    Some('s') => literal.push_str(&size.to_string()),
                    Some('%') => literal.push('%'),
                    Some('i') => {
                        flush(&mut out, &mut literal);
                        out.push(input);
                    }
                    Some('o') => {
                        flush(&mut out, &mut literal);
                        out.push(output);
                    }
                    Some('u') => literal.push_str(&file_uri(input)),
                    Some(other) => {
                        literal.push('%');
                        literal.push(other);
                    }
                    None => literal.push('%'),
                }
            }
            flush(&mut out, &mut literal);
            out
        })
        .collect()
}

/// `file:///a/b%20c`: percent-encodes everything but unreserved characters and `/`.
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// The MIME type of a file name by its extension, from `globs2` text (`weight:mime:glob`,
/// highest weight wins). Only plain `*.ext` globs count; content sniffing is the thumbnailer's.
pub(crate) fn mime_by_extension(globs2: &str, file_name: &str) -> Option<String> {
    let ext = file_name.rsplit_once('.')?.1.to_ascii_lowercase();
    let wanted = format!("*.{ext}");
    globs2
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut parts = l.splitn(4, ':');
            let weight: u32 = parts.next()?.parse().ok()?;
            let (mime, glob) = (parts.next()?, parts.next()?);
            (glob.to_ascii_lowercase() == wanted).then(|| (weight, mime.to_string()))
        })
        .max_by_key(|(weight, _)| *weight)
        .map(|(_, mime)| mime)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PDF: &str = "[Thumbnailer Entry]\nTryExec=evince-thumbnailer\nExec=evince-thumbnailer -s %s %u %o\nMimeType=application/pdf;application/x-pdf;\n";

    #[test]
    fn a_thumbnailer_file_gives_its_command_and_types() {
        let e = parse_entry(PDF).unwrap();
        assert_eq!(e.try_exec.as_deref(), Some("evince-thumbnailer"));
        assert_eq!(e.exec, ["evince-thumbnailer", "-s", "%s", "%u", "%o"]);
        assert_eq!(e.mime_types, ["application/pdf", "application/x-pdf"]);
    }

    #[test]
    fn files_without_the_entry_or_a_command_or_types_are_skipped() {
        assert_eq!(parse_entry("[Other]\nExec=x %i %o\nMimeType=a/b;"), None);
        assert_eq!(parse_entry("[Thumbnailer Entry]\nMimeType=a/b;"), None);
        assert_eq!(parse_entry("[Thumbnailer Entry]\nExec=x %i %o"), None);
    }

    #[test]
    fn exec_lines_split_on_spaces_and_quotes_without_a_shell() {
        assert_eq!(
            split_exec(r#"/usr/bin/t --opt "a b" "say \"hi\"" %i"#),
            ["/usr/bin/t", "--opt", "a b", r#"say "hi""#, "%i"]
        );
        assert_eq!(split_exec(r#"x "" y"#), ["x", "", "y"]);
    }

    #[test]
    fn placeholders_fill_in_and_a_path_with_spaces_stays_one_argument() {
        let args = [
            "t".into(),
            "-s".into(),
            "%s".into(),
            "in=%i".into(),
            "%o".into(),
            "100%%".into(),
            "%u".into(),
        ];
        let out = expand(
            &args,
            Path::new("/home/u/My Docs/a;b.pdf"),
            Path::new("/tmp/x/out.png"),
            256,
        );
        assert_eq!(
            out,
            [
                "t",
                "-s",
                "256",
                "in=/home/u/My Docs/a;b.pdf",
                "/tmp/x/out.png",
                "100%",
                "file:///home/u/My%20Docs/a%3Bb.pdf"
            ]
        );
    }

    #[test]
    fn mime_types_come_from_the_heaviest_matching_glob() {
        let globs = "# comment\n50:application/pdf:*.pdf\n50:image/jpeg:*.jpg\n10:image/x-other:*.jpg\n50:text/x-readme:README*\n";
        assert_eq!(
            mime_by_extension(globs, "Report.PDF").as_deref(),
            Some("application/pdf")
        );
        assert_eq!(
            mime_by_extension(globs, "a.jpg").as_deref(),
            Some("image/jpeg")
        );
        assert_eq!(mime_by_extension(globs, "README"), None);
        assert_eq!(mime_by_extension(globs, "noext"), None);
        assert_eq!(mime_by_extension(globs, "a.zip"), None);
    }
}
