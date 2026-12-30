//! What is running, what it costs, what starts with Windows, and its services.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod list;
mod performance;
mod resources;

use gpui::{AnyElement, ClipboardItem, InteractiveElement, RenderImage};
use kit::{Column, Select, Tabs, card, tokens::typography};
use list::{Row, Sort, Group as Programs};
use rf_win::tasks::{
    network::Connection,
    processes::{self, Ended, Priority, Process},
    services::{self, Service, ServiceDetail, Startup, State},
    startup::{self, Item},
    system::{Meter, Reading},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use suite::prelude::*;

/// A process that was meant when it was chosen, not whatever has its number later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pid: u32,
    started: i64,
}

acts! {
    Page(usize),
    Select(usize),
    Open(usize),
    Sort(usize),
    List,
    End { processes: Vec<Target> },
    ShowFile { pid: u32 },
    Service { name: String, run: bool },
    ServiceStartup { name: String, startup: usize },
    ListStartup,
    Enable { id: String, on: bool },
    ToggleDetails,
    SetPriority { pid: u32, started: i64, priority: usize },
    CopyCommandLine,
    ResourcesView(usize),
    ListeningOnly(bool),
    RefreshConnections,
    PickLockFile,
    PickLockFolder,
    CheckLocks,
    CloseLocker { pid: u32, force: bool },
}

const PAGES: [(&str, &str, IconName); 5] = [
    ("processes", m!("Processos"), IconName::List),
    ("performance", m!("Desempenho"), IconName::Activity),
    ("resources", m!("Recursos"), IconName::Network),
    ("startup", m!("Início"), IconName::Power),
    ("services", m!("Serviços"), IconName::Cog),
];
const EVERY: Duration = Duration::from_secs(1);
/// Readings kept for the lines: a minute.
const KEPT: usize = 60;
const ICON: f32 = 20.;

/// What a program is called and where it is, by its process.
#[derive(Clone, Default)]
pub struct Program {
    file: Option<PathBuf>,
    name: String,
}

/// What the reader keeps between two readings, on the background.
struct Reader {
    meter: Meter,
    before: Vec<Process>,
    at: std::time::Instant,
    programs: HashMap<(u32, i64), Program>,
    names: HashMap<PathBuf, String>,
    turn: usize,
}

struct Now {
    processes: Vec<Process>,
    paces: HashMap<u32, processes::Pace>,
    programs: HashMap<(u32, i64), Program>,
    system: Reading,
    services: Option<Vec<Service>>,
}

impl Reader {
    fn new() -> Self {
        Self { meter: Meter::new(), before: processes::read(), at: std::time::Instant::now(), programs: HashMap::new(), names: HashMap::new(), turn: 0 }
    }

    fn read(&mut self) -> Now {
        let processes = processes::read();
        let system = self.meter.read();
        let paces = processes::paces(&self.before, &processes, self.at.elapsed().as_secs_f64(), system.processors.len());
        self.at = std::time::Instant::now();
        let here: HashSet<(u32, i64)> = processes.iter().map(|p| (p.pid, p.started)).collect();
        self.programs.retain(|k, _| here.contains(k));
        for p in &processes {
            self.programs.entry((p.pid, p.started)).or_insert_with(|| {
                let file = rf_win::tasklist::process_exe_path(p.pid);
                let told = file.as_ref().map(|f| self.names.entry(f.clone()).or_insert_with(|| processes::description(f)).clone()).unwrap_or_default();
                Program { name: if told.is_empty() { p.name.strip_suffix(".exe").unwrap_or(&p.name).to_owned() } else { told }, file }
            });
        }
        self.before = processes.clone();
        // The services change seldom.
        let services = self.turn.is_multiple_of(5).then(services::read);
        self.turn += 1;
        Now { processes, paces, programs: self.programs.clone(), system, services }
    }
}

