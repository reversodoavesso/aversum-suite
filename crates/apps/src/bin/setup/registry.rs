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
const DOCS: [&str; 7] = [".md", ".markdown", ".epub", ".docx", ".odt", ".rtf", ".cbz"];
const FONTS: [&str; 4] = [".ttf", ".otf", ".ttc", ".otc"];
const CALENDARS: [&str; 1] = [".ics"];
const TORRENTS: [&str; 1] = [".torrent"];
/// The addresses of one file, with their hashes, which Downloads takes as it takes a torrent.
const METALINKS: [&str; 2] = [".meta4", ".metalink"];
/// Where Windows looks for what opens a magnet link.
const MAGNET: &str = r"Software\Classes\magnet";
const PAGES: [&str; 2] = [".htm", ".html"];
const LINKS: [&str; 2] = ["http", "https"];
const DRAW_IMAGES: [&str; 6] = [".png", ".bmp", ".jpg", ".jpeg", ".gif", ".webp"];
/// Where Windows looks for browsers.
const BROWSERS: &str = r"Software\Clients\StartMenuInternet";
/// Image "Edit" verb (replaces Paint).
const IMAGE_EDIT: &str = r"Software\Classes\SystemFileAssociations\image\shell\edit\command";
/// Folder context menu entries for Aversum Terminal.
const TERMINAL_DIR_BG: &str = r"Software\Classes\Directory\Background\shell\AversumTerminal";
const TERMINAL_DIR: &str = r"Software\Classes\Directory\shell\AversumTerminal";

/// The key for a calculator that many keyboards have.
const CALCULATOR_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AppKey\18";

struct AppReg {
    suffix: &'static str,
    name: &'static str,
    about: &'static str,
}

fn app_reg(id: &str) -> Option<AppReg> {
    Some(match id {
        "viewer" => AppReg { suffix: "Images", name: m!("Imagens"), about: m!("Vê e edita fotos") },
        "editor" => AppReg { suffix: "Editor", name: m!("Editor de texto"), about: m!("Textos simples e código") },
        "player" => AppReg { suffix: "Player", name: m!("Vídeo e música"), about: m!("Toca filmes e músicas, com legendas") },
        "pdf" => AppReg { suffix: "PDF", name: m!("Documentos"), about: m!("PDF, Markdown, EPUB, Word, planilhas, slides e quadrinhos") },
        "fonts" => AppReg { suffix: "Fonts", name: m!("Fontes"), about: m!("Vê, instala e remove letras") },
        "planner" => AppReg { suffix: "Planner", name: m!("Calendário"), about: m!("Compromissos e agendas da internet") },
        "draw" => AppReg { suffix: "Draw", name: m!("Desenho"), about: m!("Lápis, formas e texto sobre um papel ou uma imagem") },
        "downloads" => AppReg { suffix: "Downloads", name: m!("Downloads"), about: m!("Busca, baixa e compartilha arquivos e torrents") },
        _ => return None,
    })
}

/// The name under `HKCU\Software\RegisteredApplications` for an app, used by `ms-settings:defaultapps?registeredAppUser=...`.
pub fn registered_app(id: &str) -> Option<String> {
    match id {
        "browser" => Some(browser_name()),
        catalog::FILES => Some("suitefiles".into()),
        _ => app_reg(id).map(|r| format!("{}.{}", apps::SUITE, r.suffix)),
    }
}

/// Opens Windows Settings directly on this app's default-associations page.
pub fn default_app_url(id: &str) -> String {
    match registered_app(id) {
        Some(name) => format!("ms-settings:defaultapps?registeredAppUser={name}"),
        None => "ms-settings:defaultapps".into(),
    }
}

/// Whether Windows requires user confirmation in Default Apps (`UserChoice`) for this app's associations.
pub fn needs_windows_confirmation(id: &str) -> bool {
    matches!(id, "viewer" | "editor" | "player" | "pdf" | "fonts" | "planner" | "browser" | "downloads")
}

/// Real `UserChoice` status for an app whose defaults Windows guards with a hash.
pub fn default_status(id: &str) -> Option<rf_win::control::defaults::Status> {
    if !needs_windows_confirmation(id) {
        return None;
    }
    let mut exts: Vec<&str> = Vec::new();
    let mut progids: Vec<String> = Vec::new();
    for (kind, _, extensions) in kinds(id) {
        progids.push(progid(kind));
        exts.extend_from_slice(extensions);
    }
    let protos: &[&str] = match id {
        "browser" => &LINKS,
        "downloads" => &["magnet"],
        _ => &[],
    };
    let expected: Vec<&str> = progids.iter().map(String::as_str).collect();
    let prefix = if place::sandbox().is_some() { place::key("") } else { String::new() };
    Some(rf_win::control::defaults::check_under(&prefix, &exts, protos, &expected))
}

