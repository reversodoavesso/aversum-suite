//! The programs that can be uninstalled: those Windows lists from the registry, and the packaged ones.

use std::path::Path;

use windows::Management::Deployment::PackageManager;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// The uninstaller the program registered, as a command line.
    Command(String),
    /// A package, by its full name.
    Package(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Where it is kept: the same program keeps it from one reading to the next.
    pub id: String,
    pub name: String,
    pub maker: String,
    pub version: String,
    /// Bytes, when it says so.
    pub size: u64,
    /// `yyyymmdd`, when it says so.
    pub installed: String,
    pub way: Way,
}

const PLACES: [(&str, bool, &str); 3] = [
    ("machine", true, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ("machine32", true, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    ("user", false, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
];

/// What Windows' own list leaves out is left out: parts of Windows, updates and parts of another program.
fn entry(place: &str, name: &str, key: &Key) -> Option<Program> {
    let text = |v: &str| key.get_string(v).map(|t| t.trim_matches(['\0', ' ']).to_owned()).unwrap_or_default();
    let title = text("DisplayName");
    let command = text("UninstallString");
    let hidden = key.get_u32("SystemComponent").unwrap_or(0) != 0 || !text("ParentKeyName").is_empty() || !text("ReleaseType").is_empty();
    if title.is_empty() || command.is_empty() || hidden {
        return None;
    }
    let installer = key.get_u32("WindowsInstaller").unwrap_or(0) != 0;
    Some(Program {
        id: format!("{place}/{name}"),
        name: title,
        maker: text("Publisher"),
        version: text("DisplayVersion"),
        size: u64::from(key.get_u32("EstimatedSize").unwrap_or(0)) * 1024,
        installed: text("InstallDate"),
        way: Way::Command(if installer && name.starts_with('{') { format!("msiexec.exe /X{name}") } else { command }),
    })
}

fn packages() -> windows::core::Result<Vec<Program>> {
    use windows::ApplicationModel::PackageSignatureKind;
    crate::shell::ensure_com();
    let mut all = Vec::new();
    // (empty: whoever runs this)
    for p in PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())? {
        if p.IsFramework().unwrap_or(true) || p.IsResourcePackage().unwrap_or(false) || p.SignatureKind().is_ok_and(|k| k == PackageSignatureKind::System) {
            continue;
        }
        let Ok(id) = p.Id() else { continue };
        let name = p.DisplayName().map(|n| n.to_string_lossy()).unwrap_or_default();
        // (one whose name cannot be read has nothing to show itself by)
        if name.trim().is_empty() || name.starts_with("ms-resource:") {
            continue;
        }
        let version = id.Version().map(|v| format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision)).unwrap_or_default();
        let full = id.FullName()?.to_string_lossy();
        all.push(Program {
            id: format!("package/{}", id.FamilyName()?.to_string_lossy()), name, maker: p.PublisherDisplayName().map(|n| n.to_string_lossy()).unwrap_or_default(), version,
            size: 0, installed: String::new(), way: Way::Package(full),
        });
    }
    Ok(all)
}

/// By name.
pub fn list() -> Vec<Program> {
    let mut all: Vec<Program> = Vec::new();
    for (place, machine, path) in PLACES {
        let Ok(root) = (if machine { LOCAL_MACHINE } else { CURRENT_USER }).open(path) else { continue };
        let Ok(names) = root.keys() else { continue };
        all.extend(names.filter_map(|name| entry(place, &name, &root.open(&name).ok()?)));
    }
    match packages() {
        Ok(more) => all.extend(more),
        Err(e) => eprintln!("the packages were not listed: {e}"),
    }
    all.sort_by_key(|p| (p.name.to_lowercase(), p.version.clone()));
    all.dedup_by(|a, b| a.name == b.name && a.version == b.version && a.way == b.way);
    all
}

/// A package of this user, by the names Windows has for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packaged {
    /// `Microsoft.WindowsCalculator`
    pub name: String,
    /// The name and its maker: what stays the same in every version.
    pub family: String,
    pub full: String,
}

