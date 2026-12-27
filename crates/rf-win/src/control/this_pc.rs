//! What this PC is: its name, Windows, the processor, the memory, the graphics card.

use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_registry::LOCAL_MACHINE;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThisPc {
    pub name: String,
    pub maker: String,
    pub model: String,
    /// "Windows 11 Pro"
    pub edition: String,
    /// "25H2"
    pub version: String,
    /// "26200.1234"
    pub build: String,
    pub processor: String,
    pub threads: usize,
    pub memory: u64,
    pub graphics: Vec<String>,
    /// Seconds since it started.
    pub up: u64,
}

/// Windows 11 still calls itself 10 in the registry.
fn edition(name: &str, build: u32) -> String {
    if build >= crate::osver::WIN11_BUILD { name.replacen("Windows 10", "Windows 11", 1) } else { name.to_owned() }
}

pub fn read() -> ThisPc {
    let text = |key: &str, value: &str| LOCAL_MACHINE.open(key).and_then(|k| k.get_string(value)).map(|t| t.trim().to_owned()).unwrap_or_default();
    const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    const BOARD: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
    let patch = LOCAL_MACHINE.open(WINDOWS).and_then(|k| k.get_u32("UBR")).unwrap_or(0);
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut memory) };
    ThisPc {
        name: std::env::var("COMPUTERNAME").unwrap_or_default(),
        maker: text(BOARD, "SystemManufacturer"),
        model: text(BOARD, "SystemProductName"),
        edition: edition(&text(WINDOWS, "ProductName"), crate::osver::build()),
        version: text(WINDOWS, "DisplayVersion"),
        build: format!("{}.{patch}", crate::osver::build()),
        processor: text(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString"),
        threads: std::thread::available_parallelism().map_or(0, Into::into),
        memory: memory.ullTotalPhys,
        graphics: graphics(),
        up: unsafe { GetTickCount64() } / 1000,
    }
}

fn graphics() -> Vec<String> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    let mut names: Vec<String> = (0..)
        .map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok())
        .filter_map(|a| unsafe { a.GetDesc1() }.ok())
        .filter(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
        .map(|d| String::from_utf16_lossy(&d.Description).trim_end_matches('\0').trim().to_owned())
        .collect();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_is_called_by_its_name() {
        assert_eq!(edition("Windows 10 Pro", 26200), "Windows 11 Pro");
        assert_eq!(edition("Windows 10 Pro", 19045), "Windows 10 Pro");
    }

    #[test]
    fn this_pc_has_memory_and_a_processor() {
        let pc = read();
        assert!(pc.memory > 0 && pc.threads > 0 && !pc.processor.is_empty() && !pc.edition.is_empty());
    }
}