pub struct Tasks {
    search: Entity<InputState>,
    page: usize,
    now: Option<Now>,
    services: Vec<Service>,
    startup: Feed<Vec<Item>>,
    history: performance::Kept,
    groups: Vec<Programs>,
    rows: Vec<Row>,
    open: HashSet<String>,
    sort: Sort,
    /// By name on the first page, so that it stays on the same program when the order changes.
    chosen: Option<Row>,
    selected: Option<usize>,
    show_details: bool,
    process_detail: Option<processes::ProcessInspect>,
    process_detail_for: Option<(u32, i64)>,
    service_detail: Option<ServiceDetail>,
    service_detail_for: Option<String>,
    resources_view: usize,
    listening_only: bool,
    connections: Feed<Vec<Connection>>,
    connections_tick: usize,
    lock_path: Entity<InputState>,
    lock_result: Option<Feed<rf_win::lockers::Holdings>>,
    icons: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    loading: bool,
    _search: gpui::Subscription,
}

impl EventEmitter<Note> for Tasks {}

impl Tasks {
    fn take(&mut self, mut now: Now, cx: &mut Context<Self>) {
        if let Some(services) = now.services.take() {
            self.services = services;
        }
        self.history.push(&now.system);
        self.now = Some(now);
        self.arrange(cx);
        self.load_icons(cx);
        if PAGES[self.page].0 == "resources" && self.resources_view == 0 {
            self.connections_tick += 1;
            if self.connections_tick >= 3 {
                self.connections_tick = 0;
                self.refresh_connections(cx);
            }
        }
    }

    fn ensure_process_detail(&mut self, cx: &mut Context<Self>) {
        if !self.show_details {
            return;
        }
        let Some(target) = self.chosen_processes().into_iter().next() else {
            self.process_detail = None;
            self.process_detail_for = None;
            return;
        };
        let key = (target.pid, target.started);
        if self.process_detail_for == Some(key) {
            return;
        }
        self.process_detail_for = Some(key);
        self.process_detail = None;
        job(
            cx,
            move || processes::inspect(target.pid, target.started),
            move |this, info, _| {
                if this.process_detail_for == Some(key) {
                    this.process_detail = Some(info);
                }
            },
        );
    }

    fn ensure_service_detail(&mut self, cx: &mut Context<Self>) {
        if PAGES[self.page].0 != "services" {
            return;
        }
        let name = {
            let shown = self.found(&self.services, |s| format!("{} {}", s.title, s.name), cx);
            self.selected.and_then(|i| shown.get(i).map(|s| s.name.clone()))
        };
        let Some(name) = name else {
            self.service_detail = None;
            self.service_detail_for = None;
            return;
        };
        if self.service_detail_for.as_deref() == Some(name.as_str()) {
            return;
        }
        let key = name.clone();
        self.service_detail_for = Some(key.clone());
        self.service_detail = None;
        job(
            cx,
            move || services::detail(&name),
            move |this, detail, _| {
                if this.service_detail_for.as_deref() == Some(key.as_str()) {
                    this.service_detail = detail;
                }
            },
        );
    }

    /// The groups and the rows of the first page, from what was read, the order and the search.
    fn arrange(&mut self, cx: &gpui::App) {
        let Some(now) = &self.now else { return };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        self.groups = list::groups(&now.processes, &now.paces, &now.programs, &now.system.graphics_by, &self.services);
        self.groups.retain(|g| list::holds(g, &wanted));
        list::order(&mut self.groups, self.sort);
        self.rows = list::rows(&self.groups, &self.open);
        if self.chosen.as_ref().is_some_and(|c| !self.rows.contains(c)) {
            self.chosen = None;
        }
    }

    /// One after the other, and each program once.
    fn load_icons(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let Some(file) = self.groups.iter().filter_map(|g| g.file.clone()).find(|f| !self.icons.contains_key(f)) else { return };
        self.loading = true;
        let from = rf_win::dock::model::IconSource::File(file.clone());
        job(cx, move || apps::icons::load(&[from], ICON, 2.), move |this, icon, cx| {
            this.icons.insert(file, icon.and_then(apps::icons::to_image));
            this.loading = false;
            this.load_icons(cx);
        });
    }

    fn read_startup(&mut self, cx: &mut Context<Self>) {
        job(cx, startup::read, |this, all, _| this.startup = Feed::Ready(all));
    }

