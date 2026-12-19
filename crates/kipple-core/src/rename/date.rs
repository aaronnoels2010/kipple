// SPDX-License-Identifier: GPL-3.0-or-later
//! Dates in names: a civil date from a [`Timestamp`], with no time zone database (the caller
//! passes the offset) and no `strftime`.

use std::fmt::Write;

use crate::time::{Timestamp, civil_from_days};

const NANOS_PER_SEC: i64 = 1_000_000_000;
const SECS_PER_DAY: i64 = 86_400;

/// Whether every `%` in `format` is `%Y %y %m %d %H %M %S` or `%%`.
pub(super) fn valid_format(format: &str) -> bool {
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c == '%'
            && !matches!(
                chars.next(),
                Some('Y' | 'y' | 'm' | 'd' | 'H' | 'M' | 'S' | '%')
            )
        {
            return false;
        }
    }
    true
}

/// `at` as local time (`offset_secs` from UTC) written with `format` (checked by
/// [`valid_format`]).
pub(crate) fn format(at: Timestamp, offset_secs: i32, format: &str) -> String {
    let secs = at.0.div_euclid(NANOS_PER_SEC) + i64::from(offset_secs);
    let days = secs.div_euclid(SECS_PER_DAY);
    let of_day = secs.rem_euclid(SECS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let mut out = String::with_capacity(format.len() + 8);
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => {
                let _ = write!(out, "{year:04}");
            }
            Some('y') => {
                let _ = write!(out, "{:02}", year.rem_euclid(100));
            }
            Some('m') => {
                let _ = write!(out, "{month:02}");
            }
            Some('d') => {
                let _ = write!(out, "{day:02}");
            }
            Some('H') => {
                let _ = write!(out, "{:02}", of_day / 3600);
            }
            Some('M') => {
                let _ = write!(out, "{:02}", of_day % 3600 / 60);
            }
            Some('S') => {
                let _ = write!(out, "{:02}", of_day % 60);
            }
            _ => out.push('%'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_a_known_instant() {
        // 2026-10-21 10:20:30 UTC
        let at = Timestamp::from_secs(1_792_578_030);
        assert_eq!(format(at, 0, "%Y-%m-%d %H:%M:%S"), "2026-10-21 10:20:30");
        assert_eq!(format(at, 0, "%y%%"), "26%");
        assert_eq!(format(at, 2 * 3600, "%H"), "12");
    }

    #[test]
    fn offset_crosses_midnight_and_pre_epoch_works() {
        let at = Timestamp::from_secs(1_792_578_030 + 14 * 3600);
        assert_eq!(format(at, 0, "%d"), "22");
        assert_eq!(
            format(Timestamp::from_secs(-1), 0, "%Y-%m-%d %S"),
            "1969-12-31 59"
        );
        assert_eq!(
            format(Timestamp::from_secs(951_782_400), 0, "%Y-%m-%d"),
            "2000-02-29"
        );
    }

    #[test]
    fn rejects_unknown_specifiers() {
        assert!(valid_format("%Y-%m-%d"));
        assert!(!valid_format("%Q"));
        assert!(!valid_format("trailing%"));
    }
}
