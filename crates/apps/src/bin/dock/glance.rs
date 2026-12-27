//! The volume and what plays, shown for a moment when their keys are pressed.

use crate::{edge, hint, panel_open, win};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, Context, Entity, Global, IntoElement, Render, Window, point, px};
use kit::{Glance, IconName};
use rf_win::{
    sysstatus::{Subscription, audio, hyperwatch, media},
    winkey::queue::VolumeKey,
};
use std::time::{Duration, Instant};

const WIDTH: f32 = 248.;
const HEIGHT: f32 = 52.;
const STAY: Duration = Duration::from_millis(1600);
/// One frame, so that the window comes back with its new words.
const DRAWN: Duration = Duration::from_millis(30);
/// News of the music this soon after a media key was asked for with it.
const ASKED: Duration = Duration::from_millis(1500);
const STEP: f32 = 0.02;

#[derive(Clone)]
enum Said {
    Volume { level: f32, muted: bool },
    Music { title: String, artist: String, playing: bool },
}

struct Words(Said);

impl Render for Words {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.0 {
            Said::Volume { level, muted } => {
                let icon = match (*muted, *level) {
                    (true, _) => IconName::VolumeX,
                    (_, l) if l < 0.005 => IconName::Volume,
                    (_, l) if l < 0.5 => IconName::Volume1,
                    _ => IconName::Volume2,
                };
                Glance::new(icon, t!("Volume")).level(if *muted { 0. } else { *level }).detail(if *muted { t!("Mudo").into() } else { format!("{:.0}%", level * 100.) })
            }
            Said::Music { title, artist, playing } => Glance::new(if *playing { IconName::Music } else { IconName::Pause }, title.clone()).detail(artist.clone()),
        }
    }
}

/// One window, kept and hidden.
#[derive(Default)]
struct Shown {
    made: Option<(isize, Entity<Words>)>,
    /// The level that was asked for last. Windows tells it back too late for a key that repeats.
    level: Option<(f32, bool)>,
    turn: u64,
    _watch: Option<(Subscription, media::Media)>,
}

impl Global for Shown {}

/// The level and the mute after a key.
fn turned((level, muted): (f32, bool), key: VolumeKey) -> (f32, bool) {
    match key {
        VolumeKey::Mute => (level, !muted),
        // Up brings the sound back, as in Windows.
        VolumeKey::Up => ((level + STEP).min(1.), false),
        VolumeKey::Down => ((level - STEP).max(0.), muted),
    }
}

pub fn volume(key: VolumeKey, now: Option<&audio::AudioSnapshot>, cx: &mut App) {
    let Some(now) = now.filter(|a| a.available) else { return };
    let was = cx.default_global::<Shown>().level.unwrap_or((audio::volume_to_slider(now.volume), now.muted));
    let (level, muted) = turned(was, key);
    cx.background_executor().spawn(async move {
        if level != was.0 {
            audio::set_volume(level);
        }
        if muted != was.1 {
            audio::set_muted(muted);
        }
    }).detach();
    cx.global_mut::<Shown>().level = Some((level, muted));
    show(Said::Volume { level, muted }, cx);
}

/// Follow the media keys. Windows acts on them, and shows nothing.
pub fn follow_music(cx: &mut App) {
    enum News {
        Key,
        Music(media::MediaSnapshot),
    }
    let (tx, mut rx) = mpsc::unbounded();
    let to = tx.clone();
    let keys = hyperwatch::start(move |s| {
        if s == hyperwatch::Signal::UserKey {
            let _ = to.unbounded_send(News::Key);
        }
    });
    let music = media::subscribe(move |m| {
        let _ = tx.unbounded_send(News::Music(m.clone()));
    });
    cx.default_global::<Shown>()._watch = Some((keys, music));
    cx.spawn(async move |cx| {
        let (mut pressed, mut last) = (None::<Instant>, None);
        while let Some(news) = rx.next().await {
            match news {
                News::Key => pressed = Some(Instant::now()),
                News::Music(m) => {
                    let now = m.session.map(|s| (s.title, s.artist, s.playing));
                    if now != last && pressed.is_some_and(|p| p.elapsed() < ASKED) && let Some((title, artist, playing)) = now.clone().filter(|n| !n.0.is_empty()) {
                        cx.update(|cx| show(Said::Music { title, artist, playing }, cx));
                    }
                    last = now;
                }
            }
        }
    }).detach();
}

fn show(said: Said, cx: &mut App) {
    // The quick settings and the sound panel show it themselves.
    if panel_open(cx) {
        return;
    }
    let shown = cx.default_global::<Shown>();
    shown.turn += 1;
    let turn = shown.turn;
    let Some(screen) = win::screen() else { return };
    let scale = kit::style::current().text_scale().max(1.);
    let (width, height) = (WIDTH * scale, HEIGHT * scale);
    let dock = edge::dock();
    let mut bounds = edge::beside(&screen, &dock, edge::middle(), width, height);
    if dock.edge.upright() {
        // At a side it would hide what the user looks at. The foot of the screen is free.
        bounds.origin = point(px(screen.left + (screen.width - width) / 2.), px(screen.top + screen.height - height) - bounds.size.height);
    }
    let made = match cx.global::<Shown>().made.clone() {
        Some(made) => made,
        None => {
            let Some(made) = hint::quiet(bounds, cx, Words(said.clone())) else { return };
            cx.global_mut::<Shown>().made = Some(made.clone());
            made
        }
    };
    let (hwnd, words) = made;
    words.update(cx, |w, cx| {
        w.0 = said;
        cx.notify();
    });
    win::place(hwnd, edge::device(bounds, screen.scale));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(DRAWN).await;
        rf_win::window::look_active(hwnd);
        rf_win::dock::island::raise(hwnd);
        rf_win::window::set_cloaked(hwnd, false);
        cx.background_executor().timer(STAY).await;
        cx.update(|cx| {
            let shown = cx.global_mut::<Shown>();
            if shown.turn == turn {
                shown.level = None;
                rf_win::window::set_cloaked(hwnd, true);
            }
        });
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_brings_the_sound_back_and_down_does_not() {
        assert_eq!(turned((0.5, true), VolumeKey::Up), (0.52, false));
        assert_eq!(turned((0.01, true), VolumeKey::Down), (0., true));
        assert_eq!(turned((0.99, false), VolumeKey::Up), (1., false));
        assert_eq!(turned((0.3, false), VolumeKey::Mute), (0.3, true));
    }
}
