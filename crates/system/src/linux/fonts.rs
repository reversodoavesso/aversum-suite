//! The fonts of the PC and those inside a file, from fontconfig's programs.

use std::path::{Path, PathBuf};

use super::says;

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub name: String,
    /// 400 is regular, 700 is bold.
    pub weight: u32,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub name: String,
    pub styles: Vec<Style>,
    pub files: Vec<PathBuf>,
}

// One font in a line. The first name of a list of them is the one in English.
const FORM: &str = "%{family[0]}\t%{style[0]}\t%{weight}\t%{slant}\t%{file}\n";

/// From fontconfig's measure, which has points of its own.
fn weight(theirs: f32) -> u32 {
    const POINTS: [(f32, f32); 9] = [(0., 100.), (40., 200.), (50., 300.), (80., 400.), (100., 500.), (180., 600.), (200., 700.), (205., 800.), (210., 900.)];
    let after = POINTS.iter().position(|(at, _)| *at >= theirs).unwrap_or(POINTS.len() - 1).max(1);
    let ((a, x), (b, y)) = (POINTS[after - 1], POINTS[after]);
    (x + (y - x) * ((theirs - a) / (b - a)).clamp(0., 1.)).round() as u32
}

fn read(text: &str) -> Vec<Family> {
    let mut all: Vec<Family> = Vec::new();
    for line in text.lines() {
        let cells: Vec<&str> = line.split('\t').collect();
        let [name, style, heavy, slant, file] = cells[..] else { continue };
        let at = all.iter().position(|f| f.name == name).unwrap_or_else(|| {
            all.push(Family { name: name.into(), styles: Vec::new(), files: Vec::new() });
            all.len() - 1
        });
        let family = &mut all[at];
        let style = Style { name: style.into(), weight: heavy.parse().map_or(400, weight), italic: slant != "0" };
        if !family.styles.contains(&style) {
            family.styles.push(style);
        }
        let file = PathBuf::from(file);
        if !family.files.contains(&file) {
            family.files.push(file);
        }
    }
    all.iter_mut().for_each(|f| f.styles.sort_by_key(|s| (s.weight, s.italic)));
    all.sort_by_key(|f| f.name.to_lowercase());
    all
}

/// Every family of the PC, by name.
pub fn installed() -> anyhow::Result<Vec<Family>> {
    says("fc-list", &["--format", FORM]).map(|t| read(&t)).ok_or_else(|| anyhow::anyhow!("fontconfig did not answer"))
}

/// The families in a font file, which need not be installed.
pub fn in_file(path: &Path) -> anyhow::Result<Vec<Family>> {
    let path = path.to_str().ok_or_else(|| anyhow::anyhow!("the name of the file cannot be read"))?;
    says("fc-scan", &["--format", FORM, path]).map(|t| read(&t)).ok_or_else(|| anyhow::anyhow!("it is not a font"))
}

fn folder() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute());
    Some(data.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?.join("fonts"))
}

/// The files that this user installed, with their names.
pub fn mine() -> Vec<(String, PathBuf)> {
    let Some(all) = folder().and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    all.flatten().map(|e| e.path()).filter(|p| p.is_file()).map(|p| (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), p)).collect()
}

/// Removes files that this user installed, to the trash. Returns how many went.
pub fn remove(files: &[PathBuf]) -> anyhow::Result<usize> {
    let gone: Vec<_> = mine().into_iter().map(|(_, m)| m).filter(|m| files.contains(m)).collect();
    if !gone.is_empty() {
        super::fileops::shell_delete_quiet(&gone, true)?;
        let _ = super::quiet("fc-cache", &[]).status();
    }
    Ok(gone.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_fonts_is_read() {
        let all = read("Noto Sans\tBold\t200\t0\t/a/b.ttf\nNoto Sans\tRegular\t80\t0\t/a/r.ttf\nArimo\tItalic\t80\t100\t/a/i.ttf\n");
        assert_eq!(all.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Arimo", "Noto Sans"]);
        assert_eq!(all[1].styles.iter().map(|s| s.weight).collect::<Vec<_>>(), [400, 700]);
        assert!(all[0].styles[0].italic);
    }
}
