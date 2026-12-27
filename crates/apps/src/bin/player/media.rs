//! Opens a film or a song and plays it: with our own engine, or with Windows' for what ours cannot do in time or at all.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use rf_player::{Media, NullSink, Player};
use rf_win::{preview_host, sta};
use windows::Win32::Foundation::RECT;

/// Past 1080p at 60 frames a second the processor is not trusted to keep up.
const MOST_PIXELS: f64 = 1920. * 1080. * 60. * 1.05;

pub enum Opened {
    Film(Media, (f32, f32)),
    Song(Media),
    /// Windows plays it, in a window of its own over ours. The size of the picture, when known.
    Windows(Option<(f32, f32)>),
    Failed(String),
}

pub fn plays(path: &Path) -> bool {
    rf_player::can_open(path) || preview_host::is_playable(path)
}

fn too_heavy(width: u32, height: u32, fps: f64) -> bool {
    f64::from(width) * f64::from(height) * if fps > 0. { fps } else { 30. } > MOST_PIXELS
}

/// The address of a film that is still coming, which the downloads app serves on this PC. No other address is played.
pub fn coming(path: &Path) -> Option<&str> {
    path.to_str().filter(|p| p.starts_with("http://127.0.0.1:"))
}

/// Reads the file's index and its first picture: off the interface thread. `abort` stops it.
pub fn open(path: &Path, abort: Arc<AtomicBool>) -> Opened {
    if let Some(address) = coming(path) {
        let media = match rf_player::open_stream(address, address) {
            Ok(media) => media,
            Err(e) => {
                eprintln!("{e:#}");
                return Opened::Failed(t!("O download deste filme parou, ou o começo dele ainda não chegou.").into());
            }
        };
        return film(media, false);
    }
    if let Err(e) = std::fs::metadata(path) {
        let gone = e.kind() == std::io::ErrorKind::NotFound;
        return Opened::Failed(if gone { t!("O arquivo não está mais aqui.").into() } else { e.to_string() });
    }
    let windows = preview_host::is_playable(path);
    let media = match rf_player::open_abortable(path, abort) {
        Ok(media) => media,
        Err(_) if windows => return Opened::Windows(None),
        Err(e) => return Opened::Failed(format!("{e:#}")),
    };
    film(media, windows)
}

/// `windows` tells whether Windows can play it too.
fn film(media: Media, windows: bool) -> Opened {
    let Some(v) = media.info().video.clone() else { return Opened::Song(media) };
    let wide = if v.par.1 > 0 { v.par.0 as f32 / v.par.1 as f32 } else { 1. };
    let size = ((v.width as f32 * wide).max(1.), (v.height as f32).max(1.));
    if windows && too_heavy(v.width, v.height, v.frame_rate.as_f64()) && preview_host::mf_decodes(&v.codec) {
        return Opened::Windows(Some(size));
    }
    // Some kinds open and then have no picture. Windows has no decoder for H.264 in 4:4:4 either.
    match media.frame_at(0.) {
        Ok(_) => Opened::Film(media, size),
        Err(_) if windows && !(v.codec.starts_with("H.264") && v.pixel_format.contains("4:4:4")) => Opened::Windows(Some(size)),
        Err(e) => Opened::Failed(format!("{e:#}")),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub ended: bool,
}

pub enum Engine {
    Ours(Player),
    /// The path until it is first shown, where Windows starts to play it.
    Windows { path: PathBuf, shown: bool },
}

impl Engine {
    pub fn ours(media: Media) -> Self {
        let sink = rf_player::wasapi_sink().unwrap_or_else(|e| {
            eprintln!("no sound: {e:#}");
            Box::new(NullSink::new(48000, 2))
        });
        Self::Ours(Player::new(media, sink))
    }

    pub fn windows(path: PathBuf) -> Self {
        Self::Windows { path, shown: false }
    }

    pub fn play(&mut self, on: bool) {
        match self {
            Self::Ours(p) => if on { p.play() } else { p.pause() },
            Self::Windows { .. } => sta::run_preview(move |_| {
                if preview_host::media_state().is_some_and(|s| s.playing != on) {
                    preview_host::media_toggle();
                }
            }),
        }
    }

    pub fn seek(&mut self, to: f64, duration: f64) {
        match self {
            Self::Ours(p) => p.seek(to),
            Self::Windows { .. } if duration > 0. => sta::run_preview(move |_| preview_host::media_seek((to / duration).clamp(0., 1.))),
            Self::Windows { .. } => {}
        }
    }

    pub fn sound(&mut self, volume: f32, muted: bool) {
        match self {
            Self::Ours(p) => {
                p.set_volume(volume);
                p.set_mute(muted);
            }
            Self::Windows { .. } => sta::run_preview(move |_| preview_host::media_set_sound(volume, muted)),
        }
    }

    /// Puts Windows' picture over `at`, in pixels of the screen, and starts it the first time, at `start` seconds.
    pub fn place(&mut self, owner: isize, [left, top, right, bottom]: [i32; 4], start: f64) {
        let Self::Windows { path, shown } = self else { return };
        let at = RECT { left, top, right, bottom };
        if std::mem::replace(shown, true) {
            return sta::run_preview(move |_| preview_host::media_reposition(at));
        }
        let path = path.clone();
        preview_host::begin_show(owner);
        sta::run_preview(move |_| preview_host::media_play_from(owner, &path, Some(at), (start > 0.).then_some(start)));
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Self::Windows { shown: true, .. } = self {
            preview_host::detach_for_hide();
            sta::run_preview(|_| preview_host::hide());
        }
    }
}

/// What Windows' player says. Not on the interface thread.
pub async fn windows_state() -> Option<State> {
    let (tx, rx) = futures::channel::oneshot::channel();
    sta::run_preview(move |_| {
        let _ = tx.send(preview_host::media_state());
    });
    let s = rx.await.ok()??;
    let ended = s.duration > 0. && !s.playing && s.position >= s.duration - 0.3;
    Some(State { playing: s.playing, position: s.position, duration: s.duration, ended })
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_this_pc_sends_a_film() {
        use super::coming;
        use std::path::Path;
        assert!(coming(Path::new("http://127.0.0.1:5000/a/0/1/b.mkv")).is_some());
        for no in ["http://127.0.0.1.example/a.mkv", "https://a.example/a.mkv", "C:\\a.mkv"] {
            assert!(coming(Path::new(no)).is_none(), "{no}");
        }
    }

    #[test]
    fn large_films_go_to_windows() {
        assert!(!super::too_heavy(1920, 1080, 60.));
        assert!(super::too_heavy(3840, 2160, 24.));
        assert!(!super::too_heavy(1280, 720, 0.));
    }
}
