//! New programs and new versions, through Windows' own package manager. Only its command line is on every Windows; what it prints is
//! a table for people, in their language, so it is read by where its columns start.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub name: String,
    /// The version in the machine, empty for one that is not there.
    pub now: String,
    pub new: String,
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn run(args: &[&str]) -> Result<(bool, String), String> {
    let out = Command::new("winget").args(args).arg("--disable-interactivity").stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    Ok((out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned()))
}

/// The rows under the line of dashes, by the columns of the line above it. A row with a name cut short keeps its columns.
fn table(text: &str) -> Vec<Vec<String>> {
    // What moves while it waits is written over with returns.
    let lines: Vec<&str> = text.lines().map(|l| l.rsplit('\r').next().unwrap_or(l)).collect();
    let Some(rule) = lines.iter().position(|l| l.len() > 20 && l.bytes().all(|b| b == b'-')) else { return Vec::new() };
    let Some(head) = rule.checked_sub(1).map(|i| lines[i].chars().collect::<Vec<_>>()) else { return Vec::new() };
    let starts: Vec<usize> = (0..head.len()).filter(|&i| head[i] != ' ' && (i == 0 || head[i - 1] == ' ')).collect();
    lines[rule + 1..].iter().map_while(|line| {
        let line: Vec<char> = line.chars().collect();
        // The line that counts them, or nothing, ends the table: it does not leave a blank before the second column.
        let second = *starts.get(1)?;
        if line.len() <= second || line[second - 1] != ' ' {
            return None;
        }
        Some(starts.iter().enumerate().map(|(i, &from)| {
            let to = starts.get(i + 1).copied().unwrap_or(usize::MAX).min(line.len());
            line.get(from..to).map(|c| c.iter().collect::<String>().trim().to_owned()).unwrap_or_default()
        }).collect())
    }).collect()
}

/// An identifier as winget has them: nothing that could be taken for an option, or that was cut short.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('-') && id.chars().all(|c| c.is_alphanumeric() || "._-+".contains(c))
}

/// Newer versions of what is installed.
pub fn updates() -> Result<Vec<Offer>, String> {
    let (_, text) = run(&["upgrade", "--source", "winget"])?;
    Ok(table(&text).into_iter().filter(|r| r.len() >= 4 && is_id(&r[1])).map(|r| Offer { name: r[0].clone(), id: r[1].clone(), now: r[2].clone(), new: r[3].clone() }).collect())
}

pub fn find(wanted: &str) -> Result<Vec<Offer>, String> {
    let wanted = wanted.trim();
    if wanted.is_empty() || wanted.starts_with('-') {
        return Ok(Vec::new());
    }
    let (_, text) = run(&["search", wanted, "--source", "winget", "--count", "60"])?;
    Ok(table(&text).into_iter().filter(|r| r.len() >= 3 && is_id(&r[1])).map(|r| Offer { name: r[0].clone(), id: r[1].clone(), now: String::new(), new: r[2].clone() }).collect())
}

/// Installs, or updates what is there. Its installer may ask for an administrator. Terms to accept are not accepted here: it ends
/// with what winget said.
pub fn get(id: &str, update: bool) -> Result<(), String> {
    if !is_id(id) {
        return Err("not an identifier".into());
    }
    let (ok, text) = run(&[if update { "upgrade" } else { "install" }, "--id", id, "--exact", "--source", "winget"])?;
    if ok { Ok(()) } else { Err(text.lines().rev().map(|l| l.rsplit('\r').next().unwrap_or(l).trim()).find(|l| !l.is_empty()).unwrap_or_default().to_owned()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_read_by_its_columns_in_any_language() {
        let text = "   - \r   \\ \rNome             ID              Versão  Disponível Origem\n---------------------------------------------------------\nMozilla Firefox  Mozilla.Firefox 140.0   162.0.2    winget\nVisual C++ (x64… Micro.VC+.x64   14.44   14.52      winget\n2 atualizações disponíveis.\n";
        let rows = table(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], ["Mozilla Firefox", "Mozilla.Firefox", "140.0", "162.0.2", "winget"]);
        assert_eq!(rows[1][1], "Micro.VC+.x64");
        assert!(table("Nenhum pacote encontrado.").is_empty());
    }

    #[test]
    fn an_option_is_not_an_identifier() {
        assert!(is_id("Microsoft.VCRedist.2015+.x64") && is_id("7zip.7zip"));
        assert!(!is_id("--all") && !is_id("a b") && !is_id("Mozilla.Fire…") && !is_id(""));
    }
}
