//! There is no key of the user's account that every desktop has, so nothing secret is written down here.

use anyhow::{Result, bail};
use zeroize::Zeroizing;

pub fn protect(_: &[u8]) -> Result<Vec<u8>> {
    bail!("this system keeps no secrets for us")
}

pub fn unprotect(_: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    bail!("this system keeps no secrets for us")
}
