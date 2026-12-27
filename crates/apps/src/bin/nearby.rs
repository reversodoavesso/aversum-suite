//! Sending files to the devices of the same network, and taking theirs, while this window is open. Nothing listens until the user
//! turns it on, and what comes from an unknown device is only taken after a yes here.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{ffi::OsString, fs, path::{Path, PathBuf}, sync::Arc, time::{Duration, Instant}};

use futures::{StreamExt, channel::mpsc};
use gpui::{AppContext, ExternalPaths, InteractiveElement, PathPromptOptions};
use kit::{Answer, Badge, Banner, Dialog, InputEvent, Palette, Progress, ScrollArea, Tone, empty_state, text_input, tokens::typography};
use rf_nearby::{Config, LinkKind, Nearby, NearbyListener, NetStatus, Offer, Peer, SpeedResult, TransferResult, Visibility};
use serde_json::json;
use suite::prelude::*;

acts! {
    List,
    Visible(usize),
    Rename { name: String },
    Choose { device: String, folder: bool },
    Send { device: String, paths: Vec<String> },
    Answer { offer: u64, yes: bool },
    Pair { device: String },
    Confirm { device: String, yes: bool },
    Forget { device: String },
    Cancel { transfer: u64 },
    Reveal { path: String },
    Clear,
    Unready,
    Again,
}

/// Who may see this PC.
fn seen_by() -> [&'static str; 3] {
    [t!("Desligado"), t!("Só pareados"), t!("Todos por 10 minutos")]
}

const EVERYONE_MINUTES: u32 = 10;
/// The other side stops waiting for an answer after three minutes.
const QUESTION_LIFE: Duration = Duration::from_secs(180);
/// For tests: only this PC is reached, at the port that it holds, and the network is not touched.
const LOCAL: &str = "NEARBY_LOCAL";

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Kept {
    on: bool,
    name: String,
}

impl Kept {
    fn name(&self) -> String {
        match self.name.trim() {
            "" => system::computer_name().unwrap_or_else(|| "PC".into()),
            name => name.into(),
        }
    }
}

enum Ev {
    Peers(Vec<Peer>),
    Offer(Offer),
    Receiving(Offer),
    Progress(u64, u64, u64),
    Finished(u64, TransferResult),
    Code(String, String),
    Paired(String, bool),
    Visibility,
    Status(NetStatus),
}

struct Listener(mpsc::UnboundedSender<Ev>);

impl Listener {
    fn tell(&self, e: Ev) {
        let _ = self.0.unbounded_send(e);
    }
}

impl NearbyListener for Listener {
    fn peers_changed(&self, peers: Vec<Peer>) {
        self.tell(Ev::Peers(peers));
    }
    fn offer(&self, offer: Offer) {
        self.tell(Ev::Offer(offer));
    }
    fn receiving(&self, offer: Offer) {
        self.tell(Ev::Receiving(offer));
    }
    fn progress(&self, transfer: u64, done: u64, total: u64) {
        self.tell(Ev::Progress(transfer, done, total));
    }
    fn finished(&self, transfer: u64, result: TransferResult) {
        self.tell(Ev::Finished(transfer, result));
    }
    fn pairing_code(&self, peer: String, code: String) {
        self.tell(Ev::Code(peer, code));
    }
    fn paired(&self, peer: String, ok: bool) {
        self.tell(Ev::Paired(peer, ok));
    }
    fn visibility_changed(&self, _: Visibility) {
        self.tell(Ev::Visibility);
    }
    fn speed_measured(&self, _: String, _: SpeedResult) {}
    fn status(&self, status: NetStatus) {
        self.tell(Ev::Status(status));
    }
}

enum State {
    Going,
    Arrived(Option<String>),
    Failed(String),
}

struct Transfer {
    id: u64,
    what: String,
    /// The device that sends, for one that comes here.
    from: Option<String>,
    done: u64,
    total: u64,
    state: State,
}

