//! The whole machine: processor, memory, disks, network and graphics card.

use std::collections::HashMap;
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::{HSTRING, PCWSTR, w};

/// What a disk did, 0 to 1 of the time and bytes a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Disk {
    pub number: u32,
    pub active: f32,
    pub read: f64,
    pub written: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// 0 to 1, of the whole and of each processor.
    pub processor: f32,
    pub processors: Vec<f32>,
    pub memory_used: u64,
    pub memory: u64,
    pub disks: Vec<Disk>,
    /// Bytes a second over the network cards.
    pub received: f64,
    pub sent: f64,
    /// The busiest engine of the graphics card, 0 to 1; `None` where Windows does not count it.
    pub graphics: Option<f32>,
    /// The graphics card by process.
    pub graphics_by: HashMap<u32, f32>,
}

/// `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION`. The kernel's time has the idle time in it.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Processor {
    idle: i64,
    kernel: i64,
    user: i64,
    _rest: [i64; 2],
    _interrupts: u64,
}

const PROCESSORS: u32 = 8;

fn processors() -> Vec<Processor> {
    let room = super::processes::ask(PROCESSORS);
    let count = room.len() * 8 / size_of::<Processor>();
    // SAFETY: the kernel wrote that many records from the start.
    (0..count).map(|i| unsafe { room.as_ptr().cast::<Processor>().add(i).read() }).collect()
}

fn busy(before: &Processor, now: &Processor) -> f32 {
    let whole = (now.kernel - before.kernel) + (now.user - before.user);
    if whole <= 0 { 0. } else { (1. - (now.idle - before.idle) as f32 / whole as f32).clamp(0., 1.) }
}

fn disk(number: u32) -> Option<DISK_PERFORMANCE> {
    unsafe {
        // (no rights are asked for: the counters are for everybody)
        let disk = CreateFileW(&HSTRING::from(format!(r"\\.\PhysicalDrive{number}")), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let mut told = DISK_PERFORMANCE::default();
        let mut wrote = 0;
        let ok = DeviceIoControl(disk, IOCTL_DISK_PERFORMANCE, None, 0, Some(&mut told as *mut _ as *mut _), size_of::<DISK_PERFORMANCE>() as u32, Some(&mut wrote), None);
        let _ = CloseHandle(disk);
        ok.ok().map(|_| told)
    }
}

/// Received and sent in all, over the cards that are in the machine. What goes through a VPN goes through one of them too.
fn network() -> (u64, u64) {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table) != ERROR_SUCCESS || table.is_null() {
            return (0, 0);
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        // Bit 0 is a real card, bit 1 is a filter that counts again what its card did.
        let total = rows.iter().filter(|r| r.OperStatus == IfOperStatusUp && r.InterfaceAndOperStatusFlags._bitfield & 0b11 == 0b01).fold((0, 0), |t, r| (t.0 + r.InOctets, t.1 + r.OutOctets));
        FreeMibTable(table as *const _);
        total
    }
}

/// The counters of the graphics card's engines, one for each process that uses each.
struct Graphics {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
}

// The query belongs to whoever holds it, on any thread.
unsafe impl Send for Graphics {}

impl Graphics {
    fn open() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            // Closed on the way out, whatever comes.
            let mut this = Self { query, engines: PDH_HCOUNTER::default() };
            if PdhAddEnglishCounterW(query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut this.engines) != 0 {
                return None;
            }
            PdhCollectQueryData(query);
            Some(this)
        }
    }

    fn read(&self) -> Vec<(String, f64)> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return Vec::new();
            }
            let (mut bytes, mut count) = (0, 0);
            if PdhGetFormattedCounterArrayW(self.engines, PDH_FMT_DOUBLE, &mut bytes, &mut count, None) != PDH_MORE_DATA {
                return Vec::new();
            }
            let mut room = vec![0u64; (bytes as usize).div_ceil(8)];
            let items = room.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(self.engines, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(items)) != 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(items, count as usize).iter().filter(|i| i.FmtValue.CStatus == 0).filter_map(|i| Some((i.szName.to_string().ok()?, i.FmtValue.Anonymous.doubleValue))).collect()
        }
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// `pid_1234_luid_0x0_0x1_phys_0_eng_3_engtype_VideoDecode`: the process, and the engine as the rest of the name.
fn engine_of(name: &str) -> Option<(u32, &str)> {
    let (pid, engine) = name.strip_prefix("pid_")?.split_once('_')?;
    Some((pid.parse().ok()?, engine))
}

