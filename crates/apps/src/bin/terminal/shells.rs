//! The shells found on this PC.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    pub name: String,
    /// The program and its arguments, quoted as Windows expects.
    pub command: String,
}

impl Shell {
    fn new(name: impl Into<String>, program: &Path, args: &[&str]) -> Self {
        let mut command = quote(&program.to_string_lossy());
        for arg in args {
            command.push(' ');
            command.push_str(&quote(arg));
        }
        Self { name: name.into(), command }
    }
}

/// As `CommandLineToArgvW` reads it back.
fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.into();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.push_str(&"\\".repeat(slashes));
    out.push('"');
    out
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| p.is_file())
}

fn folder(variable: &str, rest: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os(variable)?).join(rest)).filter(|p| p.is_file())
}

/// The distributions of the Linux subsystem, from the registry: asking `wsl.exe` can take seconds.
fn distributions() -> Vec<String> {
    let Ok(all) = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Lxss") else { return Vec::new() };
    let mut names: Vec<String> = all
        .keys()
        .into_iter()
        .flatten()
        .filter_map(|key| all.open(key).ok()?.get_string("DistributionName").ok())
        // The machinery of another program, with no shell for people.
        .filter(|name| !name.starts_with("docker-desktop"))
        .collect();
    names.sort();
    names
}

/// The best one first. Reads the disk and the registry.
pub fn find() -> Vec<Shell> {
    let mut found = Vec::new();
    if let Some(p) = folder("ProgramFiles", r"PowerShell\7\pwsh.exe").or_else(|| on_path("pwsh.exe")) {
        found.push(Shell::new("PowerShell 7", &p, &["-NoLogo"]));
    }
    if let Some(p) = folder("SystemRoot", r"System32\WindowsPowerShell\v1.0\powershell.exe") {
        found.push(Shell::new("Windows PowerShell", &p, &["-NoLogo"]));
    }
    if let Some(p) = folder("SystemRoot", r"System32\cmd.exe") {
        found.push(Shell::new(t!("Prompt de Comando"), &p, &[]));
    }
    if let Some(p) = folder("ProgramFiles", r"Git\bin\bash.exe") {
        found.push(Shell::new("Git Bash", &p, &["--login", "-i"]));
    }
    if let Some(p) = folder("SystemRoot", r"System32\wsl.exe") {
        found.extend(distributions().iter().map(|name| Shell::new(name.as_str(), &p, &["-d", name])));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_quoting() {
        assert_eq!(quote("-NoLogo"), "-NoLogo");
        assert_eq!(quote(r"C:\Program Files\a.exe"), r#""C:\Program Files\a.exe""#);
        assert_eq!(quote(r#"a "b""#), r#""a \"b\"""#);
        assert_eq!(quote(r"a b\"), r#""a b\\""#);
        assert_eq!(quote(""), r#""""#);
    }

    #[test]
    fn windows_always_has_a_shell() {
        let all = find();
        assert!(all.iter().any(|s| s.name == "Prompt de Comando"), "{all:?}");
    }
}
