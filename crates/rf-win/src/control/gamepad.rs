//! XInput game controller tester (`joy.cpl` parity) with dynamic DLL loading and zero extra Cargo dependencies.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{PCWSTR, s, w};

const ERROR_SUCCESS: u32 = 0;
const LEFT_STICK_DEADZONE: i16 = 7849;
const RIGHT_STICK_DEADZONE: i16 = 8689;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

fn load_xinput() -> Option<XInputGetStateFn> {
    static FN: OnceLock<Option<usize>> = OnceLock::new();
    let addr = *FN.get_or_init(|| {
        for dll in [w!("xinput1_4.dll"), w!("xinput1_3.dll"), w!("xinput9_1_0.dll")] {
            // SAFETY: loading a standard system DLL by static wide string; kept loaded for process lifetime.
            let Ok(module) = (unsafe { LoadLibraryW(PCWSTR(dll.as_ptr())) }) else { continue };
            let proc = unsafe { GetProcAddress(module, s!("XInputGetState")) };
            if let Some(p) = proc {
                return Some(p as usize);
            }
        }
        None
    });
    // SAFETY: `addr` was retrieved from `GetProcAddress(..., "XInputGetState")`.
    addr.map(|a| unsafe { std::mem::transmute::<*const c_void, XInputGetStateFn>(a as *const c_void) })
}

/// Snapshot of a connected XInput controller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GamepadState {
    pub index: u8,
    pub buttons: u16,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
}

/// Normalizes a signed 16-bit stick axis into `-1.0..=1.0`, applying `deadzone`.
pub fn normalize_axis(raw: i16, deadzone: i16) -> f32 {
    let val = i32::from(raw);
    let dz = i32::from(deadzone.max(0));
    if val.abs() <= dz {
        return 0.0;
    }
    let max = if val < 0 { 32768.0 } else { 32767.0 };
    let mag = (val.abs() - dz) as f32 / (max - dz as f32);
    let clamped = mag.clamp(0.0, 1.0);
    if val < 0 { -clamped } else { clamped }
}

/// Human-readable names of pressed XInput buttons.
pub fn pressed_buttons(mask: u16) -> Vec<&'static str> {
    const FLAGS: [(u16, &str); 14] = [
        (0x0001, "D-Pad Up"),
        (0x0002, "D-Pad Down"),
        (0x0004, "D-Pad Left"),
        (0x0008, "D-Pad Right"),
        (0x0010, "Start"),
        (0x0020, "Back"),
        (0x0040, "LS"),
        (0x0080, "RS"),
        (0x0100, "LB"),
        (0x0200, "RB"),
        (0x1000, "A"),
        (0x2000, "B"),
        (0x4000, "X"),
        (0x8000, "Y"),
    ];
    FLAGS.into_iter().filter_map(|(bit, name)| (mask & bit != 0).then_some(name)).collect()
}

/// Polls XInput slots `0..4` and returns all currently connected controllers.
pub fn poll_all() -> Vec<GamepadState> {
    let Some(get_state) = load_xinput() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..4u32 {
        let mut state = XInputState::default();
        // SAFETY: `state` is a valid initialized `XInputState` matching the Win32 ABI.
        if unsafe { get_state(index, &mut state) } == ERROR_SUCCESS {
            let g = state.gamepad;
            out.push(GamepadState {
                index: index as u8,
                buttons: g.buttons,
                left_trigger: f32::from(g.left_trigger) / 255.0,
                right_trigger: f32::from(g.right_trigger) / 255.0,
                lx: normalize_axis(g.thumb_lx, LEFT_STICK_DEADZONE),
                ly: normalize_axis(g.thumb_ly, LEFT_STICK_DEADZONE),
                rx: normalize_axis(g.thumb_rx, RIGHT_STICK_DEADZONE),
                ry: normalize_axis(g.thumb_ry, RIGHT_STICK_DEADZONE),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_normalization_respects_deadzone_and_bounds() {
        assert_eq!(normalize_axis(0, LEFT_STICK_DEADZONE), 0.0);
        assert_eq!(normalize_axis(LEFT_STICK_DEADZONE, LEFT_STICK_DEADZONE), 0.0);
        assert_eq!(normalize_axis(-LEFT_STICK_DEADZONE, LEFT_STICK_DEADZONE), 0.0);
        assert!((normalize_axis(i16::MAX, LEFT_STICK_DEADZONE) - 1.0).abs() < 1e-4);
        assert!((normalize_axis(i16::MIN, LEFT_STICK_DEADZONE) + 1.0).abs() < 1e-4);
    }

    #[test]
    fn pressed_buttons_decodes_all_flags() {
        assert!(pressed_buttons(0).is_empty());
        assert_eq!(pressed_buttons(0x1000 | 0x0100 | 0x0010), vec!["Start", "LB", "A"]);
        assert_eq!(pressed_buttons(0xF3FF).len(), 14);
    }

    #[test]
    fn poll_all_runs_without_panicking() {
        let _ = poll_all();
    }
}
