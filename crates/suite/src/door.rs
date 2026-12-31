//! The door for agents: `agent program -> named pipe -> the same action a button sends`.
//!
//! Every program of the suite answers at a pipe of its own, for what the user allowed and nothing else. It looks at that again for every
//! request, so that a switch turned off counts at once. What was changed is written in a log that the user can read in the settings.
//!
//! What reaches further than the app, or cannot be put back, waits for the user: the app's window asks, and only a person can say yes there.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime},
};

use futures::channel::mpsc::UnboundedSender;
use system::{agentpipe, single_instance::session_id};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    act::{Caller, Command, Outcome, Refusal, Risk},
    host::known,
    part::Info,
    place::{keep, kept},
};

/// The form of the messages. One end that speaks another is refused.
const VERSION: u64 = 1;
/// How long an app may take to answer a command before timing out.
const ANSWER: Duration = Duration::from_secs(30);
/// How long a question stays on screen. No answer means no.
pub(crate) const QUESTION: Duration = Duration::from_secs(120);
const LOG_SIZE: u64 = 256 * 1024;

/// What agents may do in one app. Nothing, until the user says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Allowed {
    pub on: bool,
    /// Read what the user wrote or keeps in it.
    pub contents: bool,
}

/// By app. A file that is missing or damaged allows nothing.
pub fn allowed() -> BTreeMap<String, Allowed> {
    kept("agents")
}

/// Where the user lets agents in, for a refusal: `there`, a sentence about the settings, or the file where there is no settings program.
pub fn switches(there: &str) -> String {
    where_to(cfg!(windows), &kit::files::data_dir().join("agents.json"), there)
}

fn where_to(settings: bool, file: &Path, there: &str) -> String {
    if settings {
        return there.into();
    }
    format!("This system has no settings program: the switches are in the file {}, which only the user should edit. Do not change it for them", file.display())
}

pub fn allow(app: &str, what: Allowed) {
    let mut all = allowed();
    all.insert(app.into(), what);
    keep("agents", &all);
}

/// What an agent is told when it is refused: a word for the program, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct No(pub &'static str, pub String);

fn no<T>(kind: &'static str, why: impl Into<String>) -> Result<T, No> {
    Err(No(kind, why.into()))
}

impl From<Refusal> for No {
    fn from(why: Refusal) -> Self {
        match why {
            Refusal::NotBuilt => No("not-built", "this command does nothing yet".into()),
            Refusal::NeedsUser => No("needs-user", "only the user can do this, in the app's window".into()),
            Refusal::Unknown(name) => No("unknown", format!("there is no {name}")),
            Refusal::Wrong(why) => No("wrong-arguments", why),
            Refusal::Failed(why) => No("failed", why),
        }
    }
}

/// The command, when it may run now, or after a question on screen.
fn pass(info: &Info, name: &str, allowed: Allowed) -> Result<&'static Command, No> {
    if info.closed || !allowed.on {
        return no("off", format!("the user did not allow agents in this app. {}", switches("They can, in the suite's settings, under Agentes")));
    }
    let Some(command) = info.command(name) else { return no("unknown", format!("{} has no command {name}", info.id)) };
    // Without telling a person's press from a program's, the program could answer for the user.
    if !command.allows(Caller::Program) && !kit::hand::TOLD {
        return Err(Refusal::NeedsUser.into());
    }
    if command.private && !allowed.contents {
        return no("contents-off", format!("the user did not allow agents to read the contents of this app. {}", switches("They can, in the suite's settings, under Agentes")));
    }
    Ok(command)
}

/// The commands as agents see them.
fn list(info: &Info, allowed: Allowed) -> Value {
    let commands = info.commands.iter().map(|c| {
        let level = match c.risk {
            Risk::Read => "read",
            Risk::Change => "change",
            Risk::Reaches(_) => "reaches",
            Risk::Destructive(_) => "destructive",
        };
        let mut one = json!({
            "name": c.name,
            "about": c.about,
            "level": level,
            "private": c.private,
            "eachTime": c.each,
            "inputSchema": crate::act::infer_schema(c.example),
            "annotations": c.mcp_annotations(),
        });
        if !c.example.is_empty() {
            one["example"] = serde_json::from_str(c.example).unwrap_or_default();
        }
        if !c.shortcut.is_empty() {
            one["shortcut"] = c.shortcut.into();
        }
        if let Err(No(kind, _)) = pass(info, c.name, allowed) {
            one["refused"] = kind.into();
        } else if !c.allows(Caller::Program) {
            one["asks"] = true.into();
        }
        one
    });
    Value::Array(commands.collect())
}

