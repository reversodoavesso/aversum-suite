//! A file that only one holds at a time, among all the programs of the user. It is gone with its owner, however that ends.

use std::{fs::File, io, path::Path};

/// Holds a file until it is dropped.
pub struct Held {
    _file: File,
    #[cfg(target_os = "linux")]
    path: std::path::PathBuf,
}

/// An error when another holds it. `new`: also when the file is there.
#[cfg(windows)]
pub fn hold(path: &Path, new: bool) -> io::Result<Held> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let mut options = File::options();
    options.write(true).create(true).create_new(new).truncate(false).share_mode(0).custom_flags(DELETE_ON_CLOSE);
    options.open(path).map(|file| Held { _file: file })
}

/// An error when another holds it. (`new` tells nothing here: a file that a crash left behind has no lock, and is free.)
#[cfg(target_os = "linux")]
pub fn hold(path: &Path, _new: bool) -> io::Result<Held> {
    use std::os::unix::fs::MetadataExt;
    let file = File::options().write(true).create(true).truncate(false).open(path)?;
    file.try_lock().map_err(io::Error::from)?;
    // Its last owner may have removed the file between the two lines above: then this lock is on nothing.
    let (mine, there) = (file.metadata()?, std::fs::metadata(path)?);
    if (mine.dev(), mine.ino()) != (there.dev(), there.ino()) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Held { _file: file, path: path.to_owned() })
}

#[cfg(target_os = "linux")]
impl Drop for Held {
    fn drop(&mut self) {
        // Before the lock goes, so that it is never the file of another.
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holds_it_and_it_goes_with_them() {
        let path = std::env::temp_dir().join(format!("suite-held-{}", std::process::id()));
        for new in [false, true] {
            let first = hold(&path, new).unwrap();
            assert!(hold(&path, new).is_err() && hold(&path, false).is_err());
            drop(first);
            assert!(!path.exists());
        }
    }
}
