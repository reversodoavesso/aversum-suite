//! Windows Optional Features (`appwiz.cpl` parity): non-elevated read, per-action elevated `dism.exe` toggle.

use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::process::Command;

use serde::Deserialize;
use windows_registry::LOCAL_MACHINE;

use crate::admin::{Outcome, elevated_cmd};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CBS_PACKAGES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\Packages";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionalFeature {
    pub name: String,
    pub caption: String,
    pub enabled: bool,
}

#[derive(Deserialize)]
struct CimRow {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "Caption")]
    caption: Option<String>,
    #[serde(rename = "InstallState")]
    install_state: Option<i64>,
}

/// Parses JSON emitted by `Get-CimInstance Win32_OptionalFeature | Select-Object Name,Caption,InstallState | ConvertTo-Json -Compress`.
pub fn parse_cim_json(raw: &str) -> Result<Vec<OptionalFeature>, String> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<CimRow> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).map_err(|e| e.to_string())?
    } else if trimmed.starts_with('{') {
        vec![serde_json::from_str(trimmed).map_err(|e| e.to_string())?]
    } else {
        return Err("unexpected CIM output".into());
    };
    let mut out: Vec<OptionalFeature> = rows
        .into_iter()
        .filter_map(|r| {
            let name = r.name?.trim().to_owned();
            if name.is_empty() {
                return None;
            }
            let caption = r.caption.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| name.clone());
            // Win32_OptionalFeature.InstallState: 1 = Enabled, 2 = Disabled, 3 = Absent.
            Some(OptionalFeature { name, caption, enabled: r.install_state == Some(1) })
        })
        .collect();
    out.sort_by(|a, b| a.caption.to_lowercase().cmp(&b.caption.to_lowercase()));
    Ok(out)
}

fn list_via_cim() -> Result<Vec<OptionalFeature>, String> {
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_OptionalFeature | Select-Object Name,Caption,InstallState | ConvertTo-Json -Compress",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("CIM exited with {:?}", out.status.code()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_cim_json(&text)
}

fn list_via_cbs_registry() -> Vec<OptionalFeature> {
    let Ok(packages) = LOCAL_MACHINE.open(CBS_PACKAGES) else {
        return Vec::new();
    };
    let Ok(names) = packages.keys() else {
        return Vec::new();
    };
    let mut found: BTreeMap<String, bool> = BTreeMap::new();
    for pkg_name in names {
        let Ok(pkg) = packages.open(&pkg_name) else { continue };
        let Ok(updates) = pkg.open("Updates") else { continue };
        let installed = pkg.get_u32("CurrentState").ok() == Some(112);
        let Ok(values) = updates.values() else { continue };
        for (feat_name, val) in values {
            if feat_name.is_empty() || !valid_feature_name(&feat_name) {
                continue;
            }
            let raw_state = u32::try_from(val).ok().unwrap_or(0);
            let enabled = raw_state == 112 || (raw_state == 255 && installed);
            found.entry(feat_name).and_modify(|e| *e |= enabled).or_insert(enabled);
        }
    }
    found
        .into_iter()
        .map(|(name, enabled)| OptionalFeature { caption: name.clone(), name, enabled })
        .collect()
}

/// Lists Windows Optional Features without elevation (CIM first, CBS registry fallback).
pub fn list() -> Result<Vec<OptionalFeature>, String> {
    match list_via_cim() {
        Ok(list) if !list.is_empty() => Ok(list),
        _ => {
            let fallback = list_via_cbs_registry();
            if fallback.is_empty() {
                Err("could not read optional features".into())
            } else {
                Ok(fallback)
            }
        }
    }
}

pub fn valid_feature_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Enables or disables a Windows Optional Feature using a single elevated `dism.exe` call.
/// Returns `Ok(true)` on success (exit code 0 or 3010 restart required).
pub fn set_enabled(name: &str, enable: bool) -> Result<bool, String> {
    if !valid_feature_name(name) {
        return Err(format!("invalid feature name: {name}"));
    }
    let feat_arg = format!("/FeatureName:{name}");
    let args: Vec<&str> = if enable {
        vec!["/Online", "/Enable-Feature", &feat_arg, "/All", "/NoRestart"]
    } else {
        vec!["/Online", "/Disable-Feature", &feat_arg, "/NoRestart"]
    };
    match elevated_cmd("dism.exe", &args, &[0, 3010]) {
        Outcome::Done => Ok(true),
        Outcome::Declined => Err("declined".into()),
        Outcome::Failed => Err("dism failed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cim_json_parses_array_single_and_empty() {
        let arr = r#"[{"Name":"TelnetClient","Caption":"Telnet Client","InstallState":2},{"Name":"Printing-PrintToPDFServices-Features","Caption":"Microsoft Print to PDF","InstallState":1}]"#;
        let parsed = parse_cim_json(arr).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "Printing-PrintToPDFServices-Features");
        assert!(parsed[0].enabled);
        assert!(!parsed[1].enabled);

        let one = r#"{"Name":"Foo","Caption":null,"InstallState":1}"#;
        let single = parse_cim_json(one).unwrap();
        assert_eq!(single, vec![OptionalFeature { name: "Foo".into(), caption: "Foo".into(), enabled: true }]);

        assert!(parse_cim_json("").unwrap().is_empty());
        assert!(parse_cim_json("not json").is_err());
    }

    #[test]
    fn feature_name_validation_rejects_injection() {
        assert!(valid_feature_name("Microsoft-Hyper-V-All"));
        assert!(valid_feature_name("NetFx3"));
        assert!(valid_feature_name("IIS.WebServer"));
        assert!(!valid_feature_name(""));
        assert!(!valid_feature_name("Foo /All"));
        assert!(!valid_feature_name("Foo\"bar"));
        assert!(!valid_feature_name("Foo;whoami"));
    }

    #[test]
    fn list_does_not_panic() {
        let _ = list();
    }
}
