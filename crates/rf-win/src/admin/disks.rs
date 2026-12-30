//! The disks and how each is divided. Read only: nothing here opens a disk to write.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::{GUID, HSTRING};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It holds a volume.
    Data,
    /// What the PC starts from.
    Start,
    Recovery,
    /// Kept by Windows for itself.
    Reserved,
    Other,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub number: u32,
    pub from: u64,
    pub size: u64,
    pub kind: Kind,
    /// Its letter, with what the volume says of itself.
    pub volume: Option<crate::drives::Drive>,
}

#[derive(Clone, Debug)]
pub struct Disk {
    pub number: u32,
    pub model: String,
    pub size: u64,
    pub bus: &'static str,
    pub gpt: bool,
    pub removable: bool,
    /// In the order they lie.
    pub parts: Vec<Part>,
}

struct Opened(HANDLE);

impl Opened {
    /// With no rights over the content: only questions about it.
    fn new(path: &str) -> Option<Self> {
        unsafe { CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Self)
    }

    /// The answer, in room for `bytes`, aligned for any record.
    fn ask<Q>(&self, code: u32, question: Option<&Q>, bytes: usize) -> Option<Vec<u64>> {
        let mut room = vec![0u64; bytes.div_ceil(8)];
        let mut wrote = 0;
        unsafe {
            DeviceIoControl(self.0, code, question.map(|q| q as *const Q as *const _), question.map_or(0, |_| size_of::<Q>() as u32), Some(room.as_mut_ptr() as *mut _), (room.len() * 8) as u32, Some(&mut wrote), None).ok()?;
        }
        Some(room)
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(self.0); }
    }
}

fn kind_of(part: &PARTITION_INFORMATION_EX) -> Kind {
    // SAFETY: the style tells which of the two it is.
    unsafe {
        if part.PartitionStyle == PARTITION_STYLE_GPT { gpt(part.Anonymous.Gpt.PartitionType) } else { mbr(part.Anonymous.Mbr.PartitionType) }
    }
}

fn gpt(id: GUID) -> Kind {
    match id.to_u128() {
        0xebd0a0a2_b9e5_4433_87c0_68b6b72699c7 => Kind::Data,
        0xc12a7328_f81f_11d2_ba4b_00a0c93ec93b => Kind::Start,
        0xde94bba4_06d1_4d40_a16a_bfd50179d6ac => Kind::Recovery,
        0xe3c9e316_0b5c_4db8_817d_f92df00215ae => Kind::Reserved,
        _ => Kind::Other,
    }
}

fn mbr(kind: u8) -> Kind {
    match kind {
        0x01 | 0x04 | 0x06 | 0x07 | 0x0b | 0x0c | 0x0e => Kind::Data,
        0x27 => Kind::Recovery,
        0xef => Kind::Start,
        _ => Kind::Other,
    }
}

#[allow(non_upper_case_globals)] // named by Windows
fn bus(kind: STORAGE_BUS_TYPE) -> &'static str {
    match kind {
        BusTypeNvme => "NVMe",
        BusTypeSata => "SATA",
        BusTypeAta | BusTypeAtapi => "ATA",
        BusTypeUsb => "USB",
        BusTypeSas => "SAS",
        BusTypeScsi | BusTypeiScsi => "SCSI",
        BusTypeRAID | BusTypeSpaces => "RAID",
        BusTypeSd | BusTypeMmc => "SD",
        BusTypeVirtual | BusTypeFileBackedVirtual => "Virtual",
        _ => "",
    }
}

/// Which disk a volume is on and where it starts. A volume over several disks counts for its first.
fn place(letter: &str) -> Option<(u32, i64)> {
    let volume = Opened::new(&format!(r"\\.\{}", letter.trim_end_matches('\\')))?;
    let room = volume.ask::<()>(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, 1024)?;
    let extents = unsafe { &*(room.as_ptr() as *const VOLUME_DISK_EXTENTS) };
    (extents.NumberOfDiskExtents > 0).then(|| (extents.Extents[0].DiskNumber, extents.Extents[0].StartingOffset))
}