/// A request on its way to the window.
pub(crate) struct Order {
    pub name: String,
    pub with: Value,
    /// Nobody waits for it any more, so it must not start.
    late: Arc<AtomicBool>,
    reply: mpsc::Sender<Result<Value, No>>,
}

impl Order {
    /// Runs it on the interface thread, unless it came too late.
    pub fn settle(self, run: impl FnOnce(&str, Value) -> Outcome) {
        if !self.late.swap(true, Ordering::SeqCst) {
            let _ = self.reply.send(run(&self.name, self.with).map_err(No::from));
        }
    }

    /// Takes it, for what ends later. `None` when nobody waits for it any more.
    pub fn begin(self) -> Option<(String, Value, Reply)> {
        (!self.late.swap(true, Ordering::SeqCst)).then(|| (self.name, self.with, Reply(self.reply)))
    }

    #[cfg(test)]
    pub fn made(name: &str, with: Value) -> (Self, mpsc::Receiver<Result<Value, No>>) {
        let (reply, answer) = mpsc::channel();
        (Self { name: name.into(), with, late: Arc::default(), reply }, answer)
    }

    /// Whether nobody waits for it any more.
    pub fn is_late(&self) -> bool {
        self.late.load(Ordering::SeqCst)
    }

    pub fn refuse(self, no: No) {
        if !self.late.swap(true, Ordering::SeqCst) {
            let _ = self.reply.send(Err(no));
        }
    }
}

pub(crate) struct Reply(mpsc::Sender<Result<Value, No>>);

impl Reply {
    pub fn give(self, done: Outcome) {
        let _ = self.0.send(done.map_err(No::from));
    }
}

/// `gone` says whether the one who asked is.
fn run(name: &str, with: Value, tell: &UnboundedSender<Order>, wait: Duration, gone: &dyn Fn() -> bool) -> Result<Value, No> {
    let (reply, answer) = mpsc::channel();
    let late = Arc::new(AtomicBool::new(false));
    if tell.unbounded_send(Order { name: name.into(), with, late: late.clone(), reply }).is_err() {
        return no("closed", "the window was closed");
    }
    let until = Instant::now() + wait;
    let heard = loop {
        let left = until.saturating_duration_since(Instant::now());
        match answer.recv_timeout(left.min(Duration::from_millis(200))) {
            Err(mpsc::RecvTimeoutError::Timeout) if !left.is_zero() && !gone() => {}
            heard => break heard,
        }
    };
    match heard {
        Ok(done) => done,
        // Whoever sets it first decides whether it runs.
        Err(mpsc::RecvTimeoutError::Disconnected) => no("closed", "the window was closed"),
        Err(_) if !late.swap(true, Ordering::SeqCst) => no("busy", "the app did not answer in time, and nothing was done"),
        Err(_) => answer.recv_timeout(wait.min(ANSWER)).map_err(|_| No("busy", "the app started on it and did not finish in time. It may still be done".into()))?,
    }
}

fn answer(info: &Info, asked: &str, tell: &UnboundedSender<Order>, gone: &dyn Fn() -> bool) -> Result<Value, No> {
    let Ok(mut asked) = serde_json::from_str::<Value>(asked) else { return no("wrong-arguments", "not JSON") };
    if asked["v"] != VERSION {
        return no("version", "the app and the agent server are of different versions: update the suite");
    }
    let allowed = allowed().get(info.id).copied().unwrap_or_default();
    let Some(name) = asked["do"].as_str().map(String::from) else {
        return if info.closed || !allowed.on { pass(info, "", allowed).map(|_| Value::Null) } else { Ok(list(info, allowed)) };
    };
    let with = asked["with"].take();
    let told = short(&with);
    let command = pass(info, &name, allowed);
    // The window ends the question itself, a little before this.
    let outcome = command.and_then(|c| run(&name, with, tell, if c.allows(Caller::Program) { ANSWER } else { QUESTION + ANSWER }, gone));
    // Reading is not written down, nor what never got past the switch.
    let level = info.command(&name).map(|c| c.risk);
    if allowed.on && level.is_some_and(|r| r != Risk::Read) {
        log(info.id, &name, &told, outcome.as_ref().err().map(|n| n.0));
    }
    outcome
}