/// Which of the packages called `names` this user has and may take away.
pub fn packaged(names: &[&str]) -> Result<Vec<Packaged>, String> {
    crate::shell::ensure_com();
    let all = PackageManager::new().and_then(|m| m.FindPackagesByUserSecurityId(&HSTRING::new())).map_err(|e| e.message())?;
    let mut found = Vec::new();
    for p in all {
        let Ok(id) = p.Id() else { continue };
        let name = id.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
        // (the resources of a package carry its name too)
        if !names.contains(&name.as_str()) || p.IsResourcePackage().unwrap_or(false) || p.IsBundle().unwrap_or(false) {
            continue;
        }
        let (Ok(family), Ok(full)) = (id.FamilyName(), id.FullName()) else { continue };
        found.push(Packaged { name, family: family.to_string_lossy(), full: full.to_string_lossy() });
    }
    Ok(found)
}

/// Gives this user a package back that Windows still keeps on the disk, as it does with those it came with. When it does not,
/// only the Store has it: see [`store_page`].
pub fn bring_back(family: &str) -> Result<(), String> {
    use windows::Management::Deployment::DeploymentOptions;
    crate::shell::ensure_com();
    let done = PackageManager::new()
        .and_then(|m| m.RegisterPackageByFamilyNameAndOptionalPackagesAsync(&HSTRING::from(family), None, DeploymentOptions::None, None, None))
        .and_then(|o| o.join())
        .map_err(|e| e.message())?;
    match done.ExtendedErrorCode() {
        Ok(code) if code.is_err() => Err(code.message()),
        _ => Ok(()),
    }
}

/// The page of the Store for a package.
pub fn store_page(family: &str) -> String {
    format!("ms-windows-store://pdp/?PFN={family}")
}

/// The program and its arguments. Many write the path without quotes, spaces and all: the first beginning that is a file is taken.
fn split(command: &str, is_file: &dyn Fn(&str) -> bool) -> (String, String) {
    let command = command.trim();
    if let Some((program, rest)) = command.strip_prefix('"').and_then(|c| c.split_once('"')) {
        return (program.into(), rest.trim().into());
    }
    let ends = command.char_indices().filter(|c| c.1 == ' ').map(|c| c.0).chain([command.len()]);
    for end in ends {
        if is_file(&command[..end]) {
            return (command[..end].into(), command[end..].trim().into());
        }
    }
    let (program, rest) = command.split_once(' ').unwrap_or((command, ""));
    (program.into(), rest.trim().into())
}

/// An uninstaller that is left open by the user is not waited for longer.
const PATIENCE: u32 = 15 * 60 * 1000;

/// Starts the program's own uninstaller, which asks what it has to, or takes a package away. Returns when it has ended.
/// `Ok(false)`: the user said no to Windows' question.
pub fn uninstall(way: &Way) -> Result<bool, String> {
    let command = match way {
        Way::Package(name) => {
            crate::shell::ensure_com();
            let done = PackageManager::new().and_then(|m| m.RemovePackageAsync(&HSTRING::from(name.as_str()))).and_then(|o| o.join()).map_err(|e| e.message())?;
            // (a refusal is told in the answer, with no error)
            return match done.ExtendedErrorCode() {
                Ok(code) if code.is_err() => Err(code.message()),
                _ => Ok(true),
            };
        }
        Way::Command(c) => c,
    };
    let (program, arguments) = split(command, &|p| Path::new(p).is_file());
    let (program, arguments) = (HSTRING::from(program), HSTRING::from(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(false) } else { Err(e.message()) };
        }
        if !info.hProcess.is_invalid() {
            WaitForSingleObject(info.hProcess, PATIENCE);
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_split_where_its_program_ends() {
        let there = |p: &str| p == r"C:\Program Files\My App\un.exe";
        let split = |c| split(c, &there);
        assert_eq!(split(r#""C:\a b\u.exe" /S "x y""#), (r"C:\a b\u.exe".into(), r#"/S "x y""#.into()));
        assert_eq!(split(r"C:\Program Files\My App\un.exe /quiet"), (r"C:\Program Files\My App\un.exe".into(), "/quiet".into()));
        assert_eq!(split("msiexec.exe /X{12}"), ("msiexec.exe".into(), "/X{12}".into()));
        assert_eq!(split("un.exe"), ("un.exe".into(), String::new()));
    }

    #[test]
    fn this_machine_has_programs_with_a_way_out() {
        let all = list();
        assert!(all.iter().any(|p| matches!(p.way, Way::Command(_))) && all.iter().any(|p| matches!(p.way, Way::Package(_))));
        assert!(all.iter().all(|p| !p.name.is_empty() && !p.id.is_empty()));
    }
}
