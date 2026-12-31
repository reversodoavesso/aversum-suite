//! What more than one app needs: files kept safely, search ranking and the clock.

#[macro_use]
extern crate lang;

use std::{fs, path::{Path, PathBuf}};

pub use kit::files::{SUITE, data_dir, write_whole};

#[cfg(windows)]
pub mod bluetooth_list;
pub mod calc;
pub mod canvas2d;
pub mod creative;
pub mod desktops;
pub mod dock;
pub mod folder;
pub mod ics;
#[cfg(windows)]
pub mod icons;
pub mod marks;
pub mod mcp_image;
pub mod pages;
#[cfg(windows)]
pub mod pdf_text;
pub mod picture;
pub mod plan;
pub mod ring;
pub mod roster;
pub mod shortcuts;
pub mod snap;
pub mod text_file;
pub mod tiling;
#[cfg(windows)]
pub mod updates;
#[cfg(windows)]
pub mod wifi_list;
mod said;
pub mod words;

/// What the user chose for the shell, in `settings.json`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Tile the open windows. Off, windows behave as Windows has them.
    pub tiling: bool,
    /// Pixels between tiled windows.
    pub gap: i32,
    /// Windows fit into halves and quarters of the screen at its edges and with Win and the arrows. Not while they are tiled.
    pub snap: bool,
    /// The dock answers the Windows key and its shortcuts.
    pub keys: bool,
    /// Alt+Tab and Win+Tab show the dock's own switcher.
    pub switcher: bool,
    /// The icons other programs keep beside the clock.
    pub tray: bool,
    /// Those of them that are always in sight.
    pub tray_shown: Vec<String>,
    /// Optional city name for the dock's weather card (empty = disabled unless location is on).
    #[serde(default)]
    pub weather_city: String,
    /// Allow the dock's weather card to use Windows' approximate location.
    #[serde(default)]
    pub weather_location: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tiling: false,
            gap: 8,
            snap: true,
            keys: true,
            switcher: true,
            tray: true,
            tray_shown: Vec::new(),
            weather_city: String::new(),
            weather_location: false,
        }
    }
}

impl Settings {
    pub const WIDEST_GAP: i32 = 64;

    fn file() -> PathBuf {
        data_dir().join("settings.json")
    }

    /// The defaults when there is no file or it cannot be read.
    pub fn load() -> Self {
        let mut found: Self = kit::files::read_json(&Self::file()).unwrap_or_default();
        found.gap = found.gap.clamp(0, Self::WIDEST_GAP);
        found
    }

    /// Changes them as they are on disk now, for the dock and the settings app both write them. Gives what is kept from now on. Blocks.
    pub fn change(change: impl FnOnce(&mut Self)) -> Self {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut now = Self::load();
        change(&mut now);
        now.save();
        now
    }

    fn save(&self) {
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        if let Err(e) = write_whole(&Self::file(), &text) {
            eprintln!("settings were not saved: {e}");
        }
    }
}

/// The name Windows knows the notices of the downloads app by. The setup registers it.
pub fn downloads_app_id() -> String {
    format!("{SUITE}.Downloads")
}

/// Another program of the suite, in the folder of this one: by its installed name, `{} Name.exe`, or as it was built.
pub fn beside(built: &str, installed: &str) -> Option<PathBuf> {
    found([&format!("{SUITE} {installed}"), built])
}

/// The first of these programs that is beside this one. Only Windows has the `.exe` of their names.
fn found(names: [&str; 2]) -> Option<PathBuf> {
    let here = std::env::current_exe().ok()?;
    names.into_iter().map(|n| here.with_file_name(if cfg!(windows) { n } else { n.trim_end_matches(".exe") })).find(|p| p.is_file())
}

/// Starts a program that goes on by itself.
pub fn start(command: &mut std::process::Command) -> std::io::Result<()> {
    #[cfg_attr(windows, allow(unused_mut, unused_variables))]
    let mut child = command.spawn()?;
    // Elsewhere a program that ended stays in the list until who started it asks.
    #[cfg(not(windows))]
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Show a file selected in its folder: in the suite's file manager when it is installed beside the dock, else in Windows' own.
/// Blocks: call it off the interface thread.
#[cfg(windows)]
pub fn reveal(path: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    let ours = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("current").join(format!("{}.exe", SUITE)))).filter(|p| p.exists());
    // A path holds no quotes, so quoting it is enough.
    let done = match ours {
        Some(exe) => std::process::Command::new(exe).raw_arg(format!("--select \"{}\"", path.display())).spawn(),
        None => std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn(),
    };
    if let Err(e) = done {
        eprintln!("the folder did not open: {e}");
    }
}

/// Opens the folder of a file. Blocks: call it off the interface thread.
#[cfg(not(windows))]
pub fn reveal(path: &std::path::Path) {
    if let Err(e) = system::shell::open(path.parent().unwrap_or(path)) {
        eprintln!("the folder did not open: {e}");
    }
}

/// Lower case without Latin accents, so that "musica" finds "Música".
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| {
            Some(match c {
                'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
                'ú' | 'ù' | 'û' | 'ü' => 'u',
                'ç' => 'c',
                'ñ' => 'n',
                // Combining marks, for names stored decomposed.
                '\u{300}'..='\u{36f}' => return None,
                c => c,
            })
        })
        .collect()
}

