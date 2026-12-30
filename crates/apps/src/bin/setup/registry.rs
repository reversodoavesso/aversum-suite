//! Puts programs of the suite in the place of Windows' own for this user, and takes them back out, each by itself.
//!
//! Only this user's registry is written. What was there before is kept in `before.json` and put back.
//!
//! Windows lets nobody but the user choose the default app for a kind of file. This only offers ours: the choice is
//! made in Settings › Default apps.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use windows::Win32::UI::{
    Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
    WindowsAndMessaging::{
        SPI_SETSCREENSAVEACTIVE, SPI_SETSCREENSAVETIMEOUT, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
    },
};
use windows_registry::CURRENT_USER;

use super::{catalog, place};

const DESKTOP: &str = r"Control Panel\Desktop";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const REGISTERED: &str = r"Software\RegisteredApplications";
const CLASSES: &str = r"Software\Classes";

const SAVER: [&str; 4] = ["SCRNSAVE.EXE", "ScreenSaveActive", "ScreenSaverIsSecure", "ScreenSaveTimeOut"];
/// Seconds, for a PC that had no screen saver.
const TIMEOUT: u32 = 600;

const IMAGES: [&str; 9] = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".tif", ".tiff"];
const TEXTS: [&str; 12] = [".txt", ".log", ".md", ".ini", ".cfg", ".conf", ".csv", ".json", ".xml", ".yaml", ".yml", ".toml"];
const FILMS: [&str; 13] = [".mp4", ".m4v", ".mov", ".mkv", ".webm", ".avi", ".wmv", ".mpg", ".mpeg", ".ts", ".m2ts", ".mts", ".3gp"];
const SONGS: [&str; 8] = [".mp3", ".wav", ".m4a", ".aac", ".flac", ".wma", ".ogg", ".opus"];
const PAPERS: [&str; 1] = [".pdf"];
const FONTS: [&str; 4] = [".ttf", ".otf", ".ttc", ".otc"];
const CALENDARS: [&str; 1] = [".ics"];
const TORRENTS: [&str; 1] = [".torrent"];
const PAGES: [&str; 2] = [".htm", ".html"];
const LINKS: [&str; 2] = ["http", "https"];
/// Where Windows looks for browsers.
const BROWSERS: &str = r"Software\Clients\StartMenuInternet";

/// The key for a calculator that many keyboards have.
const CALCULATOR_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AppKey\18";


/// The registry as it was: `None` for a value that did not exist.
#[derive(Default, Serialize, Deserialize)]
struct Before {
    /// Empty when our lock screen is not in its place.
    saver: BTreeMap<String, Option<String>>,
    /// The timeout `turn_on("lock")` wrote, so `turn_off` restores the prior value only when the user did not change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saver_timeout: Option<u32>,
    /// The program of the calculator key. The outer `None` means that it was never changed by us.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "known")]
    calculator: Option<Option<String>>,
}

/// Tells "there was no value" from "nobody looked", which plain JSON reads as the same.
mod known {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Option<String>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_ref().and_then(Option::as_ref).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
        Option::<String>::deserialize(d).map(Some)
    }
}

fn before_file() -> PathBuf {
    apps::data_dir().join("before.json")
}

fn read(key: &str, name: &str) -> Option<String> {
    CURRENT_USER.open(place::key(key)).ok()?.get_string(name).ok()
}

fn write(key: &str, name: &str, value: &str) -> Result<()> {
    CURRENT_USER.create(place::key(key)).and_then(|k| k.set_string(name, value)).with_context(|| format!("{key}: {name}"))
}

fn erase(key: &str, name: &str) {
    if let Ok(k) = CURRENT_USER.options().read().write().open(place::key(key)) {
        let _ = k.remove_value(name);
    }
}

fn erase_tree(key: &str) {
    let _ = CURRENT_USER.remove_tree(place::key(key));
}

fn tell_saver(active: bool, timeout: u32) {
    if place::sandbox().is_some() {
        return;
    }
    let how = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE;
    // SAFETY: both calls take their value in the second argument.
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETSCREENSAVETIMEOUT, timeout, None, how);
        let _ = SystemParametersInfoW(SPI_SETSCREENSAVEACTIVE, u32::from(active), None, how);
    }
}

