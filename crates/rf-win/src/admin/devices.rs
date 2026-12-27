//! The hardware, by kind, and what is wrong with it.

use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::{GUID, PCWSTR};

use crate::wide::from_wide;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// In the language of Windows: "Display adapters".
    pub kind: String,
    pub maker: String,
    pub driver: String,
    /// Windows' number for what is wrong, 0 for nothing.
    pub problem: u32,
    /// The user turned it off.
    pub off: bool,
    /// Windows lets it be turned off.
    pub stops: bool,
}

fn property(set: HDEVINFO, device: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let (mut kind, mut room, mut needed) = (DEVPROPTYPE::default(), vec![0u8; 1024], 0);
    for _ in 0..2 {
        match unsafe { SetupDiGetDevicePropertyW(set, device, key, &mut kind, Some(&mut room), Some(&mut needed), 0) } {
            Ok(()) => {
                room.truncate(needed as usize);
                return Some(room);
            }
            Err(_) if needed as usize > room.len() => room.resize(needed as usize, 0),
            Err(_) => return None,
        }
    }
    None
}

fn text(set: HDEVINFO, device: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> String {
    let bytes = property(set, device, key).unwrap_or_default();
    from_wide(&bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>())
}

fn kind(class: &GUID) -> String {
    let mut name = [0u16; 256];
    unsafe { SetupDiGetClassDescriptionW(class, &mut name, None) }.map(|()| from_wide(&name)).unwrap_or_default()
}

/// Those with a problem first, then by kind and name, those of no kind last. Only what is there now.
pub fn read() -> Vec<Device> {
    let mut all = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_ALLCLASSES | DIGCF_PRESENT) else { return all };
        for i in 0.. {
            let mut device = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut device).is_err() {
                break;
            }
            let mut id = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(set, &device, Some(&mut id), None).is_err() {
                continue;
            }
            let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS::default(), CM_PROB::default());
            let known = CM_Get_DevNode_Status(&mut status, &mut problem, device.DevInst, 0) == CR_SUCCESS;
            let problem = if known && status.0 & DN_HAS_PROBLEM.0 != 0 { problem.0 } else { 0 };
            all.push(Device {
                id: from_wide(&id),
                name: text(set, &device, &DEVPKEY_NAME),
                kind: kind(&device.ClassGuid),
                maker: text(set, &device, &DEVPKEY_Device_Manufacturer),
                driver: text(set, &device, &DEVPKEY_Device_DriverVersion),
                off: problem == CM_PROB_DISABLED.0,
                problem,
                stops: known && status.0 & DN_DISABLEABLE.0 != 0,
            });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    all.retain(|d| !d.id.starts_with("HTREE\\"));
    all.sort_by_cached_key(|d| (d.problem == 0, d.kind.is_empty(), d.kind.to_lowercase(), d.name.to_lowercase()));
    all
}

/// Asks for an administrator.
pub fn switch(id: &str, on: bool) -> super::Outcome {
    super::elevated("pnputil.exe", if on { "/enable-device" } else { "/disable-device" }, id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_machine_has_devices_with_a_kind() {
        let all = super::read();
        assert!(all.len() > 20 && all.iter().all(|d| !d.id.is_empty()));
        assert!(all.iter().filter(|d| !d.kind.is_empty() && !d.name.is_empty()).count() > all.len() / 2);
    }
}
