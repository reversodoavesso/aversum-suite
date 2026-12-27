//! Bytes that only this Windows account can turn back (DPAPI). Any program that runs as the user can do so too.

use anyhow::Result;
use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
};
use zeroize::Zeroizing;

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

/// Copy what Windows allocated, wipe it and give it back.
fn taken(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
    // SAFETY: Windows filled `out` with `cbData` bytes that are ours until LocalFree.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        zeroize::Zeroize::zeroize(bytes);
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        copy
    }
}

pub fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the input outlives the call and is only read.
    unsafe { CryptProtectData(&blob(bytes), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)? };
    Ok(taken(out).to_vec())
}

pub fn unprotect(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as above.
    unsafe { CryptUnprotectData(&blob(bytes), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)? };
    Ok(taken(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_sealed_comes_back_and_is_not_in_the_clear() {
        let sealed = protect(b"segredo").unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"segredo"));
        assert_eq!(&unprotect(&sealed).unwrap()[..], b"segredo");
        assert!(unprotect(b"not it").is_err());
    }
}
