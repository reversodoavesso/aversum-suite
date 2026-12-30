//! System hardware/BIOS report (`msinfo32.exe`), boot/pagefile (`msconfig.exe`), and environment variables / `PATH` editor (`sysdm.cpl`).

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::w;
use windows_registry::{CURRENT_USER, LOCAL_MACHINE, Type};

use crate::control::this_pc::{self, ThisPc};
use crate::localized::expand_env;

const USER_ENV: &str = r"Environment";
const SYSTEM_ENV: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
const BIOS_KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const SECURE_BOOT_KEY: &str = r"SYSTEM\CurrentControlSet\Control\SecureBoot\State";
const CONTROL_KEY: &str = r"SYSTEM\CurrentControlSet\Control";
const MEM_MGMT_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";

#[derive(Clone, Debug)]
pub struct SystemInfo {
    pub pc: ThisPc,
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
    pub board_maker: String,
    pub board_model: String,
    pub secure_boot: Option<bool>,
    pub boot_options: String,
    pub pagefiles: Vec<String>,
}

pub fn read_info() -> SystemInfo {
    let pc = this_pc::read();
    let (bios_vendor, bios_version, bios_date, board_maker, board_model) = LOCAL_MACHINE
        .open(BIOS_KEY)
        .map(|k| {
            (
                k.get_string("BIOSVendor").unwrap_or_default().trim().to_owned(),
                k.get_string("BIOSVersion").unwrap_or_default().trim().to_owned(),
                k.get_string("BIOSReleaseDate").unwrap_or_default().trim().to_owned(),
                k.get_string("BaseBoardManufacturer").unwrap_or_default().trim().to_owned(),
                k.get_string("BaseBoardProduct").unwrap_or_default().trim().to_owned(),
            )
        })
        .unwrap_or_default();
    let secure_boot = LOCAL_MACHINE
        .open(SECURE_BOOT_KEY)
        .and_then(|k| k.get_u32("UEFISecureBootEnabled"))
        .ok()
        .map(|v| v != 0);
    let boot_options = LOCAL_MACHINE
        .open(CONTROL_KEY)
        .and_then(|k| k.get_string("SystemStartOptions"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    let pagefiles = LOCAL_MACHINE
        .open(MEM_MGMT_KEY)
        .and_then(|k| k.get_multi_string("PagingFiles"))
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();

    SystemInfo {
        pc,
        bios_vendor,
        bios_version,
        bios_date,
        board_maker,
        board_model,
        secure_boot,
        boot_options,
        pagefiles,
    }
}

pub fn report_text(info: &SystemInfo) -> String {
    let mut lines = Vec::new();
    let model = format!("{} {}", info.pc.maker, info.pc.model).trim().to_owned();
    let board = format!("{} {}", info.board_maker, info.board_model).trim().to_owned();
    lines.push(format!("Computer: {}", info.pc.name));
    if !model.is_empty() {
        lines.push(format!("Model: {model}"));
    }
    if !board.is_empty() {
        lines.push(format!("Motherboard: {board}"));
    }
    if !info.bios_vendor.is_empty() || !info.bios_version.is_empty() {
        lines.push(format!(
            "BIOS: {} {} ({})",
            info.bios_vendor, info.bios_version, info.bios_date
        ));
    }
    lines.push(format!(
        "Windows: {} {} (build {})",
        info.pc.edition, info.pc.version, info.pc.build
    ));
    lines.push(format!("Processor: {} ({} threads)", info.pc.processor, info.pc.threads));
    lines.push(format!("Memory: {} bytes", info.pc.memory));
    for g in &info.pc.graphics {
        lines.push(format!("Graphics: {g}"));
    }
    if let Some(sb) = info.secure_boot {
        lines.push(format!("Secure Boot: {}", if sb { "Enabled" } else { "Disabled" }));
    }
    if !info.boot_options.is_empty() {
        lines.push(format!("Boot options: {}", info.boot_options));
    }
    if !info.pagefiles.is_empty() {
        lines.push(format!("Pagefiles: {}", info.pagefiles.join(", ")));
    }
    lines.join("\r\n")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvScope {
    User,
    System,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
    pub expand: bool,
    pub scope: EnvScope,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathEntry {
    pub raw: String,
    pub expanded: String,
    pub exists: bool,
    pub duplicate: bool,
    pub scope: EnvScope,
}

fn value_to_string(v: &windows_registry::Value) -> (String, bool) {
    let bytes: &[u8] = v;
    let wide = String::from_utf16_lossy(
        &bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )
    .trim_end_matches('\0')
    .to_owned();
    (wide, v.ty() == Type::ExpandString)
}

fn read_scope_vars(root: &windows_registry::Key, subkey: &str, scope: EnvScope) -> Vec<EnvVar> {
    let Ok(key) = root.open(subkey) else {
        return Vec::new();
    };
    let Ok(values) = key.values() else {
        return Vec::new();
    };
    values
        .filter_map(|(name, v)| {
            if matches!(v.ty(), Type::String | Type::ExpandString) {
                let (value, expand) = value_to_string(&v);
                Some(EnvVar { name, value, expand, scope })
            } else {
                None
            }
        })
        .collect()
}

pub fn read_vars() -> Vec<EnvVar> {
    let mut vars = read_scope_vars(CURRENT_USER, USER_ENV, EnvScope::User);
    vars.extend(read_scope_vars(LOCAL_MACHINE, SYSTEM_ENV, EnvScope::System));
    vars.sort_by(|a, b| {
        let ra = u8::from(a.scope == EnvScope::System);
        let rb = u8::from(b.scope == EnvScope::System);
        ra.cmp(&rb).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    vars
}

pub fn split_path(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn analyze_path(raw: &str, scope: EnvScope) -> Vec<PathEntry> {
    let mut seen = HashSet::new();
    split_path(raw)
        .into_iter()
        .map(|entry| {
            let expanded = expand_env(&entry);
            let norm = expanded.trim_end_matches('\\').to_lowercase();
            let duplicate = !seen.insert(norm);
            let exists = Path::new(&expanded).exists();
            PathEntry { raw: entry, expanded, exists, duplicate, scope }
        })
        .collect()
}

pub fn read_paths() -> Vec<PathEntry> {
    let user_raw = CURRENT_USER
        .open(USER_ENV)
        .and_then(|k| k.get_string("Path"))
        .unwrap_or_default();
    let sys_raw = LOCAL_MACHINE
        .open(SYSTEM_ENV)
        .and_then(|k| k.get_string("Path"))
        .unwrap_or_default();
    let mut all = analyze_path(&user_raw, EnvScope::User);
    all.extend(analyze_path(&sys_raw, EnvScope::System));
    all
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct EnvBackup {
    name: String,
    old: Option<(u32, Vec<u8>)>,
}

fn broadcast_env_change() {
    let mut result = 0usize;
    // SAFETY: WM_SETTINGCHANGE with "Environment" notifies running shells of updated user env vars.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("Environment").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut result),
        );
    }
}

fn valid_var_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty() && !trimmed.contains('=') && !trimmed.chars().any(char::is_control)
}

fn append_backup(journal: &Path, backup: &EnvBackup) -> Result<(), String> {
    if let Some(parent) = journal.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = serde_json::to_string(backup).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(journal)
        .map_err(|e| e.to_string())?;
    writeln!(file, "{line}")
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())
}

pub fn write_user_var(name: &str, value: &str, expand: bool, journal: &Path) -> Result<(), String> {
    let name = name.trim();
    if !valid_var_name(name) {
        return Err("invalid environment variable name".into());
    }
    let key = CURRENT_USER
        .options()
        .read()
        .write()
        .create()
        .open(USER_ENV)
        .map_err(|e| e.message())?;
    let old = key
        .get_value(name)
        .ok()
        .map(|v| (u32::from(v.ty()), v.to_vec()));
    append_backup(journal, &EnvBackup { name: name.to_owned(), old })?;

    let ty = if expand { Type::ExpandString } else { Type::String };
    let bytes: Vec<u8> = value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    key.set_bytes(name, ty, &bytes).map_err(|e| e.message())?;
    broadcast_env_change();
    Ok(())
}

pub fn delete_user_var(name: &str, journal: &Path) -> Result<(), String> {
    let name = name.trim();
    if !valid_var_name(name) {
        return Err("invalid environment variable name".into());
    }
    let key = CURRENT_USER
        .options()
        .read()
        .write()
        .open(USER_ENV)
        .map_err(|e| e.message())?;
    let old = key
        .get_value(name)
        .ok()
        .map(|v| (u32::from(v.ty()), v.to_vec()));
    if old.is_none() {
        return Ok(());
    }
    append_backup(journal, &EnvBackup { name: name.to_owned(), old })?;
    key.remove_value(name).map_err(|e| e.message())?;
    broadcast_env_change();
    Ok(())
}

pub fn write_user_path(entries: &[String], journal: &Path) -> Result<(), String> {
    let cleaned: Vec<&str> = entries
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    write_user_var("Path", &cleaned.join(";"), true, journal)
}

pub fn has_undo(journal: &Path) -> bool {
    std::fs::read_to_string(journal)
        .ok()
        .is_some_and(|t| t.lines().any(|l| !l.trim().is_empty()))
}

pub fn undo_env(journal: &Path) -> Result<Option<String>, String> {
    let Ok(text) = std::fs::read_to_string(journal) else {
        return Ok(None);
    };
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(last) = lines.pop() else {
        return Ok(None);
    };
    let backup: EnvBackup = serde_json::from_str(last).map_err(|e| e.to_string())?;
    let key = CURRENT_USER
        .options()
        .read()
        .write()
        .create()
        .open(USER_ENV)
        .map_err(|e| e.message())?;
    match backup.old {
        Some((kind, bytes)) => key
            .set_bytes(&backup.name, Type::from(kind), &bytes)
            .map_err(|e| e.message())?,
        None => {
            let _ = key.remove_value(&backup.name);
        }
    }
    let rest: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(journal, rest).map_err(|e| e.to_string())?;
    broadcast_env_change();
    Ok(Some(backup.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_splitting_and_duplicate_detection() {
        let existing = std::env::temp_dir().to_string_lossy().into_owned();
        let raw = format!(" {existing} ; ; {existing}\\ ; C:\\__aversum_nonexistent_dir__ ");
        let parts = split_path(&raw);
        assert_eq!(parts.len(), 3);
        let entries = analyze_path(&raw, EnvScope::User);
        assert_eq!(entries.len(), 3);
        assert!(entries[0].exists && !entries[0].duplicate);
        assert!(entries[1].exists && entries[1].duplicate);
        assert!(!entries[2].exists && !entries[2].duplicate);
    }

    #[test]
    fn system_info_and_env_vars_can_be_read() {
        let info = read_info();
        assert!(!info.pc.name.is_empty());
        let report = report_text(&info);
        assert!(report.contains("Computer:"));
        let vars = read_vars();
        assert!(!vars.is_empty());
        let paths = read_paths();
        assert!(!paths.is_empty());
    }

    #[test]
    fn user_env_write_and_undo_roundtrip() {
        let var = format!("AVERSUM_TEST_ENV_{}", std::process::id());
        let journal = std::env::temp_dir().join(format!("aversum-env-journal-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&journal);

        write_user_var(&var, "first", false, &journal).unwrap();
        assert!(has_undo(&journal));
        assert_eq!(CURRENT_USER.open(USER_ENV).unwrap().get_string(&var).unwrap(), "first");

        write_user_var(&var, "second", false, &journal).unwrap();
        assert_eq!(CURRENT_USER.open(USER_ENV).unwrap().get_string(&var).unwrap(), "second");

        assert_eq!(undo_env(&journal).unwrap().as_deref(), Some(var.as_str()));
        assert_eq!(CURRENT_USER.open(USER_ENV).unwrap().get_string(&var).unwrap(), "first");

        assert_eq!(undo_env(&journal).unwrap().as_deref(), Some(var.as_str()));
        assert!(CURRENT_USER.open(USER_ENV).unwrap().get_string(&var).is_err());
        assert!(!has_undo(&journal));

        let _ = std::fs::remove_file(&journal);
    }
}
