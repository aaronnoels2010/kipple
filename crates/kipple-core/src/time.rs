// SPDX-License-Identifier: GPL-3.0-or-later
//! Points in time as plain values. The core never reads the clock: callers pass `now` in.

use serde::{Deserialize, Serialize};

/// Nanoseconds since the Unix epoch (UTC). Nanoseconds, because content stamps compare exact
/// file times; `i64` covers the years 1677 to 2262.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Timestamp(pub i64);

/// An hour and a day in [`Timestamp`] units (nanoseconds).
pub const HOUR_NS: i64 = 3_600 * 1_000_000_000;
pub const DAY_NS: i64 = 24 * HOUR_NS;

impl Timestamp {
    /// Whole days from `self` to `now` (0 when `self` is later).
    pub fn days_until(self, now: Timestamp) -> i64 {
        (now.0.saturating_sub(self.0) / DAY_NS).max(0)
    }

    /// A time from the OS, clamped like [`Timestamp::from_secs`]. Converting isn't reading the
    /// clock: callers still pass `now` in.
    pub fn from_system_time(time: std::time::SystemTime) -> Self {
        let nanos = |d: std::time::Duration| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX);
        match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(after) => Self(nanos(after)),
            Err(before) => Self(nanos(before.duration()).saturating_neg()),
        }
    }

    /// Seconds since the epoch, clamped to the representable range (1677–2262): junk dates and
    /// Windows' "FILETIME 0" (1601) don't overflow, they pin to the earliest time.
    pub const fn from_secs(secs: i64) -> Self {
        Self(secs.saturating_mul(1_000_000_000))
    }

    /// An RFC 3339 time such as `2026-10-21T10:20:30Z`, with an optional fraction
    /// (`…30.123456Z`) and a zone: `Z` or an offset (`+02:00`), which is converted to UTC. `None`
    /// for anything else: other shapes, dates that can't be.
    pub fn from_rfc3339(text: &str) -> Option<Self> {
        let (date, rest) = text.split_once('T')?;
        let (time, offset_secs) = if let Some(time) = rest.strip_suffix('Z') {
            (time, 0)
        } else {
            let at = rest
                .len()
                .checked_sub(6)
                .filter(|&at| rest.is_char_boundary(at))?;
            let (time, zone) = rest.split_at(at);
            let sign = match zone.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let (h, m) = zone[1..].split_once(':')?;
            let digits = |t: &str| t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
            if !digits(h) || !digits(m) {
                return None;
            }
            let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
            if h > 23 || m > 59 {
                return None;
            }
            (time, sign * (h * 3_600 + m * 60))
        };
        let mut ymd = date.splitn(3, '-');
        let year: i64 = ymd.next()?.parse().ok()?;
        let month: u8 = ymd.next()?.parse().ok()?;
        let day: u8 = ymd.next()?.parse().ok()?;
        let (hms, fraction) = time.split_once('.').unwrap_or((time, ""));
        let mut parts = hms.splitn(3, ':');
        let hour: i64 = parts.next()?.parse().ok()?;
        let minute: i64 = parts.next()?.parse().ok()?;
        let second: i64 = parts.next()?.parse().ok()?;
        if !(1..=12).contains(&month)
            || !(1..=days_in_month(year, month)).contains(&day)
            || hour > 23
            || minute > 59
            || second > 60
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        // Nanoseconds: the first nine digits of the fraction.
        let nanos: i64 = format!("{fraction:0<9}")[..9].parse().ok()?;
        let secs = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
            - offset_secs;
        secs.checked_mul(1_000_000_000)?
            .checked_add(nanos)
            .map(Self)
    }
}

/// How many days `month` (1–12) of `year` has, in the proleptic Gregorian calendar.
pub fn days_in_month(year: i64, month: u8) -> u8 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`).
pub fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let (month, day) = (i64::from(month), i64::from(day));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Days since 1970-01-01 → (year, month, day), proleptic Gregorian (Howard Hinnant's
/// `civil_from_days`, the inverse of [`days_from_civil`]).
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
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

/// The calendar day (`YYYY-MM-DD`) `at` falls on, `utc_offset_secs` east of UTC: the user's
/// local day when the caller passes the local zone's offset.
pub fn local_day(at: Timestamp, utc_offset_secs: i32) -> String {
    let secs = (at.0.div_euclid(1_000_000_000)).saturating_add(i64::from(utc_offset_secs));
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_local_day_follows_the_offset() {
        // 2026-12-19T23:30:00Z
        let at = Timestamp::from_secs(days_from_civil(2026, 12, 19) * 86_400 + 23 * 3_600 + 1_800);
        assert_eq!(local_day(at, 0), "2026-12-19");
        assert_eq!(local_day(at, 3_600), "2026-12-20", "Brussels in winter");
        assert_eq!(local_day(at, -8 * 3_600), "2026-12-19");
        assert_eq!(local_day(Timestamp(-1), 0), "1969-12-31");
    }

    #[test]
    fn system_times_convert_both_sides_of_1970() {
        use std::time::{Duration, UNIX_EPOCH};
        assert_eq!(Timestamp::from_system_time(UNIX_EPOCH), Timestamp(0));
        assert_eq!(
            Timestamp::from_system_time(UNIX_EPOCH + Duration::from_nanos(1_500)),
            Timestamp(1_500)
        );
        assert_eq!(
            Timestamp::from_system_time(UNIX_EPOCH - Duration::from_secs(2)),
            Timestamp(-2_000_000_000)
        );
    }

    #[test]
    fn from_secs_saturates_instead_of_overflowing() {
        assert_eq!(Timestamp::from_secs(0), Timestamp(0));
        assert_eq!(
            Timestamp::from_secs(1_700_000_000),
            Timestamp(1_700_000_000_000_000_000)
        );
        assert_eq!(Timestamp::from_secs(-11_644_473_600), Timestamp(i64::MIN)); // FILETIME 0
        assert_eq!(Timestamp::from_secs(i64::MAX), Timestamp(i64::MAX));
    }

    #[test]
    fn rfc3339_utc_times_parse_with_or_without_a_fraction() {
        let t = Timestamp::from_rfc3339;
        assert_eq!(t("1970-01-01T00:00:00Z"), Some(Timestamp(0)));
        assert_eq!(
            t("2026-05-06T05:08:09Z"),
            Some(Timestamp::from_secs(1_778_044_089))
        );
        assert_eq!(
            t("2024-02-29T12:00:00.5Z"),
            Some(Timestamp(1_709_208_000_500_000_000))
        );
        assert_eq!(
            t("2024-02-29T12:00:00.123456789123Z"),
            Some(Timestamp(1_709_208_000_123_456_789)),
            "more than nanoseconds are cut"
        );
        assert_eq!(
            t("2026-05-06T07:08:09+02:00"),
            t("2026-05-06T05:08:09Z"),
            "an offset is converted to UTC"
        );
        assert_eq!(t("2026-05-06T00:30:00-05:30"), t("2026-05-06T06:00:00Z"));
        for bad in [
            "",
            "2026-05-06",
            "2026-05-06T05:08:09",
            "2026-05-06T05:08:09+2:00",
            "2026-05-06T05:08:09+24:00",
            "2026-05-06T05:08:09 02:00",
            "2026-13-06T05:08:09Z",
            "2026-02-29T05:08:09Z",
            "2026-05-06T25:08:09Z",
            "2026-05-06T05:08:09.xZ",
            "x-05-06T05:08:09Z",
        ] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }
}
