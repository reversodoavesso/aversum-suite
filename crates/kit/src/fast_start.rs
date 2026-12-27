//! Opens the window without waiting for the graphics card.
//!
//! Making the card's device is most of what a small app does before it is seen: 215 of 315 ms on the PC this was measured on, for Windows'
//! software renderer one or two. So where the card is slow, the first frames are drawn on the CPU and the card takes over as soon as it is
//! ready, which cannot be seen. How long the card took is kept for the whole suite. The first app ever opened does not know it, and does not
//! wait either.
//!
//! For programs with one window. With several, as in the dock, some would stay empty when the card takes over.

use std::{path::PathBuf, time::Duration};

use gpui::App;
use gpui_platform_windows::hybrid;

use crate::files;

/// The card is worth not waiting for from here on.
const SLOW: u32 = 60;

fn file() -> PathBuf {
    files::data_dir().join("gpu-device-ms")
}

fn read(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|ms| (1..60_000).contains(ms))
}

/// The time varies by a few milliseconds, and is not written at each start for that.
fn differs(old: Option<u32>, now: u32) -> bool {
    old.is_none_or(|old| now.abs_diff(old) * 5 > old)
}

/// Before the platform is made. `SUITE_FAST_START` is `1` or `0` to measure either way.
pub fn ask() {
    hybrid::set_fast_start(match std::env::var("SUITE_FAST_START").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => std::fs::read_to_string(file()).ok().and_then(|t| read(&t)).is_none_or(|ms| ms >= SLOW),
    });
}

/// Once the window is open. The card's device may still be on its way.
pub fn remember(cx: &App) {
    cx.background_executor().spawn({
        let wait = cx.background_executor().timer(Duration::from_secs(2));
        async move {
            wait.await;
            let Some(now) = hybrid::gpu_device_ms() else { return };
            let old = std::fs::read_to_string(file()).ok().and_then(|t| read(&t));
            if differs(old, now) && let Err(e) = files::write_whole(&file(), &now.to_string()) {
                eprintln!("the time of the graphics card is not kept: {e}");
            }
        }
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_time_that_changed_is_written() {
        assert_eq!([read("215\n"), read("0"), read("x"), read("99999999")], [Some(215), None, None, None]);
        assert!(differs(None, 215) && differs(Some(8), 215) && !differs(Some(200), 215));
    }
}