/// Real `UserChoice` status for every file/protocol-associated app. Run off the UI thread.
pub fn all_default_statuses() -> BTreeMap<&'static str, rf_win::control::defaults::Status> {
    catalog::items().filter_map(|i| Some((i.id, default_status(i.id)?))).collect()
}

fn replace_key() -> String {
    format!(r"Software\{}\Replace", apps::SUITE)
}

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
    /// Previous image "Edit" verb command. The outer `None` means it was never changed by us.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "known")]
    draw_edit: Option<Option<String>>,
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
    }
    Ok(())
}

fn app_root(suffix: &str) -> String {
    format!(r"Software\{}\Apps\{suffix}", apps::SUITE)
}

fn app_capabilities(suffix: &str) -> String {
    format!(r"{}\Capabilities", app_root(suffix))
}

/// Registers an individual entry in `HKCU\Software\RegisteredApplications` for this app so Windows Settings
/// can open directly on it (`ms-settings:defaultapps?registeredAppUser=<AppRegName>`).
fn register_app_capabilities(id: &str, exe: &Path) -> Result<()> {
    let Some(reg) = app_reg(id) else { return Ok(()) };
    let reg_name = format!("{}.{}", apps::SUITE, reg.suffix);
    let caps = app_capabilities(reg.suffix);
    let exe_str = exe.display();
    write(&caps, "ApplicationName", &format!("{} {}", apps::SUITE, lang::say(reg.name)))?;
    write(&caps, "ApplicationDescription", lang::say(reg.about))?;
    write(&caps, "ApplicationIcon", &format!("\"{exe_str}\",0"))?;
    for (kind, _, extensions) in kinds(id) {
        let pid = progid(kind);
        for e in *extensions {
            write(&format!(r"{caps}\FileAssociations"), e, &pid)?;
        }
    }
    if id == "downloads" {
        write(&format!(r"{caps}\URLAssociations"), "magnet", &progid("Torrent"))?;
    }
    write(REGISTERED, &reg_name, &caps)
}

fn unregister_app_capabilities(id: &str) {
    if let Some(reg) = app_reg(id) {
        let reg_name = format!("{}.{}", apps::SUITE, reg.suffix);
        erase(REGISTERED, &reg_name);
        erase_tree(&app_root(reg.suffix));
    }
}

