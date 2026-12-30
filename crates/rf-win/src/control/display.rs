//! The monitors: their resolution, refresh rate and scale.
//!
//! A new resolution is tried first and kept only when the user says so ([`try_mode`], then [`keep`] or [`put_back`]): on a monitor
//! that cannot show it there is nothing to click on. What is tried is not written down, so signing out ends it too.
//!
//! The scale goes through two requests of `DisplayConfigGetDeviceInfo` that Microsoft never published, the ones its own Settings
//! uses. Should they go, [`Monitor::scale`] is `None` and the rest works.

use std::ffi::c_void;

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_SUCCESS, LUID};
use windows::Win32::Graphics::Gdi::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub hertz: u32,
}

/// The scales a monitor takes, in percent, with the one in use and the one Windows recommends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scale {
    pub choices: Vec<u32>,
    pub now: usize,
    pub recommended: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// `\\.\DISPLAY1`
    pub device: String,
    pub name: String,
    pub primary: bool,
    pub mode: Mode,
    /// Largest first, each once.
    pub modes: Vec<Mode>,
    pub scale: Option<Scale>,
}

impl Monitor {
    /// Width and height of its modes, largest first.
    pub fn sizes(&self) -> Vec<(u32, u32)> {
        let mut sizes: Vec<_> = self.modes.iter().map(|m| (m.width, m.height)).collect();
        sizes.dedup();
        sizes
    }

    /// The refresh rates at a size, fastest first.
    pub fn rates(&self, (width, height): (u32, u32)) -> Vec<u32> {
        self.modes.iter().filter(|m| (m.width, m.height) == (width, height)).map(|m| m.hertz).collect()
    }

    /// The mode for another size: the same refresh rate if it has it, else its fastest.
    pub fn at_size(&self, size: (u32, u32)) -> Option<Mode> {
        let rates = self.rates(size);
        let hertz = rates.iter().copied().find(|r| *r == self.mode.hertz).or(rates.first().copied())?;
        Some(Mode { width: size.0, height: size.1, hertz })
    }
}

/// The percentages Windows offers, in the order its requests count in.
const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

/// The requests count from the recommended scale: `least` and `most` are how far it goes down and up, `now` where it stands.
fn scale_of(least: i32, now: i32, most: i32) -> Option<Scale> {
    let recommended = usize::try_from(least.checked_neg()?).ok()?;
    let last = usize::try_from(recommended as i32 + most).ok()?;
    // (a scale typed by hand stands outside of the range)
    let now = usize::try_from(recommended as i32 + now).ok()?;
    let choices = SCALES.get(..=last)?.to_vec();
    (recommended <= last && now <= last).then_some(Scale { choices, now, recommended })
}

const GET_SCALE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(-3);
const SET_SCALE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(-4);

#[repr(C)]
struct GetScale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    least: i32,
    now: i32,
    most: i32,
}

#[repr(C)]
struct SetScale {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    to: i32,
}

fn header<T>(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size_of::<T>() as u32, adapterId: adapter, id }
}

fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The active outputs: the GDI name of each source, the monitor's own name, and what the requests about it are addressed to.
fn outputs() -> Vec<(String, String, LUID, u32)> {
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, path.as_mut_ptr(), &mut modes, mode.as_mut_ptr(), None) != ERROR_SUCCESS {
            return Vec::new();
        }
        path.truncate(paths as usize);
        path.iter()
            .filter_map(|p| {
                let (adapter, id) = (p.sourceInfo.adapterId, p.sourceInfo.id);
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, adapter, id), ..Default::default() };
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                    return None;
                }
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, p.targetInfo.adapterId, p.targetInfo.id),
                    ..Default::default()
                };
                let named = DisplayConfigGetDeviceInfo(&mut target.header) == 0;
                Some((text(&source.viewGdiDeviceName), if named { text(&target.monitorFriendlyDeviceName) } else { String::new() }, adapter, id))
            })
            .collect()
    }
}

