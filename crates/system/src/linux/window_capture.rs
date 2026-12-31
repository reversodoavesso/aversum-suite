//! Unsupported until a Linux capture provider can isolate a single allowed window.
#[derive(Clone, Debug)]
pub struct CapturedWindow {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn capture_pid(_pid: u32) -> Result<CapturedWindow, String> {
    Err("window capture is not available on this system".into())
}

#[test]
fn capture_never_substitutes_the_whole_desktop() {
    for pid in [std::process::id(), u32::MAX] {
        assert_eq!(capture_pid(pid).unwrap_err(), "window capture is not available on this system");
    }
}