/// Windows shows a notice only for a program that it knows by a name: the program, the key and the name.
fn notices() -> [(&'static str, String, &'static str); 3] {
    [("planner", apps::plan::app_id(), t!("Calendário")), ("downloads", apps::downloads_app_id(), t!("Downloads")), ("setup", apps::updates::app_id(), t!("Agorel Central"))]
        .map(|(id, known, name)| (id, format!(r"{CLASSES}\AppUserModelId\{known}"), name))
}

fn progid(kind: &str) -> String {
    format!("{}.{kind}", apps::SUITE)
}

fn offer(kind: &str, about: &'static str, exe: &Path, extensions: &[&str]) -> Result<()> {
    let (id, about) = (progid(kind), lang::say(about));
    let base = format!(r"{CLASSES}\{id}");
    let exe = exe.display();
    write(&base, "", about)?;
    write(&format!(r"{base}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
    write(&format!(r"{base}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""))?;
    write(&format!(r"{base}\Application"), "ApplicationName", &format!("{} {about}", apps::SUITE))?;
    for e in extensions {
        write(&format!(r"{CLASSES}\{e}\OpenWithProgids"), &id, "")?;
        write(&capabilities("FileAssociations"), e, &id)?;
    }
    Ok(())
}

/// The browser, when it is installed. Windows lists one for links only with a place under [`BROWSERS`]. Which one opens them stays
/// the user's choice: Windows lets no program make it.
fn offer_browser(exe: &Path) -> Result<()> {
    offer("Page", m!("Página da web"), exe, &PAGES)?;
    let id = progid("Page");
    write(&format!(r"{CLASSES}\{id}"), "URL Protocol", "")?;
    for link in LINKS {
        write(&capabilities("URLAssociations"), link, &id)?;
    }
    let base = browser_key();
    let exe = exe.display();
    write(&base, "", "Rumo")?;
    write(&format!(r"{base}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
    write(&format!(r"{base}\shell\open\command"), "", &format!("\"{exe}\""))?;
    let own = format!(r"{base}\Capabilities");
    write(&own, "ApplicationName", "Rumo")?;
    write(&own, "ApplicationDescription", t!("Navegador"))?;
    write(&own, "ApplicationIcon", &format!("\"{exe}\",0"))?;
    write(&format!(r"{own}\StartMenu"), "StartMenuInternet", &browser_name())?;
    for link in LINKS {
        write(&format!(r"{own}\URLAssociations"), link, &id)?;
    }
    for page in PAGES {
        write(&format!(r"{own}\FileAssociations"), page, &id)?;
    }
    write(REGISTERED, &browser_name(), &own)
}

/// Torrents, when the app for them is installed. A magnet link goes the same way as its file.
fn offer_downloads(exe: &Path) -> Result<()> {
    offer("Torrent", "Torrent", exe, &TORRENTS)?;
    let id = progid("Torrent");
    write(&format!(r"{CLASSES}\{id}"), "URL Protocol", "")?;
    write(&capabilities("URLAssociations"), "magnet", &id)
}

fn browser_name() -> String {
    format!("{}.Rumo", apps::SUITE)
}

fn browser_key() -> String {
    format!(r"{BROWSERS}\{}", browser_name())
}

fn capabilities(part: &str) -> String {
    format!(r"Software\{}\Capabilities\{part}", apps::SUITE).trim_end_matches('\\').to_string()
}

fn withdraw(kind: &str, extensions: &[&str]) {
    let id = progid(kind);
    for e in extensions {
        erase(&format!(r"{CLASSES}\{e}\OpenWithProgids"), &id);
    }
    for e in extensions {
        erase(&capabilities("FileAssociations"), e);
    }
    erase_tree(&format!(r"{CLASSES}\{id}"));
}

/// A shortcut for each program that is there, and none for the others. The launcher and Windows' own search read them.
pub fn start_menu(root: &Path) -> Result<()> {
    let folder = place::start_folder()?;
    let all: Vec<_> = catalog::shown().map(|(file, name)| (root.join(file), format!("{}.lnk", lang::say(name)))).collect();
    // Those of our programs under a name of another language.
    for old in std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))) {
        let known = old.file_name().is_some_and(|n| all.iter().any(|(_, name)| n == name.as_str()));
        if !known && rf_win::shortcut::resolve(&old).is_ok_and(|to| all.iter().any(|(target, _)| to.target.as_path() == target.as_path())) {
            let _ = std::fs::remove_file(old);
        }
    }
    for (target, name) in all {
        let link = folder.join(&name);
        if target.is_file() {
            std::fs::create_dir_all(&folder)?;
            rf_win::shortcut::create(&link, &target).with_context(|| format!("shortcut of {name}"))?;
        } else {
            let _ = std::fs::remove_file(link);
        }
    }
    // Stays when the user put something of their own in it.
    let _ = std::fs::remove_dir(&folder);
    Ok(())
}

fn dock_name() -> String {
    format!("{} Dock", apps::SUITE)
}

/// The kinds of file each program is offered for: kind, what Windows calls it, extensions.
fn kinds(id: &str) -> &'static [(&'static str, &'static str, &'static [&'static str])] {
    match id {
        "viewer" => &[("Image", m!("Imagem"), &IMAGES)],
        "editor" => &[("Text", m!("Texto"), &TEXTS)],
        "player" => &[("Film", m!("Vídeo"), &FILMS), ("Song", m!("Música"), &SONGS)],
        "pdf" => &[("Paper", "PDF", &PAPERS)],
        "fonts" => &[("Font", m!("Fonte"), &FONTS)],
        "planner" => &[("Calendar", m!("Calendário"), &CALENDARS)],
        "browser" => &[("Page", m!("Página da web"), &PAGES)],
        "downloads" => &[("Torrent", "Torrent", &TORRENTS)],
        _ => &[],
    }
}

/// Whether a program is in the place of Windows' own.
pub fn is_on(id: &str) -> bool {
    match id {
        catalog::FILES => rf_win::default_fm::is_enabled(&place::key(CLASSES)),
        "dock" => read(RUN, &dock_name()).is_some(),
        "lock" => read(DESKTOP, SAVER[0]).is_some_and(|p| p.to_lowercase().ends_with(&format!("{}.scr", apps::SUITE.to_lowercase()))),
        "calculator" => read(CALCULATOR_KEY, "ShellExecute").is_some_and(|p| p.ends_with(&format!("{} Calculator.exe", apps::SUITE))),
        _ => kinds(id).first().is_some_and(|k| read(&format!(r"{CLASSES}\{}\shell\open\command", progid(k.0)), "").is_some()),
    }
}

fn load() -> Result<Before> {
    match std::fs::File::open(before_file()) {
        // A damaged one is put aside: without it our programs still leave, and nothing of ours stays behind.
        Ok(_) => Ok(kit::files::read_json(&before_file()).unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Before::default()),
        Err(e) => Err(e).context("before.json"),
    }
}

/// Written before the change it is about, so that a crash between the two still leaves a way back.
fn keep(before: &Before) -> Result<()> {
    if before.saver.is_empty() && before.saver_timeout.is_none() && before.calculator.is_none() {
        return match std::fs::remove_file(before_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    Ok(apps::write_whole(&before_file(), &serde_json::to_string_pretty(before)?)?)
}

fn put_back(key: &str, name: &str, value: &Option<String>) -> Result<()> {
    match value {
        Some(v) => write(key, name, v),
        None => {
            erase(key, name);
            Ok(())
        }
    }
}

/// The screen saver's time while ours is on.
/// Keeps the current screen saver timeout if a screen saver was already active; otherwise follows
/// Windows' lock delay (`DelayLockInterval`) or display-off timeout (`VIDEOIDLE`), falling back to [`TIMEOUT`].
fn initial_timeout(was_active: bool, saved_timeout: Option<&str>, delay_lock: Option<u32>, screen_off: Option<u32>) -> u32 {
    let parsed = saved_timeout.and_then(|t| t.parse::<u32>().ok()).filter(|&t| t >= 60);
    if was_active && let Some(t) = parsed {
        return t;
    }
    if let Some(t) = delay_lock.filter(|&t| t >= 60) {
        return t;
    }
    if let Some(t) = screen_off.filter(|&t| t >= 60) {
        return t;
    }
    parsed.unwrap_or(TIMEOUT)
}

fn turn_on(id: &str, exe: &Path) -> Result<()> {
    // Noted only while ours is not there: our own values must not be taken for the user's.
    match id {
        catalog::FILES => rf_win::default_fm::enable(&exe.display().to_string(), &place::key(CLASSES)).context("folders")?,
        "dock" => write(RUN, &dock_name(), &format!("\"{}\" --taskbar", exe.display()))?,
        "lock" => {
            let mut before = load()?;
            let was_active = read(DESKTOP, SAVER[0]).is_some() && read(DESKTOP, SAVER[1]).as_deref() == Some("1");
            let delay_lock = CURRENT_USER.open(place::key(DESKTOP)).ok().and_then(|k| k.get_u32("DelayLockInterval").ok());
            let screen_off = if place::sandbox().is_some() {
                None
            } else {
                let t = rf_win::control::power::read(rf_win::control::power::Timer::Screen);
                t.plugged.filter(|&s| s >= 60).or_else(|| t.battery.filter(|&s| s >= 60))
            };
            let timeout = initial_timeout(was_active, read(DESKTOP, SAVER[3]).as_deref(), delay_lock, screen_off);
            if !is_on(id) {
                before.saver = SAVER.iter().map(|n| (n.to_string(), read(DESKTOP, n))).collect();
                before.saver_timeout = Some(timeout);
                keep(&before)?;
            }
            write(DESKTOP, SAVER[0], &exe.display().to_string())?;
            write(DESKTOP, SAVER[1], "1")?;
            // The password is asked for on resume. That part is Windows' own.
            write(DESKTOP, SAVER[2], "1")?;
            write(DESKTOP, SAVER[3], &timeout.to_string())?;
            tell_saver(true, timeout);
        }
        "calculator" => {
            let mut before = load()?;
            if !is_on(id) {
                before.calculator = Some(read(CALCULATOR_KEY, "ShellExecute"));
                keep(&before)?;
            }
            write(CALCULATOR_KEY, "ShellExecute", &exe.display().to_string())?;
        }
        "browser" => offer_browser(exe)?,
        "downloads" => offer_downloads(exe)?,
        _ => {
            for (kind, about, extensions) in kinds(id) {
                offer(kind, about, exe, extensions)?;
            }
        }
    }
    Ok(())
}

fn turn_off(id: &str) -> Result<()> {
    match id {
        // Only when it is ours: another file manager may stand there.
        catalog::FILES if rf_win::default_fm::is_enabled(&place::key(CLASSES)) => rf_win::default_fm::disable(&place::key(CLASSES)).context("folders")?,
        "dock" => erase(RUN, &dock_name()),
        "lock" => {
            let mut before = load()?;
            // Another screen saver that the user chose meanwhile stays, and so does each value they changed under ours.
            if is_on(id) {
                let timeout = before.saver_timeout.unwrap_or_else(|| initial_timeout(true, before.saver.get(SAVER[3]).and_then(Option::as_deref), None, None)).to_string();
                for (name, ours) in [(SAVER[1], "1"), (SAVER[2], "1"), (SAVER[3], timeout.as_str())] {
                    if let Some(value) = before.saver.get(name) && read(DESKTOP, name).as_deref() == Some(ours) {
                        put_back(DESKTOP, name, value)?;
                    }
                }
                // Last, for it is what says that ours is there.
                put_back(DESKTOP, SAVER[0], &before.saver.get(SAVER[0]).cloned().flatten())?;
                let active = read(DESKTOP, SAVER[0]).is_some() && read(DESKTOP, SAVER[1]).as_deref() == Some("1");
                tell_saver(active, read(DESKTOP, SAVER[3]).and_then(|t| t.parse().ok()).unwrap_or(TIMEOUT));
            }
            before.saver.clear();
            before.saver_timeout = None;
            keep(&before)?;
        }
        "calculator" => {
            let mut before = load()?;
            if is_on(id) {
                put_back(CALCULATOR_KEY, "ShellExecute", &before.calculator.take().flatten())?;
            }
            before.calculator = None;
            keep(&before)?;
        }
        _ => {
            for (kind, _, extensions) in kinds(id) {
                withdraw(kind, extensions);
            }
            for link in LINKS.iter().filter(|_| id == "browser") {
                erase(&capabilities("URLAssociations"), link);
            }
            if id == "browser" {
                erase(REGISTERED, &browser_name());
                erase_tree(&browser_key());
            }
            if id == "downloads" {
                erase(&capabilities("URLAssociations"), "magnet");
            }
        }
    }
    Ok(())
}

/// The programs in `wanted` take the place of Windows' and all others give it back. One that is not installed never takes it.
/// What fails does not keep the rest from being done: the first reason is told at the end.
pub fn apply(root: &Path, wanted: &BTreeSet<&'static str>) -> Result<()> {
    let mut first = Ok(());
    let mut offers = false;
    for item in catalog::items().filter(|i| i.takes.is_some()) {
        let exe = catalog::installed(root, item.id).filter(|_| wanted.contains(item.id));
        offers |= exe.is_some() && !kinds(item.id).is_empty();
        let done = match &exe {
            Some(exe) => turn_on(item.id, exe),
            None => turn_off(item.id),
        };
        if let Err(e) = done.with_context(|| lang::say(item.name)) {
            eprintln!("{e:#}");
            first = first.and(Err(e));
        }
    }
    let own = || -> Result<()> {
        if offers {
            write(&capabilities(""), "ApplicationName", apps::SUITE)?;
            write(&capabilities(""), "ApplicationDescription", t!("Imagens, textos, vídeos, músicas, PDF, fontes e calendários"))?;
            write(REGISTERED, apps::SUITE, &capabilities(""))?;
        } else {
            erase(REGISTERED, apps::SUITE);
            erase_tree(&capabilities(""));
        }
        for (id, key, name) in notices() {
            if catalog::installed(root, id).is_some() {
                write(&key, "DisplayName", name)?;
            } else {
                erase_tree(&key);
            }
        }
        Ok(())
    };
    first = first.and(own());
    if place::sandbox().is_none() {
        // SAFETY: it only announces a change.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
    first
}

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// Its line in Windows' list of installed programs, with the way to change it and to take it away.
pub fn list_in_windows(root: &Path, bytes: u64) -> Result<()> {
    let key = format!(r"{UNINSTALL}\{}", apps::SUITE);
    let setup = root.join("setup.exe");
    for (name, value) in [
        ("DisplayName", apps::SUITE.to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("DisplayIcon", format!("\"{}\",0", setup.display())),
        ("Publisher", apps::SUITE.into()),
        ("InstallLocation", root.display().to_string()),
        ("ModifyPath", format!("\"{}\"", setup.display())),
        ("UninstallString", format!("\"{}\" uninstall", setup.display())),
    ] {
        write(&key, name, &value)?;
    }
    CURRENT_USER.create(place::key(&key))?.set_u32("EstimatedSize", (bytes / 1024) as u32)?;
    Ok(())
}

pub fn leave_windows_list() {
    erase_tree(&format!(r"{UNINSTALL}\{}", apps::SUITE));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_that_was_not_there_is_not_one_nobody_looked_for() {
        let old: Before = serde_json::from_str(r#"{"saver":{}}"#).unwrap();
        assert_eq!(old.calculator, None);
        for calculator in [None, Some(None), Some(Some("calc.exe".to_string()))] {
            let text = serde_json::to_string(&Before { calculator: calculator.clone(), ..Default::default() }).unwrap();
            assert_eq!(serde_json::from_str::<Before>(&text).unwrap().calculator, calculator, "{text}");
        }
    }

    /// On a branch of the registry and folders of its own. One test does it all, for the place is one for the whole program.
    #[test]
    fn each_program_takes_its_place_and_gives_it_back() {
        let dir = std::env::temp_dir().join(format!("suite-setup-{}-registry", std::process::id()));
        // SAFETY: the other tests of this program do not read the environment.
        unsafe {
            std::env::set_var("SETUP_SANDBOX", &dir);
            std::env::set_var("SUITE_DATA_DIR", dir.join("data"));
        }
        assert_eq!(place::sandbox(), Some(&*dir));
        let root = place::root();
        for (_, file) in catalog::items().flat_map(|i| catalog::files(i.id)) {
            let file = root.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let folders = format!(r"{CLASSES}\Folder\shell\open\command");
        write(DESKTOP, SAVER[0], "old.scr").unwrap();
        write(CALCULATOR_KEY, "ShellExecute", "calc.exe").unwrap();
        write(&folders, "", "another file manager").unwrap();

        // Nothing of ours is there: what belongs to others stays.
        apply(&root, &BTreeSet::new()).unwrap();
        assert_eq!(read(&folders, "").as_deref(), Some("another file manager"));
        assert_eq!(read(DESKTOP, SAVER[0]).as_deref(), Some("old.scr"));

        let all: BTreeSet<_> = catalog::items().filter(|i| i.takes.is_some()).map(|i| i.id).collect();
        for _ in 0..2 {
            apply(&root, &all).unwrap();
            assert!(all.iter().all(|id| is_on(id)), "{:?}", all.iter().filter(|id| !is_on(id)).collect::<Vec<_>>());
        }
        // One of them goes, and the rest stays.
        let some: BTreeSet<_> = all.iter().copied().filter(|id| !["lock", "viewer"].contains(id)).collect();
        apply(&root, &some).unwrap();
        assert!(!is_on("lock") && !is_on("viewer") && is_on("calculator") && is_on("editor") && is_on("dock"));
        assert_eq!(read(DESKTOP, SAVER[0]).as_deref(), Some("old.scr"));
        assert_eq!(read(DESKTOP, SAVER[3]), None);
        assert_eq!(read(&capabilities("FileAssociations"), ".png"), None);
        assert!(read(&capabilities("FileAssociations"), ".txt").is_some());

        start_menu(&root).unwrap();
        let link = place::start_folder().unwrap().join("Calculadora.lnk");
        assert!(link.is_file());
        // One that is not installed cannot take a place, and its shortcut goes.
        std::fs::remove_file(catalog::installed(&root, "calculator").unwrap()).unwrap();
        apply(&root, &all).unwrap();
        start_menu(&root).unwrap();
        assert!(!is_on("calculator") && !link.exists());
        assert_eq!(read(CALCULATOR_KEY, "ShellExecute").as_deref(), Some("calc.exe"));

        // What the user chose while ours was there stays.
        write(DESKTOP, SAVER[3], "120").unwrap();
        apply(&root, &BTreeSet::new()).unwrap();
        assert_eq!([0, 1, 3].map(|i| read(DESKTOP, SAVER[i])), [Some("old.scr".into()), None, Some("120".into())]);
        apply(&root, &all).unwrap();
        write(DESKTOP, SAVER[0], "theirs.scr").unwrap();
        apply(&root, &BTreeSet::new()).unwrap();
        assert_eq!(read(DESKTOP, SAVER[0]).as_deref(), Some("theirs.scr"));

        // Without what was noted, ours leaves all the same.
        apply(&root, &all).unwrap();
        std::fs::write(before_file(), "{ damaged").unwrap();
        apply(&root, &BTreeSet::new()).unwrap();
        assert!(!is_on("lock") && read(DESKTOP, SAVER[0]).is_none());

        list_in_windows(&root, 4096).unwrap();
        apply(&root, &BTreeSet::new()).unwrap();
        leave_windows_list();
        assert!(!all.iter().any(|id| is_on(id)) && !before_file().exists());
        assert_eq!(read(REGISTERED, apps::SUITE), None);
        assert_eq!(read(&format!(r"{UNINSTALL}\{}", apps::SUITE), "DisplayName"), None);
        CURRENT_USER.remove_tree(place::key("").trim_end_matches('\\')).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn initial_timeout_respects_active_saver_or_windows_lock_and_screen_times() {
        assert_eq!(initial_timeout(true, Some("300"), Some(900), Some(1200)), 300);
        assert_eq!(initial_timeout(false, Some("600"), Some(900), Some(1200)), 900);
        assert_eq!(initial_timeout(false, Some("600"), Some(0), Some(1200)), 1200);
        assert_eq!(initial_timeout(false, Some("600"), None, Some(1200)), 1200);
        assert_eq!(initial_timeout(false, Some("300"), Some(30), Some(45)), 300);
        assert_eq!(initial_timeout(false, Some("30"), Some(30), Some(45)), TIMEOUT);
        assert_eq!(initial_timeout(false, None, None, None), TIMEOUT);
    }

    #[test]
    fn what_offers_itself_for_files_has_a_switch() {
        for i in catalog::items() {
            assert!(i.takes.is_some() || kinds(i.id).is_empty(), "{}", i.id);
        }
    }
}
