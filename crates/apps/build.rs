//! Gives each program its icon and the name that Windows shows in Open with, Default apps and Task Manager.
//! `scripts/icons.ps1` draws the icons.

#[cfg(windows)]
fn main() {
    use std::{env, fs, path::PathBuf};

    let var = |name: &str| env::var(name).expect(name);
    let (here, out) = (PathBuf::from(var("CARGO_MANIFEST_DIR")), PathBuf::from(var("OUT_DIR")));

    // The suite's name is written in one place, which `scripts/brand.ps1` changes.
    let names = here.join("../kit/src/files.rs");
    println!("cargo:rerun-if-changed={}", names.display());
    let text = fs::read_to_string(&names).expect("read files.rs");
    let suite = text.split_once("pub const SUITE: &str = \"").and_then(|(_, t)| t.split_once('"')).expect("SUITE in files.rs").0;
    let list = here.join("programs.txt");
    println!("cargo:rerun-if-changed={}", list.display());
    let list = fs::read_to_string(&list).expect("read programs.txt");
    let named = list.lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
        let cells: Vec<&str> = l.split('|').map(str::trim).collect();
        Some((*cells.first()?, cells.get(2)?.replace("{}", suite)))
    });

    // Every language in one packed file, for the setup.
    let words = here.join("../lang/words");
    println!("cargo:rerun-if-changed={}", words.display());
    let mut all = std::collections::BTreeMap::new();
    for file in fs::read_dir(&words).expect("read the languages").flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
        println!("cargo:rerun-if-changed={}", file.display());
        all.insert(file.file_stem().unwrap().to_string_lossy().into_owned(), fs::read_to_string(&file).expect("read a language"));
    }
    let all = serde_json::to_vec(&all).expect("write the languages");
    fs::write(out.join("words.zst"), zstd::encode_all(&all[..], 19).expect("pack the languages")).expect("write the languages");

    let version = var("CARGO_PKG_VERSION");
    let numbers = version.split('.').chain(["0"]).collect::<Vec<_>>().join(",");
    for (bin, name) in named {
        let icon = here.join(format!("assets/{bin}.ico"));
        println!("cargo:rerun-if-changed={}", icon.display());
        // Copied beside the script, so that no path has to be escaped in it.
        fs::copy(&icon, out.join(format!("{bin}.ico"))).expect("copy the icon");
        let script = out.join(format!("{bin}.rc"));
        let rc = format!(
            r#"1 ICON "{bin}.ico"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "041604B0"
    BEGIN
      VALUE "FileDescription", "{name}"
      VALUE "ProductName", "{name}"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0416, 0x04B0
  END
END
"#
        );
        fs::write(&script, rc).expect("write the .rc");
        embed_resource::compile_for(&script, [bin], embed_resource::NONE).manifest_optional().expect("embed the icon");
    }
}

#[cfg(not(windows))]
fn main() {}
