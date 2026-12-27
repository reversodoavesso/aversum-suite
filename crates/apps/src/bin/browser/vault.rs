//! Passwords, kept by Bitwarden. This runs its command line program, which is installed apart.
//!
//! Secrets go to it in environment variables or standard input, never as arguments, which other programs can list.
//! Nothing secret is written to disk here: the program keeps its own encrypted copy, in a folder of ours so that it
//! does not disturb another use of it. Every call blocks, so call from a background thread.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::Deserialize;
use std::{
    ffi::OsStr,
    io::Write as _,
    os::windows::process::CommandExt as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use zeroize::{Zeroize as _, Zeroizing};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PASSWORD: &str = "VAULT_PASSWORD";

pub type Secret = Zeroizing<String>;

/// Said to the user as it is.
pub type Failure = String;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// The command line program was not found.
    Missing,
    SignedOut,
    Locked { email: String },
}

/// An entry of the vault that signs in to something.
#[derive(Clone)]
pub struct Login {
    pub id: String,
    pub name: String,
    pub user: String,
    pub pass: Secret,
    uris: Vec<Uri>,
    /// The user wants the master password asked for before this one is used.
    pub guarded: bool,
}

impl Login {
    #[cfg(test)]
    pub fn sample(id: &str, user: &str, pass: &str, site: &str) -> Self {
        let uris = vec![Uri { kind: None, uri: site.into() }];
        Self { id: id.into(), name: id.into(), user: user.into(), pass: Secret::new(pass.into()), uris, guarded: false }
    }

    pub fn belongs(&self, page: &str) -> bool {
        self.uris.iter().any(|u| crate::address::belongs(&u.uri, u.kind, page))
    }
}

#[derive(Clone, Deserialize)]
struct Uri {
    #[serde(default, rename = "match")]
    kind: Option<u8>,
    #[serde(default)]
    uri: String,
}

#[derive(Deserialize)]
struct RawItem {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    reprompt: u8,
    login: Option<RawLogin>,
}

#[derive(Deserialize)]
struct RawLogin {
    username: Option<String>,
    password: Option<String>,
    uris: Option<Vec<Uri>>,
}

impl RawItem {
    /// None for cards, notes and identities.
    fn login(self) -> Option<Login> {
        let login = self.login?;
        Some(Login {
            id: self.id,
            name: self.name.unwrap_or_default(),
            user: login.username.unwrap_or_default(),
            pass: login.password.unwrap_or_default().into(),
            uris: login.uris.unwrap_or_default(),
            guarded: self.reprompt != 0,
        })
    }
}

pub enum Account {
    Email { email: String, code: String },
    /// For accounts that the program cannot sign in with a password alone.
    Key { id: String, secret: Secret },
}

#[derive(Clone)]
pub struct Cli {
    program: PathBuf,
    dir: PathBuf,
}

