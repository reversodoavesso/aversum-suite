//! Whether a person made the press that is being handled, or a program did.

/// Whether this system tells one from the other. Where it does not, nothing may count on [`pressed`].
pub const TOLD: bool = cfg!(windows);

/// The mouse button, key or touch being handled now came from a device of this PC. What a program makes up, with `SendInput`, with a
/// message to the window or as a screen reader does, did not. A program that Windows trusts as an accessibility tool counts as a device.
#[cfg(windows)]
pub fn pressed() -> bool {
    use windows::Win32::UI::Input::{GetCurrentInputMessageSource, IMO_HARDWARE, INPUT_MESSAGE_SOURCE};
    let mut from = INPUT_MESSAGE_SOURCE::default();
    unsafe { GetCurrentInputMessageSource(&mut from) }.is_ok() && from.originId == IMO_HARDWARE
}

#[cfg(not(windows))]
pub fn pressed() -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_press_is_not_a_hand() {
        assert!(!super::pressed());
    }
}