pub struct Near {
    kept: Kept,
    nearby: Option<Arc<Nearby>>,
    starting: bool,
    problem: Option<String>,
    /// Where this PC is reached by hand.
    address: String,
    peers: Vec<Peer>,
    offers: Vec<(Offer, Instant)>,
    codes: Vec<(String, String, Instant)>,
    transfers: Vec<Transfer>,
    /// What the program was opened with, for the next device chosen.
    ready: Vec<PathBuf>,
    /// The user is asked whether the window closes with files on their way.
    leaving: bool,
    tx: mpsc::UnboundedSender<Ev>,
    name: Entity<InputState>,
    to: Entity<InputState>,
}

impl EventEmitter<Note> for Near {}

impl Drop for Near {
    fn drop(&mut self) {
        if let Some(n) = self.nearby.take() {
            n.stop();
        }
    }
}

/// The engine's reasons are for logs. Those a user meets are said here.
fn reason(error: Option<&str>) -> String {
    let e = error.unwrap_or_default();
    let has = |s: &str| e.contains(s);
    if has("only takes files from its trusted devices") {
        t!("O aparelho só recebe de quem está pareado com ele. Pareie primeiro.").into()
    } else if has("declined") {
        t!("O outro aparelho recusou.").into()
    } else if has("did not answer") || has("no answer") || has("timed out") {
        t!("O outro aparelho não respondeu.").into()
    } else if has("busy with other offers") {
        t!("O outro aparelho ainda tem uma oferta sua para responder.").into()
    } else if has("arrived damaged") {
        t!("Um arquivo chegou com defeito. Envie de novo: ele continua de onde parou.").into()
    } else if e.is_empty() {
        t!("A transferência parou no meio.").into()
    } else {
        tf!("A transferência falhou: {e}")
    }
}

/// "foto.jpg", or "foto.jpg e mais 2".
fn names(all: &[String]) -> String {
    match all {
        [] => t!("Arquivos").into(),
        [one] => one.clone(),
        [one, rest @ ..] => tn!(rest.len(), "{one} e mais 1", "{one} e mais {}", rest.len()),
    }
}

fn system(os: &str) -> &str {
    match os {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

fn downloads() -> PathBuf {
    if std::env::var_os(LOCAL).is_some() {
        return apps::data_dir().join("recebidos");
    }
    apps::downloads_folder()
}

/// The address of this PC on the network. Asking for a route sends nothing.
fn own_address(port: u16) -> String {
    let ip = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr())).map(|a| a.ip().to_string());
    let ip = if std::env::var_os(LOCAL).is_some() { "127.0.0.1".into() } else { ip.unwrap_or_default() };
    if ip.is_empty() { ip } else { format!("{ip}:{port}") }
}

/// Windows asks before it runs a program with this mark, as for one from the web. A link is not followed.
fn mark(path: &Path, from: &str) {
    let Ok(meta) = fs::symlink_metadata(path) else { return };
    if meta.is_dir() {
        fs::read_dir(path).into_iter().flatten().flatten().for_each(|e| mark(&e.path(), from));
    } else if meta.is_file() && let Err(e) = system::fileinfo::mark_downloaded(path, from) {
        eprintln!("{} was not marked: {e}", path.display());
    }
}

impl Near {
    fn keep(&self, cx: &mut Context<Self>) {
        let kept = self.kept.clone();
        cx.background_spawn(async move { suite::keep("nearby", &kept) }).detach();
    }

