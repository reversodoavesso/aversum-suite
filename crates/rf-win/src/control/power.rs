//! When the screen goes off and the PC sleeps, plugged in and on the battery.

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemServices::{
    GUID_LIDCLOSE_ACTION, GUID_POWERBUTTON_ACTION, GUID_SLEEP_SUBGROUP, GUID_STANDBY_TIMEOUT,
    GUID_SYSTEM_BUTTON_SUBGROUP, GUID_VIDEO_POWERDOWN_TIMEOUT, GUID_VIDEO_SUBGROUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETSCREENSAVETIMEOUT, SPI_SETSCREENSAVEACTIVE, SPI_SETSCREENSAVETIMEOUT, SPIF_SENDCHANGE,
    SPIF_UPDATEINIFILE, SystemParametersInfoW,
};
use windows::core::GUID;
use windows_registry::CURRENT_USER;

const DESKTOP: &str = r"Control Panel\Desktop";
const DEFAULT_LOCK_TIMEOUT: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Screen,
    Sleep,
}

/// Seconds; 0 is never. `None` where the plan does not tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub plugged: Option<u32>,
    pub battery: Option<u32>,
}

fn place(timer: Timer) -> (GUID, GUID) {
    match timer {
        Timer::Screen => (GUID_VIDEO_SUBGROUP, GUID_VIDEO_POWERDOWN_TIMEOUT),
        Timer::Sleep => (GUID_SLEEP_SUBGROUP, GUID_STANDBY_TIMEOUT),
    }
}

fn plan() -> Option<GUID> {
    unsafe {
        let mut plan = std::ptr::null_mut::<GUID>();
        if PowerGetActiveScheme(None, &mut plan) != ERROR_SUCCESS || plan.is_null() {
            return None;
        }
        let found = *plan;
        LocalFree(Some(HLOCAL(plan as *mut _)));
        Some(found)
    }
}

pub fn read(timer: Timer) -> Times {
    let Some(plan) = plan() else { return Times::default() };
    let (group, setting) = place(timer);
    let (mut plugged, mut battery) = (0, 0);
    unsafe {
        Times {
            plugged: (PowerReadACValueIndex(None, Some(&plan), Some(&group), Some(&setting), &mut plugged) == ERROR_SUCCESS).then_some(plugged),
            battery: (PowerReadDCValueIndex(None, Some(&plan), Some(&group), Some(&setting), &mut battery) == ERROR_SUCCESS.0).then_some(battery),
        }
    }
}

pub fn write(timer: Timer, on_battery: bool, seconds: u32) -> Result<(), String> {
    let plan = plan().ok_or("Windows has no power plan in use")?;
    let (group, setting) = place(timer);
    let code = unsafe {
        let wrote = if on_battery {
            PowerWriteDCValueIndex(None, &plan, Some(&group), Some(&setting), seconds)
        } else {
            PowerWriteACValueIndex(None, &plan, Some(&group), Some(&setting), seconds).0
        };
        // (what was written counts from when the plan is made the active one again)
        if wrote == 0 { PowerSetActiveScheme(None, Some(&plan)).0 } else { wrote }
    };
    if code == 0 { Ok(()) } else { Err(format!("the power plan was not changed ({code})")) }
}

/// Seconds until the screen saver / lock screen starts; `0` when inactive, `None` when none is registered.
pub fn lock_timeout() -> Option<u32> {
    let key = CURRENT_USER.open(DESKTOP).ok()?;
    if key.get_string("SCRNSAVE.EXE").ok().is_none_or(|p| p.trim().is_empty()) {
        return None;
    }
    if key.get_string("ScreenSaveActive").ok().as_deref() != Some("1") {
        return Some(0);
    }
    if let Some(seconds) = key.get_string("ScreenSaveTimeOut").ok().and_then(|s| s.parse::<u32>().ok()).filter(|&s| s > 0) {
        return Some(seconds);
    }
    let mut live: u32 = 0;
    // SAFETY: SPI_GETSCREENSAVETIMEOUT writes a u32 into `live`.
    let ok = unsafe { SystemParametersInfoW(SPI_GETSCREENSAVETIMEOUT, 0, Some((&mut live as *mut u32).cast()), Default::default()) }.is_ok();
    Some(if ok && live > 0 { live } else { DEFAULT_LOCK_TIMEOUT })
}