    /// The processes of what is chosen.
    fn chosen_processes(&self) -> Vec<Target> {
        let of = |g: &Programs| g.members.iter().map(|m| Target { pid: m.pid, started: m.started }).collect::<Vec<_>>();
        match &self.chosen {
            Some(Row::Group(key)) => self.groups.iter().find(|g| g.key == *key).map(of).unwrap_or_default(),
            Some(Row::Member(key, pid)) => self.groups.iter().find(|g| g.key == *key).map(of).unwrap_or_default().into_iter().filter(|t| t.pid == *pid).collect(),
            None => Vec::new(),
        }
    }

    fn end(&mut self, processes: Vec<Target>, cx: &mut Context<Self>) {
        job(cx, move || processes.iter().map(|t| processes::end(t.pid, t.started)).collect::<Vec<_>>(), |_, ended, cx| {
            let why = if ended.contains(&Ended::Critical) {
                t!("O Windows não funciona sem esse processo, então ele não foi encerrado.")
            } else if ended.contains(&Ended::Refused) {
                t!("O Windows não deixou encerrar: o programa é de outro usuário ou do administrador.")
            } else {
                return;
            };
            cx.emit(Note::Refused(Refusal::Failed(why.into())));
        });
    }
}

fn startup_id(i: &Item) -> String {
    format!("{:?}/{}", i.source, i.key)
}

