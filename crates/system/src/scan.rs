//! A file looked at by the antivirus of the system, when the user asks for it.

use std::path::Path;

/// What the antivirus said of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    /// It found a threat. Nothing was done to the file: the antivirus itself acts by its own settings.
    Threat,
}

/// Microsoft Defender's own program, where Windows has it.
#[cfg(windows)]
fn defender() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("ProgramFiles").map(std::path::PathBuf::from)?;
    let path = base.join("Windows Defender").join("MpCmdRun.exe");
    path.is_file().then_some(path)
}

/// Whether there is an antivirus to ask.
pub fn offered() -> bool {
    #[cfg(windows)]
    return defender().is_some();
    #[cfg(not(windows))]
    return false;
}

/// How the program of Defender ends: 0 found nothing, 2 found something.
pub fn verdict(code: Option<i32>) -> Result<Verdict, String> {
    match code {
        Some(0) => Ok(Verdict::Clean),
        Some(2) => Ok(Verdict::Threat),
        Some(c) => Err(format!("the scan ended with {c}")),
        None => Err("the scan was stopped".into()),
    }
}

/// Looks at one file. Blocks for as long as the scan takes: never on the thread of a window.
pub fn file(path: &Path) -> Result<Verdict, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let program = defender().ok_or("Microsoft Defender is not on this PC")?;
        let ended = std::process::Command::new(program)
            .args(["-Scan", "-ScanType", "3", "-DisableRemediation", "-File"])
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        verdict(ended.code())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("no antivirus is known on this system".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_scan_is_read() {
        assert_eq!(verdict(Some(0)), Ok(Verdict::Clean));
        assert_eq!(verdict(Some(2)), Ok(Verdict::Threat));
        assert!(verdict(Some(1)).is_err() && verdict(None).is_err());
    }
}