fn mode_at(device: &[u16], at: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR(device.as_ptr()), at, &mut mode) }.as_bool().then_some(mode)
}

fn plain(m: &DEVMODEW) -> Mode {
    Mode { width: m.dmPelsWidth, height: m.dmPelsHeight, hertz: m.dmDisplayFrequency }
}

/// The primary one first.
pub fn monitors() -> Vec<Monitor> {
    let outputs = outputs();
    let mut all = Vec::new();
    for i in 0.. {
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0) }.as_bool() {
            break;
        }
        if !d.StateFlags.contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) {
            continue;
        }
        let device = text(&d.DeviceName);
        let address = wide(&device);
        let Some(now) = mode_at(&address, ENUM_CURRENT_SETTINGS) else { continue };
        let mut modes: Vec<Mode> = (0..)
            .map_while(|n| mode_at(&address, ENUM_DISPLAY_SETTINGS_MODE(n)))
            .filter(|m| m.dmBitsPerPel == now.dmBitsPerPel)
            .map(|m| plain(&m))
            .filter(|m| m.height >= 600)
            .collect();
        modes.push(plain(&now));
        modes.sort_by(|a, b| b.cmp(a));
        modes.dedup();
        let output = outputs.iter().find(|o| o.0 == device);
        let scale = output.and_then(|(.., adapter, id)| {
            let mut ask = GetScale { header: header::<GetScale>(GET_SCALE, *adapter, *id), least: 0, now: 0, most: 0 };
            (unsafe { DisplayConfigGetDeviceInfo(&mut ask.header) } == 0).then(|| scale_of(ask.least, ask.now, ask.most)).flatten()
        });
        all.push(Monitor {
            name: output.map(|o| o.1.clone()).unwrap_or_default(),
            primary: d.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE),
            mode: plain(&now),
            device,
            modes,
            scale,
        });
    }
    all.sort_by_key(|m| !m.primary);
    all
}

fn change(device: &str, mode: Mode, how: CDS_TYPE) -> Result<(), String> {
    let address = wide(device);
    let mut to = mode_at(&address, ENUM_CURRENT_SETTINGS).ok_or("the monitor is gone")?;
    (to.dmPelsWidth, to.dmPelsHeight, to.dmDisplayFrequency) = (mode.width, mode.height, mode.hertz);
    to.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    let ask = || unsafe { ChangeDisplaySettingsExW(PCWSTR(address.as_ptr()), Some(&to), None, how, None) };
    let mut answer = ask();
    // Windows fails any mode while it still settles from the last change, such as another scale.
    for _ in 0..6 {
        if answer != DISP_CHANGE_FAILED {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        answer = ask();
    }
    match answer {
        DISP_CHANGE_SUCCESSFUL => Ok(()),
        why => Err(format!("the monitor refused the mode ({})", why.0)),
    }
}

/// Shows the mode without writing it down. [`keep`] or [`put_back`] has to follow.
pub fn try_mode(device: &str, mode: Mode) -> Result<(), String> {
    change(device, mode, CDS_TEST)?;
    change(device, mode, CDS_TYPE(0))
}

/// The mode that was tried is the monitor's from now on.
pub fn keep(device: &str, mode: Mode) -> Result<(), String> {
    change(device, mode, CDS_UPDATEREGISTRY)
}

/// Back to the mode that is written down.
pub fn put_back(device: &str) {
    let address = wide(device);
    unsafe { ChangeDisplaySettingsExW(PCWSTR(address.as_ptr()), None, None, CDS_TYPE(0), None::<*const c_void>) };
}

/// `to` is a place in [`Scale::choices`].
pub fn set_scale(device: &str, to: usize) -> Result<(), String> {
    let scale = monitors().into_iter().find(|m| m.device == device).and_then(|m| m.scale).filter(|s| to < s.choices.len()).ok_or("this monitor does not take a scale")?;
    let (.., adapter, id) = outputs().into_iter().find(|o| o.0 == device).ok_or("the monitor is gone")?;
    let ask = SetScale { header: header::<SetScale>(SET_SCALE, adapter, id), to: to as i32 - scale.recommended as i32 };
    match unsafe { DisplayConfigSetDeviceInfo(&ask.header) } {
        0 => Ok(()),
        code => Err(format!("the scale was refused ({code})")),
    }
}

/// Lists installed ICC/ICM color profile filenames from Windows' color directory, sorted.
pub fn installed_color_profiles() -> Vec<String> {
    let dir = std::env::var_os("WINDIR")
        .or_else(|| std::env::var_os("SystemRoot"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
        .join(r"System32\spool\drivers\color");
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            (lower.ends_with(".icc") || lower.ends_with(".icm")).then_some(name)
        })
        .collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
}

/// Projection mode for `Win+P` / [`set_topology`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    Internal,
    Clone,
    Extend,
    External,
}