fn read_disk(number: u32, volumes: &[((u32, i64), crate::drives::Drive)]) -> Option<Disk> {
    let disk = Opened::new(&format!(r"\\.\PhysicalDrive{number}"))?;
    let geometry = disk.ask::<()>(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, 1024)?;
    let size = unsafe { &*(geometry.as_ptr() as *const DISK_GEOMETRY_EX) }.DiskSize as u64;

    let about = disk.ask(IOCTL_STORAGE_QUERY_PROPERTY, Some(&STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() }), 4096);
    let (mut model, mut kind, mut removable) = (String::new(), "", false);
    if let Some(about) = &about {
        let bytes = unsafe { std::slice::from_raw_parts(about.as_ptr() as *const u8, about.len() * 8) };
        let told = unsafe { &*(about.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
        let text = |at: u32| bytes.get(at as usize..).filter(|_| at > 0).map(|b| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or_default()).trim().to_owned()).unwrap_or_default();
        model = format!("{} {}", text(told.VendorIdOffset), text(told.ProductIdOffset)).trim().to_owned();
        (kind, removable) = (bus(told.BusType), told.RemovableMedia);
    }

    let mut parts = Vec::new();
    let mut is_gpt = false;
    if let Some(layout) = disk.ask::<()>(IOCTL_DISK_GET_DRIVE_LAYOUT_EX, None, 32 * 1024) {
        let told = unsafe { &*(layout.as_ptr() as *const DRIVE_LAYOUT_INFORMATION_EX) };
        is_gpt = told.PartitionStyle == PARTITION_STYLE_GPT.0 as u32;
        // SAFETY: the driver wrote that many after the head, and the room holds more than 200.
        let list = unsafe { std::slice::from_raw_parts(told.PartitionEntry.as_ptr(), (told.PartitionCount as usize).min(200)) };
        parts = list.iter().filter(|p| p.PartitionNumber != 0 && p.PartitionLength > 0).map(|p| Part {
            number: p.PartitionNumber,
            from: p.StartingOffset as u64,
            size: p.PartitionLength as u64,
            kind: kind_of(p),
            volume: volumes.iter().find(|v| v.0 == (number, p.StartingOffset)).map(|v| v.1.clone()),
        }).collect();
        parts.sort_by_key(|p| p.from);
    }
    Some(Disk { number, model, size, bus: kind, gpt: is_gpt, removable, parts })
}

pub fn read() -> Vec<Disk> {
    let volumes: Vec<_> = crate::drives::list_drives().into_iter().filter_map(|d| Some((place(&d.root.to_string_lossy())?, d))).collect();
    // (a number can be free in between, after a disk was taken out)
    (0..32).filter_map(|n| read_disk(n, &volumes)).collect()
}

/// Runs media-aware optimization (`defrag.exe <X>: /O`: TRIM/retrim on SSD/NVMe, optimize on HDD) elevated once via UAC.
pub fn optimize_volume(letter: char) -> crate::admin::Outcome {
    if !letter.is_ascii_alphabetic() {
        return crate::admin::Outcome::Failed;
    }
    let vol = format!("{}:", letter.to_ascii_uppercase());
    crate::admin::elevated_cmd("defrag.exe", &[&vol, "/O"], &[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disk_of_windows_is_read_with_its_volume() {
        let all = read();
        let system = std::env::var("SystemDrive").unwrap();
        let (disk, part) = all.iter().find_map(|d| d.parts.iter().find(|p| p.volume.as_ref().is_some_and(|v| v.root.to_string_lossy().starts_with(&system))).map(|p| (d, p))).expect("Windows is on a disk");
        assert!(part.kind == Kind::Data && part.size <= disk.size && !disk.model.is_empty(), "{disk:?}");
        assert!(disk.parts.windows(2).all(|p| p[0].from + p[0].size <= p[1].from), "they do not overlap");
    }

    #[test]
    fn optimize_rejects_invalid_letter() {
        assert_eq!(optimize_volume('1'), crate::admin::Outcome::Failed);
        assert_eq!(optimize_volume('\\'), crate::admin::Outcome::Failed);
        assert_eq!(optimize_volume(' '), crate::admin::Outcome::Failed);
    }
}