/// Serves `info`. Orders come out where `tell` leads.
pub(crate) fn serve(info: &'static Info, tell: UnboundedSender<Order>) {
    // Making the pipe asks Windows who the user is: not on the interface thread.
    std::thread::spawn(move || {
        agentpipe::serve(&format!("{}{}-{}", prefix(), info.id, std::process::id()), move |asked, gone| {
            match answer(info, asked, &tell, gone) {
                Ok(told) => json!({ "v": VERSION, "ok": told }),
                Err(No(kind, why)) => json!({ "v": VERSION, "no": kind, "why": why }),
            }
            .to_string()
        });
    });
}

fn prefix() -> String {
    format!("{}-{}-", known("agent"), session_id())
}

/// The windows of the suite that can be asked: the app, and the number of its process.
pub fn doors() -> Vec<(String, u32)> {
    let start = prefix();
    let read = |name: String| {
        let (id, process) = name.strip_prefix(&start)?.rsplit_once('-')?;
        Some((id.into(), process.parse().ok()?))
    };
    agentpipe::names(&start).into_iter().filter_map(read).collect()
}

fn send(door: &(String, u32), what: Value, wait: Duration, stop: &dyn Fn() -> bool) -> Result<Value, (String, String)> {
    let text = agentpipe::ask(&format!("{}{}-{}", prefix(), door.0, door.1), &what.to_string(), wait + ANSWER * 2 + Duration::from_secs(5), stop);
    let Some(mut told) = text.and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
        return Err(("closed".into(), "the app did not answer".into()));
    };
    match told["no"].as_str() {
        Some(kind) => Err((kind.into(), told["why"].as_str().unwrap_or_default().into())),
        None => Ok(told["ok"].take()),
    }
}

/// What the app behind a door can be asked for.
pub fn commands(door: &(String, u32)) -> Result<Value, (String, String)> {
    send(door, json!({ "v": VERSION }), Duration::ZERO, &|| false)
}

/// Asks for one command. A refusal has a word for it and the reason. It is given up when `stop` says so, and does not start any more.
pub fn order(door: &(String, u32), name: &str, with: Value, stop: &dyn Fn() -> bool) -> Result<Value, (String, String)> {
    send(door, json!({ "v": VERSION, "do": name, "with": with }), QUESTION, stop)
}

/// One line of the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Seconds since 1970.
    pub at: u64,
    pub app: String,
    pub command: String,
    /// The start of its arguments.
    pub with: String,
    /// Why it was refused.
    pub refused: Option<String>,
}

/// Whether a key name is likely to hold a secret that must never appear in logs or agent replies.
pub fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    ["password", "passwd", "passphrase", "secret", "token", "apikey", "api_key", "cookie", "authorization", "credential", "passkey", "proxy_pass", "proxy_user", "2fa", "pin"]
        .iter()
        .any(|needle| lower == *needle || lower.contains(needle))
}

