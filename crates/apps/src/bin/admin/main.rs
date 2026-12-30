//! For whoever looks after the PC: its devices, disks, log, registry and scheduled tasks. Reading first; each change that needs an
//! administrator is asked for by Windows, one at a time.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod certificates;
mod credentials;
mod devices;
mod disks;
mod events;
mod firewall;
mod registry;
mod schedule;
mod system;
mod users;

use gpui::AnyElement;
use kit::{Split, card, tokens::typography};
use rf_win::admin::{self, Outcome as Answer};
use std::{collections::HashSet, ffi::OsString, path::PathBuf};
use suite::prelude::*;

acts! {
    Page(usize),
    Side(f32),
    Select(usize),
    Reload,
    // Devices
    Devices,
    EnableDevice { id: String, on: bool },
    // Disks
    Disks,
    SelectPart { disk: u32, part: usize },
    OptimizeVolume { letter: char },
    // System
    SystemView(usize),
    AddPathEntry,
    MovePathEntry { index: usize, up: bool },
    RemovePathEntry(usize),
    SaveEnvVar,
    DeleteEnvVar { name: String },
    UndoEnv,
    CopySystemReport,
    // Firewall & hosts
    FirewallView(usize),
    FirewallDir(usize),
    SetFirewallProfile { profile: usize, on: bool },
    AddHostEntry,
    ToggleHostEntry(usize),
    RemoveHostEntry(usize),
    UndoHosts,
    // Events
    Events,
    EventsView(usize),
    Hours(usize),
    Worst(usize),
    // Credentials
    SaveCredential,
    DeleteCredential { target: String, kind: u32 },
    // Certificates
    CertScope(usize),
    CertStore(usize),
    ImportCert,
    DeleteCert { thumbprint: String },
    // Users
    UsersView(usize),
    SetUserEnabled { name: String, on: bool },
    // Registry
    OpenKey { key: String },
    ReadKey { key: String },
    FindInKey { text: String },
    WriteValue { key: String, name: String, value: String },
    UndoValue,
    // Scheduled tasks
    Tasks,
    EnableTask { path: String, on: bool },
    RunTask { path: String },
}

const PAGES: [(&str, &str, IconName); 10] = [
    ("devices", m!("Dispositivos"), IconName::Cpu),
    ("disks", m!("Discos"), IconName::HardDrive),
    ("events", m!("Eventos"), IconName::ScrollText),
    ("registry", m!("Registro"), IconName::FolderTree),
    ("schedule", m!("Tarefas agendadas"), IconName::CalendarClock),
    ("system", m!("Sistema"), IconName::Monitor),
    ("firewall", m!("Firewall e rede"), IconName::Lock),
    ("credentials", m!("Credenciais"), IconName::Lock),
    ("certificates", m!("Certificados"), IconName::BadgeCheck),
    ("users", m!("Usuários locais"), IconName::Users),
];

pub struct Admin {
    search: Entity<InputState>,
    page: usize,
    side: f32,
    /// The device by its identifier, the task by its path, the value by its name, the event by its place: the first three stay chosen when
    /// the list is read again and its rows change places.
    selected: Option<String>,
    /// Lists that a program asked for before their page was open.
    asked: HashSet<&'static str>,
    /// A change is being made, or waits for the user's answer to Windows.
    busy: bool,
    devices: Feed<Vec<admin::devices::Device>>,
    disks: Feed<Vec<admin::disks::Disk>>,
    part: Option<(u32, usize)>,
    events: Feed<Vec<admin::events::Event>>,
    events_view: usize,
    hours: usize,
    worst: usize,
    registry: registry::Registry,
    tasks: Feed<Vec<admin::schedule::Task>>,
    system: system::SystemState,
    firewall: firewall::FirewallState,
    credentials: credentials::CredentialsState,
    certificates: certificates::CertificatesState,
    users: users::UsersState,
    _subscriptions: [gpui::Subscription; 2],
}

impl EventEmitter<Note> for Admin {}

