//! What the PC does once a long job is over, when the user chose it: sleep or shut down. Nothing here asks the user: the app that
//! calls it shows the time left and a way to cancel first.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Sleep,
    ShutDown,
}

/// Does it now. Needs no administrator rights.
pub fn perform(after: After) -> Result<(), String> {
    #[cfg(windows)]
    {
        use rf_win::dock::power::{Action, perform};
        perform(match after {
            After::Sleep => Action::Sleep,
            After::ShutDown => Action::Shutdown,
        }).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let verb = match after {
            After::Sleep => "suspend",
            After::ShutDown => "poweroff",
        };
        let ended = std::process::Command::new("systemctl").arg(verb).status().map_err(|e| e.to_string())?;
        if ended.success() { Ok(()) } else { Err(format!("systemctl {verb} ended with {ended}")) }
    }
}
