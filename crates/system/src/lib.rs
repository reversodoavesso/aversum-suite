//! What the suite asks of the system it runs on. A program that is to run on more than one names this crate, never `rf_win`: the same
//! modules and functions are here, from [`rf-win`](../rf-win) on Windows and from [`rf-linux`](../rf-linux) and `linux/` on Linux.
//!
//! What a system does not have is asked at run time with [`offers`], so that an app leaves out the part that would do nothing.
//! `docs/systems.md` tells which programs run where.

#[cfg(windows)]
pub use rf_win::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{agentpipe, dock, encoding, fileops, film, fonts, picture_to_clipboard, seal, single_instance, sound, text_mask, toasts, window_capture};
#[cfg(target_os = "linux")]
pub use rf_linux::*;

pub mod after;
pub mod disk;
pub mod held;
#[cfg(any(target_os = "linux", test))]
mod line;
pub mod ready;
pub mod scan;

/// The name of this PC, as the user knows it.
pub fn computer_name() -> Option<String> {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(target_os = "linux")]
    let name = linux::host_name();
    name.as_deref().and_then(first_label)
}

/// `pc` of `pc.home.lan`.
fn first_label(name: &str) -> Option<String> {
    name.trim().split('.').next().filter(|n| !n.is_empty()).map(str::to_owned)
}

/// Something that not every system has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Holding back the notices of every program for a while.
    Quiet,
    /// Text drawn into a picture.
    Letters,
    /// Our dock, which rings and reminds while the app of an alarm is closed.
    Dock,
}

impl Need {
    const fn name(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Letters => "letters",
            Self::Dock => "dock",
        }
    }
}

/// Whether this system has it. `SUITE_WITHOUT=quiet,letters,dock` takes things away, to see an app as it is on a system without them.
pub fn offers(need: Need) -> bool {
    static WITHOUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let without = WITHOUT.get_or_init(|| std::env::var("SUITE_WITHOUT").unwrap_or_default());
    !named(without, need) && has(need)
}

fn named(list: &str, need: Need) -> bool {
    list.split(',').any(|n| n.trim() == need.name())
}

#[cfg(windows)]
fn has(_: Need) -> bool {
    true
}

#[cfg(target_os = "linux")]
fn has(need: Need) -> bool {
    match need {
        Need::Quiet => toasts::mute::known(),
        Need::Letters | Need::Dock => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pc_goes_by_its_first_label() {
        assert_eq!(first_label("pc.home.lan\n").as_deref(), Some("pc"));
        assert_eq!(first_label("PC-DA-SALA").as_deref(), Some("PC-DA-SALA"));
        assert_eq!(first_label(" "), None);
    }

    #[test]
    fn what_is_taken_away_is_named_whole() {
        assert!(named("quiet, letters", Need::Letters) && named("quiet", Need::Quiet));
        assert!(!named("", Need::Quiet) && !named("quieter", Need::Quiet));
    }
}
