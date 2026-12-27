//! The programs for more than one system ask the crate `system`, and only the others name Windows. `docs/systems.md`

use std::{fs, path::{Path, PathBuf}};

fn sources(at: &Path, found: &mut Vec<PathBuf>) {
    if at.is_dir() {
        fs::read_dir(at).unwrap().flatten().for_each(|e| sources(&e.path(), found));
    } else if at.extension().is_some_and(|e| e == "rs") {
        found.push(at.to_owned());
    }
}

/// Lines that name Windows and are not under a `#[cfg(windows)]` of their own item.
fn wrong(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    // How deep the item under the attribute stands, until it ends.
    let mut inside: Option<usize> = None;
    for (n, line) in text.lines().enumerate() {
        let depth = line.len() - line.trim_start().len();
        match inside {
            Some(at) => {
                let ends = depth == at && (line.trim_start().starts_with('}') || line.trim_end().ends_with(';'));
                inside = (!ends).then_some(at);
            }
            None if line.trim() == "#[cfg(windows)]" => inside = Some(depth),
            None if !line.trim_start().starts_with("//")
                && ["rf_win::", "windows::", "windows_registry", "webview2", "os::windows"].iter().any(|w| line.contains(w)) => found.push(n + 1),
            None => {}
        }
    }
    found
}

#[test]
fn only_programs_of_windows_name_it() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = fs::read_to_string(here.join("Cargo.toml")).unwrap();
    let only_windows: Vec<&str> = manifest.split("[[bin]]").skip(1).filter(|b| b.contains("required-features")).filter_map(|b| b.split('"').nth(1)).collect();
    assert!(only_windows.contains(&"dock") && !only_windows.contains(&"notes"));
    let library = fs::read_to_string(here.join("src/lib.rs")).unwrap();
    let gated: Vec<&str> = library.split("#[cfg(windows)]\npub mod ").skip(1).filter_map(|m| m.split(';').next()).collect();

    let mut all = Vec::new();
    for dir in ["src", "../suite/src"] {
        sources(&here.join(dir), &mut all);
    }
    let of_windows = |file: &Path| {
        let inside: Vec<_> = file.strip_prefix(here.join("src")).into_iter().flatten().map(|p| p.to_string_lossy().trim_end_matches(".rs").to_owned()).collect();
        match &inside[..] {
            [bin, program, ..] if bin == "bin" => only_windows.contains(&program.as_str()),
            [module] => gated.contains(&module.as_str()),
            _ => false,
        }
    };
    let bad: Vec<_> = all.iter().filter(|f| !of_windows(f)).flat_map(|f| wrong(&fs::read_to_string(f).unwrap()).into_iter().map(|n| format!("{}:{n}", f.display()))).collect();
    assert!(bad.is_empty(), "ask the crate `system` instead: {bad:#?}");
}
