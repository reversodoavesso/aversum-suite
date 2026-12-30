//! Chooses which programs of the suite to have, which of them take the place of Windows' own, and which apps of Windows go.
//!
//! With no argument it opens its window: the programs with their versions where the suite is installed, the wizard where it is not.
//! `setup updates` opens it at the versions and `setup uninstall` at the way out. `setup on` puts every installed program in its place and
//! `setup off` gives all places back. For who makes the suite: `setup pack <build> <file>` writes one file with everything inside, `setup
//! release <build> <folder>` a version that installed suites update from, and `setup key <file>` the key that signs it.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod catalog;
mod central;
mod pack;
mod place;
mod registry;
mod view;
mod words;
mod work;

use std::{collections::BTreeSet, path::Path};

use anyhow::{Context, Result, bail};

/// A program with windows has no console: it writes to that of whoever started it.
fn use_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: it fails when there is none, and nothing is written then.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn order(args: &[String]) -> Result<()> {
    let root = place::root();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["on"] => {
            let all: BTreeSet<_> = catalog::items().map(|i| i.id).filter(|id| catalog::installed(&root, id).is_some()).collect();
            anyhow::ensure!(!all.is_empty(), "nothing is installed in {}", root.display());
            let dock_was_on = registry::is_on("dock");
            registry::apply(&root, &all)?;
            work::lists(&root)?;
            work::sync_dock(&root, all.contains("dock"), dock_was_on);
        }
        // The programs stay, and open from the Start menu.
        ["off"] => {
            let dock_was_on = registry::is_on("dock");
            registry::undo_shell();
            registry::apply(&root, &BTreeSet::new())?;
            work::sync_dock(&root, false, dock_was_on);
        }
        // Native shell mode: boot directly into Aversum Dock via suitefiles-shellguard.exe.
        ["shell", "on"] => registry::set_shell(&root, true)?,
        ["shell", "off"] => {
            registry::undo_shell();
        }
        // The names of the Start menu, after the language changed.
        ["names"] => registry::start_menu(&root)?,
        // The dock asks for it when it starts, and `install-suite.ps1` at its end.
        ["ready"] => work::ready(&root),
        // The end of an update, which the new setup does after the old one brought it.
        ["settle"] => work::settle()?,
        // Silent background check triggered when any app opens (throttled and locked).
        ["check-update"] => check_update(false)?,
        // Silent background download and apply of a newer signed release.
        ["auto-update"] => check_update(true)?,
        ["pack", build, to] | ["pack", build, to, _] => {
            let bytes = pack::write(Path::new(build), Path::new(to), &notes(args.get(3).map(String::as_str))?, secret()?.as_deref()).context("the setup was not written")?;
            println!("{to}: {} MB", bytes >> 20);
        }
        ["release", build, to, ref rest @ ..] => {
            let mut notes_file: Option<&str> = None;
            let mut reuse_dir: Option<&Path> = None;
            let mut base_url: Option<&str> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i] {
                    "--reuse" => {
                        let value = rest.get(i + 1).ok_or_else(|| anyhow::anyhow!("--reuse needs a folder"))?;
                        reuse_dir = Some(Path::new(value));
                        i += 2;
                    }
                    "--base-url" => {
                        let value = rest.get(i + 1).ok_or_else(|| anyhow::anyhow!("--base-url needs an https:// URL"))?;
                        base_url = Some(value);
                        i += 2;
                    }
                    other if other.starts_with("--") => bail!("unknown flag for release: {other}"),
                    other if notes_file.is_none() => {
                        notes_file = Some(other);
                        i += 1;
                    }
                    other => bail!("unexpected argument for release: {other}"),
                }
            }
            let secret = secret()?;
            let notes_text = notes(notes_file)?;
            let stats = pack::release_with(
                Path::new(build),
                Path::new(to),
                pack::ReleaseOptions { notes: &notes_text, secret: secret.as_deref(), reuse: reuse_dir, base_url },
            )
            .context("the version was not written")?;
            println!(
                "{to}: {} {}, {} MB ({} packed, {} cached, {} linked), {}",
                apps::SUITE,
                apps::updates::VERSION,
                stats.packed_bytes >> 20,
                stats.packed_count,
                stats.reused_cache,
                stats.linked_base,
                if secret.is_some() { "signed" } else { "not signed: only a folder of the user may offer it" }
            );
        }
        ["key", to] => {
            let (secret, public) = apps::updates::new_key().map_err(anyhow::Error::msg)?;
            // Never over another one: what it signed could not be updated any more.
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(to).with_context(|| to.to_string())?;
            std::io::Write::write_all(&mut file, secret.as_bytes())?;
            println!("{to} holds the secret half: keep a copy away from this PC and out of the repository.\nFor crates/apps/release.txt: key | {public}");
        }
        _ => bail!("say `updates`, `on`, `off`, `shell on`, `shell off`, `check-update`, `auto-update`, `uninstall`, `pack <build> <file> [notes]`, `release <build> <folder> [notes] [--reuse <dir>] [--base-url <url>]` or `key <file>`"),
    }
    println!("done");
    Ok(())
}

