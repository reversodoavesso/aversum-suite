//! What Windows' AutoPlay setting asks for when a removable drive comes, read for the times no Explorer is there to do it (issue 1285:
//! "AutoPlay" did nothing with suitefiles as the Windows shell). Explorer shows the AutoPlay prompt and runs the chosen handler; its
//! prompt is a notification of the shell that does not come without it. So the user's own choice is read and followed where it can
//! be: nothing when AutoPlay is off or "Take no action" is chosen, otherwise the drive is opened (the choice most AutoPlay prompts
//! end with; a third-party handler cannot be started faithfully from here).

/// What to do for a removable drive that has just come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// AutoPlay is off, or "Take no action" is chosen for removable drives.
    Nothing,
    /// Open the drive in a file window.
    OpenDrive,
}

/// The decision, on what the registry says: `disabled` is `DisableAutoplay` (1: off), `choice` the handler chosen for removable
/// drives (`UserChosenExecuteHandlers\StorageOnArrival`; none when "Ask me every time").
pub fn decide(disabled: Option<u32>, choice: Option<&str>) -> Arrival {
    if disabled == Some(1) {
        return Arrival::Nothing;
    }
    match choice {
        Some(c) if c.eq_ignore_ascii_case("MSTakeNoAction") => Arrival::Nothing,
        _ => Arrival::OpenDrive,
    }
}

/// What the user chose for removable drives (`StorageOnArrival`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovableChoice {
    Ask,
    OpenFolder,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoPlayState {
    pub enabled: bool,
    pub removable: RemovableChoice,
}

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers";
const CHOSEN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers\UserChosenExecuteHandlers";

pub fn parse_removable(choice: Option<&str>) -> RemovableChoice {
    match choice.map(str::trim) {
        Some(c) if c.eq_ignore_ascii_case("MSOpenFolder") => RemovableChoice::OpenFolder,
        Some(c) if c.eq_ignore_ascii_case("MSTakeNoAction") => RemovableChoice::Nothing,
        _ => RemovableChoice::Ask,
    }
}

/// Reads the user's AutoPlay state for the settings UI.
pub fn read_state() -> AutoPlayState {
    let disabled = windows_registry::CURRENT_USER
        .open(KEY)
        .ok()
        .and_then(|k| k.get_u32("DisableAutoplay").ok());
    let choice = windows_registry::CURRENT_USER
        .open(CHOSEN_KEY)
        .ok()
        .and_then(|k| k.get_string("StorageOnArrival").ok());
    AutoPlayState {
        enabled: disabled != Some(1),
        removable: parse_removable(choice.as_deref()),
    }
}

/// Enables or disables AutoPlay for the current user.
pub fn write_enabled(enabled: bool) -> Result<(), String> {
    let key = windows_registry::CURRENT_USER.create(KEY).map_err(|e| e.to_string())?;
    key.set_u32("DisableAutoplay", u32::from(!enabled)).map_err(|e| e.to_string())
}

/// Sets the default AutoPlay action for removable drives.
pub fn write_removable(choice: RemovableChoice) -> Result<(), String> {
    let key = windows_registry::CURRENT_USER.create(CHOSEN_KEY).map_err(|e| e.to_string())?;
    match choice {
        RemovableChoice::Ask => {
            // Removing the chosen handler restores "Ask me every time".
            let _ = key.remove_value("StorageOnArrival");
            Ok(())
        }
        RemovableChoice::OpenFolder => key.set_string("StorageOnArrival", "MSOpenFolder").map_err(|e| e.to_string()),
        RemovableChoice::Nothing => key.set_string("StorageOnArrival", "MSTakeNoAction").map_err(|e| e.to_string()),
    }
}

/// Reads the user's AutoPlay setting and decides.
pub fn on_removable_arrival() -> Arrival {
    let disabled = windows_registry::CURRENT_USER.open(KEY).ok().and_then(|k| k.get_u32("DisableAutoplay").ok());
    let choice = windows_registry::CURRENT_USER
        .open(CHOSEN_KEY)
        .ok()
        .and_then(|k| k.get_string("StorageOnArrival").ok());
    decide(disabled, choice.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_autoplay_choice_is_followed() {
        assert_eq!(decide(Some(1), None), Arrival::Nothing, "AutoPlay off");
        assert_eq!(decide(Some(1), Some("MSOpenFolder")), Arrival::Nothing, "off wins over a choice");
        assert_eq!(decide(Some(0), Some("MSTakeNoAction")), Arrival::Nothing);
        assert_eq!(decide(Some(0), Some("mstakenoaction")), Arrival::Nothing);
        assert_eq!(decide(Some(0), Some("MSOpenFolder")), Arrival::OpenDrive);
        assert_eq!(decide(None, None), Arrival::OpenDrive, "ask every time: the drive is opened");
        assert_eq!(decide(Some(0), Some("SomeVendorImport")), Arrival::OpenDrive);
        assert_eq!(parse_removable(None), RemovableChoice::Ask);
        assert_eq!(parse_removable(Some("MSOpenFolder")), RemovableChoice::OpenFolder);
        assert_eq!(parse_removable(Some("msopenfolder")), RemovableChoice::OpenFolder);
        assert_eq!(parse_removable(Some("MSTakeNoAction")), RemovableChoice::Nothing);
        assert_eq!(parse_removable(Some("Other")), RemovableChoice::Ask);
    }
}
