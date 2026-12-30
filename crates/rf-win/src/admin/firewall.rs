//! Windows Defender Firewall profiles/rules (`Firewall.cpl`, `WF.msc`) and safe `hosts` file editor.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use windows_registry::LOCAL_MACHINE;

use crate::admin::{Outcome, elevated_cmd};
use crate::localized;

const POLICY_BASE: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy";
const RULES_KEY: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Domain,
    Private,
    Public,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub kind: ProfileKind,
    pub enabled: bool,
    pub block_inbound: bool,
    pub block_outbound: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Allow,
    Block,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub direction: Direction,
    pub action: Action,
    pub protocol: String,
    pub local_port: String,
    pub remote_port: String,
    pub app: String,
    pub profiles: String,
}

pub fn read_profiles() -> Vec<Profile> {
    let entries = [
        (ProfileKind::Domain, "DomainProfile"),
        (ProfileKind::Private, "StandardProfile"),
        (ProfileKind::Public, "PublicProfile"),
    ];
    entries
        .into_iter()
        .map(|(kind, sub)| {
            let key = LOCAL_MACHINE.open(format!(r"{POLICY_BASE}\{sub}")).ok();
            let enabled = key
                .as_ref()
                .and_then(|k| k.get_u32("EnableFirewall").ok())
                .map_or(true, |v| v != 0);
            let block_inbound = key
                .as_ref()
                .and_then(|k| k.get_u32("DefaultInboundAction").ok())
                .map_or(true, |v| v != 0);
            let block_outbound = key
                .as_ref()
                .and_then(|k| k.get_u32("DefaultOutboundAction").ok())
                .map_or(false, |v| v != 0);
            Profile { kind, enabled, block_inbound, block_outbound }
        })
        .collect()
}

pub fn set_profile(kind: ProfileKind, enabled: bool) -> Outcome {
    let profile = match kind {
        ProfileKind::Domain => "domainprofile",
        ProfileKind::Private => "privateprofile",
        ProfileKind::Public => "publicprofile",
    };
    let state = if enabled { "on" } else { "off" };
    elevated_cmd("netsh.exe", &["advfirewall", "set", profile, "state", state], &[0])
}

fn protocol_label(code: &str) -> String {
    match code {
        "6" => "TCP".into(),
        "17" => "UDP".into(),
        "1" => "ICMPv4".into(),
        "58" => "ICMPv6".into(),
        "256" | "" => "Any".into(),
        other => other.to_owned(),
    }
}

pub(crate) fn parse_rule(id: String, raw: &str) -> Option<Rule> {
    let mut name = String::new();
    let mut enabled = false;
    let mut direction = Direction::In;
    let mut action = Action::Allow;
    let mut protocol = "Any".to_owned();
    let mut local_port = String::new();
    let mut remote_port = String::new();
    let mut app = String::new();
    let mut profiles = Vec::new();

    for field in raw.split('|') {
        let Some((k, v)) = field.split_once('=') else { continue };
        match k {
            "Action" => action = if v.eq_ignore_ascii_case("Block") { Action::Block } else { Action::Allow },
            "Active" => enabled = v.eq_ignore_ascii_case("TRUE"),
            "Dir" => direction = if v.eq_ignore_ascii_case("Out") { Direction::Out } else { Direction::In },
            "Protocol" => protocol = protocol_label(v),
            "LPort" => local_port = v.to_owned(),
            "RPort" => remote_port = v.to_owned(),
            "App" => app = v.to_owned(),
            "Profile" => profiles.push(v.to_owned()),
            "Name" => name = v.to_owned(),
            _ => {}
        }
    }

    let resolved = if name.starts_with('@') {
        localized::resolve(&name)
            .map(|s| s.to_string())
            .unwrap_or_else(|| id.clone())
    } else if name.is_empty() {
        id.clone()
    } else {
        name
    };

    Some(Rule {
        id,
        name: resolved,
        enabled,
        direction,
        action,
        protocol,
        local_port,
        remote_port,
        app,
        profiles: profiles.join(", "),
    })
}