impl Cli {
    /// Beside our own data first, then wherever the user installed it.
    pub fn find(data: &Path) -> Option<Self> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let folders = std::iter::once(data.join("bitwarden")).chain(std::env::split_paths(&path));
        let program = folders
            // A relative entry would be looked up in whatever folder this was started from.
            .filter(|d| d.is_absolute())
            .flat_map(|d| [d.join("bw.exe"), d.join("bw.cmd")])
            .find(|p| p.is_file())?;
        Some(Self { program, dir: data.join("bitwarden").join("data") })
    }

    fn run<S: AsRef<OsStr>>(&self, args: &[S], secrets: &[(&str, &str)], input: Option<&str>) -> Result<Secret, Failure> {
        let missing = |e: std::io::Error| tf!("O Bitwarden CLI não abriu: {e}");
        std::fs::create_dir_all(&self.dir).map_err(missing)?;
        let mut child = Command::new(&self.program)
            .args(args)
            .arg("--nointeraction")
            .env("BITWARDENCLI_APPDATA_DIR", &self.dir)
            .env_remove("BW_SESSION")
            .envs(secrets.iter().copied())
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(missing)?;
        if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
            // A program that ends early closes the pipe. Its own words say why.
            let _ = pipe.write_all(input.as_bytes());
        }
        let mut out = child.wait_with_output().map_err(missing)?;
        let said = Zeroizing::new(String::from_utf8_lossy(&out.stdout).trim().to_string());
        out.stdout.zeroize();
        if out.status.success() { Ok(said) } else { Err(explain(&String::from_utf8_lossy(&out.stderr))) }
    }

    pub fn status(&self) -> Result<Status, Failure> {
        #[derive(Deserialize)]
        struct Raw {
            status: String,
            #[serde(rename = "userEmail")]
            email: Option<String>,
        }
        let said = self.run(&["status"], &[], None)?;
        let raw: Raw = serde_json::from_str(&said).map_err(|_| t!("O Bitwarden CLI deu uma resposta desconhecida").to_string())?;
        Ok(if raw.status == "unauthenticated" { Status::SignedOut } else { Status::Locked { email: raw.email.unwrap_or_default() } })
    }

    /// The vault's server must be set while signed out.
    pub fn sign_in(&self, server: &str, account: &Account, password: &Secret) -> Result<Session, Failure> {
        self.run(&["config", "server", server], &[], None)?;
        match account {
            Account::Email { email, code } => {
                let mut args = vec!["login", email.trim(), "--raw", "--passwordenv", PASSWORD];
                if !code.trim().is_empty() {
                    args.extend(["--method", "0", "--code", code.trim()]);
                }
                let key = self.run(&args, &[(PASSWORD, password)], None)?;
                self.open(key)
            }
            Account::Key { id, secret } => {
                self.run(&["login", "--apikey"], &[("BW_CLIENTID", id.trim()), ("BW_CLIENTSECRET", secret.trim())], None)?;
                self.unlock(password)
            }
        }
    }

    pub fn unlock(&self, password: &Secret) -> Result<Session, Failure> {
        let key = self.run(&["unlock", "--raw", "--passwordenv", PASSWORD], &[(PASSWORD, password)], None)?;
        self.open(key)
    }

    fn open(&self, key: Secret) -> Result<Session, Failure> {
        if key.is_empty() {
            return Err(t!("O Bitwarden não destravou o cofre").into());
        }
        Ok(Session { cli: self.clone(), key })
    }

    pub fn sign_out(&self) -> Result<(), Failure> {
        self.run(&["logout"], &[], None).map(drop)
    }
}

/// An open vault. The key is wiped from memory when the last copy goes.
#[derive(Clone)]
pub struct Session {
    cli: Cli,
    key: Secret,
}

impl Session {
    fn run(&self, args: &[&str], input: Option<&str>) -> Result<Secret, Failure> {
        self.cli.run(args, &[("BW_SESSION", &self.key)], input)
    }

    /// Every login, by name. Without a connection it is the copy from the last time.
    pub fn logins(&self) -> Result<Vec<Login>, Failure> {
        if let Err(e) = self.run(&["sync"], None) {
            eprintln!("the vault was not brought up to date: {e}");
        }
        let said = self.run(&["list", "items"], None)?;
        let raw: Vec<RawItem> = serde_json::from_str(&said).map_err(|_| t!("O cofre veio em um formato desconhecido").to_string())?;
        let mut list: Vec<Login> = raw.into_iter().filter_map(RawItem::login).collect();
        list.sort_by_key(|l| apps::fold(&l.name));
        Ok(list)
    }

    pub fn add(&self, name: &str, site: &str, user: &str, pass: &Secret) -> Result<Login, Failure> {
        let mut item = serde_json::json!({
            "type": 1, "name": name, "notes": null, "favorite": false, "reprompt": 0, "fields": [],
            "organizationId": null, "collectionIds": null, "folderId": null,
            "login": { "username": user, "password": pass.as_str(), "totp": null, "uris": [{ "match": null, "uri": site }] },
        });
        self.send(&["create", "item"], &mut item)
    }

    /// Everything else in the entry stays as it is.
    pub fn change(&self, id: &str, pass: &Secret) -> Result<Login, Failure> {
        let said = self.run(&["get", "item", id], None)?;
        let mut item: serde_json::Value = serde_json::from_str(&said).map_err(|_| t!("O item veio em um formato desconhecido").to_string())?;
        if !item["login"].is_object() {
            return Err(t!("Este item não guarda um login").into());
        }
        item["login"]["password"] = pass.as_str().into();
        self.send(&["edit", "item", id], &mut item)
    }

    fn send(&self, args: &[&str], item: &mut serde_json::Value) -> Result<Login, Failure> {
        let text = Zeroizing::new(item.to_string());
        let coded = Zeroizing::new(BASE64_STANDARD.encode(text.as_bytes()));
        if let Some(serde_json::Value::String(pass)) = item.pointer_mut("/login/password") {
            pass.zeroize();
        }
        let said = self.run(args, Some(&coded))?;
        serde_json::from_str::<RawItem>(&said)
            .ok()
            .and_then(RawItem::login)
            .ok_or_else(|| t!("O Bitwarden não confirmou que salvou").to_string())
    }

