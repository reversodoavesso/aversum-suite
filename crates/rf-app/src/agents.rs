//! What agents may ask of the file manager. Listing and searching run, and what touches a file waits for the user, who sees each path.
//! Nothing is deleted for good here: it goes to the Recycle Bin, and each operation is one that Ctrl+Z puts back.

use std::path::{Component, Path, PathBuf, Prefix};

use gpui::{App, AppContext, Task};
use kit::IconName;
use lang::m;
use rf_win::fileops::Transfer;
use serde_json::{Value, json};
use suite::{Command, Desk, Group, Info, Outcome, Refusal};

use crate::{quick_search::{self, Target}, settings::Settings, undo, workspace};

/// Of a folder. A larger one is searched and not read whole.
const LISTED: usize = 2000;
/// Of a search.
const FOUND: usize = 200;

suite::acts! {
    /// The open windows, their folders and what is selected in them.
    State,
    List(PathBuf),
    /// By name, on every indexed drive.
    Search(String),
    /// Shows an item in its folder.
    Select(PathBuf),
    Copy { paths: Vec<PathBuf>, to: PathBuf },
    Move { paths: Vec<PathBuf>, to: PathBuf },
    Rename { path: PathBuf, name: String },
    Delete(Vec<PathBuf>),
}

pub struct Agents;

/// Beginning at a drive and just as it is read: `C:\a\..\b` is not where it seems to be, and merely looking at `\\server\x` signs the user in there.
fn whole(path: &Path) -> Result<(), Refusal> {
    let text = path.to_str().unwrap_or_default();
    let mut parts = path.components();
    let drive = matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)));
    let plain = parts.all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    // Windows leaves out a dot or a space at the end of a name, and `a:b` is a stream inside a file.
    let odd = text.split(['\\', '/']).any(|p| p == "." || p.ends_with([' ', '.'])) || text.chars().skip(2).any(|c| c == ':');
    if drive && path.has_root() && plain && !odd && suite::shown_whole(text) && !rf_win::fileops::device_named(path) {
        return Ok(());
    }
    Err(Refusal::Wrong(format!("{text}: it has to be a whole path that begins with the letter of a drive, with no .. in it and short enough to be read")))
}

fn there(path: &Path) -> Result<std::fs::Metadata, Refusal> {
    whole(path)?;
    let no = |e| Refusal::Failed(format!("{}: {e}", path.display()));
    let found = std::fs::symlink_metadata(path).map_err(no)?;
    // `CONTRA~1.PDF` does not tell the user which file it is.
    let long = rf_win::fileops::long_path(path).map_err(no)?;
    if long.to_string_lossy().to_lowercase() != path.to_string_lossy().to_lowercase() && path.to_string_lossy().contains('~') {
        return Err(Refusal::Wrong(format!("{} is a short name of {}: use that one", path.display(), long.display())));
    }
    Ok(found)
}

fn all_there(paths: &[PathBuf]) -> Result<Vec<String>, Refusal> {
    if paths.is_empty() {
        return Err(Refusal::Wrong("no path was given".into()));
    }
    paths.iter().map(|p| {
        there(p)?;
        if p.parent().is_none() {
            return Err(Refusal::Wrong(format!("{} is a whole drive", p.display())));
        }
        Ok(p.display().to_string())
    }).collect()
}

fn sent(paths: &[PathBuf], to: &Path) -> Result<Vec<String>, Refusal> {
    let mut lines = all_there(paths)?;
    there(to)?;
    if !to.is_dir() {
        return Err(Refusal::Failed(format!("{} is not a folder", to.display())));
    }
    // First, where it is seen even when the paths are many and long.
    lines.insert(0, format!("→ {}", to.display()));
    Ok(lines)
}

fn renamed(path: &Path, name: &str) -> Result<Vec<String>, Refusal> {
    let mut lines = all_there(&[path.to_path_buf()])?;
    let new = path.with_file_name(name);
    whole(&new)?;
    if new.parent() != path.parent() || new.file_name().and_then(|n| n.to_str()) != Some(name) || name.contains(['*', '?', '"', '<', '>', '|']) {
        return Err(Refusal::Wrong("the new name is a name, not a path, and has none of * ? \" < > |".into()));
    }
    if crate::status_center::still_arriving(path) {
        return Err(Refusal::Failed(format!("{} is still being copied", path.display())));
    }
    // Only another case of the same name is the same item.
    if !name.eq_ignore_ascii_case(&path.file_name().unwrap_or_default().to_string_lossy()) && std::fs::symlink_metadata(&new).is_ok() {
        return Err(Refusal::Failed(format!("{} is there already", new.display())));
    }
    lines.push(format!("→ {name}"));
    Ok(lines)
}