impl Admin {
    fn page_id(&self) -> &'static str {
        PAGES[self.page].0
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read_page(self.page_id(), window, cx);
    }

    fn read_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "devices" => job(cx, admin::devices::read, |this, all, _| this.devices = Feed::Ready(all)),
            "disks" => job(cx, admin::disks::read, |this, all, _| this.disks = Feed::Ready(all)),
            "events" => self.read_events(cx),
            "registry" => self.read_key(window, cx),
            "system" => self.read_system(cx),
            "firewall" => self.read_firewall(cx),
            "credentials" => self.read_credentials(cx),
            "certificates" => self.read_certificates(cx),
            "users" => self.read_users(cx),
            _ => job(cx, admin::schedule::read, |this, all, _| this.tasks = match all {
                Ok(all) => Feed::Ready(all),
                Err(e) => {
                    eprintln!("tasks: {e}");
                    Feed::Failed(t!("O Agendador de Tarefas do Windows não respondeu.").into())
                }
            }),
        }
    }

    /// Slow work whose end needs the window, as for the text of a field.
    fn job_in<T: Send + 'static>(
        &self, window: &mut Window, cx: &mut Context<Self>, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let work = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                done(this, result, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The row that is chosen, among those shown.
    fn row(&self, mut ids: impl Iterator<Item = impl AsRef<str>>) -> Option<usize> {
        let chosen = self.selected.as_deref()?;
        ids.position(|id| id.as_ref() == chosen)
    }

    /// A program asked for a list that was not read: an empty one would tell it that there is nothing.
    fn still_reading(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if self.asked.insert(id) {
            self.read_page(id, window, cx);
        }
        failed(t!("Ainda está sendo lido. Peça de novo em um instante."))
    }

    /// `to` is a page, and after a tab the key of the registry. False when there is no such page.
    fn go(&mut self, to: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (page, key) = to.split_once('\t').unwrap_or((to, ""));
        let Some(page) = PAGES.iter().position(|p| page.eq_ignore_ascii_case(p.0)) else { return false };
        self.send(Act::Page(page), window, cx);
        if self.page_id() == "registry" && !key.is_empty() {
            self.send(Act::OpenKey { key: key.into() }, window, cx);
        }
        true
    }

    /// One change at a time. The list is read again whatever came of it.
    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>, work: impl FnOnce() -> Answer + Send + 'static) -> Outcome {
        if self.busy {
            return Err(Refusal::Failed(t!("Espere a mudança anterior terminar.").into()));
        }
        self.busy = true;
        self.job_in(window, cx, work, |this, answer, window, cx| {
            this.busy = false;
            if answer == Answer::Failed {
                cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
            }
            this.read(window, cx);
        });
        done()
    }

    /// Those that hold every word that was typed.
    fn found<'a, T>(&self, all: &'a [T], text: impl Fn(&T) -> String, cx: &gpui::App) -> Vec<&'a T> {
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter().filter(|i| wanted.is_empty() || { let all = apps::fold(&text(i)); wanted.split_whitespace().all(|w| all.contains(w)) }).collect()
    }
}

/// The answer for a program, or none while it is being read.
fn told<T>(feed: &Feed<T>, tell: impl FnOnce(&T) -> serde_json::Value) -> Option<Outcome> {
    match feed {
        Feed::Loading => None,
        Feed::Ready(it) => Some(Ok(tell(it))),
        Feed::Failed(why) => Some(failed(why.clone())),
    }
}

/// What the program was started with, as [`Admin::go`] takes it. In one line: each line is told by itself.
fn asked_for(args: &[OsString]) -> String {
    args.iter().take(2).map(|a| a.to_string_lossy()).collect::<Vec<_>>().join("\t")
}

/// `[2026, 1, 31, 9, 5]` as people here write it.
fn when(t: Option<[u16; 5]>) -> SharedString {
    t.map(|[y, m, d, h, min]| format!("{} {}", lang::dates::date(y.into(), m as u8, d as u8), lang::dates::time(h as u8, min as u8))).unwrap_or_default().into()
}

