//! The look every app of the suite shares, in `style.json`. A change made in one app shows in all of them at once:
//! each app watches the file and draws again when it changes. Nothing polls, so an idle app stays idle.
//!
//! The themes are in [`crate::theme`]. Light and dark are not here. They are Windows' own setting, which every app already follows.

use std::{
    path::PathBuf,
    sync::{
        Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures::StreamExt;
use gpui::{App, Window, WindowBackgroundAppearance, px};
use rf_ui::scrollbar::ScrollbarMode;
use serde::{Deserialize, Serialize};

use crate::{
    files::{data_dir, write_whole},
    theme::{THEMES, Theme},
};

/// Colours offered for the accent. None of them is the neutral look.
pub const ACCENTS: [u32; 7] = [0x4C9AFF, 0x2BB5A6, 0x4CB782, 0xE5A000, 0xEB6F5C, 0xD96BB0, 0x9B7BEA];

/// Text sizes offered, in percent.
pub const TEXT: [u16; 4] = [90, 100, 112, 125];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corners {
    Square,
    #[default]
    Soft,
    Round,
}

impl Corners {
    fn scale(self) -> f32 {
        match self {
            Self::Square => 0.,
            Self::Soft => 1.,
            Self::Round => 1.6,
        }
    }
}

/// What a window is made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    /// What is behind the window, blurred.
    #[default]
    Glass,
    /// The tone of the wallpaper only: calmer, and lighter on the graphics card.
    Mica,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    /// As Windows' accessibility settings say.
    #[default]
    System,
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    /// The id of one of [`crate::theme::THEMES`]. One that is not known is worn as the first.
    pub theme: String,
    #[serde(deserialize_with = "lenient")]
    pub material: Material,
    /// The interface font, or none for Windows' own. One that is not installed counts as none.
    pub font: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub motion: Motion,
    /// Scroll bars stay in sight instead of coming with the pointer.
    pub bars: bool,
    /// How much of what is behind a window shows, 0 to 100. 0 is solid.
    pub clear: u8,
    /// `#RRGGBB`, or none for the neutral look.
    #[serde(with = "hex")]
    pub accent: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    pub corners: Corners,
    /// Percent of the usual size, 75 to 125.
    pub text: u16,
    /// The tag of the language of the suite, such as `de`, or none for Windows' own.
    pub language: Option<String>,
    /// When it was chosen, in milliseconds. The newest choice wins, so an app that hears of an older one keeps its own.
    stamp: u64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            theme: THEMES[0].id.into(), material: Material::default(), font: None, motion: Motion::default(), bars: false,
            clear: 50, accent: None, corners: Corners::default(), text: 100, language: None, stamp: 0,
        }
    }
}

/// A choice this version does not know is the usual one: the rest of the file still counts.
fn lenient<'de, D: serde::Deserializer<'de>, T: Default + serde::de::DeserializeOwned>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

mod hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(color: &Option<u32>, s: S) -> Result<S::Ok, S::Error> {
        match color {
            Some(c) => s.serialize_str(&format!("#{c:06X}")),
            None => s.serialize_none(),
        }
    }

    /// Text that is no colour is no colour: the rest of the file still counts.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
        let text = Option::<String>::deserialize(d)?;
        Ok(text.and_then(|t| {
            let t = t.trim().trim_start_matches('#').to_owned();
            (t.len() == 6 && t.is_ascii()).then(|| u32::from_str_radix(&t, 16).ok()).flatten()
        }))
    }
}

impl Style {
    fn tidy(mut self) -> Self {
        self.clear = self.clear.min(100);
        self.text = self.text.clamp(75, 125);
        self.accent = self.accent.map(|c| c & 0xFF_FFFF);
        self
    }

    fn same_look(&self, other: &Self) -> bool {
        Self { stamp: 0, ..self.clone() } == Self { stamp: 0, ..other.clone() }
    }

    /// Whether `heard`, read from the file, takes the place of this one. An equal stamp is an edit by hand.
    fn gives_way_to(&self, heard: &Self) -> bool {
        heard.stamp >= self.stamp && !self.same_look(heard)
    }

    pub fn theme(&self) -> &'static Theme {
        crate::theme::by_id(&self.theme)
    }

    /// The transparency as worn: none in a solid window, and as much as can be read through where nothing blurs what is behind.
    pub fn glass(&self) -> u8 {
        if self.material == Material::Solid || self.theme().solid {
            return 0;
        }
        match behind() {
            Behind::Blurred => self.clear,
            Behind::Sharp => closed(self.clear),
            Behind::Nothing => 0,
        }
    }

    /// The text size as a factor of the usual one, for measures given in pixels.
    pub fn text_scale(&self) -> f32 {
        f32::from(self.text) / 100.
    }
}

static CURRENT: RwLock<Option<Style>> = RwLock::new(None);
static HOOK: OnceLock<fn(&mut App)> = OnceLock::new();