pub fn read_rules() -> Vec<Rule> {
    let Ok(key) = LOCAL_MACHINE.open(RULES_KEY) else {
        return Vec::new();
    };
    let Ok(values) = key.values() else {
        return Vec::new();
    };
    let mut rules = Vec::new();
    for (id, value) in values {
        let bytes: &[u8] = &value;
        let text = String::from_utf16_lossy(
            &bytes
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
        .trim_end_matches('\0')
        .to_owned();
        if let Some(rule) = parse_rule(id, &text) {
            rules.push(rule);
        }
    }
    rules.sort_by(|a, b| {
        (!a.enabled)
            .cmp(&(!b.enabled))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    rules
}

// ------------------------------------------------------------------ hosts editor

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostEntry {
    pub line: usize,
    pub enabled: bool,
    pub ip: String,
    pub host: String,
    pub comment: String,
}

pub fn hosts_path() -> PathBuf {
    std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\drivers\etc\hosts")
}

pub fn read_hosts_text() -> Result<String, String> {
    std::fs::read_to_string(hosts_path()).map_err(|e| e.to_string())
}

pub fn validate_ip(ip: &str) -> bool {
    ip.trim().parse::<IpAddr>().is_ok()
}

pub fn validate_host(host: &str) -> bool {
    let h = host.trim();
    !h.is_empty()
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

pub fn parse_hosts(text: &str) -> Vec<HostEntry> {
    let mut entries = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (enabled, body) = if let Some(rest) = trimmed.strip_prefix('#') {
            (false, rest.trim())
        } else {
            (true, trimmed)
        };
        let (mapping, comment) = match body.split_once('#') {
            Some((m, c)) => (m.trim(), c.trim().to_owned()),
            None => (body, String::new()),
        };
        let mut tokens = mapping.split_whitespace();
        let (Some(ip), Some(host)) = (tokens.next(), tokens.next()) else {
            continue;
        };
        if !validate_ip(ip) || !validate_host(host) {
            continue;
        }
        entries.push(HostEntry {
            line: idx,
            enabled,
            ip: ip.to_owned(),
            host: host.to_owned(),
            comment,
        });
    }
    entries
}

pub fn toggle_host_entry(text: &str, line_idx: usize) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if let Some(line) = lines.get_mut(line_idx) {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('#') {
            *line = rest.trim_start().to_owned();
        } else {
            *line = format!("# {trimmed}");
        }
    }
    let mut out = lines.join(nl);
    if text.ends_with('\n') || !out.is_empty() {
        out.push_str(nl);
    }
    out
}

pub fn remove_host_entry(text: &str, line_idx: usize) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().collect();
    if line_idx < lines.len() {
        lines.remove(line_idx);
    }
    let mut out = lines.join(nl);
    if text.ends_with('\n') || !out.is_empty() {
        out.push_str(nl);
    }
    out
}

pub fn add_host_entry(text: &str, ip: &str, host: &str, comment: &str) -> Result<String, String> {
    let ip = ip.trim();
    let host = host.trim();
    let comment = comment.trim();
    if !validate_ip(ip) {
        return Err("invalid IP address".into());
    }
    if !validate_host(host) {
        return Err("invalid hostname".into());
    }
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    if comment.is_empty() {
        out.push_str(&format!("{ip}\t{host}{nl}"));
    } else {
        out.push_str(&format!("{ip}\t{host} # {comment}{nl}"));
    }
    Ok(out)
}

pub fn write_hosts_text(new_text: &str, backup: &Path, stage_dir: &Path) -> Result<Outcome, String> {
    let current = read_hosts_text()?;
    if let Some(parent) = backup.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(backup, current).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(stage_dir).map_err(|e| e.to_string())?;
    let staged = stage_dir.join("hosts");
    std::fs::write(&staged, new_text).map_err(|e| e.to_string())?;

    let target_dir = hosts_path()
        .parent()
        .ok_or("hosts parent directory not found")?
        .to_path_buf();
    let src_s = stage_dir.to_string_lossy().trim_end_matches('\\').to_owned();
    let dst_s = target_dir.to_string_lossy().trim_end_matches('\\').to_owned();
    // Robocopy returns 0..=7 for success / minor copy states; >= 8 is failure.
    let outcome = elevated_cmd(
        "robocopy.exe",
        &[&src_s, &dst_s, "hosts", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"],
        &[0, 1, 2, 3],
    );
    Ok(outcome)
}

pub fn undo_hosts(backup: &Path, stage_dir: &Path) -> Result<Outcome, String> {
    let saved = std::fs::read_to_string(backup).map_err(|e| e.to_string())?;
    let tmp_backup = backup.with_extension("prev");
    let outcome = write_hosts_text(&saved, &tmp_backup, stage_dir)?;
    if outcome == Outcome::Done {
        let _ = std::fs::remove_file(backup);
    }
    let _ = std::fs::remove_file(tmp_backup);
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firewall_rule_parser_decodes_fields() {
        let raw = "v2.33|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Private|Profile=Public|LPort=8080|App=C:\\app.exe|Name=My Rule|";
        let rule = parse_rule("id-1".into(), raw).unwrap();
        assert_eq!(rule.name, "My Rule");
        assert!(rule.enabled);
        assert_eq!(rule.direction, Direction::In);
        assert_eq!(rule.action, Action::Allow);
        assert_eq!(rule.protocol, "TCP");
        assert_eq!(rule.local_port, "8080");
        assert_eq!(rule.app, r"C:\app.exe");
        assert_eq!(rule.profiles, "Private, Public");
    }

    #[test]
    fn hosts_parse_add_toggle_remove_roundtrip() {
        let sample = "# Copyright Microsoft\n127.0.0.1 localhost\n# 10.0.0.2 dev.local # internal\n";
        let parsed = parse_hosts(sample);
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].enabled && parsed[0].ip == "127.0.0.1" && parsed[0].host == "localhost");
        assert!(!parsed[1].enabled && parsed[1].host == "dev.local" && parsed[1].comment == "internal");

        assert!(validate_ip("::1") && validate_ip("192.168.1.10") && !validate_ip("999.0.0.1"));
        assert!(validate_host("api.local") && !validate_host("bad host") && !validate_host("bad#host"));

        let added = add_host_entry(sample, "127.0.0.1", "test.local", "note").unwrap();
        assert_eq!(parse_hosts(&added).len(), 3);
        let toggled = toggle_host_entry(&added, 2);
        assert!(parse_hosts(&toggled)[1].enabled);
        let removed = remove_host_entry(&toggled, 3);
        assert_eq!(parse_hosts(&removed).len(), 2);
    }

    #[test]
    fn firewall_profiles_and_rules_can_be_read() {
        let profiles = read_profiles();
        assert_eq!(profiles.len(), 3);
        let _rules = read_rules();
    }
}
