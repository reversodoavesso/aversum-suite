//! Windows Credential Manager (`CredEnumerateW` / `CredWriteW` / `CredDeleteW`).
//! Stored secret blobs are NEVER exposed or logged by this module.

use std::ffi::c_void;
use std::ptr;

use windows::Win32::Foundation::FILETIME;

use crate::cert::filetime_ms;
use crate::wide::wide;

#[repr(C)]
struct CredentialW {
    flags: u32,
    cred_type: u32,
    target_name: *mut u16,
    comment: *mut u16,
    last_written: FILETIME,
    credential_blob_size: u32,
    credential_blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    target_alias: *mut u16,
    user_name: *mut u16,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredEnumerateW(filter: *const u16, flags: u32, count: *mut u32, credentials: *mut *mut *mut CredentialW) -> i32;
    fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
    fn CredDeleteW(target: *const u16, cred_type: u32, flags: u32) -> i32;
    fn CredFree(buffer: *mut c_void);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredKind {
    Generic,
    DomainPassword,
    DomainCertificate,
    GenericCertificate,
    Other(u32),
}

impl CredKind {
    pub fn from_raw(v: u32) -> Self {
        match v {
            1 => Self::Generic,
            2 => Self::DomainPassword,
            3 => Self::DomainCertificate,
            5 => Self::GenericCertificate,
            other => Self::Other(other),
        }
    }

    pub fn to_raw(self) -> u32 {
        match self {
            Self::Generic => 1,
            Self::DomainPassword => 2,
            Self::DomainCertificate => 3,
            Self::GenericCertificate => 5,
            Self::Other(v) => v,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persist {
    Session,
    LocalMachine,
    Enterprise,
    Other(u32),
}

impl Persist {
    fn from_raw(v: u32) -> Self {
        match v {
            1 => Self::Session,
            2 => Self::LocalMachine,
            3 => Self::Enterprise,
            other => Self::Other(other),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub target: String,
    pub user: String,
    pub comment: String,
    pub kind: CredKind,
    pub persist: Persist,
    pub written_ms: i64,
}

unsafe fn read_pwstr(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while len < 4096 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

/// Lists saved credentials metadata without reading or returning secret blobs.
pub fn list() -> Vec<Credential> {
    let mut count = 0u32;
    let mut creds: *mut *mut CredentialW = ptr::null_mut();
    // SAFETY: advapi32 populates `creds` with `count` pointers owned by CredFree.
    let ok = unsafe { CredEnumerateW(ptr::null(), 0, &mut count, &mut creds) };
    if ok == 0 || creds.is_null() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count as usize);
    unsafe {
        let slice = std::slice::from_raw_parts(creds, count as usize);
        for &ptr in slice {
            if ptr.is_null() {
                continue;
            }
            let c = &*ptr;
            out.push(Credential {
                target: read_pwstr(c.target_name),
                user: read_pwstr(c.user_name),
                comment: read_pwstr(c.comment),
                kind: CredKind::from_raw(c.cred_type),
                persist: Persist::from_raw(c.persist),
                written_ms: filetime_ms(c.last_written.dwLowDateTime, c.last_written.dwHighDateTime),
            });
        }
        CredFree(creds.cast());
    }
    out.sort_by_key(|c| c.target.to_lowercase());
    out
}

/// Writes or updates a generic credential in `CRED_PERSIST_LOCAL_MACHINE`.
pub fn save_generic(target: &str, user: &str, secret: &str, comment: &str) -> Result<(), String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("target name cannot be empty".into());
    }
    let mut target_w = wide(target);
    let mut user_w = wide(user.trim());
    let mut comment_w = wide(comment.trim());
    let mut blob: Vec<u8> = secret
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();

    let cred = CredentialW {
        flags: 0,
        cred_type: 1, // CRED_TYPE_GENERIC
        target_name: target_w.as_mut_ptr(),
        comment: if comment.trim().is_empty() { ptr::null_mut() } else { comment_w.as_mut_ptr() },
        last_written: FILETIME::default(),
        credential_blob_size: blob.len() as u32,
        credential_blob: if blob.is_empty() { ptr::null_mut() } else { blob.as_mut_ptr() },
        persist: 2, // CRED_PERSIST_LOCAL_MACHINE
        attribute_count: 0,
        attributes: ptr::null_mut(),
        target_alias: ptr::null_mut(),
        user_name: if user.trim().is_empty() { ptr::null_mut() } else { user_w.as_mut_ptr() },
    };
    // SAFETY: all pointers remain valid for the synchronous CredWriteW call.
    let ok = unsafe { CredWriteW(&cred, 0) };
    // Zero out secret buffer before returning.
    blob.fill(0);
    if ok != 0 {
        Ok(())
    } else {
        Err("CredWriteW failed".into())
    }
}

pub fn delete(target: &str, kind: CredKind) -> Result<(), String> {
    let target_w = wide(target);
    // SAFETY: `target_w` is null-terminated UTF-16.
    let ok = unsafe { CredDeleteW(target_w.as_ptr(), kind.to_raw(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err("CredDeleteW failed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cred_write_list_and_delete_roundtrip() {
        let target = format!("AversumTestCred_{}", std::process::id());
        let _ = delete(&target, CredKind::Generic);

        save_generic(&target, "tester", "dummy-value", "unit-test").unwrap();
        let found = list()
            .into_iter()
            .find(|c| c.target == target)
            .expect("saved credential should be listed");
        assert_eq!(found.user, "tester");
        assert_eq!(found.comment, "unit-test");
        assert_eq!(found.kind, CredKind::Generic);

        delete(&target, CredKind::Generic).unwrap();
        assert!(!list().iter().any(|c| c.target == target));
    }
}
