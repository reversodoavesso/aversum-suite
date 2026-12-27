//! What is running, what it costs, what starts with Windows, and its services.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod list;
mod performance;

use gpui::{AnyElement, InteractiveElement, RenderImage};
use kit::{Column, Tabs};
use list::{Row, Sort, Group as Programs};
use rf_win::tasks::{
    processes::{self, Ended, Process},
    services::{self, Service, State},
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
    ListStartup,
    Enable { id: String, on: bool },
}

const PAGES: [(&str, &str, IconName); 4] = [
    ("processes", m!("Processos"), IconName::List),
    ("performance", m!("Desempenho"), IconName::Activity),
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
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = text_field(t!("Buscar"), window, cx);
        let _search = cx.observe(&search, |this: &mut Self, _, cx| {
            this.arrange(cx);
            this.selected = None;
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
            open: HashSet::new(), sort: Sort { column: 2, down: true }, chosen: None, selected: None, icons: HashMap::new(), loading: false, _search,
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
    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        match PAGES[self.page].0 {
            "startup" => self.read_startup(cx),
            "services" => job(cx, services::read, |this, all, _| this.services = all),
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
                if PAGES[self.page].0 == "startup" {
                    self.read_startup(cx);
                }
            }
            Act::Select(row) if self.page == 0 => self.chosen = self.rows.get(row).cloned(),
            Act::Select(row) => self.selected = Some(row),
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
            .child(
                h_flex().flex_shrink_0().gap(space::SM)
                    .child(muted(tn!(count, "1 processo, processador {:.0}%, memória {:.0}%", "{count} processos, processador {:.0}%, memória {:.0}%", busy * 100., used * 100.), cx).flex_1())
                    .child(Button::new("show-file", t!("Mostrar arquivo")).kind(ButtonKind::Ghost).disabled(one.is_none()).on_click(press(cx, Act::ShowFile { pid: one.unwrap_or(0) })))
                    .child(Button::new("end", t!("Encerrar")).disabled(chosen.is_empty()).on_click(press(cx, Act::End { processes: chosen }))),
            )
            .into_any_element()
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
        column().p(px(0.)).child(div().flex_1().min_h_0().child(list))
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