/// Redacts credentials embedded in URL userinfo (`scheme://user:pass@host`) or sensitive query params.
pub fn redact_text(text: &str) -> String {
    let mut out = text.to_owned();
    // Redact userinfo in any http/https/socks/udp URL segment.
    let mut cursor = 0;
    while let Some(pos) = out[cursor..].find("://") {
        let start = cursor + pos + 3;
        let end = out[start..].find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ')' | ']')).map_or(out.len(), |i| start + i);
        let segment = &out[start..end];
        let authority_end = segment.find(['/', '?', '#']).unwrap_or(segment.len());
        let authority = &segment[..authority_end];
        if let Some(at) = authority.rfind('@') {
            let replaced = format!("[redacted]{}", &segment[at..]);
            out.replace_range(start..end, &replaced);
            cursor = start + replaced.len();
        } else {
            cursor = end;
        }
    }
    // Redact sensitive query parameters (`apikey=...`, `token=...`, `password=...`, etc.).
    let sensitive = ["apikey=", "api_key=", "token=", "password=", "pass=", "secret=", "passkey=", "auth=", "cookie="];
    for needle in sensitive {
        let mut from = 0;
        loop {
            let lower = out[from..].to_ascii_lowercase();
            let Some(rel) = lower.find(needle) else { break };
            let key_start = from + rel;
            let boundary_ok = key_start == 0 || matches!(out.as_bytes()[key_start - 1], b'?' | b'&' | b';' | b' ');
            let val_start = key_start + needle.len();
            if boundary_ok {
                let val_end = out[val_start..].find(|c: char| c.is_whitespace() || matches!(c, '&' | '#' | '"' | '\'')).map_or(out.len(), |i| val_start + i);
                out.replace_range(val_start..val_end, "[redacted]");
                from = val_start + "[redacted]".len();
            } else {
                from = val_start;
            }
        }
    }
    out
}

/// Enough to know which thing it was about, and not a copy of what was written in it. Secrets are redacted.
fn short(with: &Value) -> String {
    const MOST: usize = 40;
    let cut = |text: String| {
        let clean = redact_text(&text);
        if clean.chars().count() > MOST { clean.chars().take(MOST).chain(['…']).collect() } else { clean }
    };
    match with {
        Value::Null => String::new(),
        Value::Object(all) => all.iter().map(|(k, v)| {
            if is_secret_key(k) {
                format!("{k}: [redacted]")
            } else {
                format!("{k}: {}", cut(v.as_str().map_or_else(|| v.to_string(), String::from)))
            }
        }).collect::<Vec<_>>().join(", "),
        Value::String(text) => cut(text.clone()),
        other => cut(other.to_string()),
    }
}

fn log_file() -> PathBuf {
    kit::files::data_dir().join("agents.log")
}

fn log(app: &str, command: &str, with: &str, refused: Option<&str>) {
    let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let entry = Entry { at, app: app.into(), command: command.into(), with: with.into(), refused: refused.map(String::from) };
    let file = log_file();
    if fs::metadata(&file).is_ok_and(|m| m.len() > LOG_SIZE) {
        let _ = fs::rename(&file, file.with_extension("old.log"));
    }
    let line = serde_json::to_string(&entry).unwrap_or_default() + "\n";
    // In one write, since other apps add to the same file.
    let done = fs::create_dir_all(kit::files::data_dir()).and_then(|_| fs::OpenOptions::new().create(true).append(true).open(&file)).and_then(|mut f| f.write_all(line.as_bytes()));
    if let Err(e) = done {
        eprintln!("the agents' log: {e}");
    }
}

