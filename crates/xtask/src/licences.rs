//! The licences of the libraries that the installed programs are made of, in one file that goes with them. It is made from the packages this
//! PC has already fetched, and `cargo xtask check` fails when it no longer fits `Cargo.lock`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{Found, root, says_in};

/// A workspace, and the file with the licences of what its programs are made of.
pub struct Of {
    folder: &'static str,
    file: &'static str,
    programs: &'static [&'static str],
    head: &'static str,
}

/// The setup puts it beside the programs.
pub const SUITE: Of = Of {
    folder: ".",
    file: "crates/apps/libraries.txt",
    programs: &["apps", "rf-app", "rf-elevate", "rf-shellguard"],
    head: "Libraries of the suite and their licences\n\nMade by `cargo xtask licences`. The parts that were taken into the suite's own code are in THIRD-PARTY-NOTICES.md.\nThe source of each library, in the version used here, is at the address beside its name.\n",
};
pub const REELIOZ: Of = Of {
    folder: "reelioz",
    file: "reelioz/LIBRARIES.txt",
    programs: &["reelioz"],
    head: "Libraries of Reelioz and their licences\n\nMade by `cargo xtask licences`. The parts that were taken into its own code are in THIRD_PARTY_NOTICES.md.\nThe source of each library, in the version used here, is at the address beside its name.\n",
};
const ZLIB: &str = "This software is provided 'as-is', without any express or implied warranty. In no event will the authors be held liable for any damages\narising from the use of this software.\n\nPermission is granted to anyone to use this software for any purpose, including commercial applications, and to alter it and redistribute it\nfreely, subject to the following restrictions:\n\n1. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software\n   in a product, an acknowledgment in the product documentation would be appreciated but is not required.\n2. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.\n3. This notice may not be removed or altered from any source distribution.";

struct Package {
    name: String,
    version: String,
    licence: String,
    /// Where its files are, and the top of the repository they came in.
    folder: PathBuf,
    source: String,
}

fn cargo_home() -> PathBuf {
    std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".cargo"))).unwrap_or_default()
}

fn folders(of: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(of).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

/// `name v1.2.3 (where)|licence|repository`, as `cargo tree` writes it. None for what is our own.
fn package(line: &str) -> Option<Result<Package, String>> {
    let mut parts = line.split('|');
    let (what, licence) = (parts.next()?, parts.next()?.to_owned());
    let mut words = what.splitn(3, ' ');
    let (name, version) = (words.next()?.to_owned(), words.next()?.trim_start_matches('v').to_owned());
    let place = words.next().map(|w| w.trim_matches(['(', ')']));
    let (folder, source) = match place {
        None => (
            folders(&cargo_home().join("registry/src")).into_iter().map(|d| d.join(format!("{name}-{version}"))).find(|d| d.is_dir()),
            format!("https://crates.io/crates/{name}/{version}"),
        ),
        Some(web) if web.starts_with("https://") => {
            let (address, commit) = web.split_once('#')?;
            let address = address.split('?').next().unwrap_or(address).trim_end_matches(".git");
            let start = format!("{}-", address.rsplit('/').next()?);
            let of_it = |d: &PathBuf| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&start));
            let folder = folders(&cargo_home().join("git/checkouts")).into_iter().filter(of_it).flat_map(|d| folders(&d))
                .find(|d| d.file_name().is_some_and(|n| commit.starts_with(&*n.to_string_lossy())));
            (folder, format!("{address}/tree/{commit}"))
        }
        // Copies in `vendor` are changed, and named in the notices. The rest is the suite itself.
        Some(_) => return None,
    };
    Some(folder.ok_or_else(|| format!("{name} {version} is not on this PC: run `cargo fetch`")).map(|folder| Package { name, version, licence, folder, source }))
}

/// Its own files: the MIT one where there is a choice, all of them otherwise, and what it says of others.
fn files(p: &Package) -> Vec<PathBuf> {
    let mut all: Vec<_> = std::fs::read_dir(&p.folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| f.is_file()).collect();
    all.sort();
    let named = |f: &PathBuf, words: &[&str]| f.file_name().is_some_and(|n| words.iter().any(|w| n.to_string_lossy().to_lowercase().contains(w)));
    all.retain(|f| named(f, &["license", "licence", "copying", "unlicense", "notice", "third-party", "third_party", "thirdparty"]) && !named(f, &[".html", ".rs", ".toml", ".json", ".yml"]));
    let choice = !p.licence.contains(" AND ") && (p.licence.contains(" OR ") || p.licence.contains('/')) && p.licence.contains("MIT");
    let (others, own): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| named(f, &["notice", "third"]));
    let mit: Vec<_> = own.iter().filter(|f| choice && named(f, &["mit"])).cloned().collect();
    (if mit.is_empty() { own } else { mit }).into_iter().chain(others).collect()
}