    fn start(&mut self, visibility: Visibility, cx: &mut Context<Self>) {
        if self.starting {
            return;
        }
        self.starting = true;
        self.problem = None;
        let (tx, name) = (self.tx.clone(), self.kept.name());
        let work = move || {
            let local_port = std::env::var(LOCAL).ok().map(|p| p.parse().unwrap_or(0));
            let local = local_port.is_some();
            let inbox = downloads();
            fs::create_dir_all(&inbox).map_err(|e| e.to_string())?;
            let text = |p: PathBuf| p.to_string_lossy().into_owned();
            let config = Config {
                name, os: std::env::consts::OS.into(), state_dir: text(apps::data_dir().join("nearby")), inbox: text(inbox),
                // A paired device is still asked about: the window may be open for another reason.
                auto_accept_trusted: false, port: local_port.unwrap_or(0), discovery: !local, everyone_minutes: EVERYONE_MINUTES, local_only: local,
            };
            let nearby = Nearby::start(config, Arc::new(Listener(tx))).map_err(|e| e.to_string())?;
            nearby.set_visibility(visibility);
            let address = own_address(nearby.port());
            Ok::<_, String>((nearby, address))
        };
        job(cx, work, |this, done, cx| {
            this.starting = false;
            match done {
                Ok((nearby, address)) => {
                    // Turned off while it started.
                    if !this.kept.on {
                        cx.background_spawn(async move { nearby.stop() }).detach();
                        return;
                    }
                    (this.nearby, this.address) = (Some(nearby), address);
                    this.watch_link(cx);
                }
                Err(e) => this.problem = Some(tf!("Não foi possível usar a rede: {e}")),
            }
        });
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.peers.clear();
        self.offers.clear();
        self.codes.clear();
        self.problem = None;
        for t in &mut self.transfers {
            if matches!(t.state, State::Going) {
                t.state = State::Failed(t!("Cancelado.").into());
            }
        }
        if let Some(n) = self.nearby.take() {
            cx.background_spawn(async move { n.stop() }).detach();
        }
    }

    /// The others show how fast this PC's network is.
    fn watch_link(&mut self, cx: &mut Context<Self>) {
        let Some(nearby) = self.nearby.as_ref().map(Arc::downgrade) else { return };
        cx.background_spawn({
            let clock = cx.background_executor().clone();
            async move {
                while let Some(n) = nearby.upgrade() {
                    use system::network::LinkType;
                    let (kind, mbps) = match system::network::lan_link() {
                        Some((LinkType::Wifi, m)) => (LinkKind::Wifi, m),
                        Some((LinkType::Ethernet, m)) => (LinkKind::Ethernet, m),
                        Some((LinkType::Other, m)) => (LinkKind::Other, m),
                        None => (LinkKind::Unknown, 0),
                    };
                    n.set_link(kind, mbps);
                    drop(n);
                    clock.timer(Duration::from_secs(30)).await;
                }
            }
        }).detach();
    }

