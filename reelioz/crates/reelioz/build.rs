//! Dá ao programa o ícone e o nome que o Windows mostra. O ícone é feito por `scripts/icons.ps1` da suíte Aversum.

#[cfg(windows)]
fn main() {
    use std::{env, fs, path::PathBuf};

    println!("cargo:rerun-if-changed=assets/reelioz.ico");
    // A versão da suíte com que ele sai: a marca do repositório onde está o seu código.
    println!("cargo:rerun-if-changed=../../../crates/apps/Cargo.toml");
    let suite = fs::read_to_string("../../../crates/apps/Cargo.toml").unwrap_or_default();
    let suite = suite.lines().find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"')).unwrap_or_default();
    println!("cargo:rustc-env=SUITE_VERSION={suite}");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    // Ao lado do roteiro, para nenhum caminho precisar de escape dentro dele.
    fs::copy("assets/reelioz.ico", out.join("reelioz.ico")).expect("copia o ícone");
    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let numbers = version.split('.').chain(["0"]).collect::<Vec<_>>().join(",");
    let script = out.join("reelioz.rc");
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "reelioz.ico"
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
      VALUE "FileDescription", "Acervel Mídia"
      VALUE "ProductName", "Acervel Mídia"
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
    fs::write(&script, rc).expect("escreve o roteiro");
    embed_resource::compile(&script, embed_resource::NONE).manifest_optional().expect("o ícone entra no programa");
}

#[cfg(not(windows))]
fn main() {}