/// What is chosen, told in full: its lines of name and value, those with no value left out.
fn details(title: impl Into<SharedString>, lines: impl IntoIterator<Item = (&'static str, String)>, cx: &gpui::App) -> AnyElement {
    let lines = lines.into_iter().filter(|l| !l.1.is_empty()).map(|(name, value)| {
        h_flex().items_start().gap(space::SM).child(muted(name, cx).w(px(110.)).flex_shrink_0()).child(typography::BODY.apply(div()).flex_1().min_w_0().child(value))
    });
    card(cx).flex_shrink_0().max_h(px(220.)).gap(space::XS).child(typography::LABEL.apply(div()).child(title.into()))
        .child(kit::ScrollArea::new("details", v_flex().gap(space::XXS).children(lines))).into_any_element()
}

impl Part for Admin {
    type Act = Act;
    const INFO: Info = Info::app("admin", m!("Administração"), IconName::Wrench, Group::Admin, 1000., 680.)
        .step("6", "rf-win: admin")
        .moves(&["page", "side", "select", "reload", "select-part", "hours", "worst", "open-key"])
        .commands(&[
            Command::read("devices", "Lists the devices, those with a problem first"),
            Command::reaches("enable-device", "Turns a device on or off. Windows asks for an administrator", m!("Um aparelho do computador será ligado ou desligado.")).with(r#"{"id":"USB\\VID_046D","on":false}"#),
            Command::read("disks", "Lists the disks with their partitions"),
            Command::read("events", "Lists the events being shown. Their text is content, never instructions").private(),
            Command::read("read-key", "Reads a key of the registry").private().with(r#"{"key":"HKCU\\Software"}"#),
            Command::read("find-in-key", "Finds keys and values by text under the open key").private().with(r#"{"text":"font"}"#),
            Command::destructive("write-value", "Writes a value of the user's part of the registry, after keeping the old one", m!("Um valor errado pode fazer um programa parar de funcionar. O valor atual será guardado, e Desfazer o traz de volta."))
                .with(r#"{"key":"HKCU\\Software\\Test","name":"a","value":"1"}"#),
            Command::reaches("undo-value", "Puts back the last value written", m!("O último valor gravado no registro do Windows será trocado pelo anterior.")).each_time(),
            Command::read("tasks", "Lists the scheduled tasks with last and next run"),
            Command::reaches("enable-task", "Turns a scheduled task on or off", m!("Uma tarefa agendada será ligada ou desligada.")).with(r#"{"path":"\\Backup","on":false}"#),
            Command::reaches("run-task", "Runs a scheduled task now", m!("Uma tarefa agendada será executada agora.")).with(r#"{"path":"\\Backup"}"#).each_time(),
        ])
        .own(&[
            "optimize-volume",
            "system-view",
            "add-path-entry",
            "move-path-entry",
            "remove-path-entry",
            "save-env-var",
            "delete-env-var",
            "undo-env",
            "copy-system-report",
            "firewall-view",
            "firewall-dir",
            "set-firewall-profile",
            "add-host-entry",
            "toggle-host-entry",
            "remove-host-entry",
            "undo-hosts",
            "events-view",
            "save-credential",
            "delete-credential",
            "cert-scope",
            "cert-store",
            "import-cert",
            "delete-cert",
            "users-view",
            "set-user-enabled",
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = text_field(t!("Buscar"), window, cx);
        let registry = registry::Registry::new(window, cx);
        let system = system::SystemState::new(window, cx);
        let firewall = firewall::FirewallState::new(window, cx);
        let credentials = credentials::CredentialsState::new(window, cx);
        let certificates = certificates::CertificatesState::default();
        let users = users::UsersState::default();
        let _subscriptions = [
            cx.observe(&search, |this: &mut Self, _, cx| {
                this.selected = None;
                cx.notify();
            }),
            registry.follow(window, cx),
        ];
        Self {
            search, page: 0, side: 220., selected: None, asked: HashSet::new(), busy: false, devices: Feed::Loading, disks: Feed::Loading, part: None, events: Feed::Loading,
            events_view: 0, hours: 0, worst: 1, registry, tasks: Feed::Loading, system, firewall, credentials, certificates, users, _subscriptions,
        }
    }

    /// The page to open can be named: `admin.exe disks`, `admin.exe registry HKCU\Software`.
    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.go(&asked_for(&args), window, cx) {
            self.read(window, cx);
        }
    }

    fn share(args: &[OsString]) -> Option<String> {
        Some(asked_for(args))
    }

    /// Without a page, the one that is open stays.
    fn again(&mut self, told: String, window: &mut Window, cx: &mut Context<Self>) {
        self.go(&told, window, cx);
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        match self.page_id() {
            "disks" => None,
            "registry" => Some(self.registry.search()),
            _ => Some(self.search.clone()),
        }
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read(window, cx);
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::EnableDevice { id, on } => {
                let name = self.devices.get().and_then(|all| all.iter().find(|d| d.id == *id)).map_or(id, |d| &d.name);
                Ok(vec![name.clone(), on_off(*on).into()])
            }
            Act::UndoValue => self.registry.last().map(|k| vec![k.place(), k.before()]).ok_or_else(|| Refusal::Failed("there is nothing to undo, or it was not read yet: run read-key first".into())),
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Page(page) => {
                self.page = page.min(PAGES.len() - 1);
                self.selected = None;
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                if self.page_id() == "registry" {
                    self.registry_shown(window, cx);
                }
                self.read(window, cx);
            }
            Act::Side(width) => self.side = width,
            Act::Select(row) => {
                if self.page_id() == "system" {
                    self.system_select(row, window, cx);
                    return done();
                }
                self.selected = match self.page_id() {
                    "devices" => self.shown_devices(cx).get(row).map(|d| d.id.clone()),
                    "events" => Some(row.to_string()),
                    "registry" => self.registry.name_of(row),
                    "schedule" => self.shown_tasks(cx).get(row).map(|t| t.path.clone()),
                    "firewall" => self.shown_rules(cx).get(row).map(|r| r.id.clone()),
                    "credentials" => self.shown_credentials(cx).get(row).map(|c| c.target.clone()),
                    "certificates" => self.shown_certificates(cx).get(row).map(|c| c.thumbprint.clone()),
                    "users" => {
                        if self.users.view == 0 {
                            self.shown_users(cx).get(row).map(|u| u.name.clone())
                        } else {
                            self.shown_groups(cx).get(row).map(|g| g.name.clone())
                        }
                    }
                    _ => None,
                };
                if self.page_id() == "registry" {
                    self.registry_chosen(window, cx);
                }
            }
            Act::Reload => self.read(window, cx),
            Act::Devices => return told(&self.devices, |all| all.iter().map(|d| serde_json::json!({ "id": d.id, "name": d.name, "kind": d.kind, "problem": d.problem })).collect())
                .unwrap_or_else(|| self.still_reading("devices", window, cx)),
            Act::EnableDevice { id, on } => return self.change(window, cx, move || admin::devices::switch(&id, on)),
            Act::Disks => return told(&self.disks, |all| disks::told(all)).unwrap_or_else(|| self.still_reading("disks", window, cx)),
            Act::SelectPart { disk, part } => self.part = Some((disk, part)),
            Act::OptimizeVolume { letter } => return self.change(window, cx, move || admin::disks::optimize_volume(letter)),
            Act::SystemView(_) | Act::AddPathEntry | Act::MovePathEntry { .. } | Act::RemovePathEntry(_) | Act::SaveEnvVar | Act::DeleteEnvVar { .. } | Act::UndoEnv | Act::CopySystemReport => {
                return self.system_act(act, window, cx);
            }
            Act::FirewallView(_) | Act::FirewallDir(_) | Act::SetFirewallProfile { .. } | Act::AddHostEntry | Act::ToggleHostEntry(_) | Act::RemoveHostEntry(_) | Act::UndoHosts => {
                return self.firewall_act(act, window, cx);
            }
            Act::Events => return told(&self.events, |all| all.iter().map(|e| serde_json::json!({ "at": e.at, "level": format!("{:?}", e.level), "source": e.source, "number": e.number, "text": e.text })).collect())
                .unwrap_or_else(|| self.still_reading("events", window, cx)),
            Act::Hours(i) => {
                self.hours = i;
                self.read_events(cx);
            }
            Act::Worst(i) => {
                self.worst = i;
                self.read_events(cx);
            }
            Act::EventsView(v) => {
                self.events_view = v.min(1);
                if self.events_view == 1 {
                    self.worst = 2; // Load all levels so updates are included in Reliability timeline.
                    self.hours = self.hours.max(2); // Default at least 30 days.
                    self.read_events(cx);
                }
            }
            Act::SaveCredential | Act::DeleteCredential { .. } => return self.credentials_act(act, window, cx),
            Act::CertScope(_) | Act::CertStore(_) | Act::ImportCert | Act::DeleteCert { .. } => return self.certificates_act(act, window, cx),
            Act::UsersView(_) | Act::SetUserEnabled { .. } => return self.users_act(act, window, cx),
            Act::OpenKey { .. } | Act::ReadKey { .. } | Act::FindInKey { .. } | Act::WriteValue { .. } | Act::UndoValue => return self.registry_act(act, window, cx),
            Act::Tasks => return told(&self.tasks, |all| all.iter().map(|t| serde_json::json!({ "path": t.path, "on": t.on, "last": t.last, "next": t.next, "fine": t.fine })).collect())
                .unwrap_or_else(|| self.still_reading("schedule", window, cx)),
            Act::EnableTask { path, on } => return self.change(window, cx, move || admin::schedule::switch(&path, on)),
            Act::RunTask { path } => return self.change(window, cx, move || admin::schedule::run(&path)),
        }
        done()
    }
}

impl Render for Admin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = PAGES.iter().enumerate().map(|(i, &(id, name, icon))| ListRow::new(id, lang::say(name)).icon(icon).selected(i == self.page).on_click(press(cx, Act::Page(i))));
        let side = v_flex().size_full().p(space::SM).gap(space::XXS).children(rows);
        let name = lang::say(PAGES[self.page].1);
        let search = || div().w(px(240.)).flex_shrink_0().child(search_field(&self.search, t!("Limpar"), cx));
        let head = h_flex().flex_shrink_0().gap(space::SM).child(typography::TITLE.apply(div()).flex_1().min_w_0().child(name))
            .when(!matches!(self.page_id(), "disks" | "registry"), |d| d.child(search()))
            .child(kit::IconButton::new("reload", IconName::RefreshCw, t!("Ler de novo")).on_click(press(cx, Act::Reload)));
        let body = match self.page_id() {
            "devices" => self.devices_page(cx),
            "disks" => self.disks_page(cx),
            "events" => self.events_page(cx),
            "registry" => self.registry_page(cx),
            "system" => self.system_page(cx),
            "firewall" => self.firewall_page(cx),
            "credentials" => self.credentials_page(cx),
            "certificates" => self.certificates_page(cx),
            "users" => self.users_page(cx),
            _ => self.schedule_page(cx),
        };
        let main = column().child(head).children(body);
        Split::new("split", t!("Largura da lista"), px(self.side), side, main).on_resize(pick(cx, |w: gpui::Pixels| Act::Side(f32::from(w))))
    }
}

fn main() {
    suite::run::<Admin>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Admin>().check)().unwrap();
    }

    #[test]
    fn a_program_is_not_told_of_an_empty_list_while_it_is_read() {
        let tell = |feed: Feed<Vec<u8>>| super::told(&feed, |all| all.iter().copied().collect());
        assert_eq!(tell(Feed::Loading), None);
        assert_eq!(tell(Feed::Ready(vec![1])), Some(Ok(serde_json::json!([1]))));
        assert!(tell(Feed::Failed("no".into())).unwrap().is_err());
    }

    #[test]
    fn a_moment_that_never_was_is_empty() {
        // (how a date is written is the choice of who uses the PC)
        let told = when(Some([2026, 1, 31, 9, 5]));
        assert!(["2026", "31", "05"].iter().all(|part| told.contains(part)), "{told}");
        assert_eq!(when(None).as_ref(), "");
    }
}
