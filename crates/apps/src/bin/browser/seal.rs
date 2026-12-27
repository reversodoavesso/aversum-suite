//! Encryption of what leaves this PC, and of the keys that stay on it.
//!
//! The copy in the cloud is sealed with AES-256-GCM. Its key comes from the user's phrase through Argon2id, so
//! whoever holds the file, Google included, cannot read it without the phrase. On this PC the key is kept with DPAPI:
//! only this Windows account can open it, but so can any program that runs as the user.

use crate::vault::Secret;
use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use anyhow::{Context as _, Result, anyhow, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, prelude::BASE64_STANDARD as B64};
use serde::{Deserialize, Serialize};
use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
};
use zeroize::Zeroizing;

/// It stands for the cipher and for the Argon2 costs below: change one and this must change too.
const FORMAT: u32 = 1;
const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;

pub type Salt = [u8; 16];

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0; N];
    getrandom::fill(&mut out).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(out)
}

#[derive(Clone)]
pub struct Key {
    pub salt: Salt,
    key: Zeroizing<[u8; 32]>,
}

/// The file in the cloud.
#[derive(Serialize, Deserialize)]
pub struct Sealed {
    format: u32,
    salt: String,
    nonce: String,
    data: String,
}

pub enum Unsealed {
    Open(Zeroizing<Vec<u8>>),
    /// Sealed with another phrase, or changed by someone.
    Closed,
}

impl Key {
    /// Slow on purpose, and takes 64 MB while it runs.
    pub fn from_phrase(phrase: &str, salt: Salt) -> Result<Self> {
        let params = Params::new(MEMORY_KIB, PASSES, 1, Some(32)).map_err(|e| anyhow!("argon2: {e}"))?;
        let mut key = Zeroizing::new([0; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(phrase.trim().as_bytes(), &salt, &mut key[..])
            .map_err(|e| anyhow!("argon2: {e}"))?;
        Ok(Self { salt, key })
    }

    pub fn seal(&self, plain: &[u8]) -> Result<Sealed> {
        let nonce: [u8; 12] = random()?;
        let data = self.cipher()?.encrypt(&nonce.into(), Payload { msg: plain, aad: &aad(&self.salt) }).map_err(|_| anyhow!("sealing failed"))?;
        Ok(Sealed { format: FORMAT, salt: B64.encode(self.salt), nonce: B64.encode(nonce), data: B64.encode(data) })
    }

    pub fn open(&self, sealed: &Sealed) -> Result<Unsealed> {
        if sealed.salt()? != self.salt {
            return Ok(Unsealed::Closed);
        }
        let nonce: [u8; 12] = B64.decode(&sealed.nonce)?.try_into().map_err(|_| anyhow!("wrong nonce length"))?;
        let data = B64.decode(&sealed.data)?;
        Ok(match self.cipher()?.decrypt(&nonce.into(), Payload { msg: &data, aad: &aad(&self.salt) }) {
            Ok(plain) => Unsealed::Open(Zeroizing::new(plain)),
            Err(_) => Unsealed::Closed,
        })
    }

    fn cipher(&self) -> Result<Aes256Gcm> {
        Aes256Gcm::new_from_slice(&self.key[..]).map_err(|_| anyhow!("wrong key length"))
    }

    /// For `protect`.
    pub fn to_text(&self) -> Secret {
        let mut both = Zeroizing::new([0; 48]);
        both[..16].copy_from_slice(&self.salt);
        both[16..].copy_from_slice(&self.key[..]);
        Zeroizing::new(B64.encode(&both[..]))
    }

    pub fn from_text(text: &str) -> Result<Self> {
        let both = Zeroizing::new(B64.decode(text)?);
        ensure!(both.len() == 48, "wrong key length");
        let mut key = Zeroizing::new([0; 32]);
        key.copy_from_slice(&both[16..]);
        Ok(Self { salt: both[..16].try_into()?, key })
    }
}

fn aad(salt: &Salt) -> Vec<u8> {
    [b"browser bookmarks 1 ".as_slice(), salt].concat()
}

impl Sealed {
    /// `Ok(None)` when a newer version of this program wrote it.
    pub fn read(text: &str) -> Result<Option<Self>> {
        #[derive(Deserialize)]
        struct Head {
            format: u32,
        }
        let head: Head = serde_json::from_str(text).context("not a sealed file")?;
        if head.format > FORMAT { Ok(None) } else { Ok(Some(serde_json::from_str(text)?)) }
    }

    pub fn salt(&self) -> Result<Salt> {
        B64.decode(&self.salt)?.try_into().map_err(|_| anyhow!("wrong salt length"))
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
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

/// Text that only this Windows account can turn back.
pub fn protect(text: &str) -> Result<String> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the input outlives the call and is only read.
    unsafe { CryptProtectData(&blob(text.as_bytes()), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)? };
    Ok(B64.encode(&taken(out)[..]))
}

pub fn unprotect(text: &str) -> Result<Secret> {
    let data = B64.decode(text.trim())?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as above.
    unsafe { CryptUnprotectData(&blob(&data), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)? };
    Ok(Zeroizing::new(std::str::from_utf8(&taken(out))?.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_phrase_opens_it() {
        let key = Key::from_phrase("uma frase bem comprida", random().unwrap()).unwrap();
        let sealed = key.seal(b"https://segredo.com").unwrap();
        let text = serde_json::to_string(&sealed).unwrap();
        assert!(!text.contains("segredo"));
        let back = Sealed::read(&text).unwrap().unwrap();

        // As on another PC, which has only the file and the phrase.
        let same = Key::from_phrase(" uma frase bem comprida ", back.salt().unwrap()).unwrap();
        assert!(matches!(same.open(&back).unwrap(), Unsealed::Open(p) if *p == b"https://segredo.com"));
        let wrong = Key::from_phrase("outra frase bem comprida", back.salt().unwrap()).unwrap();
        assert!(matches!(wrong.open(&back).unwrap(), Unsealed::Closed));

        let mut changed = B64.decode(&back.data).unwrap();
        changed[0] ^= 1;
        assert!(matches!(key.open(&Sealed { data: B64.encode(changed), ..back }).unwrap(), Unsealed::Closed));
        // The same text never looks the same twice.
        assert_ne!(key.seal(b"x").unwrap().data, key.seal(b"x").unwrap().data);
    }

    #[test]
    fn a_newer_format_is_not_guessed_at() {
        assert!(Sealed::read(r#"{"format":2,"other":true}"#).unwrap().is_none());
        assert!(Sealed::read("{}").is_err());
    }

    #[test]
    fn keys_on_this_pc_are_not_in_the_clear() {
        let key = Key { salt: [7; 16], key: Zeroizing::new([9; 32]) };
        let text = key.to_text();
        let kept = protect(&text).unwrap();
        assert!(!kept.contains(text.as_str()));
        let back = Key::from_text(&unprotect(&kept).unwrap()).unwrap();
        assert!(back.salt == key.salt && back.key == key.key);
        assert!(unprotect("bm90IGl0").is_err());
    }
}
