//! The printers and what waits in them.

use windows::Win32::Graphics::Printing::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: u32,
    pub document: String,
    pub owner: String,
    pub pages: u32,
    pub printed: u32,
    pub paused: bool,
    /// It stopped and somebody has to look at it.
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printer {
    pub name: String,
    pub driver: String,
    pub place: String,
    pub default: bool,
    pub paused: bool,
    pub offline: bool,
    pub jobs: Vec<Job>,
}

/// Asks for the room, then for the content: `ask(room, needed, count)`.
fn read<T>(mut ask: impl FnMut(Option<&mut [u8]>, *mut u32, *mut u32) -> windows::core::Result<()>, mut each: impl FnMut(&T)) {
    let (mut needed, mut count) = (0, 0);
    let _ = ask(None, &mut needed, &mut count);
    // (one more can come in between: those that no longer fit are for the next reading)
    let mut room = vec![0u64; (needed as usize).div_ceil(8)];
    if needed == 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts_mut(room.as_mut_ptr() as *mut u8, room.len() * 8) };
    if ask(Some(bytes), &mut needed, &mut count).is_ok() {
        // SAFETY: Windows wrote `count` records at the start; their texts lie in the same room.
        unsafe { std::slice::from_raw_parts(room.as_ptr() as *const T, count as usize) }.iter().for_each(&mut each);
    }
}

fn text(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() }
}

fn opened<R>(name: &str, work: impl FnOnce(PRINTER_HANDLE) -> R) -> Result<R, String> {
    unsafe {
        let mut printer = PRINTER_HANDLE::default();
        OpenPrinterW(&HSTRING::from(name), &mut printer, None).map_err(|e| e.message())?;
        let done = work(printer);
        let _ = ClosePrinter(printer);
        Ok(done)
    }
}

fn jobs(name: &str) -> Vec<Job> {
    let mut all = Vec::new();
    let _ = opened(name, |printer| {
        read(|room, needed, count| unsafe { EnumJobsW(printer, 0, 200, 1, room, needed, count) }, |j: &JOB_INFO_1W| {
            all.push(Job {
                id: j.JobId,
                document: text(j.pDocument),
                owner: text(j.pUserName),
                pages: j.TotalPages,
                printed: j.PagesPrinted,
                paused: j.Status & JOB_STATUS_PAUSED != 0,
                failed: j.Status & (JOB_STATUS_ERROR | JOB_STATUS_PAPEROUT | JOB_STATUS_BLOCKED_DEVQ | JOB_STATUS_USER_INTERVENTION) != 0,
            });
        });
    });
    all
}

fn default() -> String {
    let mut name = [0u16; 512];
    let mut len = name.len() as u32;
    unsafe { GetDefaultPrinterW(Some(PWSTR(name.as_mut_ptr())), &mut len) }.as_bool().then(|| crate::wide::from_wide(&name)).unwrap_or_default()
}

/// The default one first.
pub fn list() -> Vec<Printer> {
    let default = default();
    let mut all = Vec::new();
    read(|room, needed, count| unsafe { EnumPrintersW(PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS, PCWSTR::null(), 2, room, needed, count) }, |p: &PRINTER_INFO_2W| {
        let name = text(p.pPrinterName);
        all.push(Printer {
            default: name == default,
            driver: text(p.pDriverName),
            place: text(p.pLocation),
            paused: p.Status & PRINTER_STATUS_PAUSED != 0,
            offline: p.Status & PRINTER_STATUS_OFFLINE != 0 || p.Attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0,
            jobs: if p.cJobs > 0 { jobs(&name) } else { Vec::new() },
            name,
        });
    });
    all.sort_by_key(|p| (!p.default, p.name.to_lowercase()));
    all
}

pub fn set_default(name: &str) -> Result<(), String> {
    unsafe { SetDefaultPrinterW(&HSTRING::from(name)) }.ok().map_err(|e| e.message())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Pause,
    Resume,
    Cancel,
}

pub fn tell(printer: &str, job: u32, order: Order) -> Result<(), String> {
    let order = match order {
        Order::Pause => JOB_CONTROL_PAUSE,
        Order::Resume => JOB_CONTROL_RESUME,
        Order::Cancel => JOB_CONTROL_DELETE,
    };
    opened(printer, |p| unsafe { SetJobW(p, job, 0, None, order) }.ok().map_err(|e| e.message()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_one_printer_is_the_default() {
        let all = list();
        assert!(all.iter().filter(|p| p.default).count() <= 1 && all.iter().all(|p| !p.name.is_empty()), "{all:?}");
        assert!(tell("no printer has this name", 1, Order::Cancel).is_err());
    }
}
