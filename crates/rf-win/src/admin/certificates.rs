//! Windows Certificate Stores (`certmgr.msc` / `certlm.msc`).

use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Security::Cryptography::{
    CERT_CONTEXT, CERT_NAME_ISSUER_FLAG, CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_OPEN_STORE_FLAGS,
    CERT_SHA1_HASH_PROP_ID, CERT_STORE_ADD_REPLACE_EXISTING, CERT_STORE_OPEN_EXISTING_FLAG,
    CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_CURRENT_USER,
    CERT_SYSTEM_STORE_LOCAL_MACHINE, CertAddEncodedCertificateToStore, CertCloseStore,
    CertDeleteCertificateFromStore, CertEnumCertificatesInStore,
    CertGetCertificateContextProperty, CertGetNameStringW, CertOpenStore, PKCS_7_ASN_ENCODING,
    X509_ASN_ENCODING,
};
use windows::core::{HSTRING, PCWSTR};

use crate::cert::{der, filetime_ms};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertScope {
    User,
    Machine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertStore {
    Personal,
    Root,
    Intermediate,
}

impl CertStore {
    fn sys_name(self) -> &'static str {
        match self {
            Self::Personal => "MY",
            Self::Root => "ROOT",
            Self::Intermediate => "CA",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub scope: CertScope,
    pub store: CertStore,
    pub subject: String,
    pub issuer: String,
    pub thumbprint: String,
    pub not_before_ms: i64,
    pub not_after_ms: i64,
}

unsafe fn thumbprint_of(ctx: *const CERT_CONTEXT) -> String {
    let mut len = 0u32;
    let _ = unsafe { CertGetCertificateContextProperty(ctx, CERT_SHA1_HASH_PROP_ID, None, &mut len) };
    if len == 0 || len > 64 {
        return String::new();
    }
    let mut buf = vec![0u8; len as usize];
    let ok = unsafe {
        CertGetCertificateContextProperty(
            ctx,
            CERT_SHA1_HASH_PROP_ID,
            Some(buf.as_mut_ptr().cast()),
            &mut len,
        )
    };
    if ok.is_err() {
        return String::new();
    }
    buf.truncate(len as usize);
    buf.iter().map(|b| format!("{b:02X}")).collect()
}

unsafe fn name_of(ctx: *const CERT_CONTEXT, flags: u32) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { CertGetNameStringW(ctx, CERT_NAME_SIMPLE_DISPLAY_TYPE, flags, None, Some(&mut buf)) };
    String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)])
}

pub fn list(scope: CertScope, store: CertStore) -> Vec<Certificate> {
    let scope_flag = match scope {
        CertScope::User => CERT_SYSTEM_STORE_CURRENT_USER,
        CertScope::Machine => CERT_SYSTEM_STORE_LOCAL_MACHINE,
    };
    let name = HSTRING::from(store.sys_name());
    let Ok(handle) = (unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            None,
            CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG | CERT_OPEN_STORE_FLAGS(scope_flag),
            Some(name.as_ptr().cast::<c_void>()),
        )
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    unsafe {
        let mut prev: *const CERT_CONTEXT = std::ptr::null();
        loop {
            let ctx = CertEnumCertificatesInStore(handle, Some(prev));
            if ctx.is_null() {
                break;
            }
            let ci = &*(*ctx).pCertInfo;
            out.push(Certificate {
                scope,
                store,
                subject: name_of(ctx, 0),
                issuer: name_of(ctx, CERT_NAME_ISSUER_FLAG),
                thumbprint: thumbprint_of(ctx),
                not_before_ms: filetime_ms(ci.NotBefore.dwLowDateTime, ci.NotBefore.dwHighDateTime),
                not_after_ms: filetime_ms(ci.NotAfter.dwLowDateTime, ci.NotAfter.dwHighDateTime),
            });
            prev = ctx;
        }
        let _ = CertCloseStore(Some(handle), 0);
    }

    out.sort_by(|a, b| {
        a.not_after_ms
            .cmp(&b.not_after_ms)
            .then_with(|| a.subject.to_lowercase().cmp(&b.subject.to_lowercase()))
    });
    out
}

pub fn import_user(store: CertStore, file: &Path) -> Result<(), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    if data.len() > 1 << 20 {
        return Err("certificate file exceeds 1 MiB".into());
    }
    let encoded = der(&data).ok_or("invalid DER/PEM certificate")?;
    let name = HSTRING::from(store.sys_name());
    let handle = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            None,
            CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER),
            Some(PCWSTR(name.as_ptr()).as_ptr().cast::<c_void>()),
        )
    }
    .map_err(|e| e.to_string())?;

    let res = unsafe {
        CertAddEncodedCertificateToStore(
            Some(handle),
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            &encoded,
            CERT_STORE_ADD_REPLACE_EXISTING,
            None,
        )
    }
    .map_err(|e| e.to_string());
    unsafe {
        let _ = CertCloseStore(Some(handle), 0);
    }
    res
}

pub fn delete_user(store: CertStore, thumbprint: &str) -> Result<(), String> {
    let target = thumbprint.trim().to_ascii_uppercase();
    if target.is_empty() {
        return Err("empty thumbprint".into());
    }
    let name = HSTRING::from(store.sys_name());
    let handle = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            None,
            CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER),
            Some(PCWSTR(name.as_ptr()).as_ptr().cast::<c_void>()),
        )
    }
    .map_err(|e| e.to_string())?;

    let mut found = false;
    let mut err: Option<String> = None;
    unsafe {
        let mut prev: *const CERT_CONTEXT = std::ptr::null();
        loop {
            let ctx = CertEnumCertificatesInStore(handle, Some(prev));
            if ctx.is_null() {
                break;
            }
            if thumbprint_of(ctx) == target {
                found = true;
                // CertDeleteCertificateFromStore always frees `ctx` regardless of result.
                if let Err(e) = CertDeleteCertificateFromStore(ctx) {
                    err = Some(e.to_string());
                }
                break;
            }
            prev = ctx;
        }
        let _ = CertCloseStore(Some(handle), 0);
    }
    if let Some(e) = err {
        Err(e)
    } else if found {
        Ok(())
    } else {
        Err("certificate not found".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_root_certificates_can_be_listed() {
        let certs = list(CertScope::Machine, CertStore::Root);
        assert!(!certs.is_empty(), "expected machine root certificates");
        for c in &certs {
            assert_eq!(c.thumbprint.len(), 40);
            assert!(!c.subject.is_empty() || !c.issuer.is_empty());
        }
    }
}