    fn hear(&mut self, e: Ev, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            Ev::Peers(peers) => self.peers = peers,
            Ev::Offer(offer) => {
                self.offers.push((offer, Instant::now()));
                self.call(window, cx);
            }
            Ev::Receiving(offer) => self.take(&offer),
            Ev::Progress(id, done, total) => if let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) {
                (t.done, t.total) = (done, total);
            },
            Ev::Finished(id, result) => {
                // The other side gave up before the answer.
                self.offers.retain(|(o, _)| o.transfer != id);
                let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) else { return };
                t.state = if result.ok {
                    t.done = t.total;
                    State::Arrived(result.paths.first().cloned())
                } else if result.cancelled {
                    State::Failed(t!("Cancelado.").into())
                } else {
                    State::Failed(reason(result.error.as_deref()))
                };
                if let Some(from) = t.from.clone().filter(|_| result.ok) {
                    cx.background_spawn(async move { result.paths.iter().for_each(|p| mark(Path::new(p), &from)) }).detach();
                }
            }
            Ev::Code(peer, code) => {
                self.codes.retain(|c| c.0 != peer);
                self.codes.push((peer, code, Instant::now()));
                self.call(window, cx);
            }
            Ev::Paired(peer, ok) => {
                self.codes.retain(|c| c.0 != peer);
                let name = self.name_of(&peer);
                cx.emit(if ok { Note::Done(tf!("{name} está pareado").into()) } else { Note::Refused(Refusal::Failed(tf!("{name} não foi pareado."))) });
            }
            // Only the time for everyone ran out.
            Ev::Visibility => {}
            Ev::Status(status) => self.problem = match status {
                NetStatus::Ready => None,
                NetStatus::DiscoveryUnavailable { .. } => Some(t!("Os aparelhos por perto não podem ser procurados nesta rede. Use o endereço.").into()),
            },
        }
        cx.notify();
    }

    /// Something waits for an answer.
    fn call(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            cx.background_spawn(async { system::sound::notify() }).detach();
            window.activate_window();
        }
    }

    fn take(&mut self, offer: &Offer) {
        self.transfers.insert(0, Transfer { id: offer.transfer, what: names(&offer.names), from: Some(offer.from_name.clone()), done: 0, total: offer.total_bytes, state: State::Going });
    }

    fn name_of(&self, id: &str) -> String {
        self.peers.iter().find(|p| p.id == id).map_or_else(|| t!("O aparelho").into(), |p| p.name.clone())
    }

    fn give(&mut self, device: &str, paths: Vec<String>) -> Outcome {
        let Some(nearby) = &self.nearby else { return failed(t!("Ligue o envio primeiro.")) };
        if paths.is_empty() {
            return failed(t!("Falta dizer o que enviar."));
        }
        if let Some(lost) = paths.iter().find(|p| !Path::new(p).exists()) {
            return failed(tf!("{lost} não existe."));
        }
        let what = names(&paths.iter().map(|p| Path::new(p).file_name().unwrap_or(p.as_ref()).to_string_lossy().into_owned()).collect::<Vec<_>>());
        let peer = self.peers.iter().find(|p| p.id == device || p.name == device);
        let sent = match peer {
            Some(p) => nearby.send(p.id.clone(), paths),
            None => nearby.send_to_address(device.trim().into(), paths),
        };
        let Ok(id) = sent else { return failed(tf!("{device} não está por perto, nem é um endereço como 192.168.0.10:50000.")) };
        self.transfers.insert(0, Transfer { id, what, from: None, done: 0, total: 0, state: State::Going });
        Ok(json!({ "transfer": id }))
    }

    /// Files to send, one path to a line, for the next device chosen.
    fn prepare(&mut self, told: String, cx: &mut Context<Self>) {
        job(cx, move || told.lines().map(PathBuf::from).filter(|p| p.exists()).collect::<Vec<_>>(), |this, paths, _| {
            for path in paths {
                if !this.ready.contains(&path) {
                    this.ready.push(path);
                }
            }
        });
    }

    fn going(&self) -> bool {
        self.transfers.iter().any(|t| matches!(t.state, State::Going))
    }

    /// Which of the choices of who sees this PC is on.
    fn seen(&self) -> usize {
        match self.nearby.as_ref().map(|n| n.visibility()) {
            _ if !self.kept.on => 0,
            Some(Visibility::Everyone) => 2,
            _ => 1,
        }
    }
}