fn file() -> PathBuf {
    data_dir().join("style.json")
}

/// The look in use. The defaults until `load` finds a file.
pub fn current() -> Style {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// The look the user chose, or none when nobody chose one yet.
pub fn chosen() -> Option<Style> {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn keep(style: Style) {
    rf_ui::tokens::radius::set_scale(style.corners.scale());
    lang::choose(style.language.as_deref());
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(style);
}

fn read() -> Option<Style> {
    let text = std::fs::read_to_string(file()).ok()?;
    serde_json::from_str::<Style>(&text).map_err(|e| eprintln!("style: {e}")).ok().map(Style::tidy)
}

/// Read the file into this process. Called before the first window, so that no window opens in another look.
pub fn load() {
    if let Some(found) = read()
        && current().gives_way_to(&found)
    {
        keep(found);
    } else if chosen().is_none() {
        lang::choose(None);
    }
}

/// Change the look here at once, and in the other apps as soon as they hear of the file.
pub fn set(cx: &mut App, change: impl FnOnce(&mut Style)) {
    let old = current();
    let mut new = old.clone();
    change(&mut new);
    let mut new = new.tidy();
    if new.same_look(&old) {
        return;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    new.stamp = now.max(old.stamp + 1);
    keep(new.clone());
    save(new);
    changed(cx);
}

/// The look of a new user. The language is not part of it.
pub fn reset(cx: &mut App) {
    set(cx, |s| *s = Style { language: s.language.take(), ..Style::default() });
}

/// One thread writes, in order. While a slider moves, only the newest value reaches the disk.
fn save(style: Style) {
    static WRITER: Mutex<Option<mpsc::Sender<Style>>> = Mutex::new(None);
    let mut writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let to = writer.get_or_insert_with(|| {
        let (tx, rx) = mpsc::channel::<Style>();
        std::thread::spawn(move || {
            while let Ok(mut style) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    style = newer;
                }
                let text = serde_json::to_string_pretty(&style).unwrap_or_default();
                if let Err(e) = write_whole(&file(), &text) {
                    eprintln!("the style was not saved: {e}");
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        tx
    });
    let _ = to.send(style);
}

fn changed(cx: &mut App) {
    if let Some(hook) = HOOK.get() {
        hook(cx);
    }
}

/// Call `hook` whenever the look changes, here or in another app. `kit::run` does this for apps built on the kit.
pub fn follow(cx: &mut App, hook: fn(&mut App)) {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    let _ = HOOK.set(hook);
    if WATCHING.swap(true, Ordering::Relaxed) {
        return;
    }
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<Style>();
    std::thread::spawn(move || {
        watch(|| {
            // Another app may hold the file for a moment.
            let found = (0..5).find_map(|i| {
                std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 10 }));
                read()
            });
            found.is_none_or(|style| tx.unbounded_send(style).is_ok())
        })
    });
    cx.spawn(async move |cx| {
        while let Some(mut heard) = rx.next().await {
            while let Ok(newer) = rx.try_recv() {
                heard = newer;
            }
            if current().gives_way_to(&heard) {
                keep(heard);
                cx.update(changed);
            }
        }
    })
    .detach();
}

/// Call `look` now and after every change in the suite's folder, until it says to stop. The thread sleeps in between.
#[cfg(windows)]
fn watch(look: impl Fn() -> bool) {
    use windows::{
        Win32::{
            Foundation::WAIT_OBJECT_0,
            Storage::FileSystem::{
                FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification,
                FindFirstChangeNotificationW, FindNextChangeNotification,
            },
            System::Threading::{INFINITE, WaitForSingleObject},
        },
        core::HSTRING,
    };
    let dir = data_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return eprintln!("the style is not followed: {e}");
    }
    // SAFETY: the handle is ours, valid until it is closed below, and used on this thread only.
    unsafe {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
        let change = match FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, what) {
            Ok(h) => h,
            Err(e) => return eprintln!("the style is not followed: {e}"),
        };
        // Looking after the handle exists leaves no gap in which a change goes unheard.
        while look() {
            if WaitForSingleObject(change, INFINITE) != WAIT_OBJECT_0 || FindNextChangeNotification(change).is_err() {
                break;
            }
        }
        let _ = FindCloseChangeNotification(change);
    }
}

/// The same where there is no such wait in common: it looks when a file of the folder is newer, every second.
#[cfg(not(windows))]
fn watch(look: impl Fn() -> bool) {
    let newest = || std::fs::read_dir(data_dir()).ok()?.flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max();
    let mut last = newest();
    while look() {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = newest();
            if now != last {
                last = now;
                break;
            }
        }
    }
}

/// Square or round the frame Windows draws around a window.
pub fn frame_corners(hwnd: isize, corners: Corners) {
    #[cfg(windows)]
    if hwnd != 0 {
        use windows::Win32::{
            Foundation::HWND,
            Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute},
        };
        let v = if corners == Corners::Square { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
        // SAFETY: the attribute is read from `v`, whose size is given. A stale handle only makes the call fail.
        unsafe {
            let _ = DwmSetWindowAttribute(
                HWND(hwnd as *mut _), DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const v).cast(), size_of_val(&v) as u32,
            );
        }
    }
}

