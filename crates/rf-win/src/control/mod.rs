//! What the settings app reads and changes: each call is one value of Windows, kept by Windows, and needs no administrator.
//! Everything here can take a moment: off the interface thread.

pub mod cleanup;
pub mod defaults;
pub mod display;
pub mod features;
pub mod gamepad;
pub mod input;
pub mod network;
pub mod notices;
pub mod picture;
pub mod power;
pub mod printers;
pub mod programs;
pub mod this_pc;
pub mod time;
pub mod winget;

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes what is already so, and one harmless value that is put back at once. Run by hand: it writes to this machine.
    #[test]
    #[ignore]
    fn windows_takes_what_it_already_has() {
        use power::Timer;
        for timer in [Timer::Screen, Timer::Sleep] {
            let now = power::read(timer);
            assert_eq!(power::write(timer, false, now.plugged.unwrap()), Ok(()));
            assert_eq!(power::read(timer), now);
        }
        let shown = picture::read().unwrap();
        assert_eq!(picture::set_fill(shown.fill), Ok(()));
        assert_eq!(picture::read().unwrap(), shown);

        for m in display::monitors() {
            assert_eq!(display::set_scale(&m.device, m.scale.as_ref().unwrap().now), Ok(()));
            assert_eq!(display::try_mode(&m.device, m.mode), Ok(()));
            display::put_back(&m.device);
            assert_eq!(display::monitors().iter().find(|n| n.device == m.device), Some(&m));
        }

        let before = input::read();
        let other = input::Input { wheel_lines: before.wheel_lines + 1, ..before };
        let wrote = input::write(&before, &other);
        let read = input::read();
        assert_eq!(input::write(&other, &before), Ok(()));
        assert_eq!((wrote, read, input::read()), (Ok(()), other, before));
    }
}
