// SPDX-License-Identifier: GPL-3.0-or-later
//! The local time zone's offset from UTC, for what is counted per local day (`stat_daily`).

/// Seconds east of UTC of the local time zone now (daylight saving included). 0 when the OS
/// won't say.
pub fn local_utc_offset_secs() -> i32 {
    offset().unwrap_or(0)
}

#[cfg(unix)]
fn offset() -> Option<i32> {
    // SAFETY: `time(NULL)` only returns the time; `localtime_r` writes into the zeroed `tm` it
    // is given and reads `now`; both are thread-safe.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&now, &mut tm).is_null()).then_some(tm)
    }?;
    i32::try_from(tm.tm_gmtoff).ok()
}

#[cfg(windows)]
fn offset() -> Option<i32> {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

    // SAFETY: the zeroed struct is written by the call and read only after it.
    let (id, info) = unsafe {
        let mut info: TIME_ZONE_INFORMATION = std::mem::zeroed();
        (GetTimeZoneInformation(&mut info), info)
    };
    // UTC = local + bias (minutes); 1 = standard time, 2 = daylight time, 0 = no DST rules.
    let bias = match id {
        1 => info.Bias + info.StandardBias,
        2 => info.Bias + info.DaylightBias,
        0 => info.Bias,
        _ => return None,
    };
    bias.checked_mul(-60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_offset_is_a_real_time_zone() {
        let secs = super::local_utc_offset_secs();
        assert!((-12 * 3_600..=14 * 3_600).contains(&secs), "{secs}");
        assert_eq!(secs % 900, 0, "zones are whole quarter hours: {secs}");
    }
}