/// Applies a display projection topology (`SetDisplayConfig`).
pub fn set_topology(mode: Topology) -> Result<(), String> {
    use windows::Win32::Devices::Display::{
        SDC_APPLY, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_EXTERNAL,
        SDC_TOPOLOGY_INTERNAL, SetDisplayConfig,
    };
    let flag = match mode {
        Topology::Internal => SDC_TOPOLOGY_INTERNAL,
        Topology::Clone => SDC_TOPOLOGY_CLONE,
        Topology::Extend => SDC_TOPOLOGY_EXTEND,
        Topology::External => SDC_TOPOLOGY_EXTERNAL,
    };
    // SAFETY: topology-only call passes no path or mode arrays.
    let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | flag) };
    if code == 0 { Ok(()) } else { Err(format!("SetDisplayConfig failed ({code})")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_counts_from_the_recommended_one() {
        let s = scale_of(-2, 1, 3).unwrap();
        assert_eq!((s.choices, s.now, s.recommended), (vec![100, 125, 150, 175, 200, 225], 3, 2));
        assert_eq!(scale_of(0, 0, 0).unwrap().choices, [100]);
        // Out of the range, or more than Windows has: nothing is offered.
        assert_eq!((scale_of(-1, -2, 1), scale_of(0, 0, 12), scale_of(1, 0, 1)), (None, None, None));
    }

    #[test]
    fn another_size_keeps_the_refresh_rate_when_it_can() {
        let m = |width, height, hertz| Mode { width, height, hertz };
        let monitor = Monitor {
            device: String::new(), name: String::new(), primary: true, mode: m(2560, 1440, 144),
            modes: vec![m(2560, 1440, 144), m(2560, 1440, 60), m(1920, 1080, 165), m(1920, 1080, 144), m(1280, 720, 60)], scale: None,
        };
        assert_eq!(monitor.sizes(), [(2560, 1440), (1920, 1080), (1280, 720)]);
        assert_eq!(monitor.rates((2560, 1440)), [144, 60]);
        assert_eq!(monitor.at_size((1920, 1080)), Some(m(1920, 1080, 144)));
        assert_eq!(monitor.at_size((1280, 720)), Some(m(1280, 720, 60)));
        assert_eq!(monitor.at_size((1, 1)), None);
    }

    #[test]
    fn reads_the_monitors_of_this_machine() {
        // A session without a screen has none: what is there must hold together.
        for m in monitors() {
            assert!(m.modes.contains(&m.mode) && !m.device.is_empty(), "{m:?}");
            assert!(m.scale.is_none_or(|s| s.now < s.choices.len() && s.recommended < s.choices.len()));
        }
    }

    #[test]
    fn color_profiles_can_be_listed() {
        let profiles = installed_color_profiles();
        for p in &profiles {
            let lower = p.to_ascii_lowercase();
            assert!(lower.ends_with(".icc") || lower.ends_with(".icm"), "{p}");
        }
    }
}
