//! The clock, under the name it has on Windows.

pub use rf_linux::dock::*;

pub mod clock {
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A moment of local time.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ClockTime {
        pub year: u16,
        pub month: u8,
        pub day: u8,
        pub hour: u8,
        pub minute: u8,
        pub second: u8,
        pub millisecond: u16,
    }

    pub(crate) fn local(unix: i64, millisecond: u16) -> Option<ClockTime> {
        // SAFETY: the call gets a time to read and one to write, both ours. Zeroes are a time.
        let t = unsafe {
            let mut out: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&unix, &mut out).is_null() {
                return None;
            }
            out
        };
        Some(ClockTime {
            year: u16::try_from(t.tm_year + 1900).ok()?,
            month: t.tm_mon as u8 + 1,
            day: t.tm_mday as u8,
            hour: t.tm_hour as u8,
            minute: t.tm_min as u8,
            second: t.tm_sec.min(59) as u8,
            millisecond,
        })
    }

    pub fn local_time() -> ClockTime {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        local(now.as_secs() as i64, now.subsec_millis() as u16)
            .unwrap_or(ClockTime { year: 1970, month: 1, day: 1, hour: 0, minute: 0, second: 0, millisecond: 0 })
    }

    pub fn ms_until_next_minute(t: &ClockTime) -> u32 {
        60_000 - (u32::from(t.second) * 1000 + u32::from(t.millisecond)).min(59_999)
    }

    /// 0 is Monday.
    pub fn weekday_mon0(year: u16, month: u8, day: u8) -> usize {
        // Sakamoto's: the year starts in March, and 0 is Sunday.
        const SHIFT: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let y = u32::from(year) - u32::from(month < 3);
        let sunday0 = (y + y / 4 - y / 100 + y / 400 + SHIFT[usize::from(month.clamp(1, 12)) - 1] + u32::from(day)) % 7;
        (sunday0 as usize + 6) % 7
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn days_of_the_week() {
            assert_eq!(super::weekday_mon0(2026, 12, 27), 6);
            assert_eq!(super::weekday_mon0(2024, 2, 29), 3);
        }
    }
}