impl Part for Near {
    type Act = Act;
    const INFO: Info = Info::app("nearby", m!("Enviar por perto"), IconName::Send, Group::Apps, 620., 720.)
        .step("4.19", "rf-nearby")
        .moves(&["choose", "answer", "pair", "confirm", "forget", "reveal", "clear", "unready", "again"])
        .commands(&[
            Command::read("list", "Lists the devices nearby"),
            Command::reaches("visible", "Who may see this PC: 0 nobody, 1 paired devices, 2 everyone for ten minutes", m!("Outros aparelhos da rede podem passar a ver este computador.")).with("1"),
            Command::change("rename", "Changes the name the others see").with(r#"{"name":"PC da sala"}"#),
            Command::destructive("send", "Offers files to a device, by its name or its address", m!("Os arquivos serão enviados para outro aparelho.")).with(r#"{"device":"Celular","paths":["C:\\foto.jpg"]}"#),
            Command::change("cancel", "Stops a transfer").with(r#"{"transfer":1}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kept: Kept = suite::kept("nearby");
        let name = text_field(t!("Nome deste PC"), window, cx);
        name.update(cx, |f, cx| f.set_value(kept.name(), window, cx));
        let to = text_field(t!("Endereço, como 192.168.0.10:50000"), window, cx);
        cx.subscribe_in(&name, window, |this, field, e: &InputEvent, window, cx| if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            let name = field.read(cx).value().trim().to_string();
            if name != this.kept.name() {
                this.send(Act::Rename { name }, window, cx);
            }
        }).detach();
        cx.subscribe(&to, |_, _, e: &InputEvent, cx| if matches!(e, InputEvent::Change) {
            cx.notify();
        }).detach();
        let (tx, mut rx) = mpsc::unbounded();
        cx.spawn_in(window, async move |this, cx| while let Some(e) = rx.next().await {
            if this.update_in(cx, |this, window, cx| this.hear(e, window, cx)).is_err() {
                return;
            }
        }).detach();
        // A question goes when nobody waits for its answer any more.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let gone = this.update(cx, |this, cx| {
                let before = this.offers.len() + this.codes.len();
                this.offers.retain(|o| o.1.elapsed() < QUESTION_LIFE);
                this.codes.retain(|c| c.2.elapsed() < QUESTION_LIFE);
                if this.offers.len() + this.codes.len() != before {
                    cx.notify();
                }
            });
            if gone.is_err() {
                return;
            }
        }).detach();
        let mut this = Self {
            nearby: None, starting: false, problem: None, address: String::new(), peers: Vec::new(), offers: Vec::new(), codes: Vec::new(), transfers: Vec::new(), ready: Vec::new(), leaving: false, tx, name, to, kept,
        };
        if this.kept.on {
            this.start(Visibility::Trusted, cx);
        }
        this
    }

    /// A second window would take the same port, and the others would see this PC twice.
    fn share(args: &[OsString]) -> Option<String> {
        Some(lines(args))
    }

    fn again(&mut self, told: String, _: &mut Window, cx: &mut Context<Self>) {
        self.prepare(told, cx);
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.prepare(lines(&args), cx);
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Act::Again, window, cx);
    }

    fn leave(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        self.leaving = self.going();
        cx.notify();
        !self.leaving
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::Visible(who) => seen_by().get(*who).map(|w| vec![(*w).into()]).ok_or_else(|| Refusal::Unknown(who.to_string())),
            Act::Send { device, paths } => {
                let name = self.peers.iter().find(|p| p.id == *device || p.name == *device).map_or(device, |p| &p.name);
                Ok([std::slice::from_ref(name), paths].concat())
            }
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, _: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::List => {
                let devices: Vec<_> = self.peers.iter().map(|p| json!({ "id": p.id, "name": p.name, "system": system(&p.os), "paired": p.trusted })).collect();
                let transfers: Vec<_> = self.transfers.iter().map(|t| {
                    let state = match t.state {
                        State::Going => "going",
                        State::Arrived(_) => "done",
                        State::Failed(_) => "failed",
                    };
                    json!({ "id": t.id, "what": t.what, "from": t.from, "state": state, "done": t.done, "total": t.total })
                }).collect();
                return Ok(json!({ "devices": devices, "transfers": transfers }));
            }
            Act::Visible(who) => {
                self.kept.on = who > 0;
                self.keep(cx);
                let visibility = if who > 1 { Visibility::Everyone } else { Visibility::Trusted };
                match &self.nearby {
                    _ if who == 0 => self.stop(cx),
                    Some(n) => n.set_visibility(visibility),
                    None => self.start(visibility, cx),
                }
            }
            Act::Rename { name } => {
                self.kept.name = name.chars().filter(|c| !c.is_control()).take(40).collect();
                self.keep(cx);
                // The engine takes its name when it starts.
                if self.nearby.is_some() {
                    if self.going() {
                        return failed(t!("O nome novo vale depois das transferências, quando você abrir de novo."));
                    }
                    let who = if self.seen() == 2 { Visibility::Everyone } else { Visibility::Trusted };
                    self.stop(cx);
                    self.start(who, cx);
                }
            }
            Act::Choose { device, folder } => {
                if !self.ready.is_empty() {
                    let paths = std::mem::take(&mut self.ready);
                    self.offer(&device, &paths, cx);
                    return done();
                }
                let asked = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: true, prompt: Some(t!("Enviar").into()) });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = asked.await {
                        let _ = this.update(cx, |this, cx| this.offer(&device, &paths, cx));
                    }
                }).detach();
            }
            Act::Send { device, paths } => return self.give(&device, paths),
            Act::Answer { offer, yes } => {
                let Some(at) = self.offers.iter().position(|(o, _)| o.id == offer) else { return failed(t!("Esta oferta já acabou.")) };
                let (o, _) = self.offers.remove(at);
                let Some(nearby) = self.nearby.clone() else { return done() };
                if yes {
                    self.take(&o);
                    cx.background_spawn(async move { nearby.accept(o.id, downloads().to_string_lossy().into_owned()) }).detach();
                } else {
                    nearby.reject(o.id);
                }
            }
            Act::Pair { device } => if let Some(n) = &self.nearby && n.pair(device).is_err() {
                return failed(t!("Este aparelho não está mais por perto."));
            },
            Act::Confirm { device, yes } => {
                self.codes.retain(|c| c.0 != device);
                if let Some(n) = &self.nearby {
                    n.confirm_pairing(device, yes);
                }
            }
            Act::Forget { device } => if let Some(n) = &self.nearby && let Err(e) = n.forget(device) {
                return failed(tf!("O aparelho continua pareado: {e}"));
            },
            Act::Cancel { transfer } => if let Some(n) = &self.nearby {
                n.cancel(transfer);
            },
            Act::Reveal { path } => cx.background_spawn(async move { apps::reveal(Path::new(&path)) }).detach(),
            Act::Unready => self.ready.clear(),
            Act::Clear => self.transfers.retain(|t| matches!(t.state, State::Going)),
            Act::Again => if let Some(n) = &self.nearby {
                n.refresh();
            },
        }
        done()
    }
}

