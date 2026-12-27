//! Files that are not written from start to end.

use std::{fs::File, io};

/// Room that nothing was written to takes none on the disk. Linux has every file so.
pub fn sparse(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE}};
        // SAFETY: the handle is open for as long as `file` is, and this control takes and gives no data.
        unsafe { DeviceIoControl(HANDLE(file.as_raw_handle()), FSCTL_SET_SPARSE, None, 0, None, 0, None, None) }?;
    }
    #[cfg(not(windows))]
    let _ = file;
    Ok(())
}