impl Part for Tasks {
    type Act = Act;
    const INFO: Info = Info::app("tasks", m!("Tarefas"), IconName::Activity, suite::Group::System, 940., 680.)
        .step("3.1 3.2", "rf-win: tasks")
        .moves(&["page", "select", "open", "sort"])
        .commands(&[
            Command::read("list", "Lists the programs that run, with their processes, processor, memory, transfers and graphics card"),
            Command::destructive("end", "Ends processes at once", m!("O programa será encerrado na hora. O que não foi salvo nele se perde.")).with(r#"{"processes":[{"pid":4321,"started":0}]}"#),
            Command::read("show-file", "Shows the file of a process in its folder").with(r#"{"pid":4321}"#),
            Command::reaches("service", "Starts or stops a service. Windows asks for an administrator", m!("Um serviço do Windows será ligado ou desligado.")).with(r#"{"name":"Spooler","run":true}"#),
            Command::read("list-startup", "Lists what starts with Windows and whether it is on"),
            Command::reaches("enable", "Turns an entry of the startup on or off, without removing it", m!("Um programa passará a abrir com o Windows, ou deixará de abrir.")).with(r#"{"id":"RunUser/OneDrive","on":false}"#),
        ])
        .own(&[
            "toggle-details",
            "set-priority",
            "copy-command-line",
            "service-startup",
            "resources-view",
            "listening-only",
            "refresh-connections",
            "pick-lock-file",
            "pick-lock-folder",
            "check-locks",
            "close-locker",
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = text_field(t!("Buscar"), window, cx);
        let lock_path = text_field(t!("Caminho do arquivo ou pasta"), window, cx);
        let _search = cx.observe(&search, |this: &mut Self, _, cx| {
            this.arrange(cx);
            this.selected = None;
            this.ensure_service_detail(cx);
            cx.notify();
        });
        cx.spawn(async move |this, cx| {
            let mut reader = cx.background_executor().spawn(async { Reader::new() }).await;
            loop {
                cx.background_executor().timer(EVERY).await;
                let now;
                (reader, now) = cx.background_executor().spawn(async move {
                    let now = reader.read();
                    (reader, now)
                }).await;
                let kept = this.update(cx, |this, cx| {
                    this.take(now, cx);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            search, page: 0, now: None, services: Vec::new(), startup: Feed::Loading, history: performance::Kept::default(), groups: Vec::new(), rows: Vec::new(),
            open: HashSet::new(), sort: Sort { column: 2, down: true }, chosen: None, selected: None,
            show_details: false, process_detail: None, process_detail_for: None,
            service_detail: None, service_detail_for: None,
            resources_view: 0, listening_only: false, connections: Feed::Loading, connections_tick: 0,
            lock_path, lock_result: None,
            icons: HashMap::new(), loading: false, _search,
        }
    }

    /// The page to open can be named: `tasks.exe startup`.
    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        self.read_startup(cx);
        if let Some(page) = args.first().and_then(|a| PAGES.iter().position(|p| a.eq_ignore_ascii_case(p.0))) {
            let _ = self.act(Act::Page(page), window, cx);
        }
    }

    fn share(args: &[OsString]) -> Option<String> {
        Some(args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// Without a page, the one that is open stays.
    fn again(&mut self, told: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = PAGES.iter().position(|p| told.eq_ignore_ascii_case(p.0)) {
            self.send(Act::Page(page), window, cx);
        }
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        (PAGES[self.page].0 != "performance").then(|| self.search.clone())
    }

    /// The other pages are read all the time.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match PAGES[self.page].0 {
            "startup" => self.read_startup(cx),
            "services" => {
                self.service_detail_for = None;
                job(cx, services::read, |this, all, cx| {
                    this.services = all;
                    this.ensure_service_detail(cx);
                });
            }
            "resources" if self.resources_view == 0 => self.refresh_connections(cx),
            "resources" if self.resources_view == 2 => {
                let _ = self.resources_act(Act::CheckLocks, window, cx);
            }
            _ => {}
        }
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::End { processes } => {
                let Some(now) = &self.now else { return still_reading().map(|_| Vec::new()) };
                let name = |t: &Target| {
                    let found = now.programs.get(&(t.pid, t.started)).ok_or_else(|| Refusal::Unknown(format!("process {} started at {}", t.pid, t.started)))?;
                    Ok(format!("{} ({})", found.name, t.pid))
                };
                processes.iter().map(name).collect()
            }
            Act::Service { name, run } => {
                if self.services.is_empty() {
                    return still_reading().map(|_| Vec::new());
                }
                let found = self.services.iter().find(|s| s.name.eq_ignore_ascii_case(name)).ok_or_else(|| Refusal::Unknown(name.clone()))?;
                Ok(vec![found.title.clone(), if *run { t!("Iniciar") } else { t!("Parar") }.into()])
            }
            Act::Enable { id, on } => {
                let Some(all) = self.startup.get() else { return still_reading().map(|_| Vec::new()) };
                let found = all.iter().find(|i| startup_id(i) == *id).ok_or_else(|| Refusal::Unknown(id.clone()))?;
                Ok(vec![found.name.clone(), found.program.clone(), on_off(*on).into()])
            }
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Page(page) => {
                self.page = page.min(PAGES.len() - 1);
                self.selected = None;
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                match PAGES[self.page].0 {
                    "startup" => self.read_startup(cx),
                    "resources" => {
                        self.connections_tick = 0;
                        self.enter_resources(cx);
                    }
                    "services" => self.ensure_service_detail(cx),
                    _ => {}
                }
            }
            Act::Select(row) if self.page == 0 => {
                self.chosen = self.rows.get(row).cloned();
                self.ensure_process_detail(cx);
            }
            Act::Select(row) => {
                self.selected = Some(row);
                self.ensure_service_detail(cx);
            }
            Act::Open(row) => {
                if let Some(Row::Group(key)) = self.rows.get(row).cloned() {
                    if !self.open.remove(&key) {
                        self.open.insert(key);
                    }
                    self.arrange(cx);
                }
            }
            Act::Sort(column) => {
                // Names go from A, numbers from the largest.
                self.sort = if self.sort.column == column { Sort { column, down: !self.sort.down } } else { Sort { column, down: column != 0 } };
                self.arrange(cx);
            }
            Act::List if self.now.is_none() => return still_reading(),
            Act::List => return Ok(serde_json::to_value(&self.groups).unwrap_or_default()),
            Act::End { processes } => self.end(processes, cx),
            Act::ShowFile { pid } => {
                let file = self.now.as_ref().and_then(|n| n.programs.iter().find(|(k, _)| k.0 == pid)).and_then(|(_, p)| p.file.clone());
                let Some(file) = file else { return Err(Refusal::Failed(t!("O Windows não informou o arquivo desse processo.").into())) };
                cx.background_executor().spawn(async move { apps::reveal(&file) }).detach();
            }
            Act::Service { name, run } => job(cx, move || (services::run(&name, run), services::read()), |this, (outcome, all), cx| {
                this.services = all;
                if outcome == services::Outcome::Failed {
                    cx.emit(Note::Refused(Refusal::Failed(t!("O serviço não aceitou. Outro pode depender dele, ou ele está desativado.").into())));
                }
            }),
            Act::ServiceStartup { name, startup } => {
                let kind = [Startup::Automatic, Startup::Delayed, Startup::Manual, Startup::Disabled][startup.min(3)];
                let svc_name = name.clone();
                job(
                    cx,
                    move || (services::set_startup(&svc_name, kind), services::read(), services::detail(&svc_name)),
                    move |this, (outcome, all, detail), cx| {
                        this.services = all;
                        if this.service_detail_for.as_deref() == Some(name.as_str()) {
                            this.service_detail = detail;
                        }
                        match outcome {
                            services::Outcome::Done => cx.emit(Note::Done(t!("Tipo de inicialização atualizado").into())),
                            services::Outcome::Declined => {}
                            services::Outcome::Failed => cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into()))),
                        }
                    },
                );
            }
            Act::ToggleDetails => {
                self.show_details = !self.show_details;
                self.ensure_process_detail(cx);
            }
            Act::SetPriority { pid, started, priority } => {
                let level = Priority::ALL[priority.min(Priority::ALL.len() - 1)];
                let key = (pid, started);
                job(
                    cx,
                    move || (processes::set_priority(pid, started, level), processes::inspect(pid, started)),
                    move |this, (res, info), cx| {
                        if this.process_detail_for == Some(key) {
                            this.process_detail = Some(info);
                        }
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Prioridade atualizada").into())),
                            Err(e) => {
                                eprintln!("set priority failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
                            }
                        }
                    },
                );
            }
            Act::CopyCommandLine => {
                if let Some(cmd) = self.process_detail.as_ref().and_then(|d| d.command_line.clone()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                    cx.emit(Note::Done(t!("Linha de comando copiada").into()));
                }
            }
            Act::ResourcesView(_) | Act::ListeningOnly(_) | Act::RefreshConnections | Act::PickLockFile | Act::PickLockFolder | Act::CheckLocks | Act::CloseLocker { .. } => {
                return self.resources_act(act, window, cx);
            }
            Act::ListStartup | Act::Enable { .. } if self.startup.get().is_none() => return still_reading(),
            Act::ListStartup => return Ok(self.startup.get().into_iter().flatten().map(|i| serde_json::json!({ "id": startup_id(i), "name": i.name, "program": i.program, "on": i.on, "everyone": i.everyone })).collect()),
            Act::Enable { id, on } => {
                let found = self.startup.get().into_iter().flatten().find(|i| startup_id(i) == id).map(|i| (i.source, i.key.clone()));
                let Some((source, key)) = found else { return Err(Refusal::Unknown(id)) };
                job(cx, move || (startup::switch(source, &key, on), startup::read()), |this, (done, all), cx| {
                    this.startup = Feed::Ready(all);
                    if let Err(e) = done {
                        eprintln!("not switched: {e}");
                        cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
                    }
                });
            }
        }
        done()
    }
}

/// An empty list would tell a program that there is nothing.
fn still_reading() -> Outcome {
    failed(t!("Ainda está sendo lido. Peça de novo em um instante."))
}

impl Tasks {
    fn processes_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.chosen_processes();
        let one = chosen.first().map(|t| t.pid);
        let (used, busy) = self.now.as_ref().map_or((0., 0.), |n| (n.system.memory_used as f32 / n.system.memory.max(1) as f32, n.system.processor));
        let count = self.now.as_ref().map_or(0, |n| n.processes.len());
        column().p(px(0.))
            .child(div().flex_1().min_h_0().child(self.processes_table(cx)).on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let processes = this.chosen_processes();
                if e.keystroke.key == "delete" && !e.keystroke.modifiers.modified() && !processes.is_empty() {
                    cx.stop_propagation();
                    this.send(Act::End { processes }, window, cx);
                }
            })))
            .children(self.process_details_card(cx))
            .child(
                h_flex().flex_shrink_0().gap(space::SM)
                    .child(muted(tn!(count, "1 processo, processador {:.0}%, memória {:.0}%", "{count} processos, processador {:.0}%, memória {:.0}%", busy * 100., used * 100.), cx).flex_1())
                    .child(Button::new("toggle-details", t!("Detalhes")).kind(if self.show_details { ButtonKind::Primary } else { ButtonKind::Ghost }).on_click(press(cx, Act::ToggleDetails)))
                    .child(Button::new("show-file", t!("Mostrar arquivo")).kind(ButtonKind::Ghost).disabled(one.is_none()).on_click(press(cx, Act::ShowFile { pid: one.unwrap_or(0) })))
                    .child(Button::new("end", t!("Encerrar")).disabled(chosen.is_empty()).on_click(press(cx, Act::End { processes: chosen }))),
            )
            .into_any_element()
    }