fn read(file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let text = String::from_utf8_lossy(&bytes).replace('\r', "");
    Ok(text.trim_start_matches('\u{feff}').lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_matches('\n').to_owned())
}

/// Code of others that a package carries, with a licence in a folder of its own.
const INNER: [(&str, &str); 6] = [
    ("aws-lc-sys", "aws-lc/LICENSE"),
    ("aws-lc-sys", "aws-lc/third_party/fiat/LICENSE"),
    ("ring", "third_party/fiat/LICENSE"),
    ("rquickjs-sys", "quickjs/LICENSE"),
    ("tracing-core", "src/spin/LICENSE"),
    ("zstd-sys", "zstd/LICENSE"),
];

/// The words of a licence, for a package that only names it.
fn standard(p: &Package, all: &[Package]) -> Result<String, String> {
    let of = |name: &str| all.iter().find(|p| p.name == name).ok_or_else(|| format!("{name}, whose text {} needs, is gone", p.name)).and_then(|p| read(files(p).first().ok_or("it has no file")?));
    if p.name == "alloc-stdlib" {
        // (of the same repository)
        return of("alloc-no-stdlib");
    }
    let text = match p.licence.as_str() {
        l if l.contains("MIT") => {
            let own = read(&root().join("LICENSE"))?;
            format!("MIT License\n\n{}", &own[own.find("Permission").ok_or("LICENSE has no permission")?..])
        }
        "Apache-2.0" => read(&root().join("vendor/rio/LICENSE-APACHE"))?,
        l if l.contains("MPL-2.0") => of("option-ext")?,
        "Zlib" => ZLIB.into(),
        other => return Err(format!("{} {} has no licence file, and {other} is not known here", p.name, p.version)),
    };
    let manifest = read(&p.folder.join("Cargo.toml"))?;
    let authors: String = manifest.lines().skip_while(|l| !l.starts_with("authors")).take_while(|l| !l.is_empty()).scan(false, |over, l| {
        (!std::mem::replace(over, l.ends_with(']'))).then_some(l)
    }).collect();
    let authors: Vec<_> = authors.split('"').skip(1).step_by(2).map(|a| a.split(" <").next().unwrap_or(a)).filter(|a| !a.contains('@')).collect();
    let whose = if authors.is_empty() { format!("the authors of {}", p.name) } else { authors.join(", ") };
    Ok(format!("By {whose}\n\n{text}"))
}

fn made(what: &Of) -> Result<String, String> {
    let mut args = vec!["tree", "--locked", "-e", "normal,no-proc-macro", "--target", "x86_64-pc-windows-msvc", "--prefix", "none", "--no-dedupe", "-f", "{p}|{l}|{r}"];
    args.extend(what.programs.iter().flat_map(|p| ["-p", p]));
    let tree = says_in(&root().join(what.folder), "cargo", &args).ok_or("`cargo tree` failed")?;
    let mut lines: Vec<_> = tree.lines().collect();
    lines.sort();
    lines.dedup();
    let all = lines.into_iter().filter_map(package).collect::<Result<Vec<_>, _>>()?;
    if all.len() < 100 {
        return Err(format!("only {} libraries were found", all.len()));
    }
    // One text stands once, under all that have it.
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in &all {
        let own = files(p);
        let mut found: Vec<_> = if own.is_empty() { vec![standard(p, &all)?] } else { own.iter().map(|f| read(f)).collect::<Result<_, _>>()? };
        for (_, inner) in INNER.iter().filter(|(name, _)| *name == p.name) {
            found.push(read(&p.folder.join(inner))?);
        }
        for text in found {
            texts.entry(text).or_default().push(format!("{} {} ({})\n  {}", p.name, p.version, p.licence, p.source));
        }
    }
    let mut parts: Vec<_> = texts.into_iter().map(|(text, mut of)| {
        of.dedup();
        (of.join("\n"), text)
    }).collect();
    parts.sort();
    let line = "=".repeat(100);
    Ok(parts.into_iter().fold(what.head.to_owned(), |all, (of, text)| format!("{all}\n{line}\n{of}\n\n{text}\n")))
}

pub fn write(what: &Of) -> Found {
    let text = made(what)?;
    std::fs::write(root().join(what.file), &text).map_err(|e| e.to_string())?;
    Ok(format!("{}, {} KB", what.file, text.len() >> 10))
}

pub fn fit(what: &Of) -> Found {
    let file = what.file;
    let there = std::fs::read_to_string(root().join(file)).unwrap_or_default().replace('\r', "");
    if there == made(what)? { Ok(format!("{file} fits Cargo.lock")) } else { Err(format!("{file} is not of these packages: run `cargo xtask licences` and look at what changed")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_are_left_out_and_a_lost_one_is_told() {
        assert!(package(r"kit v0.1.0 (C:\x\crates\kit)|MIT|").is_none());
        assert!(package("").is_none());
        assert!(package("nothing-like-it v9.9.9|MIT|https://x").unwrap().is_err());
    }
}