/// Absolute, since the window that hears of them may be in another folder. Nothing told is an empty text.
fn lines(args: &[OsString]) -> String {
    args.iter().map(|a| std::path::absolute(a).unwrap_or_else(|_| a.into()).to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")
}

impl Near {
    fn offer(&mut self, device: &str, paths: &[PathBuf], cx: &mut Context<Self>) {
        if let Err(why) = self.give(device, paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()) {
            cx.emit(Note::Refused(why));
        }
        cx.notify();
    }

    fn questions(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut out: Vec<gpui::AnyElement> = Vec::new();
        for (o, _) in &self.offers {
            let files = tn!(o.file_count, "1 arquivo", "{} arquivos", o.file_count);
            let whose = if o.trusted { t!("Aparelho pareado") } else { t!("Aparelho não pareado: confirme com a pessoa que é ela") };
            out.push(kit::card(cx)
                .child(typography::BODY.apply(div()).font_weight(gpui::FontWeight::SEMIBOLD).child(tf!("{} quer enviar {}", o.from_name, names(&o.names))))
                .child(muted(tf!("{files}, {}. {whose}.", size_text(o.total_bytes)), cx))
                .child(row().justify_end()
                    .child(Button::new(("refuse", o.id as usize), t!("Recusar")).on_click(press(cx, Act::Answer { offer: o.id, yes: false })))
                    .child(Button::new(("accept", o.id as usize), t!("Receber")).kind(ButtonKind::Primary).on_click(press(cx, Act::Answer { offer: o.id, yes: true }))))
                .into_any_element());
        }
        for (i, (peer, code, _)) in self.codes.iter().enumerate() {
            let code = if code.len() == 6 && code.is_ascii() { format!("{} {}", &code[..3], &code[3..]) } else { code.clone() };
            out.push(kit::card(cx)
                .child(typography::BODY.apply(div()).font_weight(gpui::FontWeight::SEMIBOLD).child(tf!("Parear com {}?", self.name_of(peer))))
                .child(typography::TITLE.apply(div()).child(code))
                .child(muted(t!("Só confirme se o outro aparelho mostra o mesmo número."), cx))
                .child(row().justify_end()
                    .child(Button::new(("differs", i), t!("Cancelar")).on_click(press(cx, Act::Confirm { device: peer.clone(), yes: false })))
                    .child(Button::new(("same", i), t!("É o mesmo número")).kind(ButtonKind::Primary).on_click(press(cx, Act::Confirm { device: peer.clone(), yes: true }))))
                .into_any_element());
        }
        out
    }

    fn peer(&self, i: usize, peer: &Peer, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::get(cx);
        let id = peer.id.clone();
        let speed = (peer.estimate_bps > 0).then(|| tf!("cerca de {}/s", size_text(peer.estimate_bps)));
        let about = [Some(system(&peer.os).to_owned()), speed].into_iter().flatten().collect::<Vec<_>>().join(", ");
        kit::card(cx).id(("peer", i)).drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(p.hover))
            .on_drop({
                let id = id.clone();
                cx.listener(move |this, files: &ExternalPaths, _, cx| this.offer(&id, files.paths(), cx))
            })
            .child(row()
                .child(kit::Icon::new(IconName::Monitor).text_color(p.text_muted))
                .child(v_flex().flex_1().min_w_0().child(typography::BODY.apply(div()).truncate().child(peer.name.clone())).child(muted(about, cx)))
                .when(peer.trusted, |d| d.child(Badge::new(t!("Pareado"), Tone::Neutral))))
            .child(row()
                .child(Button::new(("files", i), t!("Enviar arquivos")).kind(ButtonKind::Primary).on_click(press(cx, Act::Choose { device: id.clone(), folder: false })))
                .child(Button::new(("folder", i), t!("Enviar pasta")).on_click(press(cx, Act::Choose { device: id.clone(), folder: true })))
                .child(div().flex_1())
                .child(if peer.trusted {
                    Button::new(("forget", i), t!("Desparear")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Forget { device: id }))
                } else {
                    Button::new(("pair", i), t!("Parear")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Pair { device: id }))
                }))
    }

    fn transfer(&self, i: usize, t: &Transfer, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let way = t.from.as_ref().map_or(t!("Envio").to_owned(), |f| tf!("De {f}"));
        let about = match &t.state {
            State::Going if t.done == 0 && t.from.is_none() => tf!("{way}: esperando a resposta"),
            State::Going => tf!("{way}: {} de {}", size_text(t.done), size_text(t.total)),
            State::Arrived(_) => tf!("{way}: pronto, {}", size_text(t.total)),
            State::Failed(why) => format!("{way}: {why}"),
        };
        let shown = match &t.state {
            State::Arrived(Some(path)) if t.from.is_some() => Some(path.clone()),
            _ => None,
        };
        v_flex().gap(space::XS).py(space::XS)
            .child(row()
                .child(v_flex().flex_1().min_w_0().child(typography::BODY.apply(div()).truncate().child(t.what.clone())).child(muted(about, cx)))
                .when(matches!(t.state, State::Going), |d| d.child(IconButton::new(("cancel", i), IconName::X, t!("Cancelar")).on_click(press(cx, Act::Cancel { transfer: t.id }))))
                .when_some(shown, |d, path| d.child(Button::new(("reveal", i), t!("Mostrar na pasta")).on_click(press(cx, Act::Reveal { path })))))
            .when(matches!(t.state, State::Going) && t.total > 0, |d| d.child(Progress::new(("progress", i), t!("Enviado"), t.done as f32 / t.total as f32)))
    }
}

