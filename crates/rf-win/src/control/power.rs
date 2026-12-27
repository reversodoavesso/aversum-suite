//! When the screen goes off and the PC sleeps, plugged in and on the battery.

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemServices::{GUID_SLEEP_SUBGROUP, GUID_STANDBY_TIMEOUT, GUID_VIDEO_POWERDOWN_TIMEOUT, GUID_VIDEO_SUBGROUP};
use windows::core::GUID;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_times_can_be_read() {
        // (a machine whose policy hides them answers None)
        let _ = (read(Timer::Screen), read(Timer::Sleep));
    }
}
