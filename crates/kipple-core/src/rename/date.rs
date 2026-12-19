// SPDX-License-Identifier: GPL-3.0-or-later
//! Dates in names: a civil date from a [`Timestamp`], with no time zone database (the caller
//! passes the offset) and no `strftime`.

use crate::time::Timestamp;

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
            Some('Y') => out.push_str(&format!("{year:04}")),
            Some('y') => out.push_str(&format!("{:02}", year.rem_euclid(100))),
            Some('m') => out.push_str(&format!("{month:02}")),
            Some('d') => out.push_str(&format!("{day:02}")),
            Some('H') => out.push_str(&format!("{:02}", of_day / 3600)),
            Some('M') => out.push_str(&format!("{:02}", of_day % 3600 / 60)),
            Some('S') => out.push_str(&format!("{:02}", of_day % 60)),
            _ => out.push('%'),
        }
    }
    out
}

/// Days since 1970-01-01 → (year, month, day), proleptic Gregorian (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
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
