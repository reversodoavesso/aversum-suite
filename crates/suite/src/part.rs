//! One part of the suite: what it is, what it can do, and its view.

use std::ffi::OsString;

use gpui::{App, AppContext, ClickEvent, Context, Entity, EntityId, EventEmitter, Render, SharedString, Task, Window};
use kit::{IconName, InputState};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::act::{Caller, Command, Outcome, Refusal, Risk, packed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Opens over the dock and goes away by itself.
    Panel,
    /// Has a window of its own.
    App,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Shell,
    Windows,
    System,
    Apps,
    Desktop,
    Admin,
}

/// What a part declares about itself, once.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: IconName,
    pub group: Group,
    pub kind: Kind,
    pub size: (f32, f32),
    /// Its rows in `docs/shell-roadmap.md`.
    pub step: &'static str,
    /// What it will stand on: code that exists, or the interface of Windows to use.
    pub base: &'static str,
    pub commands: &'static [Command],
    /// Whether it does its work. A part that is still a skeleton says so in its title bar.
    pub built: bool,
    /// Actions that only move around the interface, such as the choice of a tab. Programs do not see them.
    pub moves: &'static [&'static str],
    /// Actions that programs never see nor ask for, not even with a question: those that decide what programs may do.
    pub own: &'static [&'static str],
    /// Programs get nothing from it, whatever its actions say.
    pub closed: bool,
    /// The part draws the whole window, title bar too: one with tabs in the bar, or with a page of another program showing through it.
    pub bare: bool,
}

impl Info {
    pub const fn panel(id: &'static str, title: &'static str, icon: IconName, group: Group, width: f32, height: f32) -> Self {
        Self { id, title, icon, group, kind: Kind::Panel, size: (width, height), step: "", base: "", commands: &[], built: false, moves: &[], own: &[], closed: false, bare: false }
    }

    pub const fn app(id: &'static str, title: &'static str, icon: IconName, group: Group, width: f32, height: f32) -> Self {
        Self { kind: Kind::App, ..Self::panel(id, title, icon, group, width, height) }
    }

    /// Its name in the language of the user.
    pub fn title(&self) -> &'static str {
        lang::say(self.title)
    }

    pub const fn step(mut self, step: &'static str, base: &'static str) -> Self {
        (self.step, self.base) = (step, base);
        self
    }

    pub const fn commands(mut self, commands: &'static [Command]) -> Self {
        self.commands = commands;
        self
    }

    pub const fn built(mut self) -> Self {
        self.built = true;
        self
    }

    pub const fn moves(mut self, moves: &'static [&'static str]) -> Self {
        self.moves = moves;
        self
    }

    pub const fn own(mut self, own: &'static [&'static str]) -> Self {
        self.own = own;
        self
    }

    pub const fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub const fn closed(mut self) -> Self {
        self.closed = true;
        self
    }

    pub fn command(&self, name: &str) -> Option<&'static Command> {
        self.commands.iter().find(|c| c.name == name)
    }

    /// Emits a machine-readable JSON Schema covering the app and all declared commands.
    pub fn schema(&self) -> Value {
        let commands: Vec<Value> = self.commands.iter().map(Command::schema).collect();
        serde_json::json!({
            "id": self.id,
            "title": self.title,
            "built": self.built,
            "closed": self.closed,
            "commands": commands,
        })
    }

    /// Validates a `--do` CLI call against this part's declared commands and risk rules.
    pub fn check_cli_call(&self, call: &crate::act::CliCall) -> Result<&'static Command, Refusal> {
        let cmd = self.command(&call.name).ok_or_else(|| Refusal::Unknown(call.name.clone()))?;
        if self.closed || !cmd.allows(Caller::Program) {
            return Err(Refusal::NeedsUser);
        }
        Ok(cmd)
    }
}

/// What a part tells the window around it.
#[derive(Clone, Debug)]
pub enum Note {
    Refused(Refusal),
    /// Something that took its time is ready.
    Done(SharedString),
    /// To be confirmed by the user, with the action as data.
    Ask(&'static Command, Value),
}

/// Refuses, with the reason the user reads.
pub fn failed<T>(text: impl Into<SharedString>) -> Result<T, Refusal> {
    Err(Refusal::Failed(text.into().to_string()))
}

pub trait Part: Render + EventEmitter<Note> + Sized {
    /// Tagged as `{"do": name, "with": arguments}`; the macro `acts!` writes it. Each one is in `commands` or in `moves`:
    /// what is in neither is refused, so that nothing destructive runs because its declaration was forgotten.
    type Act: Clone + Serialize + DeserializeOwned + 'static;
    const INFO: Info;

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self;