    /// The same as `lock` without waiting for it, for when this program is ending. The other one goes on alone.
    pub fn lock_and_leave(&self) {
        let started = Command::new(&self.cli.program)
            .args(["lock", "--nointeraction"])
            .env("BITWARDENCLI_APPDATA_DIR", &self.cli.dir)
            .env_remove("BW_SESSION")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        if let Err(e) = started {
            eprintln!("the vault program did not lock: {e}");
        }
    }

    /// Makes the key useless, also to whoever may have copied it.
    pub fn lock(&self) {
        if let Err(e) = self.cli.run(&["lock"], &[], None) {
            eprintln!("the vault program did not lock: {e}");
        }
    }
}

fn explain(said: &str) -> Failure {
    let low = said.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if any(&["username or password is incorrect", "invalid master password", "invalid_grant"]) {
        t!("E-mail ou senha mestra incorretos").into()
    } else if any(&["client_id or client_secret", "invalid_client", "invalid api key"]) {
        t!("Chave de API incorreta").into()
    } else if any(&["code is required", "two-step", "new device", "verification"]) {
        t!("Digite o código do seu aplicativo autenticador. Se a conta não usa duas etapas, entre com a chave de API.").into()
    } else if any(&["enotfound", "econnrefused", "etimedout", "fetch failed", "getaddrinfo", "network"]) {
        t!("Sem conexão com o Bitwarden").into()
    } else {
        let line = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(t!("sem detalhes"));
        tf!("O Bitwarden respondeu: {}", line.chars().take(160).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_logins_are_read_and_gaps_do_no_harm() {
        let raw = r#"[
            {"id":"1","type":1,"name":"Site","reprompt":0,"login":{"username":"ana","password":"p","uris":[{"match":null,"uri":"https://exemplo.com"}]}},
            {"id":"2","type":2,"name":"Nota","reprompt":0,"secureNote":{"type":0}},
            {"id":"3","type":1,"name":null,"reprompt":1,"login":{"username":null,"password":null,"uris":null}}
        ]"#;
        let items: Vec<RawItem> = serde_json::from_str(raw).unwrap();
        let logins: Vec<Login> = items.into_iter().filter_map(RawItem::login).collect();
        assert_eq!(logins.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["1", "3"]);
        assert!(logins[0].belongs("https://conta.exemplo.com") && !logins[0].belongs("https://outro.com"));
        assert!(!logins[0].guarded && logins[1].guarded && !logins[1].belongs("https://exemplo.com"));
    }

    #[test]
    fn failures_are_explained() {
        assert_eq!(explain("Username or password is incorrect. Try again."), "E-mail ou senha mestra incorretos");
        assert!(explain("Code is required.").contains("chave de API"));
        assert_eq!(explain("FetchError: getaddrinfo ENOTFOUND x"), "Sem conexão com o Bitwarden");
        assert_eq!(explain("\n Not found.\nmore"), "O Bitwarden respondeu: Not found.");
    }

    /// The stand-in writes down how it was called. No secret may be among the arguments.
    #[test]
    fn secrets_are_never_arguments() {
        let dir = std::env::temp_dir().join(format!("vault-test-{}", std::process::id()));
        let program = dir.join("bitwarden").join("bw.cmd");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        let script = "@echo off\r\n>>\"%~dp0calls.txt\" echo %*\r\nif \"%1\"==\"login\" echo KEY-%VAULT_PASSWORD%\r\nif \"%1\"==\"create\" (\r\nset /p LINE=\r\n>nul echo.\r\necho {\"id\":\"9\",\"name\":\"n\",\"login\":{\"username\":\"%BW_SESSION%\"}}\r\n)\r\nexit /b 0\r\n";
        std::fs::write(&program, script).unwrap();
        let cli = Cli::find(&dir).unwrap();
        assert_eq!(cli.program, program);
        let pass = Secret::new("segredo1".into());
        let account = Account::Email { email: "ana@exemplo.com".into(), code: "123456".into() };
        let session = cli.sign_in("https://vault.bitwarden.com", &account, &pass).unwrap();
        assert_eq!(session.key.as_str(), "KEY-segredo1");
        let saved = session.add("Site", "https://exemplo.com", "ana", &pass).unwrap();
        assert_eq!((saved.id.as_str(), saved.user.as_str()), ("9", "KEY-segredo1"));
        let calls = std::fs::read_to_string(dir.join("bitwarden").join("calls.txt")).unwrap();
        assert!(calls.contains("login ana@exemplo.com --raw") && calls.contains("--code 123456"), "{calls}");
        assert!(calls.contains("create item") && !calls.contains("segredo1"), "{calls}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