/// Sets the screen saver / lock screen timeout in seconds (`0` turns it off).
pub fn set_lock_timeout(seconds: u32) -> Result<(), String> {
    let key = CURRENT_USER.create(DESKTOP).map_err(|e| e.to_string())?;
    let how = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE;
    if seconds == 0 {
        key.set_string("ScreenSaveActive", "0").map_err(|e| e.to_string())?;
        // SAFETY: SPI_SETSCREENSAVEACTIVE takes its boolean value in `uiParam`.
        unsafe { SystemParametersInfoW(SPI_SETSCREENSAVEACTIVE, 0, None, how) }.map_err(|e| e.to_string())?;
        return Ok(());
    }
    let seconds = seconds.max(60);
    key.set_string("ScreenSaveActive", "1").map_err(|e| e.to_string())?;
    key.set_string("ScreenSaverIsSecure", "1").map_err(|e| e.to_string())?;
    key.set_string("ScreenSaveTimeOut", &seconds.to_string()).map_err(|e| e.to_string())?;
    // SAFETY: both calls take their integer value in `uiParam`.
    unsafe { SystemParametersInfoW(SPI_SETSCREENSAVETIMEOUT, seconds, None, how) }.map_err(|e| e.to_string())?;
    unsafe { SystemParametersInfoW(SPI_SETSCREENSAVEACTIVE, 1, None, how) }.map_err(|e| e.to_string())?;
    Ok(())
}

/// A Windows power scheme (`powercfg.cpl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Lid,
    PowerButton,
}

pub fn format_guid(g: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

pub fn parse_guid(s: &str) -> Option<GUID> {
    let trimmed = s.trim().trim_start_matches('{').trim_end_matches('}');
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 5 || parts[0].len() != 8 || parts[1].len() != 4 || parts[2].len() != 4 || parts[3].len() != 4 || parts[4].len() != 12 {
        return None;
    }
    let data1 = u32::from_str_radix(parts[0], 16).ok()?;
    let data2 = u16::from_str_radix(parts[1], 16).ok()?;
    let data3 = u16::from_str_radix(parts[2], 16).ok()?;
    let d4_hi = u16::from_str_radix(parts[3], 16).ok()?;
    let mut data4 = [0u8; 8];
    data4[0] = (d4_hi >> 8) as u8;
    data4[1] = d4_hi as u8;
    for i in 0..6 {
        data4[2 + i] = u8::from_str_radix(&parts[4][i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(GUID { data1, data2, data3, data4 })
}

fn friendly_name(scheme: &GUID) -> String {
    let mut size = 0u32;
    // SAFETY: queries required buffer size in bytes.
    let _ = unsafe { PowerReadFriendlyName(None, Some(scheme), None, None, None, &mut size) };
    if size == 0 {
        return format_guid(scheme);
    }
    let mut buf = vec![0u8; size as usize];
    let code = unsafe { PowerReadFriendlyName(None, Some(scheme), None, None, Some(buf.as_mut_ptr()), &mut size) };
    if code != ERROR_SUCCESS {
        return format_guid(scheme);
    }
    let words: Vec<u16> = buf[..(size as usize).min(buf.len())]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&w| w != 0)
        .collect();
    let name = String::from_utf16_lossy(&words);
    if name.trim().is_empty() { format_guid(scheme) } else { name }
}

/// Lists all available Windows power schemes.
pub fn plans() -> Vec<PowerPlan> {
    let active = plan();
    let mut list = Vec::new();
    for index in 0..64u32 {
        let mut guid = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        // SAFETY: `guid` holds `size_of::<GUID>()` bytes.
        let code = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&mut guid as *mut GUID).cast()),
                &mut size,
            )
        };
        if code != ERROR_SUCCESS {
            break;
        }
        list.push(PowerPlan {
            guid: format_guid(&guid),
            name: friendly_name(&guid),
            active: active.as_ref() == Some(&guid),
        });
    }
    list
}

/// Switches the active Windows power scheme by GUID string.
pub fn set_plan(guid_str: &str) -> Result<(), String> {
    let guid = parse_guid(guid_str).ok_or_else(|| format!("invalid power plan GUID: {guid_str}"))?;
    // SAFETY: `guid` is a valid GUID pointer.
    let code = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("the power plan could not be activated ({})", code.0))
    }
}

