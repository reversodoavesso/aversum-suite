//! The mouse, the keyboard and the animations: `SystemParametersInfo`, which tells every program at once and writes it down.

use std::ffi::c_void;

use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// 1 to 20; Windows starts at 10.
    pub pointer_speed: u32,
    /// The pointer goes farther when the hand is quicker.
    pub acceleration: bool,
    /// The main button is the right one.
    pub left_handed: bool,
    /// Lines a notch of the wheel scrolls.
    pub wheel_lines: u32,
    /// 0 to 3, a quarter of a second each: how long a key is held before it repeats.
    pub repeat_delay: u32,
    /// 0 to 31.
    pub repeat_speed: u32,
    pub animations: bool,
}

const SAVE: SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(SPIF_UPDATEINIFILE.0 | SPIF_SENDCHANGE.0);

fn number(what: SYSTEM_PARAMETERS_INFO_ACTION, otherwise: u32) -> u32 {
    let mut value = otherwise;
    match unsafe { SystemParametersInfoW(what, 0, Some(&mut value as *mut u32 as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) } {
        Ok(()) => value,
        Err(_) => otherwise,
    }
}

/// Two thresholds and whether it accelerates.
fn mouse() -> [i32; 3] {
    let mut m = [6, 10, 1];
    let _ = unsafe { SystemParametersInfoW(SPI_GETMOUSE, 0, Some(m.as_mut_ptr() as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    m
}

pub fn read() -> Input {
    Input {
        pointer_speed: number(SPI_GETMOUSESPEED, 10),
        acceleration: mouse()[2] != 0,
        left_handed: unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0,
        wheel_lines: number(SPI_GETWHEELSCROLLLINES, 3),
        repeat_delay: number(SPI_GETKEYBOARDDELAY, 1),
        repeat_speed: number(SPI_GETKEYBOARDSPEED, 31),
        animations: crate::sysparams::client_area_animation(),
    }
}

/// Writes what differs from `before`, so that a value nobody touched is never written.
pub fn write(before: &Input, now: &Input) -> Result<(), String> {
    let set = |what, first: u32, second: Option<*mut c_void>| unsafe { SystemParametersInfoW(what, first, second, SAVE) }.map_err(|e| e.to_string());
    // (these two take the value itself where a pointer is expected)
    let value = |v: usize| Some(v as *mut c_void);
    if before.pointer_speed != now.pointer_speed {
        set(SPI_SETMOUSESPEED, 0, value(now.pointer_speed.clamp(1, 20) as usize))?;
    }
    if before.acceleration != now.acceleration {
        let mut m = if now.acceleration { [6, 10, 1] } else { [0, 0, 0] };
        set(SPI_SETMOUSE, 0, Some(m.as_mut_ptr() as *mut c_void))?;
    }
    if before.left_handed != now.left_handed {
        set(SPI_SETMOUSEBUTTONSWAP, now.left_handed.into(), None)?;
    }
    if before.wheel_lines != now.wheel_lines {
        set(SPI_SETWHEELSCROLLLINES, now.wheel_lines, None)?;
    }
    if before.repeat_delay != now.repeat_delay {
        set(SPI_SETKEYBOARDDELAY, now.repeat_delay.min(3), None)?;
    }
    if before.repeat_speed != now.repeat_speed {
        set(SPI_SETKEYBOARDSPEED, now.repeat_speed.min(31), None)?;
    }
    if before.animations != now.animations {
        set(SPI_SETCLIENTAREAANIMATION, 0, value(now.animations.into()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_read_is_in_its_range() {
        let i = super::read();
        assert!((1..=20).contains(&i.pointer_speed) && i.repeat_delay <= 3 && i.repeat_speed <= 31, "{i:?}");
        assert_eq!(super::write(&i, &i), Ok(()));
    }
}