/// The browser, when it is installed. Windows lists one for links only with a place under [`BROWSERS`]. Which one opens them stays
/// the user's choice: Windows lets no program make it.
fn offer_browser(exe: &Path) -> Result<()> {
    offer("Page", m!("Página da web"), exe, &PAGES)?;
    let id = progid("Page");
    write(&format!(r"{CLASSES}\{id}"), "URL Protocol", "")?;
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

/// Torrents and Metalinks, when the app for them is installed. A magnet link goes the same way as a torrent.
fn offer_downloads(exe: &Path) -> Result<()> {
    offer("Torrent", "Torrent", exe, &TORRENTS)?;
    offer("Metalink", "Metalink", exe, &METALINKS)?;
    let id = progid("Torrent");
    write(&format!(r"{CLASSES}\{id}"), "URL Protocol", "")?;
    take_magnet(exe)?;
    register_app_capabilities("downloads", exe)
}

/// Windows opens a magnet link only when the protocol has a key of its own. It is written when none is there or it is ours;
/// another program's stays, and the user picks between them in the Windows settings.
fn take_magnet(exe: &Path) -> Result<()> {
    if read(&format!(r"{MAGNET}\shell\open\command"), "").is_some() && !magnet_is_ours() {
        return Ok(());
    }
    let exe = exe.display();
    write(MAGNET, "", "URL:Magnet")?;
    write(MAGNET, "URL Protocol", "")?;
    write(MAGNET, apps::SUITE, "1")?;
    write(&format!(r"{MAGNET}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
    write(&format!(r"{MAGNET}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""))
}

fn magnet_is_ours() -> bool {
    read(MAGNET, apps::SUITE).is_some()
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
        "pdf" => &[("Paper", "PDF", &PAPERS), ("Document", m!("Documento"), &DOCS)],
        "fonts" => &[("Font", m!("Fonte"), &FONTS)],
        "planner" => &[("Calendar", m!("Calendário"), &CALENDARS)],
        "draw" => &[("Draw", m!("Desenho"), &DRAW_IMAGES)],
        "browser" => &[("Page", m!("Página da web"), &PAGES)],
        "downloads" => &[("Torrent", "Torrent", &TORRENTS), ("Metalink", "Metalink", &METALINKS)],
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
        "draw" => read(IMAGE_EDIT, "").is_some_and(|p| p.to_lowercase().contains(&format!("{} draw.exe", apps::SUITE.to_lowercase()))),
        "capture" | "settings" | "tasks" | "terminal" => read(&replace_key(), id).as_deref() == Some("1"),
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
    if before.saver.is_empty() && before.saver_timeout.is_none() && before.calculator.is_none() && before.draw_edit.is_none() {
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
        catalog::FILES => {
            let exe_str = exe.display().to_string();
            let classes = place::key(CLASSES);
            rf_win::default_fm::enable(&exe_str, &classes).context("folders")?;
            if rf_win::default_fm::other_folder_handler(&classes).is_some() {
                rf_win::default_fm::take_over_folders(&exe_str, &classes).context("take over folders")?;
            }
        }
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
        "draw" => {
            let mut before = load()?;
            if !is_on(id) {
                before.draw_edit = Some(read(IMAGE_EDIT, ""));
                keep(&before)?;
            }
            write(IMAGE_EDIT, "", &format!("\"{}\" \"%1\"", exe.display()))?;
            for (kind, about, extensions) in kinds(id) {
                offer(kind, about, exe, extensions)?;
            }
            register_app_capabilities(id, exe)?;
        }
        "capture" | "settings" | "tasks" => write(&replace_key(), id, "1")?,
        "terminal" => {
            write(&replace_key(), id, "1")?;
            let exe_str = exe.display();
            for (base, arg) in [(TERMINAL_DIR_BG, "%V"), (TERMINAL_DIR, "%1")] {
                write(base, "", t!("Abrir no Terminal"))?;
                write(base, "Icon", &format!("\"{exe_str}\",0"))?;
                write(&format!(r"{base}\command"), "", &format!("\"{exe_str}\" \"{arg}\""))?;
            }
        }
        "browser" => offer_browser(exe)?,
        "downloads" => offer_downloads(exe)?,
        _ => {
            for (kind, about, extensions) in kinds(id) {
                offer(kind, about, exe, extensions)?;
            }
            register_app_capabilities(id, exe)?;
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
        "draw" => {
            let mut before = load()?;
            if is_on(id) {
                put_back(IMAGE_EDIT, "", &before.draw_edit.take().flatten())?;
            }
            before.draw_edit = None;
            keep(&before)?;
            for (kind, _, extensions) in kinds(id) {
                withdraw(kind, extensions);
            }
            unregister_app_capabilities(id);
        }
        "capture" | "settings" | "tasks" => write(&replace_key(), id, "0")?,
        "terminal" => {
            write(&replace_key(), id, "0")?;
            erase_tree(TERMINAL_DIR_BG);
            erase_tree(TERMINAL_DIR);
        }
        _ => {
            for (kind, _, extensions) in kinds(id) {
                withdraw(kind, extensions);
            }
            if id == "downloads" && magnet_is_ours() {
                erase_tree(MAGNET);
            }
            if id == "browser" {
                erase(REGISTERED, &browser_name());
                erase_tree(&browser_key());
            } else {
                unregister_app_capabilities(id);
            }
        }
    }
    Ok(())
}

/// The programs in `wanted` take the place of Windows' and all others give it back. One that is not installed never takes it.
/// What fails does not keep the rest from being done: the first reason is told at the end.
pub fn apply(root: &Path, wanted: &BTreeSet<&'static str>) -> Result<()> {
    let mut first = Ok(());
    for item in catalog::items().filter(|i| i.takes.is_some()) {
        let exe = catalog::installed(root, item.id).filter(|_| wanted.contains(item.id));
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
        // Migrate away from the legacy aggregated RegisteredApplications entry; each app registers itself individually.
        erase(REGISTERED, apps::SUITE);
        erase_tree(&capabilities(""));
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
    erase_tree(&replace_key());
}

/// Whether this Windows installation supports native shell mode (Windows 11 22H2+ with `ShellAppRuntime.exe`).
pub fn shell_supported() -> bool {
    rf_win::shell_switch::has_shell_app_runtime()
}

/// Path to `suitefiles-shellguard.exe` in `root`, when present.
pub fn shell_guard(root: &Path) -> Option<PathBuf> {
    Some(root.join(rf_win::shell_switch::GUARD_FILE)).filter(|p| p.is_file())
}

/// Whether the user's Winlogon `Shell` value currently points to the suite's guard.
pub fn shell_is_on(root: &Path) -> bool {
    let guard = root.join(rf_win::shell_switch::GUARD_FILE);
    rf_win::shell_switch::is_on_in(&place::key(rf_win::shell_switch::WINLOGON), &guard)
}

/// Enables or disables opening straight into `Aversum Dock.exe` at sign-in (via `suitefiles-shellguard.exe`).
/// Always writes `host_exe` to `shell-state.json` before setting `Winlogon\Shell`.
pub fn set_shell(root: &Path, on: bool) -> Result<()> {
    let key = place::key(rf_win::shell_switch::WINLOGON);
    if !on {
        rf_win::shell_switch::set_in(&key, Path::new(""), false).context("Winlogon Shell")?;
        return Ok(());
    }
    anyhow::ensure!(shell_supported(), "native shell mode requires Windows 11 22H2+ (ShellAppRuntime.exe)");
    let dock = catalog::installed(root, "dock").context("Aversum Dock is not installed")?;
    let guard = shell_guard(root).context("suitefiles-shellguard.exe is not installed")?;
    rf_win::shell_switch::write_host_exe(&apps::data_dir(), &dock).context("shell-state.json")?;
    rf_win::shell_switch::set_in(&key, &guard, true).context("Winlogon Shell")?;
    Ok(())
}

/// Safely reverts `Winlogon\Shell` back to Explorer (used by `setup off`, `setup shell off`, and `setup uninstall`).
/// In `SETUP_SANDBOX`, operates only on the sandboxed key and never touches the PC's real `Winlogon\Shell`.
pub fn undo_shell() -> bool {
    rf_win::shell_switch::undo_in(&place::key(rf_win::shell_switch::WINLOGON), place::sandbox().is_none())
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
        let other_dir_exe = PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\cmd.exe");
        let other_dir_cmd = format!("\"{}\" \"%1\"", other_dir_exe.display());
        write(DESKTOP, SAVER[0], "old.scr").unwrap();
        write(CALCULATOR_KEY, "ShellExecute", "calc.exe").unwrap();
        write(IMAGE_EDIT, "", "mspaint.exe \"%1\"").unwrap();
        write(&folders, "", "another file manager").unwrap();
        write(&format!(r"{CLASSES}\Directory\shell"), "", "open").unwrap();
        write(&format!(r"{CLASSES}\Directory\shell\open\command"), "", &other_dir_cmd).unwrap();
        // Legacy aggregated entry should be cleaned up on apply.
        write(REGISTERED, apps::SUITE, &capabilities("")).unwrap();

        // Nothing of ours is there: what belongs to others stays.
        apply(&root, &BTreeSet::new()).unwrap();
        assert_eq!(read(&folders, "").as_deref(), Some("another file manager"));
        assert_eq!(read(DESKTOP, SAVER[0]).as_deref(), Some("old.scr"));
        assert_eq!(read(IMAGE_EDIT, "").as_deref(), Some("mspaint.exe \"%1\""));
        assert_eq!(read(REGISTERED, apps::SUITE), None);

        let all: BTreeSet<_> = catalog::items().filter(|i| i.takes.is_some()).map(|i| i.id).collect();
        for _ in 0..2 {
            apply(&root, &all).unwrap();
            assert!(all.iter().all(|id| is_on(id)), "{:?}", all.iter().filter(|id| !is_on(id)).collect::<Vec<_>>());
        }
        // Individual RegisteredApplications entries exist; legacy aggregated entry does not.
        assert_eq!(read(REGISTERED, apps::SUITE), None);
        for suffix in ["Images", "Editor", "Player", "PDF", "Fonts", "Planner", "Draw", "Downloads", "Rumo"] {
            let name = format!("{}.{suffix}", apps::SUITE);
            assert!(read(REGISTERED, &name).is_some(), "missing RegisteredApplications entry {name}");
        }
        assert!(read(REGISTERED, "suitefiles").is_some());
        // Other folder handler was taken over by take_over_folders.
        assert!(rf_win::default_fm::other_folder_handler(&place::key(CLASSES)).is_none());
        // Draw edit verb and Terminal context menu are registered.
        assert!(read(IMAGE_EDIT, "").is_some_and(|v| v.to_lowercase().contains("draw.exe")));
        assert!(read(&format!(r"{TERMINAL_DIR_BG}\command"), "").is_some());
        // Magnet links and Metalinks open Downloads.
        assert!(read(&format!(r"{MAGNET}\shell\open\command"), "").is_some_and(|c| c.to_lowercase().contains("downloads")), "magnet");
        assert!(read(&format!(r"{CLASSES}\.meta4\OpenWithProgids"), &progid("Metalink")).is_some());

        // One of them goes, and the rest stays.
        let some: BTreeSet<_> = all.iter().copied().filter(|id| !["lock", "viewer", "draw", "terminal"].contains(id)).collect();
        apply(&root, &some).unwrap();
        assert!(!is_on("lock") && !is_on("viewer") && !is_on("draw") && !is_on("terminal") && is_on("calculator") && is_on("editor") && is_on("dock") && is_on("capture"));
        assert_eq!(read(DESKTOP, SAVER[0]).as_deref(), Some("old.scr"));
        assert_eq!(read(DESKTOP, SAVER[3]), None);
        assert_eq!(read(IMAGE_EDIT, "").as_deref(), Some("mspaint.exe \"%1\""));
        assert_eq!(read(REGISTERED, &format!("{}.Images", apps::SUITE)), None);
        assert_eq!(read(REGISTERED, &format!("{}.Draw", apps::SUITE)), None);
        assert!(read(REGISTERED, &format!("{}.Editor", apps::SUITE)).is_some());
        assert_eq!(read(&format!(r"{TERMINAL_DIR_BG}\command"), ""), None);

        // UserChoice status reading in sandbox.
        assert_eq!(default_status("pdf"), Some(rf_win::control::defaults::Status::Pending));
        write(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.pdf\UserChoiceLatest\ProgId", "ProgId", &progid("Paper")).unwrap();
        assert_eq!(default_status("pdf"), Some(rf_win::control::defaults::Status::Partial));
        for ext in DOCS {
            write(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{ext}\UserChoiceLatest\ProgId"), "ProgId", &progid("Document")).unwrap();
        }
        assert_eq!(default_status("pdf"), Some(rf_win::control::defaults::Status::Active));
        assert_eq!(default_status("draw"), None);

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
        // Other folder handler was restored on disable.
        assert_eq!(rf_win::default_fm::other_folder_handler(&place::key(CLASSES)).map(|h| h.command), Some(other_dir_cmd));
        apply(&root, &all).unwrap();
        write(DESKTOP, SAVER[0], "theirs.scr").unwrap();
        apply(&root, &BTreeSet::new()).unwrap();
        assert_eq!(read(DESKTOP, SAVER[0]).as_deref(), Some("theirs.scr"));

        // Our magnet key goes with Downloads; another program's is never taken or removed.
        assert_eq!(read(MAGNET, ""), None);
        write(&format!(r"{MAGNET}\shell\open\command"), "", "other.exe \"%1\"").unwrap();
        apply(&root, &all).unwrap();
        assert_eq!(read(&format!(r"{MAGNET}\shell\open\command"), "").as_deref(), Some("other.exe \"%1\""));
        apply(&root, &BTreeSet::new()).unwrap();
        assert_eq!(read(&format!(r"{MAGNET}\shell\open\command"), "").as_deref(), Some("other.exe \"%1\""));
        erase_tree(MAGNET);

        // Without what was noted, ours leaves all the same.
        apply(&root, &all).unwrap();
        std::fs::write(before_file(), "{ damaged").unwrap();
        apply(&root, &BTreeSet::new()).unwrap();
        assert!(!is_on("lock") && read(DESKTOP, SAVER[0]).is_none());

        list_in_windows(&root, 4096).unwrap();
        // Native shell on/off in sandbox (never touches real Winlogon\Shell).
        if shell_supported() {
            assert!(!shell_is_on(&root));
            set_shell(&root, true).unwrap();
            assert!(shell_is_on(&root));
            assert!(rf_win::shell_switch::read_host_exe(&apps::data_dir()).is_some_and(|p| p.ends_with("Aversum Dock.exe")));
            assert!(undo_shell());
            assert!(!shell_is_on(&root));
        }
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