fn button_setting(kind: ButtonKind) -> GUID {
    match kind {
        ButtonKind::Lid => GUID_LIDCLOSE_ACTION,
        ButtonKind::PowerButton => GUID_POWERBUTTON_ACTION,
    }
}

/// Reads lid-close or power-button action indices (`0`=Nothing, `1`=Sleep, `2`=Hibernate, `3`=Shutdown).
pub fn read_button(kind: ButtonKind) -> Times {
    let Some(plan) = plan() else { return Times::default() };
    let setting = button_setting(kind);
    let (mut plugged, mut battery) = (0u32, 0u32);
    unsafe {
        Times {
            plugged: (PowerReadACValueIndex(
                None,
                Some(&plan),
                Some(&GUID_SYSTEM_BUTTON_SUBGROUP),
                Some(&setting),
                &mut plugged,
            ) == ERROR_SUCCESS)
                .then_some(plugged),
            battery: (PowerReadDCValueIndex(
                None,
                Some(&plan),
                Some(&GUID_SYSTEM_BUTTON_SUBGROUP),
                Some(&setting),
                &mut battery,
            ) == ERROR_SUCCESS.0)
                .then_some(battery),
        }
    }
}

/// Writes lid-close or power-button action (`0`=Nothing, `1`=Sleep, `2`=Hibernate, `3`=Shutdown).
pub fn write_button(kind: ButtonKind, on_battery: bool, action: u32) -> Result<(), String> {
    if action > 3 {
        return Err(format!("invalid button action ({action})"));
    }
    let plan = plan().ok_or("Windows has no power plan in use")?;
    let setting = button_setting(kind);
    let code = unsafe {
        let wrote = if on_battery {
            PowerWriteDCValueIndex(None, &plan, Some(&GUID_SYSTEM_BUTTON_SUBGROUP), Some(&setting), action)
        } else {
            PowerWriteACValueIndex(None, &plan, Some(&GUID_SYSTEM_BUTTON_SUBGROUP), Some(&setting), action).0
        };
        if wrote == 0 { PowerSetActiveScheme(None, Some(&plan)).0 } else { wrote }
    };
    if code == 0 { Ok(()) } else { Err(format!("the button action was not changed ({code})")) }
}

/// Whether hibernation is currently enabled in Windows (`HibernateEnabled`).
pub fn hibernation_enabled() -> Option<bool> {
    windows_registry::LOCAL_MACHINE
        .open(r"SYSTEM\CurrentControlSet\Control\Power")
        .ok()?
        .get_u32("HibernateEnabled")
        .ok()
        .map(|v| v != 0)
}

/// Enables or disables hibernation via a single elevated `powercfg.exe /h on|off` call.
pub fn set_hibernation(on: bool) -> Result<(), String> {
    match crate::admin::elevated_cmd("powercfg.exe", &["/h", if on { "on" } else { "off" }], &[0]) {
        crate::admin::Outcome::Done => Ok(()),
        crate::admin::Outcome::Declined => Err("declined".into()),
        crate::admin::Outcome::Failed => Err("powercfg failed".into()),
    }
}

/// Windows' "require sign-in after" delay (`DelayLockInterval`), in seconds, when configured.
pub fn delay_lock_interval() -> Option<u32> {
    CURRENT_USER.open(DESKTOP).ok()?.get_u32("DelayLockInterval").ok().filter(|&s| s >= 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_times_can_be_read() {
        // (a machine whose policy hides them answers None)
        let _ = (read(Timer::Screen), read(Timer::Sleep));
        let _ = (lock_timeout(), delay_lock_interval());
    }

    #[test]
    fn guid_roundtrips() {
        let raw = "381b4222-f694-41f0-9685-ff5bb260df2e";
        let g = parse_guid(raw).unwrap();
        assert_eq!(format_guid(&g), raw);
        let braced = format!("{{{}}}", raw.to_ascii_uppercase());
        assert_eq!(parse_guid(&braced), Some(g));
        assert_eq!(parse_guid("not-a-guid"), None);
    }

    #[test]
    fn plans_and_buttons_can_be_read() {
        let list = plans();
        for p in &list {
            assert!(parse_guid(&p.guid).is_some());
            assert!(!p.name.is_empty());
        }
        let _ = (read_button(ButtonKind::PowerButton), read_button(ButtonKind::Lid), hibernation_enabled());
    }
}
