//! What Windows runs at set times.

use windows::Win32::Foundation::{E_ACCESSDENIED, SYSTEMTIME, VARIANT_BOOL};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::{VARIANT, VariantTimeToSystemTime};
use windows::core::{BSTR, Result};

use super::Outcome;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    /// "\Microsoft\Windows\Defrag\ScheduledDefrag"
    pub path: String,
    pub name: String,
    pub about: String,
    pub on: bool,
    pub running: bool,
    /// Year, month, day, hour, minute, here. `None`: never.
    pub last: Option<[u16; 5]>,
    pub next: Option<[u16; 5]>,
    /// The last run ended well, or it never ran.
    pub fine: bool,
}

fn service() -> Result<ITaskService> {
    crate::shell::ensure_com();
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&VARIANT::default(), &VARIANT::default(), &VARIANT::default(), &VARIANT::default())?;
        Ok(service)
    }
}

/// Task Scheduler's "never" is a day in 1899 or 1999.
fn moment(date: f64) -> Option<[u16; 5]> {
    let mut t = SYSTEMTIME::default();
    let ok = date > 1. && unsafe { VariantTimeToSystemTime(date, &mut t) } != 0;
    (ok && t.wYear > 2000).then_some([t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute])
}

/// What it ends with when nothing is wrong: done, it runs, it has not run yet, it was ended by the user, it is ready.
fn is_fine(result: i32) -> bool {
    matches!(result, 0 | 0x41300..=0x41303 | 0x41306)
}

fn walk(folder: &ITaskFolder, all: &mut Vec<Task>) -> Result<()> {
    unsafe {
        let tasks = folder.GetTasks(0)?;
        for i in 1..=tasks.Count()? {
            let task = tasks.get_Item(&VARIANT::from(i))?;
            let about = task.Definition().and_then(|d| d.RegistrationInfo()).and_then(|r| {
                let mut text = BSTR::new();
                r.Description(&mut text).map(|()| text.to_string())
            }).unwrap_or_default();
            all.push(Task {
                path: task.Path()?.to_string(),
                name: task.Name()?.to_string(),
                // (a text kept in a file of the program is told as "$(@%SystemRoot%…)")
                about: if about.starts_with("$(@") { String::new() } else { about },
                on: task.Enabled()?.as_bool(),
                running: task.State()? == TASK_STATE_RUNNING,
                last: moment(task.LastRunTime().unwrap_or(0.)),
                next: moment(task.NextRunTime().unwrap_or(0.)),
                fine: is_fine(task.LastTaskResult().unwrap_or(0)),
            });
        }
        let folders = folder.GetFolders(0)?;
        for i in 1..=folders.Count()? {
            // (a folder of an administrator is left out)
            let _ = walk(&folders.get_Item(&VARIANT::from(i))?, all);
        }
    }
    Ok(())
}

/// Those outside Windows' own folder first, then by path.
pub fn read() -> std::result::Result<Vec<Task>, String> {
    let mut all = Vec::new();
    unsafe { service().and_then(|s| s.GetFolder(&BSTR::from("\\"))) }.and_then(|root| walk(&root, &mut all)).map_err(|e| e.message())?;
    all.sort_by_cached_key(|t| (t.path.starts_with(r"\Microsoft\"), t.path.to_lowercase()));
    Ok(all)
}

fn with(path: &str, work: impl FnOnce(IRegisteredTask) -> Result<()>) -> Result<()> {
    unsafe { work(service()?.GetFolder(&BSTR::from("\\"))?.GetTask(&BSTR::from(path))?) }
}

/// A task of the user's is switched at once. Another one asks for an administrator.
pub fn switch(path: &str, on: bool) -> Outcome {
    match with(path, |t| unsafe { t.SetEnabled(VARIANT_BOOL::from(on)) }) {
        Ok(()) => Outcome::Done,
        Err(e) if e.code() == E_ACCESSDENIED => super::elevated("schtasks.exe", if on { "/Change /ENABLE /TN" } else { "/Change /DISABLE /TN" }, path),
        Err(_) => Outcome::Failed,
    }
}

pub fn run(path: &str) -> Outcome {
    match with(path, |t| unsafe { t.Run(&VARIANT::default()) }.map(|_| ())) {
        Ok(()) => Outcome::Done,
        Err(e) if e.code() == E_ACCESSDENIED => super::elevated("schtasks.exe", "/Run /TN", path),
        Err(_) => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_that_stands_for_never_is_never() {
        assert_eq!((moment(0.), moment(36494.)), (None, None));
        assert_eq!(moment(46053.5), Some([2026, 1, 31, 12, 0]));
        assert!(is_fine(0) && is_fine(0x41303) && !is_fine(1));
    }

    #[test]
    fn windows_has_tasks_of_its_own() {
        let all = read().unwrap();
        assert!(all.len() > 20 && all.iter().all(|t| t.path.starts_with('\\') && !t.name.is_empty()));
    }
}
