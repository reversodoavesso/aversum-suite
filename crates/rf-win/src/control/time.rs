//! Time zone selector and NTP sync (`timedate.cpl` parity).

use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation};
use windows_registry::LOCAL_MACHINE;

use crate::admin::{Outcome, elevated_cmd};

const ZONES_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeZone {
    pub id: String,
    pub display: String,
    pub standard: String,
    pub offset_minutes: i32,
}

/// Parses a UTC offset in minutes from a Windows display string like `"(UTC-03:00) Brasília"`.
pub fn parse_utc_offset(display: &str) -> i32 {
    let Some(start) = display.find("UTC") else { return 0 };
    let rest = &display[start + 3..];
    let sign = if rest.starts_with('-') {
        -1
    } else if rest.starts_with('+') {
        1
    } else {
        return 0;
    };
    let digits = &rest[1..];
    let Some((hh, mm_rest)) = digits.split_once(':') else { return 0 };
    let mm: String = mm_rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let (Ok(h), Ok(m)) = (hh.parse::<i32>(), mm.parse::<i32>()) else { return 0 };
    sign * (h * 60 + m)
}

/// Returns the active Windows time zone key name (e.g. `"E. South America Standard Time"`).
pub fn current_id() -> String {
    let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: `z` is zero-initialized and matches the Win32 struct.
    unsafe { GetDynamicTimeZoneInformation(&mut z) };
    let key = String::from_utf16_lossy(&z.TimeZoneKeyName).trim_end_matches('\0').to_owned();
    if !key.is_empty() {
        key
    } else {
        String::from_utf16_lossy(&z.StandardName).trim_end_matches('\0').to_owned()
    }
}

/// Lists all installed Windows time zones sorted by UTC offset then display name.
pub fn list_zones() -> Vec<TimeZone> {
    let Ok(root) = LOCAL_MACHINE.open(ZONES_KEY) else { return Vec::new() };
    let Ok(names) = root.keys() else { return Vec::new() };
    let mut out = Vec::new();
    for id in names {
        let Ok(sub) = root.open(&id) else { continue };
        let display = sub.get_string("Display").unwrap_or_else(|_| id.clone());
        let standard = sub.get_string("Std").unwrap_or_else(|_| id.clone());
        let offset_minutes = parse_utc_offset(&display);
        out.push(TimeZone { id, display, standard, offset_minutes });
    }
    out.sort_by(|a, b| a.offset_minutes.cmp(&b.offset_minutes).then_with(|| a.display.cmp(&b.display)));
    out
}

/// Changes the system time zone using a single elevated `tzutil.exe /s <id>` call.
pub fn set_zone(id: &str) -> Result<(), String> {
    if !list_zones().iter().any(|z| z.id == id) {
        return Err(format!("unknown time zone: {id}"));
    }
    match elevated_cmd("tzutil.exe", &["/s", id], &[0]) {
        Outcome::Done => Ok(()),
        Outcome::Declined => Err("declined".into()),
        Outcome::Failed => Err("tzutil failed".into()),
    }
}

/// Triggers an NTP clock resync using a single elevated `w32tm.exe /resync` call.
pub fn sync_ntp() -> Result<(), String> {
    match elevated_cmd("w32tm.exe", &["/resync"], &[0]) {
        Outcome::Done => Ok(()),
        Outcome::Declined => Err("declined".into()),
        Outcome::Failed => Err("w32tm failed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_offsets_parse_correctly() {
        assert_eq!(parse_utc_offset("(UTC-03:00) Brasília"), -180);
        assert_eq!(parse_utc_offset("(UTC+05:30) Chennai, Kolkata"), 330);
        assert_eq!(parse_utc_offset("(UTC) Coordinated Universal Time"), 0);
        assert_eq!(parse_utc_offset("(UTC+00:00) Dublin"), 0);
    }

    #[test]
    fn current_and_zone_list_are_readable() {
        let zones = list_zones();
        assert!(!zones.is_empty());
        let id = current_id();
        assert!(!id.is_empty());
    }
}
