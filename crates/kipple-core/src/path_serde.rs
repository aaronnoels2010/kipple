// SPDX-License-Identifier: GPL-3.0-or-later
//! Paths in serde, losslessly. A path that is valid Unicode is a JSON string, so stored plans
//! stay readable. Any other path (Unix names needn't be UTF-8, Windows names needn't be valid
//! UTF-16) is `{"raw": [..]}`: the bytes of [`crate::paths::to_bytes`]. Use it as
//! `#[serde(with = "kipple_core::path_serde")]`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Repr {
    Text(String),
    /// The bytes of [`crate::paths::to_bytes`].
    Raw {
        raw: Vec<u8>,
    },
}

pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => serializer.serialize_str(text),
        None => Repr::Raw {
            raw: crate::paths::to_bytes(path),
        }
        .serialize(serializer),
    }
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
    Ok(match Repr::deserialize(deserializer)? {
        Repr::Text(text) => text.into(),
        Repr::Raw { raw } => crate::paths::from_bytes(&raw),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Holder(#[serde(with = "super")] PathBuf);

    #[test]
    fn unicode_paths_are_plain_strings() {
        let json = serde_json::to_string(&Holder("/Users/zoë/a.txt".into())).unwrap();
        assert_eq!(json, r#""/Users/zoë/a.txt""#);
        assert_eq!(
            serde_json::from_str::<Holder>(&json).unwrap(),
            Holder("/Users/zoë/a.txt".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn paths_that_are_not_utf8_round_trip() {
        use std::os::unix::ffi::OsStrExt;
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(b"/mnt/usb/\xff\xfe.txt"));
        let json = serde_json::to_string(&Holder(path.clone())).unwrap();
        assert_eq!(
            json,
            r#"{"raw":[47,109,110,116,47,117,115,98,47,255,254,46,116,120,116]}"#
        );
        assert_eq!(serde_json::from_str::<Holder>(&json).unwrap(), Holder(path));
    }
}
