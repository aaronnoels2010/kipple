// SPDX-License-Identifier: GPL-3.0-or-later
//! What a previewed file is, and the MIME type the scheme answers with. Both come from the file
//! name (and, for an unknown name, from [`looks_like_text`]), never from what the file says it
//! is: a file named `a.png` that holds HTML is served as `image/png` with `nosniff`, so the
//! webview refuses to treat it as anything else.

use kipple_core::category::extension_of;

/// Which renderer shows a file. The codes are what the UI switches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewKind {
    Image,
    Pdf,
    Video,
    Audio,
    /// Source, config, logs and also HTML: shown as text, never rendered (ARCHITECTURE §10).
    Text,
    /// Rendered without raw HTML.
    Markdown,
    Csv,
}

impl PreviewKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Text => "text",
            Self::Markdown => "markdown",
            Self::Csv => "csv",
        }
    }
}

const IMAGES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("jpe", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("bmp", "image/bmp"),
    ("ico", "image/x-icon"),
    // Safe only because the UI shows it through <img>, where scripts never run.
    ("svg", "image/svg+xml"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
];

const VIDEOS: &[(&str, &str)] = &[
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mov", "video/quicktime"),
    ("webm", "video/webm"),
    ("mkv", "video/x-matroska"),
    ("ogv", "video/ogg"),
];

const AUDIO: &[(&str, &str)] = &[
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("aac", "audio/aac"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/ogg"),
];

/// Extensions of files read as text. HTML, XML and scripts are in here on purpose.
const TEXT: &[&str] = &[
    "txt",
    "log",
    "text",
    "json",
    "jsonc",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "xml",
    "html",
    "htm",
    "xhtml",
    "css",
    "scss",
    "less",
    "js",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "tsx",
    "vue",
    "svelte",
    "rs",
    "py",
    "rb",
    "go",
    "java",
    "kt",
    "kts",
    "swift",
    "c",
    "h",
    "cc",
    "cpp",
    "hpp",
    "cs",
    "php",
    "pl",
    "lua",
    "r",
    "sql",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "bat",
    "cmd",
    "gradle",
    "tex",
    "rst",
    "srt",
    "vtt",
    "diff",
    "patch",
    "gitignore",
    "lock",
];

fn lookup(table: &[(&str, &'static str)], ext: &str) -> Option<&'static str> {
    table.iter().find(|(e, _)| *e == ext).map(|(_, mime)| *mime)
}

/// The kind of a file by its name, if it has a name we know.
pub fn kind_of(name: &str) -> Option<PreviewKind> {
    let ext = extension_of(name)?;
    let ext = ext.as_str();
    if lookup(IMAGES, ext).is_some() {
        Some(PreviewKind::Image)
    } else if lookup(VIDEOS, ext).is_some() {
        Some(PreviewKind::Video)
    } else if lookup(AUDIO, ext).is_some() {
        Some(PreviewKind::Audio)
    } else {
        match ext {
            "pdf" => Some(PreviewKind::Pdf),
            "md" | "markdown" | "mdown" => Some(PreviewKind::Markdown),
            "csv" | "tsv" => Some(PreviewKind::Csv),
            _ if TEXT.contains(&ext) => Some(PreviewKind::Text),
            _ => None,
        }
    }
}

/// The `Content-Type` for a file of this kind and name. Text, Markdown and CSV are all
/// `text/plain`: the renderer decides how to show them, the webview never interprets them.
pub fn mime_of(kind: PreviewKind, name: &str) -> &'static str {
    let ext = extension_of(name).unwrap_or_default();
    let ext = ext.as_str();
    match kind {
        PreviewKind::Image => lookup(IMAGES, ext),
        PreviewKind::Video => lookup(VIDEOS, ext),
        PreviewKind::Audio => lookup(AUDIO, ext),
        PreviewKind::Pdf => Some("application/pdf"),
        PreviewKind::Text | PreviewKind::Markdown | PreviewKind::Csv => {
            Some("text/plain; charset=utf-8")
        }
    }
    .unwrap_or("application/octet-stream")
}

/// Whether the start of an unknown file is text: valid UTF-8 (a multi-byte character cut at the
/// end of the sample is fine) and no NUL byte.
pub fn looks_like_text(sample: &[u8]) -> bool {
    if sample.contains(&0) {
        return false;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_follow_the_extension_case_insensitively() {
        assert_eq!(kind_of("Photo.JPG"), Some(PreviewKind::Image));
        assert_eq!(kind_of("a.svg"), Some(PreviewKind::Image));
        assert_eq!(kind_of("clip.mkv"), Some(PreviewKind::Video));
        assert_eq!(kind_of("song.flac"), Some(PreviewKind::Audio));
        assert_eq!(kind_of("x.pdf"), Some(PreviewKind::Pdf));
        assert_eq!(kind_of("README.md"), Some(PreviewKind::Markdown));
        assert_eq!(kind_of("t.tsv"), Some(PreviewKind::Csv));
        assert_eq!(kind_of("main.rs"), Some(PreviewKind::Text));
        assert_eq!(kind_of("noext"), None);
        assert_eq!(kind_of("archive.zip"), None);
    }

    #[test]
    fn html_and_xml_are_text_never_a_page() {
        for name in ["a.html", "a.htm", "a.xhtml", "a.xml"] {
            assert_eq!(kind_of(name), Some(PreviewKind::Text), "{name}");
            assert_eq!(
                mime_of(PreviewKind::Text, name),
                "text/plain; charset=utf-8"
            );
        }
    }

    #[test]
    fn svg_is_an_image_type_and_nothing_executable_is_ever_a_mime_type() {
        assert_eq!(mime_of(PreviewKind::Image, "a.svg"), "image/svg+xml");
        for name in ["a.html", "a.js", "a.md", "a.csv", "a.xml"] {
            let kind = kind_of(name).unwrap();
            let mime = mime_of(kind, name);
            assert!(mime.starts_with("text/plain"), "{name}: {mime}");
        }
    }

    #[test]
    fn text_sniffing_accepts_utf8_and_refuses_binary() {
        assert!(looks_like_text("héllo\n".as_bytes()));
        assert!(looks_like_text(b""));
        // A multi-byte character cut by the sample size is still text.
        assert!(looks_like_text(&"é".as_bytes()[..1]));
        assert!(!looks_like_text(b"abc\0def"));
        assert!(!looks_like_text(&[0xff, 0xfe, 0x41]));
    }
}

#[cfg(test)]
mod agreement {
    use super::*;
    use kipple_core::category::TypeCategory;

    /// The browser's categories and the preview's kinds are two tables of the same extensions:
    /// where both know an extension, they must not disagree about images, video and audio.
    #[test]
    fn kinds_agree_with_the_core_categories() {
        let mut checked = 0;
        for (table, category) in [
            (IMAGES, TypeCategory::Images),
            (VIDEOS, TypeCategory::Videos),
            (AUDIO, TypeCategory::Audio),
        ] {
            for (ext, _) in table {
                let actual = TypeCategory::from_extension(ext);
                if actual != TypeCategory::Other {
                    assert_eq!(actual, category, "{ext}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 10, "the test must actually compare something");
        assert_eq!(
            TypeCategory::from_extension("pdf"),
            TypeCategory::Pdfs,
            "pdf"
        );
    }
}
