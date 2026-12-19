// SPDX-License-Identifier: GPL-3.0-or-later
//! What the enrichers learned about one Item (ARCHITECTURE §7.1 step 5): its sniffed type,
//! the screenshot flag, the download origin, when it was last used and media metadata.

use crate::category::TypeCategory;
use crate::identity::{ContentStamp, FileId};
use crate::item::ItemId;
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enrichment {
    pub item: ItemId,
    /// The file ID, content stamp and placeholder flag as the enricher saw them before reading.
    /// If the index has since recorded other values, a rescan saw a change and what was learned
    /// here is stale, so it isn't stored.
    pub file: Option<FileId>,
    pub content: ContentStamp,
    pub is_placeholder: bool,
    /// As sniffed; `None` when the content wasn't read or wasn't recognised.
    pub mime: Option<String>,
    /// From [`TypeCategory::classify`], so it agrees with `mime` and `is_screenshot`.
    pub category: TypeCategory,
    pub is_screenshot: bool,
    /// Where the file was downloaded from: `kMDItemWhereFroms` on macOS, `Zone.Identifier` on
    /// Windows, `user.xdg.origin.url` on Linux.
    pub origin_url: Option<String>,
    /// The newest time an OS signal says the file was used; `None` when none knows it.
    pub last_used: Option<LastUsedSignal>,
    pub media: MediaMeta,
}

/// Where a last-used time came from. The code is what `item.last_used_source` stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LastUsedSource {
    /// macOS: Spotlight's `kMDItemLastUsedDate`.
    Spotlight,
    /// Windows: the shortcuts in the user's Recent folder.
    RecentItems,
    /// Linux: `recently-used.xbel`, the list GTK and most desktops keep.
    Xbel,
    /// Linux: KDE's `RecentDocuments` shortcuts.
    KdeRecent,
    /// "Opened in Kipple" (K-2.10). Not from an OS: Kipple records it itself.
    Kipple,
}

impl LastUsedSource {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Spotlight => "spotlight",
            Self::RecentItems => "recent_items",
            Self::Xbel => "xbel",
            Self::KdeRecent => "kde_recent",
            Self::Kipple => "kipple",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [
            Self::Spotlight,
            Self::RecentItems,
            Self::Xbel,
            Self::KdeRecent,
            Self::Kipple,
        ]
        .into_iter()
        .find(|source| source.code() == code)
    }
}

/// One time a file was used, and who said so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastUsedSignal {
    pub at: Timestamp,
    pub source: LastUsedSource,
}

impl LastUsedSignal {
    /// The newer of two signals; the first when they tie.
    #[must_use]
    pub fn newest(self, other: Self) -> Self {
        if other.at > self.at { other } else { self }
    }
}

/// Dimensions and EXIF of an image. Empty for everything else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaMeta {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub taken_at: Option<Timestamp>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    /// The EXIF orientation (1–8): how the stored pixels are turned.
    pub orientation: Option<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_codes_round_trip_and_are_unique() {
        let all = [
            LastUsedSource::Spotlight,
            LastUsedSource::RecentItems,
            LastUsedSource::Xbel,
            LastUsedSource::KdeRecent,
            LastUsedSource::Kipple,
        ];
        for source in all {
            assert_eq!(LastUsedSource::from_code(source.code()), Some(source));
        }
        assert_eq!(LastUsedSource::from_code("atime"), None);
    }

    #[test]
    fn the_newest_signal_wins_and_the_first_keeps_a_tie() {
        let at = |secs, source| LastUsedSignal {
            at: Timestamp::from_secs(secs),
            source,
        };
        let old = at(1, LastUsedSource::Xbel);
        let new = at(2, LastUsedSource::KdeRecent);
        assert_eq!(old.newest(new), new);
        assert_eq!(new.newest(old), new);
        let tie = at(2, LastUsedSource::Xbel);
        assert_eq!(new.newest(tie), new);
    }
}
