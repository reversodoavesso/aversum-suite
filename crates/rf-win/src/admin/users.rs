//! Local user accounts and groups (`lusrmgr.msc`). Passwords and Microsoft accounts stay with Windows.

use std::ptr;

use windows::Win32::NetworkManagement::NetManagement::{
    FILTER_NORMAL_ACCOUNT, LG_INCLUDE_INDIRECT, LOCALGROUP_INFO_1, LOCALGROUP_USERS_INFO_0,
    MAX_PREFERRED_LENGTH, NERR_Success, NetApiBufferFree, NetLocalGroupEnum, NetUserEnum,
    NetUserGetLocalGroups, UF_ACCOUNTDISABLE, USER_INFO_2, USER_PRIV_ADMIN,
};
use windows::core::PCWSTR;

use crate::admin::{Outcome, elevated_cmd};
use crate::wide::wide;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalUser {
    pub name: String,
    pub full_name: String,
    pub comment: String,
    pub enabled: bool,
    pub admin: bool,
    pub groups: Vec<String>,
    pub last_logon_secs: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalGroup {
    pub name: String,
    pub comment: String,
}

unsafe fn str_of(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { p.to_string().unwrap_or_default() }
    }
}

fn groups_of(user: &str) -> Vec<String> {
    let user_w = wide(user);
    let mut buf: *mut u8 = ptr::null_mut();
    let mut entries_read = 0u32;
    let mut total_entries = 0u32;
    let code = unsafe {
        NetUserGetLocalGroups(
            PCWSTR::null(),
            PCWSTR(user_w.as_ptr()),
            0,
            LG_INCLUDE_INDIRECT,
            &mut buf,
            MAX_PREFERRED_LENGTH,
            &mut entries_read,
            &mut total_entries,
        )
    };
    let mut out = Vec::new();
    if code == NERR_Success && !buf.is_null() {
        unsafe {
            let slice = std::slice::from_raw_parts(buf.cast::<LOCALGROUP_USERS_INFO_0>(), entries_read as usize);
            for g in slice {
                let name = str_of(g.lgrui0_name);
                if !name.is_empty() {
                    out.push(name);
                }
            }
            let _ = NetApiBufferFree(Some(buf.cast()));
        }
    }
    out.sort_by_key(|g| g.to_lowercase());
    out
}

pub fn read_users() -> Vec<LocalUser> {
    let mut buf: *mut u8 = ptr::null_mut();
    let mut entries_read = 0u32;
    let mut total_entries = 0u32;
    let mut resume = 0u32;
    let code = unsafe {
        NetUserEnum(
            PCWSTR::null(),
            2,
            FILTER_NORMAL_ACCOUNT,
            &mut buf,
            MAX_PREFERRED_LENGTH,
            &mut entries_read,
            &mut total_entries,
            Some(&mut resume),
        )
    };
    let mut out = Vec::new();
    if code == NERR_Success && !buf.is_null() {
        unsafe {
            let slice = std::slice::from_raw_parts(buf.cast::<USER_INFO_2>(), entries_read as usize);
            for u in slice {
                let name = str_of(u.usri2_name);
                if name.is_empty() {
                    continue;
                }
                let enabled = (u.usri2_flags & UF_ACCOUNTDISABLE).0 == 0;
                let admin = u.usri2_priv == USER_PRIV_ADMIN;
                let groups = groups_of(&name);
                let is_admin = admin || groups.iter().any(|g| {
                    let l = g.to_lowercase();
                    l == "administrators" || l == "administradores"
                });
                out.push(LocalUser {
                    name,
                    full_name: str_of(u.usri2_full_name),
                    comment: str_of(u.usri2_comment),
                    enabled,
                    admin: is_admin,
                    groups,
                    last_logon_secs: u.usri2_last_logon,
                });
            }
            let _ = NetApiBufferFree(Some(buf.cast()));
        }
    }
    out.sort_by(|a, b| {
        (!a.enabled)
            .cmp(&(!b.enabled))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

pub fn read_groups() -> Vec<LocalGroup> {
    let mut buf: *mut u8 = ptr::null_mut();
    let mut entries_read = 0u32;
    let mut total_entries = 0u32;
    let mut resume = 0usize;
    let code = unsafe {
        NetLocalGroupEnum(
            PCWSTR::null(),
            1,
            &mut buf,
            MAX_PREFERRED_LENGTH,
            &mut entries_read,
            &mut total_entries,
            Some(&mut resume),
        )
    };
    let mut out = Vec::new();
    if code == NERR_Success && !buf.is_null() {
        unsafe {
            let slice = std::slice::from_raw_parts(buf.cast::<LOCALGROUP_INFO_1>(), entries_read as usize);
            for g in slice {
                let name = str_of(g.lgrpi1_name);
                if !name.is_empty() {
                    out.push(LocalGroup {
                        name,
                        comment: str_of(g.lgrpi1_comment),
                    });
                }
            }
            let _ = NetApiBufferFree(Some(buf.cast()));
        }
    }
    out.sort_by_key(|g| g.name.to_lowercase());
    out
}

pub fn set_enabled(name: &str, enabled: bool) -> Outcome {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c == '"' || c.is_control()) {
        return Outcome::Failed;
    }
    elevated_cmd(
        "net.exe",
        &["user", trimmed, if enabled { "/active:yes" } else { "/active:no" }],
        &[0],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_users_and_groups_can_be_read() {
        let users = read_users();
        assert!(!users.is_empty(), "expected at least one local user");
        assert!(users.iter().all(|u| !u.name.is_empty()));
        let groups = read_groups();
        assert!(!groups.is_empty(), "expected at least one local group");
        assert!(groups.iter().all(|g| !g.name.is_empty()));
    }
}