/// How well `name` answers `query`, higher first. Both must already be folded.
pub fn score(name: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(0);
    }
    if name == query {
        return Some(100);
    }
    if name.starts_with(query) {
        return Some(80);
    }
    let words = || name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    if words().any(|w| w.starts_with(query)) {
        return Some(60);
    }
    let initials: String = words().filter_map(|w| w.chars().next()).collect();
    if query.chars().count() > 1 && initials.starts_with(query) {
        return Some(50);
    }
    if name.contains(query) {
        return Some(40);
    }
    // Every word typed starts some word of the name, in any order.
    let mut typed = query.split_whitespace().peekable();
    typed.peek()?;
    typed.all(|t| words().any(|w| w.starts_with(t))).then_some(30)
}


fn folder_note(app: &str) -> PathBuf {
    data_dir().join("folders").join(app)
}

/// The folder where an app keeps what the user makes: the one the user chose, or `name` in `base`. That one has its name in the language of the
/// first time, and keeps it after another language is chosen: `folders` holds which it was.
pub fn own_folder(app: &str, base: PathBuf, name: &'static str) -> PathBuf {
    let note = folder_note(app);
    if let Some(kept) = fs::read_to_string(&note).ok().map(PathBuf::from).filter(|p| p.is_dir()) {
        return kept;
    }
    let native = base.join(name);
    if native.is_dir() {
        return native;
    }
    let folder = base.join(lang::say(name));
    if !lang::is_native() && let Err(e) = write_whole(&note, &folder.to_string_lossy()) {
        eprintln!("the folder of {app} is not remembered: {e}");
    }
    folder
}

/// The user chose where an app keeps its files. Those of the old folder stay there.
pub fn choose_folder(app: &str, folder: &Path) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    write_whole(&folder_note(app), &folder.to_string_lossy())
}

/// Where downloads go: the folder chosen in the downloads app, else Windows' own. The browser and what comes from nearby use it too.
pub fn downloads_folder() -> PathBuf {
    #[derive(serde::Deserialize)]
    struct Kept {
        #[serde(default)]
        folder: PathBuf,
    }
    let chosen = fs::read_to_string(data_dir().join("downloads.json")).ok().and_then(|t| serde_json::from_str::<Kept>(&t).ok()).map(|k| k.folder);
    chosen.filter(|f| f.is_dir()).or_else(dirs::download_dir).unwrap_or_else(data_dir)
}

/// Now, as it goes in the name of a file: `2026-07-31 14.05.09`.
pub fn now_for_a_file() -> String {
    let t = system::dock::clock::local_time();
    format!("{}-{:02}-{:02} {:02}.{:02}.{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

/// How long, as a player shows it: `4:05`, `1:04:05`.
pub fn span(seconds: f64) -> String {
    let t = seconds.max(0.) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// The name of a file, for a title.
pub fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Whether the dock runs, which rings the alarms and shows the notices of events while their windows are closed.
pub fn dock_runs() -> bool {
    system::single_instance::app_runs(dock::app_name())
}

/// Volume of the PC. Raising it brings back a sound that was off: nobody raises what they want silent.
#[cfg(windows)]
pub fn set_volume(level: f32) {
    use rf_win::sysstatus::audio;
    audio::set_volume(level.clamp(0., 1.));
    if level > 0. {
        audio::set_muted(false);
    }
}

pub struct Clock {
    /// 21:07
    pub time: String,
    /// 25 dez.
    pub day: String,
    /// sex., 25 dez.
    pub short: String,
    /// sexta-feira, 25 de dezembro
    pub long: String,
    /// Until the time above is out of date.
    pub next: std::time::Duration,
}

pub fn clock() -> Clock {
    clock_with(false)
}

/// With the seconds, or without.
pub fn clock_with(seconds: bool) -> Clock {
    use lang::dates;
    use system::dock::clock::{local_time, ms_until_next_minute, weekday_mon0};
    let t = local_time();
    let week = weekday_mon0(t.year, t.month, t.day);
    let (year, month, day) = (i32::from(t.year), t.month as u8, t.day as u8);
    let short = dates::month_day_short(year, month, day);
    let left = u64::from(ms_until_next_minute(&t));
    Clock {
        time: dates::clock(t.hour as u8, t.minute as u8, seconds.then(|| ((59_999 - left.min(59_999)) / 1000) as u8)),
        short: format!("{}, {short}", dates::day_short(week)),
        day: short,
        long: format!("{}, {}", dates::day(week), dates::month_day(year, month, day)),
        next: std::time::Duration::from_millis(if seconds { left % 1000 } else { left }.max(20)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_and_case_do_not_matter() {
        assert_eq!(fold("Música CONFIGURAÇÕES"), "musica configuracoes");
        assert_eq!(fold("Mu\u{301}sica"), "musica");
    }

    #[test]
    fn better_matches_rank_higher() {
        let rank = |name: &str| score(&fold(name), "code");
        assert!(rank("Code") > rank("Code Insiders"));
        assert!(rank("Code Insiders") > rank("Visual Studio Code"));
        assert!(rank("Visual Studio Code") > rank("Barcode"));
        assert_eq!(rank("Chrome"), None);
        assert_eq!(score("visual studio code", "vsc"), Some(50));
        assert_eq!(score("visual studio code", "code vis"), Some(30));
        assert_eq!(score("paint", " "), None);
    }

    #[test]
    fn a_file_is_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("suite-test-{}", std::process::id()));
        let file = dir.join("a.txt");
        write_whole(&file, "one").unwrap();
        write_whole(&file, "dois é").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "dois é");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