/// The key that signs, in the file that `SUITE_SIGN_KEY` names.
fn secret() -> Result<Option<String>> {
    let file = std::env::var_os("SUITE_SIGN_KEY").filter(|f| !f.is_empty());
    file.map(|f| std::fs::read_to_string(&f).with_context(|| format!("the key in {}", f.display()))).transpose()
}

/// What is new, from a file.
fn notes(file: Option<&str>) -> Result<String> {
    file.map_or(Ok(String::new()), |f| std::fs::read_to_string(f).with_context(|| f.to_owned()))
}

/// Checks the configured release source silently and optionally downloads & applies a newer signed version.
fn check_update(force_apply: bool) -> Result<()> {
    let lock = std::env::temp_dir().join(format!("{}-update-check", apps::SUITE));
    let Ok(_held) = system::held::hold(&lock, false) else {
        return Ok(());
    };
    let choice = apps::updates::Choice::load();
    let Some(shelf) = choice.shelf() else { return Ok(()) };
    let list = match shelf.list() {
        Ok(list) => list,
        Err(e) => {
            eprintln!("new versions: {e}");
            return Ok(());
        }
    };
    let root = place::root();
    let here = apps::updates::installed(&root).unwrap_or_else(|| apps::updates::VERSION.into());
    let updated = apps::updates::record_seen(&shelf, &list, &here);
    if !apps::updates::is_newer(&list.version, &here) {
        return Ok(());
    }
    if !(force_apply || updated.auto) {
        return Ok(());
    }
    let version = list.version.clone();
    let source = work::Source::Shelf(shelf.clone(), list);
    let plan = work::present();
    let report = work::run(&source, &plan, &work::Told::default());
    if !report.failed.is_empty() || report.stopped {
        for why in &report.failed {
            eprintln!("auto-update: {why}");
        }
        return Ok(());
    }
    apps::updates::Choice::change(|c| {
        c.read = apps::updates::now();
        c.available.clear();
        c.available_notes.clear();
        c.release_url.clear();
        c.told.clear();
    });
    let title = tf!("{} {} instalado", apps::SUITE, version);
    let line = if report.busy.is_empty() {
        t!("Os aplicativos já estão atualizados.")
    } else {
        t!("Reinicie os aplicativos abertos para concluir.")
    };
    let toast = rf_win::toast_post::Toast { tag: "version", title: &title, lines: &[line], launch: "open", buttons: &[], stays: false };
    let _ = rf_win::toast_post::show(&apps::updates::app_id(), &toast, |_| apps::updates::open(&["updates"]));
    Ok(())
}

fn main() {
    if let Some(dir) = place::sandbox().filter(|_| std::env::var_os("SUITE_DATA_DIR").is_none()) {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var("SUITE_DATA_DIR", dir.join("data")) };
    }
    words::speak();
    suite::common::translate_borrowed();
    kit::style::load();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["uninstall"] || args == ["updates"] || args == ["updates", "--apply"] {
        return suite::run::<view::Setup>();
    }
    use_console();
    if let Err(e) = order(&args) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