impl Render for Near {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.nearby.is_some();
        let address = self.to.read(cx).value().trim().to_string();
        let who = seen_by();
        let about = match self.seen() {
            0 => t!("Ninguém vê este PC, e nada é recebido."),
            1 => t!("Só os aparelhos pareados veem este PC. Para parear, os dois escolhem Todos."),
            _ => t!("Quem está nesta rede vê este PC. Você ainda decide o que receber."),
        };
        let questions = self.questions(cx);
        let peers = self.peers.iter().enumerate().map(|(i, p)| self.peer(i, p, cx).into_any_element()).collect::<Vec<_>>();
        let transfers = self.transfers.iter().enumerate().map(|(i, t)| self.transfer(i, t, cx).into_any_element()).collect::<Vec<_>>();
        let over = self.transfers.iter().any(|t| !matches!(t.state, State::Going));
        let ready = (!self.ready.is_empty()).then(|| names(&self.ready.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect::<Vec<_>>()));
        let body = v_flex().gap(space::LG)
            .child(v_flex().gap(space::SM).child(section_label(t!("Quem vê este PC"), cx))
                .child(Segmented::new("visible", who, self.seen()).on_select(pick(cx, Act::Visible)))
                .child(muted(about, cx)))
            .children(self.problem.clone().map(|e| Banner::new("problem", e, Tone::Warning)))
            .children(questions)
            .children(ready.map(|r| Banner::new("ready", tf!("Pronto para enviar: {r}. Escolha o aparelho."), Tone::Neutral)
                .action(Button::new("unready", t!("Não enviar")).on_click(press(cx, Act::Unready)))))
            .when(self.starting, |d| d.child(muted(t!("Ligando"), cx)))
            .when(!on && !self.starting && self.problem.is_none(), |d| d.child(div().h(px(320.)).child(empty_state(IconName::Send, t!("O envio está desligado"), if cfg!(windows) { t!("Escolha acima quem pode ver este PC. O Windows pode perguntar se o programa usa a rede.") } else { t!("Escolha acima quem pode ver este PC.") }, cx))))
            .when(on, |d| d
                .child(v_flex().gap(space::SM)
                    .child(row().child(div().flex_1().child(section_label(t!("Aparelhos por perto"), cx))).child(IconButton::new("again", IconName::RefreshCw, t!("Procurar de novo")).on_click(press(cx, Act::Again))))
                    .when(peers.is_empty(), |d| d.child(muted(t!("Nenhum aparelho ainda. No outro, abra este programa na mesma rede e escolha Todos."), cx)))
                    .children(peers))
                .when(!transfers.is_empty(), |d| d.child(v_flex()
                    .child(row().child(div().flex_1().child(section_label(t!("Transferências"), cx))).when(over, |d| d.child(Button::new("clear", t!("Limpar")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Clear)))))
                    .children(transfers)))
                .child(v_flex().gap(space::SM).child(section_label(t!("Por endereço"), cx))
                    .child(row().child(div().flex_1().child(text_input(&self.to, cx)))
                        .child(Button::new("to-address", t!("Enviar arquivos")).disabled(address.parse::<std::net::SocketAddr>().is_err()).on_click(press(cx, Act::Choose { device: address, folder: false }))))
                    .when(!self.address.is_empty(), |d| d.child(muted(tf!("O endereço deste PC é {}. Ele muda a cada vez que o envio é ligado.", self.address), cx)))))
            .child(v_flex().gap(space::SM).child(section_label(t!("Nome deste PC"), cx)).child(text_input(&self.name, cx))
                .child(muted(t!("O envio funciona enquanto esta janela estiver aberta. O que chega vai para a pasta dos downloads."), cx)));
        let me = cx.entity();
        let question = self.leaving.then(|| Dialog::new("leaving", t!("Há arquivos sendo transferidos"), t!("Fechar")).text(t!("Se você fechar agora, a transferência para no meio.")).cancel(t!("Continuar")).danger()
            .on_answer(move |answer, window, cx| me.update(cx, |this, cx| {
                this.leaving = false;
                if answer == Answer::Confirm {
                    suite::close::<Self>(window);
                }
                cx.notify();
            })));
        column().child(ScrollArea::new("page", body)).children(question)
    }
}

fn main() {
    suite::run::<Near>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Near>().check)().unwrap();
    }

    #[test]
    fn only_a_person_answers_an_offer() {
        for name in ["answer", "confirm", "pair", "send"] {
            assert!(Near::INFO.command(name).is_none_or(|c| !c.allows(suite::Caller::Program)), "{name}");
        }
    }

    #[test]
    fn what_to_send_is_told_with_whole_paths() {
        assert_eq!(lines(&[]), "");
        let whole = if cfg!(windows) { r"C:\x\y.txt" } else { "/x/y.txt" };
        let told = lines(&["a b.txt".into(), whole.into()]);
        let all: Vec<_> = told.lines().map(Path::new).collect();
        assert!(all.len() == 2 && all[0].is_absolute() && all[0].ends_with("a b.txt") && all[1] == Path::new(whole));
    }

    #[test]
    fn names_are_short() {
        let all = ["a.jpg".to_owned(), "b.jpg".into(), "c.jpg".into()];
        assert_eq!(names(&all), "a.jpg e mais 2");
        assert_eq!(names(&all[..1]), "a.jpg");
    }
}