    fn process_details_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_details {
            return None;
        }
        let target = self.chosen_processes().into_iter().next()?;
        let now = self.now.as_ref()?;
        let proc_info = now.processes.iter().find(|p| p.pid == target.pid && p.started == target.started)?;
        let prog_name = now
            .programs
            .get(&(target.pid, target.started))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| proc_info.name.clone());
        let parent_name = now
            .processes
            .iter()
            .find(|p| p.pid == proc_info.parent)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let parent_label = if parent_name.is_empty() {
            tf!("Pai: {}", proc_info.parent)
        } else {
            tf!("Pai: {parent_name} ({})", proc_info.parent)
        };
        let detail = self.process_detail.as_ref().filter(|d| d.pid == target.pid && d.started == target.started);
        let priority_labels = [
            t!("Baixa"),
            t!("Abaixo do normal"),
            t!("Normal"),
            t!("Acima do normal"),
            t!("Alta"),
        ];
        let priority_idx = detail
            .and_then(|d| d.priority)
            .and_then(|pr| Priority::ALL.iter().position(|p| *p == pr));
        let (pid, started) = (target.pid, target.started);
        let header = h_flex()
            .gap(space::MD)
            .flex_wrap()
            .child(typography::LABEL.apply(div()).child(format!("{prog_name} (PID {pid})")))
            .child(muted(parent_label, cx))
            .child(muted(tf!("Sessão: {}", proc_info.session), cx))
            .child(muted(tf!("Threads: {}", proc_info.threads), cx))
            .child(muted(tf!("Identificadores: {}", proc_info.handles), cx))
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap(space::SM)
                    .child(muted(t!("Prioridade"), cx))
                    .child(
                        Select::new("process-priority", t!("Prioridade"), priority_labels, priority_idx)
                            .disabled(detail.is_none() || pid <= 4)
                            .on_select(pick(cx, move |i: usize| Act::SetPriority { pid, started, priority: i })),
                    ),
            );
        let cmdline = detail.and_then(|d| d.command_line.as_deref()).unwrap_or("");
        let cmd_row = h_flex()
            .gap(space::SM)
            .child(muted(t!("Linha de comando"), cx).flex_shrink_0())
            .child(
                typography::CAPTION
                    .apply(div())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(if cmdline.is_empty() { t!("Indisponível").to_owned() } else { cmdline.to_owned() }),
            )
            .child(
                Button::new("copy-command-line", t!("Copiar"))
                    .kind(ButtonKind::Ghost)
                    .icon(IconName::Copy)
                    .disabled(cmdline.is_empty())
                    .on_click(press(cx, Act::CopyCommandLine)),
            );
        let modules_row = match detail {
            Some(d) if !d.modules.is_empty() => {
                let preview = d.modules.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
                muted(tf!("Módulos carregados ({}): {preview}", d.modules.len()), cx).truncate()
            }
            Some(_) => muted(t!("Módulos carregados: indisponível"), cx),
            None => muted(t!("Lendo detalhes..."), cx),
        };
        Some(
            card(cx)
                .flex_shrink_0()
                .p(space::MD)
                .gap(space::XS)
                .child(header)
                .child(cmd_row)
                .child(modules_row)
                .into_any_element(),
        )
    }

    fn processes_table(&self, cx: &mut Context<Self>) -> kit::Table {
        let columns = vec![
            Column::new(t!("Nome")), Column::new(t!("Processador")).width(px(116.)).end(), Column::new(t!("Memória")).width(px(104.)).end(),
            Column::new(t!("Leitura e escrita")).width(px(148.)).end(), Column::new(t!("Vídeo")).width(px(84.)).end(), Column::new("PID").width(px(84.)).end(),
        ];
        let lines: Vec<list::Line> = self.rows.iter().filter_map(|r| list::line(r, &self.groups, &self.open)).collect();
        let icons: Vec<Option<Arc<RenderImage>>> = lines.iter().map(|l| l.file.as_ref().and_then(|f| self.icons.get(f)).cloned().flatten()).collect();
        let me = cx.entity();
        let count = lines.len();
        kit::Table::new("processes", t!("Processos"), columns, count, move |row, column, _, cx| list::cell(&lines[row], icons[row].clone(), row, column, &me, cx))
            .sorted(self.sort.column, self.sort.down)
            .selected(self.chosen.as_ref().and_then(|c| self.rows.iter().position(|r| r == c)))
            .on_sort(pick(cx, Act::Sort))
            .on_select(pick(cx, Act::Select))
            .on_open(pick(cx, Act::Open))
    }

    fn found<'a, T>(&self, all: impl IntoIterator<Item = &'a T>, text: impl Fn(&T) -> String, cx: &gpui::App) -> Vec<&'a T> {
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.into_iter().filter(|i| wanted.split_whitespace().all(|w| apps::fold(&text(i)).contains(w))).collect()
    }

    fn startup_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.startup.show(IconName::Power, cx, |items| {
            let shown = self.found(items, |i| format!("{} {}", i.name, i.program), cx);
            let rows = shown.iter().map(|i| {
                let state = match (i.missing, i.on) { (true, _) => t!("Sem programa"), (_, true) => t!("Ligado"), _ => t!("Desligado") };
                vec![i.name.clone().into(), state.into(), if i.everyone { t!("Todos") } else { t!("Só você") }.into(), i.program.clone().into()]
            }).collect();
            table("items", t!("Início com o Windows"), &[(t!("Nome"), 220.), (t!("Estado"), 116.), (t!("Vale para"), 96.), (t!("Programa"), 0.)], rows, self.selected, pick(cx, Act::Select))
        });
        let all = self.startup.get().map(|a| self.found(a, |i| format!("{} {}", i.name, i.program), cx)).unwrap_or_default();
        let chosen = self.selected.and_then(|i| all.get(i).copied()).filter(|i| i.switches);
        let act = Act::Enable { id: chosen.map(startup_id).unwrap_or_default(), on: chosen.is_some_and(|i| !i.on) };
        column().p(px(0.)).child(v_flex().flex_1().min_h_0().child(list))
            .child(h_flex().flex_shrink_0().gap(space::SM)
                .child(muted(t!("Desligar não remove nada e vale só para você."), cx).flex_1())
                .child(Button::new("enable", if chosen.is_some_and(|i| !i.on) { t!("Ativar") } else { t!("Desativar") }).disabled(chosen.is_none()).on_click(press(cx, act))))
            .into_any_element()
    }

    fn services_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.found(&self.services, |s| format!("{} {}", s.title, s.name), cx);
        let rows = shown.iter().map(|s| {
            let state = match s.state { State::Running => t!("Ligado"), State::Stopped => t!("Parado"), State::Between => t!("Mudando") };
            vec![s.title.clone().into(), state.into(), if s.pid == 0 { "".into() } else { s.pid.to_string().into() }, s.name.clone().into()]
        }).collect();
        let list = table("services", t!("Serviços"), &[(t!("Nome"), 0.), (t!("Estado"), 96.), ("PID", 84.), (t!("Identificador"), 240.)], rows, self.selected, pick(cx, Act::Select));
        let chosen = self.selected.and_then(|i| shown.get(i).copied());
        let runs = chosen.is_some_and(|s| s.state == State::Running);
        let able = chosen.is_some_and(|s| s.state == State::Stopped || (runs && s.stops));
        let act = Act::Service { name: chosen.map(|s| s.name.clone()).unwrap_or_default(), run: !runs };
        let detail_card = chosen.map(|svc| {
            let detail = self.service_detail.as_ref().filter(|d| d.name.eq_ignore_ascii_case(&svc.name));
            let startup_labels = [
                t!("Automático"),
                t!("Automático (atraso)"),
                t!("Manual"),
                t!("Desativado"),
            ];
            let startup_idx = detail.and_then(|d| match d.startup {
                Startup::Automatic => Some(0),
                Startup::Delayed => Some(1),
                Startup::Manual => Some(2),
                Startup::Disabled => Some(3),
                Startup::Other => None,
            });
            let svc_name = svc.name.clone();
            let top = h_flex()
                .gap(space::MD)
                .flex_wrap()
                .child(typography::LABEL.apply(div()).child(svc.title.clone()))
                .child(muted(svc.name.clone(), cx))
                .child(div().flex_1())
                .child(
                    h_flex()
                        .gap(space::SM)
                        .child(muted(t!("Tipo de inicialização"), cx))
                        .child(
                            Select::new("service-startup", t!("Tipo de inicialização"), startup_labels, startup_idx)
                                .disabled(detail.is_none())
                                .on_select(pick(cx, move |i: usize| Act::ServiceStartup { name: svc_name.clone(), startup: i })),
                        ),
                );
            let mut lines: Vec<AnyElement> = vec![top.into_any_element()];
            if let Some(d) = detail {
                let deps = if d.dependencies.is_empty() {
                    t!("Nenhuma").to_owned()
                } else {
                    d.dependencies.join(", ")
                };
                lines.push(
                    h_flex()
                        .gap(space::LG)
                        .flex_wrap()
                        .child(muted(tf!("Conta: {}", if d.account.is_empty() { "-" } else { &d.account }), cx))
                        .child(muted(tf!("Dependências: {deps}"), cx))
                        .into_any_element(),
                );
                if !d.binary.is_empty() {
                    lines.push(muted(tf!("Executável: {}", d.binary), cx).truncate().into_any_element());
                }
                if !d.description.is_empty() {
                    lines.push(typography::CAPTION.apply(div()).truncate().child(d.description.clone()).into_any_element());
                }
            } else {
                lines.push(muted(t!("Lendo detalhes..."), cx).into_any_element());
            }
            card(cx).flex_shrink_0().p(space::MD).gap(space::XS).children(lines).into_any_element()
        });
        column().p(px(0.)).child(div().flex_1().min_h_0().child(list))
            .children(detail_card)
            .child(h_flex().flex_shrink_0().gap(space::SM)
                .child(muted(t!("O Windows pede a senha ou o sim do administrador a cada mudança."), cx).flex_1())
                .child(Button::new("service", if runs { t!("Parar") } else { t!("Iniciar") }).disabled(!able).on_click(press(cx, act))))
            .into_any_element()
    }
}

impl Render for Tasks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = PAGES.iter().fold(Tabs::new("pages", self.page), |tabs, &(_, name, icon)| tabs.tab_with(icon, lang::say(name))).on_select(pick(cx, Act::Page));
        let body = match PAGES[self.page].0 {
            "processes" => self.processes_page(cx),
            "performance" => self.performance_page(cx),
            "resources" => self.resources_page(cx),
            "startup" => self.startup_page(cx),
            _ => self.services_page(cx),
        };
        let search = (PAGES[self.page].0 != "performance").then(|| div().w(px(220.)).flex_shrink_0().child(search_field(&self.search, t!("Limpar"), cx)));
        column()
            .child(h_flex().flex_shrink_0().gap(space::MD).child(div().flex_1().min_w_0().child(tabs)).children(search))
            .child(div().flex_1().min_h_0().child(body))
    }
}

fn main() {
    suite::run::<Tasks>();
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<super::Tasks>().check)().unwrap();
    }
}