/// Looks at the disk: not on the interface thread.
fn target(act: &Act) -> Result<Vec<String>, Refusal> {
    match act {
        Act::Copy { paths, to } | Act::Move { paths, to } => sent(paths, to),
        Act::Rename { path, name } => renamed(path, name),
        Act::Delete(paths) => {
            let lines = all_there(paths)?;
            // Windows would offer to delete them for good.
            if let Some(no) = paths.iter().find(|p| !rf_win::fileops::recycles(p)) {
                return Err(Refusal::Failed(format!("the Recycle Bin does not take {}, and nothing is deleted for good here", no.display())));
            }
            Ok(lines)
        }
        _ => Ok(Vec::new()),
    }
}

fn list(dir: &Path) -> Outcome {
    whole(dir)?;
    let read = std::fs::read_dir(dir).map_err(|e| Refusal::Failed(format!("{}: {e}", dir.display())))?;
    let mut all: Vec<Value> = Vec::new();
    let mut more = false;
    for item in read.flatten() {
        if all.len() == LISTED {
            more = true;
            break;
        }
        let about = item.metadata().ok();
        let changed = about.as_ref().and_then(|a| a.modified().ok()).map(|t| chrono::DateTime::<chrono::Local>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
        // A link to a folder says of itself that it is none.
        let folder = about.as_ref().is_some_and(|a| std::os::windows::fs::MetadataExt::file_attributes(a) & 0x10 != 0);
        let mut one = json!({ "name": item.file_name().to_string_lossy(), "folder": folder, "size": about.as_ref().filter(|a| a.is_file()).map(|a| a.len()), "changed": changed });
        if about.is_some_and(|a| a.is_symlink()) {
            one["link"] = true.into();
        }
        all.push(one);
    }
    Ok(json!({ "items": all, "more": more }))
}

fn search(words: &str, index: bool) -> Outcome {
    if words.trim().is_empty() {
        return Err(Refusal::Wrong("nothing to search for".into()));
    }
    let found = quick_search::search_most(words, index, FOUND);
    if found.index_off {
        return Err(Refusal::Failed("the user turned the index of names off in the settings".into()));
    }
    let items: Vec<_> = found.items.iter().filter_map(|i| if let Target::Path { path, dir } = &i.target { Some(json!({ "path": path.to_string_lossy(), "folder": dir })) } else { None }).collect();
    Ok(json!({ "items": items, "more": found.more, "still-reading-the-drives": found.index_building }))
}

/// A long work begins, and goes on in the app with its progress and its own questions, such as the one about a name that is taken. They
/// need a window: from the notification area, one opens at `folder`.
fn begin(folder: PathBuf, cx: &mut App, work: impl FnOnce(&mut App) + 'static) -> Task<Outcome> {
    cx.spawn(async move |cx| {
        if cx.update(|cx| workspace::browser_windows(cx).is_empty()) {
            cx.update(|cx| workspace::route_ipc_shown(folder.to_string_lossy().into_owned(), cx));
            for _ in 0..60 {
                if cx.update(|cx| !workspace::browser_windows(cx).is_empty()) {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
            }
        }
        cx.update(work);
        Ok(json!({ "begun": true, "end": "list the folder to see it" }))
    })
}

/// As the app does it when the user types the name: what is ours lets go of it before, and follows it after.
fn rename(from: PathBuf, name: String, cx: &mut App) -> Task<Outcome> {
    workspace::release_paths(std::slice::from_ref(&from), cx);
    let (path, to) = (from.clone(), from.with_file_name(&name));
    let work = cx.background_spawn(async move { rf_win::fileops::rename(&path, &name) });
    cx.spawn(async move |cx| match work.await {
        Ok(true) => {
            undo::push(undo::UndoOp::Renamed { from: from.clone(), to: to.clone() });
            cx.update(|cx| {
                crate::tags::update(cx, |t| t.moved(&from, &to));
                crate::places::pins_follow(cx, &from, Some(&to));
            });
            Ok(().into())
        }
        Ok(false) => Err(Refusal::Failed("Windows did not rename it".into())),
        Err(e) => Err(Refusal::Failed(format!("{e:#}"))),
    })
}

impl Desk for Agents {
    type Act = Act;
    const INFO: Info = Info::app("files", m!("Arquivos"), IconName::Folder, Group::Apps, 1., 1.)
        .commands(&[
            Command::read("state", "Tells the open windows, their tabs with the folder of each, and what is selected").private(),
            Command::read("list", "Lists a folder of this PC: name, size and date of each item").private().with(r#""C:\\Users\\Public""#),
            Command::read("search", "Finds files and folders by name on the drives of this PC. Takes * and ?").private().with(r#""contrato*.pdf""#),
            Command::change("select", "Shows an item in its folder, selected").with(r#""C:\\Users\\Public\\Documents""#),
            Command::reaches("copy", "Copies items into a folder. One request for the whole batch, of up to 7 items", m!("Estes itens serão copiados para a pasta indicada."))
                .with(r#"{"paths":["C:\\a.txt"],"to":"C:\\b"}"#).each_time(),
            Command::reaches("move", "Moves items into a folder. One request for the whole batch, of up to 7 items", m!("Estes itens serão movidos para a pasta indicada."))
                .with(r#"{"paths":["C:\\a.txt"],"to":"C:\\b"}"#).each_time(),
            Command::reaches("rename", "Gives an item another name, in the same folder", m!("Este item terá outro nome.")).with(r#"{"path":"C:\\a.txt","name":"b.txt"}"#).each_time(),
            Command::destructive("delete", "Sends items to the Recycle Bin, up to 8 in a request", m!("Estes itens irão para a Lixeira.")).with(r#"["C:\\a.txt"]"#),
        ])
        .built();

    fn target(act: Act, cx: &mut App) -> Task<Result<Vec<String>, Refusal>> {
        cx.background_spawn(async move { target(&act) })
    }

    fn act(act: Act, cx: &mut App) -> Task<Outcome> {
        match act {
            Act::State => Task::ready(Ok(serde_json::from_str(&crate::state_api::json(cx)).unwrap_or_default())),
            Act::List(dir) => cx.background_spawn(async move { list(&dir) }),
            Act::Search(words) => {
                let index = cx.global::<Settings>().name_index;
                cx.background_spawn(async move { search(&words, index) })
            }
            Act::Select(path) => {
                let look = cx.background_spawn(async move { there(&path).map(|_| path) });
                cx.spawn(async move |cx| {
                    let path = look.await?;
                    cx.update(|cx| workspace::route_ipc_shown(format!("{}{}", workspace::SELECT_PREFIX, path.display()), cx));
                    Ok(().into())
                })
            }
            // What they are about was looked at just before.
            Act::Copy { paths, to } => begin(to.clone(), cx, |cx| crate::status_center::transfer(cx, Transfer::Copy, paths, to)),
            Act::Move { paths, to } => begin(to.clone(), cx, |cx| crate::status_center::transfer(cx, Transfer::Move, paths, to)),
            Act::Rename { path, name } => rename(path, name, cx),
            Act::Delete(paths) => begin(paths[0].parent().map(Path::to_path_buf).unwrap_or_default(), cx, |cx| {
                crate::status_center::delete_ex(cx, paths, false, crate::status_center::DeleteHistory::OnlyBin);
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        suite::check_desk::<Agents>().unwrap();
    }

    #[test]
    fn only_a_plain_path_of_a_drive_is_taken() {
        for good in [r"C:\Users\Public", r"D:\a b\ç.txt", r"C:\"] {
            assert!(whole(Path::new(good)).is_ok(), "{good}");
        }
        let long = format!(r"C:\{}", "a".repeat(400));
        for bad in ["", "a.txt", r"C:a.txt", r"\a", r"\\server\share\a", r"\\?\C:\a", r"\\.\C:", r"C:\a\..\b", r"C:\a\.\b", r"C:\a.", r"C:\a ", r"C:\a.txt:x", "C:\\a\u{202e}b", "C:\\a\nb", &long] {
            assert!(whole(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_question_names_every_item_and_nothing_that_is_not_there() {
        // The folder of temporary files may come by its short name, which is not taken: the whole one, without the `\\?\` in front.
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let temp = temp.to_str().unwrap().trim_start_matches(r"\\?\");
        let dir = Path::new(temp).join(format!("lioz-agents-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("para")).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert_eq!(sent(&[a.clone(), b.clone()], &dir.join("para")).unwrap().len(), 3);
        assert!(sent(&[a.clone()], &b).is_err() && sent(&[dir.join("c")], &dir).is_err() && sent(&[], &dir).is_err());
        assert!(target(&Act::Delete(vec![PathBuf::from(r"C:\")])).is_err(), "a whole drive");
        assert_eq!(renamed(&a, "c.txt").unwrap()[1], "→ c.txt");
        assert!(renamed(&a, "A.txt").is_ok(), "another case");
        for bad in ["b.txt", r"para\c.txt", "../c.txt", "", "c.txt:x", r"C:\c.txt"] {
            assert!(renamed(&a, bad).is_err(), "{bad}");
        }
        assert_eq!(list(&dir).unwrap()["items"].as_array().unwrap().len(), 3);
        // Where the drive keeps short names, one is told and not taken.
        let long = dir.join("um nome comprido.txt");
        std::fs::write(&long, "a").unwrap();
        let short = dir.join("UMNOME~1.TXT");
        if short.is_file() {
            assert!(matches!(all_there(&[short]), Err(Refusal::Wrong(why)) if why.contains("um nome comprido.txt")));
        }
        assert!(rf_win::fileops::recycles(&long) && !rf_win::fileops::recycles(Path::new(r"C:\$Recycle.Bin\a")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