    /// What to tell the window that is already open when the program is started again. `None`, unless a part says otherwise: each
    /// start has a window of its own.
    fn share(_args: &[OsString]) -> Option<String> {
        None
    }

    /// The program was started again, with what [`Part::share`] made of it. The window is in front by now.
    fn again(&mut self, _told: String, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// What the program was started with, such as the file to open.
    fn begin(&mut self, _args: Vec<OsString>, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// For the title bar, when it changes with what is open.
    fn title(&self, _cx: &App) -> SharedString {
        Self::INFO.title().into()
    }

    /// The field that Ctrl+F goes to.
    fn search(&self, _cx: &App) -> Option<Entity<InputState>> {
        None
    }

    /// F5: read again what may have changed outside.
    fn reload(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Whether the window may close now. One that has to ask first returns false and closes it later.
    fn leave(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        true
    }

    /// A question lies over the part, or is gone. For one that shows what another program draws, which would take the clicks.
    fn covered(&mut self, _on: bool, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Do it. The only place where the state changes. Slow work goes through [`job`].
    fn act(&mut self, act: Self::Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome;

    /// Asked for at the window.
    fn send(&mut self, act: Self::Act, window: &mut Window, cx: &mut Context<Self>) {
        let data = serde_json::to_value(&act).unwrap_or_default();
        let name = data["do"].as_str().unwrap_or_default();
        match Self::INFO.command(name) {
            Some(c) if matches!(c.risk, Risk::Destructive(_)) => cx.emit(Note::Ask(c, data)),
            None if !Self::INFO.moves.contains(&name) && !Self::INFO.own.contains(&name) => cx.emit(Note::Refused(Refusal::Unknown(name.into()))),
            _ => self.settle(act, window, cx),
        }
    }

    /// Do it and tell the user when it was refused.
    fn settle(&mut self, act: Self::Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(why) = self.act(act, window, cx) {
            cx.emit(Note::Refused(why));
        }
        cx.notify();
    }

    /// What `act` is about, one thing to a line and by the names the user knows, for the question that a program's request puts to them.
    /// Empty when its arguments say it well enough. What is not there, or would not do what the question says, is refused, and nothing is
    /// asked.
    fn target(&mut self, _act: &Self::Act, _cx: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        Ok(Vec::new())
    }

    /// Where in the part it would happen, when what [`Part::target`] tells does not say it: with two tabs alike, the one in front may be
    /// another by the time of the yes, and then nothing is done.
    fn place(&self, _act: &Self::Act, _cx: &App) -> Option<EntityId> {
        None
    }

    /// What has to be read before [`Part::target`] and [`Part::act`] can answer a program. The program waits for it, and the interface does
    /// not. For what is asked, it is read again after the yes.
    fn prepare(&mut self, _act: &Self::Act, _cx: &mut Context<Self>) -> Option<Task<()>> {
        None
    }

    /// Snapshot a read-only request for the background executor. Each job replies directly
    /// to its own caller, even when several requests finish out of order.
    fn background_read(&self, _act: Self::Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        None
    }

    /// Run an already-authorized command asynchronously without blocking the interface thread.
    /// When `Some`, the returned task settles the agent's request once it completes.
    fn background_obey(&mut self, _act: Self::Act, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Task<Outcome>> {
        None
    }

    /// Asked for by a program.
    fn order(&mut self, name: &str, with: Value, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let command = Self::INFO.command(name).ok_or_else(|| Refusal::Unknown(name.into()))?;
        if Self::INFO.closed || !command.allows(Caller::Program) {
            return Err(Refusal::NeedsUser);
        }
        self.obey(name, with, window, cx)
    }

    /// Asked for by a program, and allowed: by its level, or by the user on screen.
    fn obey(&mut self, name: &str, with: Value, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let act = Self::read(packed(name, with))?;
        let out = self.act(act, window, cx);
        cx.notify();
        out
    }

    fn read(data: Value) -> Result<Self::Act, Refusal> {
        serde_json::from_value(data).map_err(|e| Refusal::Wrong(e.to_string()))
    }
}

/// A button that asks for `act`.
pub fn press<P: Part>(cx: &Context<P>, act: P::Act) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<P> {
    let this = cx.weak_entity();
    move |_, window, cx| {
        let _ = this.update(cx, |this, cx| this.send(act.clone(), window, cx));
    }
}

/// A control that hands over a value.
pub fn pick<P: Part, T: 'static, F: Fn(T) -> P::Act + 'static>(cx: &Context<P>, act: F) -> impl Fn(T, &mut Window, &mut App) + use<P, T, F> {
    let this = cx.weak_entity();
    move |value, window, cx| {
        let _ = this.update(cx, |this, cx| this.send(act(value), window, cx));
    }
}

/// Slow work, away from the interface. `done` gets the result back in the view, if it is still there.
pub fn job<P: 'static, T: Send + 'static>(
    cx: &mut Context<P>, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut P, T, &mut Context<P>) + 'static,
) {
    let work = cx.background_spawn(async move { work() });
    cx.spawn(async move |this, cx| {
        let result = work.await;
        let _ = this.update(cx, |this, cx| {
            done(this, result, cx);
            cx.notify();
        });
    })
    .detach();
}

/// Declares `Act`, the actions of a part, in the form that [`Part::Act`] asks for.
#[macro_export]
macro_rules! acts {
    ($($body:tt)*) => {
        #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
        #[serde(tag = "do", content = "with", rename_all = "kebab-case")]
        pub enum Act { $($body)* }
    };
}

/// A part in a list of parts.
pub struct Entry {
    pub info: Info,
    pub open: fn(&mut App) -> gpui::Result<()>,
    /// Why the declaration does not fit the actions, if so. For tests.
    pub check: fn() -> Result<(), String>,
}

impl Entry {
    pub const fn of<P: Part>() -> Self {
        Self { info: P::INFO, open: |cx| crate::open::<P>(cx).map(drop), check: check::<P> }
    }
}

/// `commands.txt` beside the package's `Cargo.toml` holds the level of every action, so that a change of one is seen in review.
fn held(info: &Info, lists: &[&str]) -> Result<(), String> {
    let here = std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from);
    let Some(file) = here.iter().flat_map(|d| lists.iter().map(move |l| d.join(l))).find(|f| f.is_file()) else { return Ok(()) };
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let mark = format!("{}.", info.id);
    let held: Vec<_> = text.lines().filter(|l| l.starts_with(&mark)).collect();
    let now: Vec<_> = if info.closed { vec![format!("{mark}* closed")] } else { info.commands.iter().map(|c| c.line(info.id)).collect() };
    if held == now { Ok(()) } else { Err(format!("commands.txt does not hold what {} declares:\n{}", info.id, now.join("\n"))) }
}

fn check<P: Part>() -> Result<(), String> {
    fits::<P::Act>(P::INFO, &["commands.txt"])
}

/// Why the declaration of a [`Desk`](crate::Desk) does not fit its actions, if so. For tests.
pub fn check_desk<D: crate::Desk>() -> Result<(), String> {
    // The file manager is a package of its own, and its commands are in the list of the apps.
    fits::<D::Act>(D::INFO, &["commands.txt", "../apps/commands.txt"])
}

fn fits<A: DeserializeOwned>(info: Info, lists: &[&str]) -> Result<(), String> {
    for command in info.commands {
        let with = if command.example.is_empty() { Value::Null } else { serde_json::from_str(command.example).map_err(|e| format!("{}: {e}", command.name))? };
        serde_json::from_value::<A>(packed(command.name, with)).map_err(|e| format!("{}: {e}", command.name))?;
    }
    // The names an enum knows are in the message that refuses another one.
    let known = match serde_json::from_value::<A>(packed("?", Value::Null)) {
        Err(e) => e.to_string().split('`').skip(3).step_by(2).map(String::from).collect::<Vec<_>>(),
        Ok(_) => return Err("takes any name".into()),
    };
    let told: Vec<&str> = info.commands.iter().map(|c| c.name).chain(info.moves.iter().chain(info.own).copied()).collect();
    held(&info, lists)?;
    match (known.iter().find(|k| !told.contains(&k.as_str())), told.iter().find(|t| !known.iter().any(|k| k == *t))) {
        (Some(name), _) => Err(format!("{name} is not declared")),
        (_, Some(name)) => Err(format!("{name} is declared and does not exist")),
        _ => Ok(()),
    }
}
