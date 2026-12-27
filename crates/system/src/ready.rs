//! Programs that open at once the first time too.
//!
//! Windows' protection examines a program it does not know when it is first started, and holds it for that long: 2.4 to 3.8 s for each program
//! of the suite on the PC this was measured on, against less than 0.1 s from the second time on. Asked beforehand, nobody waits for it.
//! Nothing is kept from the protection: it does the same work on the same files, only earlier, and what it refuses stays refused.

use std::path::Path;

/// Has a program examined, without running it. Blocks until it was. Windows takes one at a time: asking for several at once only makes
/// the one that the user opens meanwhile wait behind them.
#[cfg(windows)]
pub fn examine(program: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_SUSPENDED: u32 = 4;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Reading or mapping the file is not enough: the process has to be made. It ends before its first instruction.
    let mut child = std::process::Command::new(program).creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW).spawn()?;
    child.kill()?;
    child.wait().map(drop)
}

/// Only Windows holds a program back.
#[cfg(not(windows))]
pub fn examine(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn a_program_is_examined_and_ends() {
        let dir = std::env::temp_dir().join(format!("suite-ready-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        super::examine(&program).unwrap();
        assert!(super::examine(&dir.join("not there.exe")).is_err());
        // One that still ran could not be removed.
        std::fs::remove_file(&program).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