/// What agents did last, the newest first.
pub fn logged(most: usize) -> Vec<Entry> {
    let text = fs::read_to_string(log_file()).unwrap_or_default();
    text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(most).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Group;
    use futures::StreamExt;
    use kit::IconName;

    const INFO: Info = Info::app("test", "Teste", IconName::File, Group::Apps, 1., 1.).commands(&[
        Command::read("count", "Counts"),
        Command::read("read", "Reads").private(),
        Command::change("add", "Adds").with(r#"{"text":"a"}"#),
        Command::reaches("film", "Films", "?"),
        Command::destructive("erase", "Erases", "Tudo"),
    ]);
    const ON: Allowed = Allowed { on: true, contents: false };

    fn kind(name: &str, allowed: Allowed) -> Option<&'static str> {
        pass(&INFO, name, allowed).err().map(|n| n.0)
    }

    #[test]
    fn private_batch_and_file_export_keep_both_access_checks() {
        const EDITOR: Info = Info::app("editor", "Editor", IconName::File, Group::Apps, 1., 1.).commands(&[
            Command::change("batch", "Edits with preview").private(),
            Command::reaches("save-file", "Exports", "?").private(),
        ]);
        let with_contents = Allowed { on: true, contents: true };
        assert_eq!(pass(&EDITOR, "batch", ON).unwrap_err().0, "contents-off");
        assert!(pass(&EDITOR, "batch", with_contents).is_ok());
        if kit::hand::TOLD {
            assert_eq!(pass(&EDITOR, "save-file", ON).unwrap_err().0, "contents-off");
            assert!(!pass(&EDITOR, "save-file", with_contents).unwrap().allows(Caller::Program));
        } else {
            assert_eq!(pass(&EDITOR, "save-file", with_contents).unwrap_err().0, "needs-user");
        }
    }

    #[test]
    fn nothing_passes_that_the_user_did_not_allow() {
        for c in INFO.commands {
            assert_eq!(kind(c.name, Allowed::default()), Some("off"));
            assert_eq!(kind(c.name, Allowed { on: false, contents: true }), Some("off"));
        }
        assert_eq!((kind("count", ON), kind("add", ON), kind("read", ON)), (None, None, Some("contents-off")));
        let all = Allowed { on: true, contents: true };
        // Where a question can be asked, the window asks it.
        let asked = (!kit::hand::TOLD).then_some("needs-user");
        assert_eq!((kind("read", all), kind("film", all), kind("erase", all), kind("fly", all)), (None, asked, asked, Some("unknown")));
        assert_eq!(pass(&INFO.closed(), "count", all).unwrap_err().0, "off");
    }

    #[test]
    fn a_refusal_names_a_place_that_exists() {
        assert_eq!(where_to(true, Path::new("agents.json"), "In the settings"), "In the settings");
        let told = where_to(false, Path::new("agents.json"), "In the settings");
        assert!(told.contains("agents.json") && told.contains("only the user") && !told.contains("In the settings"), "{told}");
        // The form that `docs/systems.md` gives for writing it by hand.
        let all: BTreeMap<String, Allowed> = serde_json::from_str(r#"{ "calculator": { "on": true }, "notes": { "on": true, "contents": true } }"#).unwrap();
        assert_eq!((all["calculator"], all["notes"]), (ON, Allowed { on: true, contents: true }));
    }

    #[test]
    fn the_list_says_what_is_refused() {
        let told = list(&INFO, ON);
        assert_eq!((&told[0]["refused"], &told[1]["refused"], &told[0]["asks"], &told[2]["asks"]), (&Value::Null, &"contents-off".into(), &Value::Null, &Value::Null));
        for risky in [&told[3], &told[4]] {
            assert_eq!((risky["asks"] == true, risky["refused"] == "needs-user"), (kit::hand::TOLD, !kit::hand::TOLD));
        }
        assert_eq!(told[2]["example"]["text"], "a");
    }

    #[test]
    fn what_nobody_waits_for_does_not_start() {
        let (tell, mut heard) = futures::channel::mpsc::unbounded();
        assert_eq!(run("add", Value::Null, &tell, Duration::from_millis(20), &|| false).unwrap_err().0, "busy");
        let order = futures::executor::block_on(heard.next()).unwrap();
        assert!(order.is_late());
        order.settle(|_, _| panic!("it ran"));
        // The same when the one who asked went away, long before the time is over.
        assert_eq!(run("add", Value::Null, &tell, QUESTION, &|| true).unwrap_err().0, "busy");
        futures::executor::block_on(heard.next()).unwrap().settle(|_, _| panic!("it ran"));
        let app = std::thread::spawn(move || futures::executor::block_on(heard.next()).unwrap().settle(|name, with| Ok(json!([name, with]))));
        assert_eq!(run("add", 2.into(), &tell, Duration::from_secs(5), &|| false).unwrap(), json!(["add", 2]));
        app.join().unwrap();
    }

    #[test]
    fn the_log_keeps_no_copy_of_a_text() {
        assert_eq!(short(&json!({ "id": "a.txt", "text": "x".repeat(500) })), format!("id: a.txt, text: {}…", "x".repeat(40)));
        assert_eq!((short(&Value::Null), short(&json!(0.5))), (String::new(), "0.5".into()));
        let logged = short(&json!({ "apikey": "supersecret", "url": "https://user:p4ss@example.com/api?apikey=mykey&q=1" }));
        assert!(!logged.contains("supersecret") && !logged.contains("p4ss") && !logged.contains("mykey"), "{logged}");
        assert!(logged.contains("[redacted]"), "{logged}");
    }
}
