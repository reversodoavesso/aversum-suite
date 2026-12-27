//! `cargo xtask doctor` tells what this PC lacks to build the suite. `cargo xtask check [file]` tells whether the packages it is made
//! of, and the finished file when one is given, pass. Neither installs or changes anything. `cargo xtask new-app` begins a program, and
//! `cargo xtask licences` writes the licences of the libraries.

mod licences;
mod new_app;

use std::{
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

/// What was found, or what to do about it.
type Found = Result<String, String>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("crates/xtask is two folders down").into()
}

/// What a program prints, when it starts and ends well.
fn says(program: &str, args: &[&str]) -> Option<String> {
    says_in(&root(), program, args)
}

fn says_in(folder: &Path, program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).current_dir(folder).stdin(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Runs with its output on the screen.
fn passes(program: &str, args: &[&str]) -> Found {
    match Command::new(program).args(args).current_dir(root()).stdin(Stdio::null()).status() {
        Ok(s) if s.success() => Ok("passed".into()),
        Ok(s) => Err(format!("`{program} {}` failed ({s}): its lines above say why", args.join(" "))),
        Err(e) => Err(format!("`{program}` did not start: {e}")),
    }
}

/// "rustc 1.101.0 (4fe83d837 2026-12-22)" is 1.101.
fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split_whitespace().nth(1)?.split(['.', '-']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn rust() -> Found {
    let oldest = version(concat!("rust ", env!("CARGO_PKG_RUST_VERSION"))).expect("rust-version in Cargo.toml");
    let text = says("rustc", &["-V"]).ok_or("Rust is missing: install it from https://rustup.rs")?;
    if version(&text).is_some_and(|v| v >= oldest) { Ok(text) } else { Err(format!("{text} is too old, {}.{} is needed: run `rustup update`", oldest.0, oldest.1)) }
}

fn program_files() -> PathBuf {
    std::env::var_os("ProgramFiles(x86)").map_or_else(|| r"C:\Program Files (x86)".into(), PathBuf::from)
}

/// The compiler of the shaders, in the newest SDK that has it.
fn sdk() -> Found {
    let kits = program_files().join(r"Windows Kits\10\bin");
    let mut found: Vec<_> = std::fs::read_dir(kits).into_iter().flatten().flatten().map(|e| e.path().join(r"x64\fxc.exe")).filter(|p| p.is_file()).collect();
    found.sort();
    found.pop().map(|p| p.display().to_string()).ok_or_else(|| "fxc.exe is missing: install the Windows SDK with the Visual Studio Installer".into())
}

fn linker() -> Found {
    let asks = ["-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"];
    let place = says(&program_files().join(r"Microsoft Visual Studio\Installer\vswhere.exe").to_string_lossy(), &asks).filter(|p| !p.is_empty());
    place.ok_or_else(|| "The C++ build tools are missing: install \"Desktop development with C++\" with the Visual Studio Installer".into())
}

fn git() -> Found {
    says("git", &["--version"]).ok_or_else(|| "git is missing: some packages come through it. Install it, or set CARGO_NET_GIT_FETCH_WITH_CLI=false".into())
}

fn tool(name: &str) -> Found {
    says(&format!("cargo-{name}"), &["--version"]).ok_or_else(|| format!("cargo-{name} is missing: `cargo install cargo-{name} --locked`"))
}

/// The versions and hashes of `Cargo.lock` are what the build takes, with nothing to add or change.
fn locked() -> Found {
    says("cargo", &["metadata", "--locked", "--format-version", "1"]).map(|_| "Cargo.lock is complete".into())
        .ok_or_else(|| "Cargo.lock does not fit the Cargo.toml files: build once, look at what changed in it, and commit it".into())
}

fn deny(manifest: &str) -> Found {
    tool("deny")?;
    passes("cargo-deny", &["--manifest-path", manifest, "check", "--hide-inclusion-graph", "-A", "duplicate", "advisories", "bans", "licenses", "sources"])
}

fn vet() -> Found {
    tool("vet")?;
    if !root().join("supply-chain/config.toml").is_file() {
        return Err("no package was looked at yet: `cargo vet init` starts the list".into());
    }
    passes("cargo", &["vet", "--locked"])
}

/// What Windows would say of the file. It is only looked at: nothing is moved or deleted.
fn defender(file: &Path) -> Found {
    let file = std::path::absolute(file).ok().filter(|f| f.is_file()).ok_or_else(|| format!("{} is not there", file.display()))?;
    let scanner = std::env::var_os("ProgramFiles").map_or_else(|| r"C:\Program Files".into(), PathBuf::from).join(r"Windows Defender\MpCmdRun.exe");
    let out = Command::new(scanner).args(["-Scan", "-ScanType", "3", "-DisableRemediation", "-File"]).arg(&file).output().map_err(|e| format!("Defender did not start: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(format!("nothing found in {}", file.display())),
        code => Err(format!("Defender answered {code:?}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))),
    }
}

/// A new program, with its icon drawn. What it says of itself is left to be written.
fn begin(id: &str, title: &str, glyph: &str) -> Result<(), String> {
    let (files, named) = new_app::plan(&root(), &new_app::Ask { id, title, glyph })?;
    for (file, text) in &files {
        std::fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    let script = root().join("scripts/icons.ps1");
    passes("powershell", &["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &script.to_string_lossy(), "-Only", id])?;
    println!("\n{title} is ready in crates/apps/src/bin/{id}.rs. It opens, tests and installs like the others:");
    println!("  cargo run --profile fast -p apps --bin {id}\n  cargo test --profile fast -p apps -p lang\n  scripts/install-suite.ps1 -Build target\\release -Only {id}");
    println!("Left to you:");
    println!("- crates/apps/commands.txt has \"{id}.add change\": what agents may ask of it. The user approves that line, and each one you change.");
    println!("- crates/apps/src/bin/setup/catalog.rs: the second text says what it is for, and the group is where the setup shows it.");
    if named > 0 {
        println!("- crates/lang/words: {named} languages show the name as \"{title}\". Translate it where it is not a proper name.");
    }
    Ok(())
}

fn tell(all: Vec<(&str, Found)>) -> ExitCode {
    println!();
    for (name, found) in &all {
        match found {
            Ok(text) => println!("ok    {name}: {}", text.lines().next().unwrap_or_default()),
            Err(text) => println!("FAIL  {name}: {text}"),
        }
    }
    if all.iter().all(|a| a.1.is_ok()) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["doctor"] => tell(vec![("Rust", rust()), ("C++ tools", linker()), ("Windows SDK", sdk()), ("git", git()), ("cargo-deny", tool("deny")), ("cargo-vet", tool("vet"))]),
        ["check", ref file @ ..] if file.len() < 2 => {
            let mut all = vec![("Locked versions", locked()), ("Flaws, licences and sources", deny("Cargo.toml")), ("Looked at", vet()), ("Licences that go with the programs", licences::fit(&licences::SUITE)),
                // It is beside the suite, with a list of packages of its own.
                ("Flaws, licences and sources of Reelioz", deny("reelioz/Cargo.toml")), ("Licences that go with Reelioz", licences::fit(&licences::REELIOZ))];
            all.extend(file.first().map(|f| ("Finished file", defender(Path::new(f)))));
            tell(all)
        }
        ["new-app", id, title, ref glyph @ ..] if glyph.len() < 2 => match begin(id, title, glyph.first().copied().unwrap_or("app-window")) {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                eprintln!("{why}");
                ExitCode::FAILURE
            }
        },
        ["licences"] => tell(vec![("Licences", licences::write(&licences::SUITE)), ("Licences of Reelioz", licences::write(&licences::REELIOZ))]),
        _ => {
            eprintln!("cargo xtask doctor | check [file] | licences | new-app <id> <name> [icon]\n  such as: cargo xtask new-app agenda \"Agenda\" calendar-days");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(version("rustc 1.101.0 (4fe83d837 2026-12-22)"), Some((1, 101)));
        assert_eq!(version("rustc 1.102.0-nightly (x)"), Some((1, 102)));
        assert!(version("rustc 1.99.1") < version("rustc 1.100"));
        assert_eq!(version("rustc"), None);
    }
}