/// What shows through a window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// What is behind it, blurred: Windows, and some desktops of Linux.
    Blurred,
    /// What is behind it, as it is.
    Sharp,
    /// Nothing: a desktop of Linux that does not blend windows.
    Nothing,
}

/// KDE blurs for whoever asks through Wayland. For the others there is nobody to ask, so `SUITE_BLUR=1` says that this desktop does.
fn behind() -> Behind {
    static BLURS: OnceLock<bool> = OnceLock::new();
    if cfg!(windows) {
        return Behind::Blurred;
    }
    if !rf_ui::blends() {
        return Behind::Nothing;
    }
    let set = |name| std::env::var(name).unwrap_or_default();
    let blurs = *BLURS.get_or_init(|| match set("SUITE_BLUR").as_str() {
        "" => !set("WAYLAND_DISPLAY").is_empty() && set("XDG_CURRENT_DESKTOP").split(':').any(|d| d.eq_ignore_ascii_case("kde")),
        said => said != "0",
    });
    if blurs { Behind::Blurred } else { Behind::Sharp }
}

/// Whether the glass brings its own film. Windows lays one over what it blurs, and the desktops of Linux blur alone.
pub(crate) fn films() -> bool {
    !cfg!(windows) && behind() == Behind::Blurred
}

/// The transparency for glass with nothing blurred behind it.
pub(crate) const fn closed(clear: u8) -> u8 {
    clear / 6
}

/// What an app's window asks the system to draw behind it. The palette alone makes a window solid.
pub fn backdrop() -> WindowBackgroundAppearance {
    if behind() == Behind::Nothing {
        return WindowBackgroundAppearance::Opaque;
    }
    let style = current();
    match style.material {
        // (elsewhere it would be a window with nothing blurred)
        Material::Mica if cfg!(windows) && !style.theme().solid => WindowBackgroundAppearance::MicaBackdrop,
        _ => WindowBackgroundAppearance::Blurred,
    }
}

/// Whether things may move on their way to another place or size.
pub fn moves(cx: &App) -> bool {
    !cx.reduce_motion() && (cx.global::<rf_ui::Theme>().animations)()
}

/// How the scroll bars of a list or a page show.
pub fn scrollbars() -> ScrollbarMode {
    if current().bars { ScrollbarMode::Always } else { ScrollbarMode::Hover }
}

/// Give one window the shared text size, corners and material. `kit::open` calls it.
pub fn dress(window: &mut Window) {
    window.set_background_appearance(backdrop());
    fit(window);
}

/// The text size and the corners alone, for a surface with no frame, which is always glass. `kit::popup` calls it.
pub fn fit(window: &mut Window) {
    let style = current();
    window.set_rem_size(px(16. * style.text_scale()));
    if !window.is_fullscreen() {
        frame_corners(crate::hwnd(window), style.corners);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_survives_the_file() {
        let style = Style {
            theme: "mata".into(), material: Material::Mica, font: Some("Verdana".into()), motion: Motion::Off, bars: true,
            clear: 80, accent: Some(0x0A9AFF), corners: Corners::Round, text: 112, stamp: 7,
            language: Some("de".into()),
        };
        let text = serde_json::to_string(&style).unwrap();
        assert!(text.contains("#0A9AFF"), "{text}");
        assert_eq!(serde_json::from_str::<Style>(&text).unwrap(), style);
    }

    #[test]
    fn a_file_edited_by_hand_cannot_break_the_look() {
        let read = |t: &str| serde_json::from_str::<Style>(t).unwrap().tidy();
        assert_eq!(read("{}"), Style::default());
        assert_eq!(read(r#"{"accent":"blue","text":900,"clear":250}"#), Style { clear: 100, text: 125, ..Style::default() });
        assert_eq!(read(r#"{"accent":null,"text":1}"#).text, 75);
        assert_eq!(read(r#"{"material":"wood","corners":3,"motion":null,"clear":10}"#), Style { clear: 10, ..Style::default() });
        assert_eq!(read(r#"{"theme":"from another version"}"#).theme().id, "vidro");
        assert_eq!(read(r#"{"material":"solid","clear":80}"#).glass(), 0);
    }

    #[test]
    fn the_newest_choice_wins() {
        let at = |clear, stamp| Style { clear, stamp, ..Style::default() };
        assert!(at(50, 5).gives_way_to(&at(60, 6)));
        assert!(!at(50, 5).gives_way_to(&at(60, 4)), "an echo of an older value");
        assert!(at(50, 5).gives_way_to(&at(60, 5)), "an edit by hand");
        assert!(!at(50, 5).gives_way_to(&at(50, 9)), "nothing to draw again");
    }
}