/// The busiest engine in all, and the busiest of each process, 0 to 1.
fn engines(read: &[(String, f64)]) -> (f32, HashMap<u32, f32>) {
    let (mut whole, mut by) = (HashMap::<&str, f64>::new(), HashMap::<u32, f32>::new());
    for (pid, engine, v) in read.iter().filter_map(|(name, v)| engine_of(name).map(|(p, e)| (p, e, *v))) {
        *whole.entry(engine).or_default() += v;
        let most = by.entry(pid).or_default();
        *most = most.max((v / 100.).clamp(0., 1.) as f32);
    }
    by.retain(|_, v| *v > 0.);
    ((whole.into_values().fold(0., f64::max) / 100.).clamp(0., 1.) as f32, by)
}

/// Remembers the last reading, so that the next one can tell what happened since.
pub struct Meter {
    at: Instant,
    processors: Vec<Processor>,
    disks: Vec<Option<DISK_PERFORMANCE>>,
    network: (u64, u64),
    graphics: Option<Graphics>,
}

/// More physical disks than this are not looked for.
const DISKS: u32 = 8;

impl Meter {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self { at: Instant::now(), processors: processors(), disks: (0..DISKS).map(disk).collect(), network: network(), graphics: Graphics::open() }
    }

    pub fn read(&mut self) -> Reading {
        let seconds = self.at.elapsed().as_secs_f64().max(0.001);
        self.at = Instant::now();

        let now = processors();
        let each: Vec<f32> = self.processors.iter().zip(&now).map(|(a, b)| busy(a, b)).collect();
        self.processors = now;

        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let _ = unsafe { GlobalMemoryStatusEx(&mut memory) };

        let now: Vec<_> = (0..DISKS).map(disk).collect();
        let disks = self.disks.iter().zip(&now).enumerate().filter_map(|(number, (a, b))| {
            let (a, b) = (a.as_ref()?, b.as_ref()?);
            let time = (b.QueryTime - a.QueryTime) as f32;
            Some(Disk {
                number: number as u32,
                active: if time > 0. { (1. - (b.IdleTime - a.IdleTime) as f32 / time).clamp(0., 1.) } else { 0. },
                read: (b.BytesRead - a.BytesRead).max(0) as f64 / seconds,
                written: (b.BytesWritten - a.BytesWritten).max(0) as f64 / seconds,
            })
        }).collect();
        self.disks = now;

        let now = network();
        let (received, sent) = (now.0.saturating_sub(self.network.0) as f64 / seconds, now.1.saturating_sub(self.network.1) as f64 / seconds);
        self.network = now;

        let graphics = self.graphics.as_ref().map(|g| engines(&g.read()));
        Reading {
            processor: if each.is_empty() { 0. } else { each.iter().sum::<f32>() / each.len() as f32 },
            processors: each,
            memory_used: memory.ullTotalPhys - memory.ullAvailPhys,
            memory: memory.ullTotalPhys,
            disks,
            received,
            sent,
            graphics: graphics.as_ref().map(|g| g.0),
            graphics_by: graphics.map(|g| g.1).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_add_up_over_the_processes() {
        let read = |n: &str, v| (n.to_owned(), v);
        let (whole, by) = engines(&[
            read("pid_10_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 30.), read("pid_20_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 25.),
            read("pid_10_luid_0x0_0x1_phys_0_eng_4_engtype_VideoDecode", 40.), read("pid_30_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 0.), read("other", 90.),
        ]);
        assert!((whole - 0.55).abs() < 1e-6);
        assert_eq!((by.len(), by[&10], by[&20]), (2, 0.4, 0.25));
    }

    #[test]
    fn a_reading_of_this_machine_is_in_its_range() {
        let mut meter = Meter::new();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let r = meter.read();
        assert_eq!(r.processors.len(), processors().len());
        assert!(!r.processors.is_empty() && (0. ..=1.).contains(&r.processor), "{r:?}");
        assert!(r.memory_used > 0 && r.memory_used < r.memory);
        assert!(r.disks.iter().all(|d| (0. ..=1.).contains(&d.active)));
    }
}
