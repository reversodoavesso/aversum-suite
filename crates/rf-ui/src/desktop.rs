/// Whether the desktop blends windows with what is behind them. Always on Windows and under Wayland. Under X11 only while a compositor
/// runs, and GPUI takes any window manager for one. Without it a window with our frame has black around it, so there it gets a plain one.
/// Asked once: a window that is open keeps the frame it has.
pub fn blends() -> bool {
    #[cfg(not(target_os = "linux"))]
    return true;
    #[cfg(target_os = "linux")]
    {
        static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ANSWER.get_or_init(|| std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty()) || composited().unwrap_or(false))
    }
}

/// A compositor owns the selection `_NET_WM_CM_Sn` of its screen: that is how the standard for window managers says it is told.
#[cfg(target_os = "linux")]
fn composited() -> Option<bool> {
    use x11rb::protocol::xproto::ConnectionExt;
    let (x, screen) = x11rb::connect(None).ok()?;
    let atom = x.intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes()).ok()?.reply().ok()?.atom;
    Some(x.get_selection_owner(atom).ok()?.reply().ok()?.owner != x11rb::NONE)
}
