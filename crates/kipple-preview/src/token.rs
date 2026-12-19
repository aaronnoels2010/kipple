// SPDX-License-Identifier: GPL-3.0-or-later
//! Preview tokens: short-lived, one per item, unguessable (ADR-0007). A token stands for an
//! Item ID, never a path: the path is looked up again, and checked again, on every request.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use kipple_core::item::ItemId;

/// How long a token lives after it was issued or last used. Playing a video keeps asking, so a
/// long film stays valid while it plays; a leaked token dies soon after.
pub const TOKEN_IDLE_TTL: Duration = Duration::from_secs(5 * 60);

/// Most tokens alive at once. Quick Look moves item to item, so a handful is enough; the oldest
/// goes first, so a script asking for thousands can't grow the table.
pub const MAX_TOKENS: usize = 64;

/// An item and what its token was issued for: its content, or its thumbnail at one size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub item: ItemId,
    pub thumbnail: Option<u32>,
}

#[derive(Debug)]
pub struct TokenStore {
    ttl: Duration,
    live: HashMap<String, (Grant, Instant)>,
}

impl TokenStore {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            live: HashMap::new(),
        }
    }

    /// A new token for `item`. 128 random bits, hex: the only characters [`is_token`] accepts.
    pub fn issue(&mut self, grant: Grant, now: Instant) -> String {
        self.live
            .retain(|_, (_, seen)| now.duration_since(*seen) < self.ttl);
        if self.live.len() >= MAX_TOKENS
            && let Some(oldest) = self
                .live
                .iter()
                .min_by_key(|(_, (_, seen))| *seen)
                .map(|(token, _)| token.clone())
        {
            self.live.remove(&oldest);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("the OS random source is available");
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.live.insert(token.clone(), (grant, now));
        token
    }

    /// What `token` stands for, if it's alive. Using it keeps it alive.
    pub fn resolve(&mut self, token: &str, now: Instant) -> Option<Grant> {
        if !is_token(token) {
            return None;
        }
        let (grant, seen) = self.live.get_mut(token)?;
        if now.duration_since(*seen) >= self.ttl {
            self.live.remove(token);
            return None;
        }
        *seen = now;
        Some(*grant)
    }

    pub fn revoke_all(&mut self) {
        self.live.clear();
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }
}

/// Whether `text` has the shape of a token: 32 lowercase hex characters. Anything else (paths,
/// `..`, encoded separators, other schemes' leftovers) never reaches the table.
pub fn is_token(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_secs(10);

    fn content(id: i64) -> Grant {
        Grant {
            item: ItemId(id),
            thumbnail: None,
        }
    }

    #[test]
    fn a_token_stands_for_its_item_and_is_random_hex() {
        let mut store = TokenStore::new(T);
        let now = Instant::now();
        let a = store.issue(content(7), now);
        let b = store.issue(content(7), now);
        assert!(is_token(&a));
        assert_ne!(a, b, "one token per call, never derived from the item");
        assert_eq!(store.resolve(&a, now), Some(content(7)));
    }

    #[test]
    fn a_token_expires_when_idle_and_use_keeps_it_alive() {
        let mut store = TokenStore::new(T);
        let start = Instant::now();
        let token = store.issue(content(1), start);
        let later = start + Duration::from_secs(9);
        assert!(store.resolve(&token, later).is_some());
        // 9 s after the last use: alive, although 18 s after issue.
        assert!(
            store
                .resolve(&token, later + Duration::from_secs(9))
                .is_some()
        );
        assert!(
            store
                .resolve(&token, later + Duration::from_secs(30))
                .is_none()
        );
        assert!(
            store.is_empty(),
            "an expired token is dropped when it's seen"
        );
    }

    #[test]
    fn things_that_are_not_tokens_never_resolve() {
        let mut store = TokenStore::new(T);
        let now = Instant::now();
        let token = store.issue(content(1), now);
        for bad in [
            "",
            "..",
            "../../etc/passwd",
            "%2e%2e%2f",
            &token.to_uppercase(),
            &format!("{token}/"),
            &format!("{token}/../x"),
            &token[..31],
            "1",
        ] {
            assert!(store.resolve(bad, now).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_table_is_bounded_and_the_oldest_token_goes_first() {
        let mut store = TokenStore::new(Duration::from_secs(3600));
        let start = Instant::now();
        let first = store.issue(content(0), start);
        for i in 1..=MAX_TOKENS as i64 {
            store.issue(content(i), start + Duration::from_millis(i as u64));
        }
        assert_eq!(store.len(), MAX_TOKENS);
        assert!(
            store
                .resolve(&first, start + Duration::from_secs(1))
                .is_none()
        );
    }
}
