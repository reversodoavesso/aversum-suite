//! The calendar and the things to do, told in plain words.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{collections::BTreeSet, ffi::OsString, path::{Path, PathBuf}, sync::Arc, time::{Duration, SystemTime}};

use apps::{plan::{self, Book, Entry, Followed, Item, Plan, Rule, Subtask, TaskFilter, TaskList, Unit, Whose}, words};
use gpui::{ExternalPaths, InteractiveElement, PathPromptOptions};
use kit::{Calendar, CalendarNames, Checkbox, Date, InputEvent, Palette, ScrollArea, Select, Split, empty_state, text_input, tokens::{radius, typography}};
use serde_json::json;
use system::{Need, offers};
use suite::prelude::*;

acts! {
    Day { year: i32, month: u8, day: u8 },
    Today,
    Show(usize),
    Side(f32),
    FilterAll,
    FilterImportant,
    FilterList { id: u32 },
    AddList,
    RemoveList { id: u32 },
    ToggleImportant { id: u32 },
    SetRepeat { id: u32, kind: usize },
    SetTaskList { id: u32, list: Option<u32> },
    ExpandTask { id: u32 },
    AddSubtask { task: u32 },
    ToggleSubtask { task: u32, sub: u32, on: bool },
    RemoveSubtask { task: u32, sub: u32 },
    List { year: i32, month: u8 },
    Add { text: String },
    Change { id: u32 },
    Keep,
    Leave,
    Done { id: u32, on: bool },
    Remove { id: u32 },
    Follow { address: String },
    Unfollow { id: u32 },
    Choose,
    Warn(usize),
}

const WARNS: [(&str, Option<u16>); 5] = [(m!("Na hora do evento"), Some(0)), (m!("10 minutos antes"), Some(10)), (m!("30 minutos antes"), Some(30)), (m!("1 hora antes"), Some(60)), (m!("Não avisar"), None)];
/// How far the list of what comes next goes.
const NEXT: i32 = 30;
const PAGES: [&str; 3] = [m!("Dia"), m!("Próximos 30 dias"), m!("A fazer")];

pub struct Planner {
    plan: Feed<Arc<Plan>>,
    today: Date,
    day: Date,
    page: usize,
    side: f32,
    task_filter: TaskFilter,
    expanded: Option<u32>,
    new: Entity<InputState>,
    new_list: Entity<InputState>,
    new_subtask: Entity<InputState>,
    address: Entity<InputState>,
    /// The item that the field is changing.
    changing: Option<u32>,
    following: bool,
    /// Of the files that `plan` was read from.
    stamp: Option<SystemTime>,
    /// Without the dock, nothing tells of an event.
    dock: bool,
}

impl EventEmitter<Note> for Planner {}

fn say(cx: &mut Context<Planner>, text: impl Into<String>) {
    cx.emit(Note::Refused(Refusal::Failed(text.into())));
}

impl Planner {
    fn load(&mut self, cx: &mut Context<Self>) {
        // The time first: a change made while they are read is seen the next time.
        job(cx, || (plan::stamp(), Plan::load().map(Arc::new)), |this, (stamp, read), _| {
            // One that could not be read is tried again.
            this.stamp = stamp.filter(|_| read.is_ok());
            this.plan = Feed::from(read);
        });
    }

    /// Reads again what another program, such as an agent's or a second copy of this one, wrote.
    fn check(&mut self, cx: &mut Context<Self>) {
        job(cx, || (plan::stamp(), apps::dock_runs()), |this, (stamp, dock), cx| {
            this.dock = dock;
            if stamp != this.stamp {
                this.load(cx);
            }
        });
    }

    /// Changes the file, and shows what it says then.
    fn write(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Book) + Send + 'static) {
        job(cx, move || Book::change(change).and_then(|_| Plan::load()), |this, done, cx| match done {
            Ok(plan) => this.plan = Feed::Ready(Arc::new(plan)),
            Err(e) => say(cx, tf!("O calendário não foi salvo: {e}")),
        });
    }

    /// `id`: the item that changes, when it is not a new one.
    fn add(&mut self, text: &str, id: Option<u32>, cx: &mut Context<Self>) -> Outcome {
        let told = words::read(text, plan::now());
        if told.title.is_empty() {
            return failed(t!("Diga também o que é, como em \"dentista amanhã às 15h\"."));
        }
        let default_list = match (id, told.minute, self.page, self.task_filter) {
            (None, None, 2, TaskFilter::List(lid)) => Some(lid),
            _ => None,
        };
        let default_important = id.is_none() && told.minute.is_none() && self.page == 2 && self.task_filter == TaskFilter::Important;
        if let Some(day) = told.day {
            self.day = day;
        }
        self.page = if told.day.is_none() { 2 } else if self.page == 2 { 0 } else { self.page };
        self.write(cx, move |b| {
            let new = Item {
                id: id.unwrap_or_else(|| b.free_id()),
                title: told.title,
                day: told.day,
                minute: told.minute,
                until: told.until,
                rule: told.rule,
                done: None,
                list: default_list,
                subtasks: Vec::new(),
                important: default_important,
            };
            match b.items.iter_mut().find(|i| i.id == new.id) {
                Some(old) => {
                    *old = Item {
                        done: old.done,
                        list: old.list,
                        subtasks: std::mem::take(&mut old.subtasks),
                        important: old.important,
                        ..new
                    }
                }
                None => b.items.push(new),
            }
        });
        done()
    }

    fn follow(&mut self, read: impl FnOnce() -> Result<(Option<String>, String, String), String> + Send + 'static, cx: &mut Context<Self>) {
        self.following = true;
        let work = move || -> Result<(String, Plan), String> {
            let (address, text, fallback) = read()?;
            let name = plan::follow(address.as_deref(), &text, &fallback).map_err(|e| e.to_string())?;
            Ok((name, Plan::load().map_err(|e| e.to_string())?))
        };
        job(cx, work, |this, done, cx| {
            this.following = false;
            match done {
                Ok((name, plan)) => {
                    this.plan = Feed::Ready(Arc::new(plan));
                    cx.emit(Note::Done(tf!("{name} está no calendário").into()));
                }
                Err(e) => say(cx, e),
            }
        });
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.follow(move || {
            let bytes = std::fs::read(&path).map_err(|e| tf!("O arquivo não abriu: {e}"))?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if apps::ics::read(&text).is_none() {
                return Err(t!("Este arquivo não é um calendário.").into());
            }
            Ok((None, text, path.file_stem().unwrap_or_default().to_string_lossy().into_owned()))
        }, cx);
    }

    fn item(&self, id: u32) -> Option<&Item> {
        self.plan.get()?.book.items.iter().find(|i| i.id == id)
    }
}

/// The month that begins on `first`, for programs: with the ids that `done`, `remove` and `unfollow` take, and what has no day.
fn listed(plan: &Plan, first: Date) -> serde_json::Value {
    let hour = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
    let row = |e: Entry| {
        let (id, done, calendar) = match e.whose {
            Whose::Mine(id, done) => (Some(id), done, None),
            Whose::Followed(id) => (None, None, Some(id)),
        };
        json!({ "id": id, "calendar": calendar, "day": e.day.to_string(), "from": e.minute.map(hour), "until": e.until.map(hour), "title": e.title, "done": done })
    };
    let undated = plan.book.items.iter().filter(|i| i.day.is_none())
        .map(|i| json!({ "id": i.id, "calendar": null, "day": null, "from": null, "until": null, "title": i.title, "done": i.done.is_some() }));
    plan.between(first, Date { day: first.month_length(), ..first }).into_iter().map(row).chain(undated).collect()
}

fn is_calendar(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ics"))
}

impl Part for Planner {
    type Act = Act;
    const INFO: Info = Info::app("planner", m!("Calendário"), IconName::CalendarDays, Group::Apps, 960., 680.)
        .step("1.10 and 4.14", "apps: plan, words and ics")
        .moves(&["day", "today", "show", "side", "change", "keep", "leave", "choose", "warn"])
        .own(&[
            "filter-all",
            "filter-important",
            "filter-list",
            "add-list",
            "remove-list",
            "toggle-important",
            "set-repeat",
            "set-task-list",
            "expand-task",
            "add-subtask",
            "toggle-subtask",
            "remove-subtask",
        ])
        .commands(&[
            Command::read("list", "Lists the events and tasks of a month").private().with(r#"{"year":2026,"month":12}"#),
            Command::change("add", "Adds an event or a task told in plain words").with(r#"{"text":"dentista amanhã às 15h"}"#),
            Command::change("done", "Marks a task as done, or not").with(r#"{"id":4,"on":true}"#),
            Command::destructive("remove", "Removes an event or a task", m!("O item será apagado do calendário.")).with(r#"{"id":4}"#),
            Command::reaches("follow", "Follows a calendar on the web", m!("O calendário deste endereço será baixado e acompanhado.")).with(r#"{"address":"https://exemplo.com/feriados.ics"}"#),
            Command::destructive("unfollow", "Stops following a calendar", m!("Os compromissos dele saem do calendário.")).with(r#"{"id":4}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new = text_field(t!("Dentista amanhã às 15h"), window, cx);
        let new_list = text_field(t!("Nova lista"), window, cx);
        let new_subtask = text_field(t!("Nova subtarefa"), window, cx);
        let address = text_field("https://… .ics", window, cx);
        cx.subscribe_in(&new, window, |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } if !field.read(cx).value().trim().is_empty() => this.send(Act::Keep, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        cx.subscribe_in(&new_list, window, |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } if !field.read(cx).value().trim().is_empty() => this.send(Act::AddList, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        cx.subscribe_in(&new_subtask, window, |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } if !field.read(cx).value().trim().is_empty() => {
                if let Some(task) = this.expanded {
                    this.send(Act::AddSubtask { task }, window, cx);
                }
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        cx.subscribe_in(&address, window, |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => {
                let address = field.read(cx).value().to_string();
                this.send(Act::Follow { address }, window, cx);
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        new.update(cx, |f, cx| f.focus(window, cx));
        let today = plan::now().0;
        let mut this = Self {
            plan: Feed::Loading,
            today,
            day: today,
            page: 0,
            side: 300.,
            task_filter: TaskFilter::All,
            expanded: None,
            new,
            new_list,
            new_subtask,
            address,
            changing: None,
            following: false,
            stamp: None,
            dock: true,
        };
        this.load(cx);
        this.check(cx);
        cx.observe_window_activation(window, |this, window, cx| if window.is_window_active() {
            this.check(cx);
        }).detach();
        // What the web says now comes a little later.
        job(cx, plan::refresh, |this, read, cx| if read {
            this.load(cx);
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(30)).await;
            // The day turns with the window open.
            let turned = this.update(cx, |this, cx| {
                this.check(cx);
                let today = plan::now().0;
                if today != this.today {
                    if this.day == this.today {
                        this.day = today;
                    }
                    this.today = today;
                    cx.notify();
                }
            });
            if turned.is_err() {
                return;
            }
        }).detach();
        this
    }

    /// The calendar to open, whole, since the window that hears of it may be in another folder.
    fn share(args: &[OsString]) -> Option<String> {
        let path = args.iter().map(Path::new).find(|p| is_calendar(p));
        Some(path.map(|p| std::path::absolute(p).unwrap_or_else(|_| p.into()).to_string_lossy().into_owned()).unwrap_or_default())
    }

    fn again(&mut self, told: String, _: &mut Window, cx: &mut Context<Self>) {
        if !told.is_empty() {
            self.open(told.into(), cx);
        }
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = args.into_iter().map(PathBuf::from).find(|p| is_calendar(p)) {
            self.open(path, cx);
        }
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.load(cx);
        job(cx, plan::refresh, |this, read, cx| if read {
            this.load(cx);
        });
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        let Some(plan) = self.plan.get() else { return failed(t!("O calendário ainda não foi lido.")) };
        let found = match act {
            Act::Remove { id } => plan.book.items.iter().find(|i| i.id == *id).map(|i| i.title.clone()),
            Act::Unfollow { id } => plan.book.followed.iter().find(|f| f.id == *id).map(|f| f.name.clone()),
            _ => return Ok(Vec::new()),
        };
        found.map(|name| vec![name]).ok_or_else(|| Refusal::Unknown("item with this id".into()))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Day { year, month, day } => {
                self.day = Date::new(year, month, day).ok_or(Refusal::Failed(t!("Este dia não existe.").into()))?;
                self.page = 0;
            }
            Act::Today => (self.day, self.page) = (self.today, 0),
            Act::Show(page) => self.page = page,
            Act::Side(width) => self.side = width,
            Act::FilterAll => {
                self.task_filter = TaskFilter::All;
                self.page = 2;
            }
            Act::FilterImportant => {
                self.task_filter = TaskFilter::Important;
                self.page = 2;
            }
            Act::FilterList { id } => {
                self.task_filter = TaskFilter::List(id);
                self.page = 2;
            }
            Act::AddList => {
                let name = self.new_list.read(cx).value().trim().to_owned();
                if name.is_empty() {
                    return done();
                }
                self.new_list.update(cx, |f, cx| f.set_value("", window, cx));
                self.write(cx, move |b| {
                    let id = b.free_id();
                    b.lists.push(TaskList { id, name });
                });
            }
            Act::RemoveList { id } => {
                if self.task_filter == TaskFilter::List(id) {
                    self.task_filter = TaskFilter::All;
                }
                self.write(cx, move |b| {
                    b.lists.retain(|l| l.id != id);
                    for item in &mut b.items {
                        if item.list == Some(id) {
                            item.list = None;
                        }
                    }
                });
            }
            Act::ToggleImportant { id } => {
                self.write(cx, move |b| if let Some(i) = b.items.iter_mut().find(|i| i.id == id) {
                    i.important = !i.important;
                });
            }
            Act::SetRepeat { id, kind } => {
                let today = self.today;
                self.write(cx, move |b| if let Some(i) = b.items.iter_mut().find(|i| i.id == id) {
                    i.rule = match kind {
                        1 => Some(Rule::every(Unit::Day)),
                        2 => Some(Rule::every(Unit::Week)),
                        3 => Some(Rule::every(Unit::Month)),
                        _ => None,
                    };
                    if i.rule.is_some() && i.day.is_none() {
                        i.day = Some(today);
                    }
                });
            }
            Act::SetTaskList { id, list } => {
                self.write(cx, move |b| if let Some(i) = b.items.iter_mut().find(|i| i.id == id) {
                    i.list = list;
                });
            }
            Act::ExpandTask { id } => {
                self.expanded = if self.expanded == Some(id) { None } else { Some(id) };
                self.new_subtask.update(cx, |f, cx| f.set_value("", window, cx));
            }
            Act::AddSubtask { task } => {
                let title = self.new_subtask.read(cx).value().trim().to_owned();
                if title.is_empty() {
                    return done();
                }
                self.new_subtask.update(cx, |f, cx| f.set_value("", window, cx));
                self.write(cx, move |b| {
                    let sub_id = b.free_id();
                    if let Some(i) = b.items.iter_mut().find(|i| i.id == task) {
                        i.subtasks.push(Subtask { id: sub_id, title, done: false });
                    }
                });
            }
            Act::ToggleSubtask { task, sub, on } => {
                self.write(cx, move |b| {
                    if let Some(s) = b.items.iter_mut().find(|i| i.id == task).and_then(|i| i.subtasks.iter_mut().find(|s| s.id == sub)) {
                        s.done = on;
                    }
                });
            }
            Act::RemoveSubtask { task, sub } => {
                self.write(cx, move |b| if let Some(i) = b.items.iter_mut().find(|i| i.id == task) {
                    i.subtasks.retain(|s| s.id != sub);
                });
            }
            Act::List { year, month } => {
                let first = Date::new(year, month, 1).ok_or(Refusal::Failed(t!("Este mês não existe.").into()))?;
                let Some(plan) = self.plan.get() else { return failed(t!("O calendário ainda não foi lido.")) };
                return Ok(listed(plan, first));
            }
            Act::Add { text } => return self.add(&text, None, cx),
            Act::Keep => {
                let text = self.new.read(cx).value().to_string();
                let out = self.add(&text, self.changing, cx);
                if out.is_ok() {
                    self.changing = None;
                    self.new.update(cx, |f, cx| f.set_value("", window, cx));
                }
                return out;
            }
            Act::Change { id } => {
                let Some(text) = self.item(id).map(words::say) else { return failed(t!("Este item não existe mais.")) };
                self.changing = Some(id);
                self.new.update(cx, |f, cx| {
                    f.set_value(text, window, cx);
                    f.focus(window, cx);
                });
            }
            Act::Leave => {
                self.changing = None;
                self.new.update(cx, |f, cx| f.set_value("", window, cx));
            }
            Act::Done { id, on } => {
                if self.item(id).is_none_or(|i| !i.is_task()) {
                    return failed(t!("Só dá para marcar o que é para fazer."));
                }
                // One that repeats is done up to the day that is seen.
                let (day, today) = (self.day, self.today);
                self.write(cx, move |b| if let Some(i) = b.items.iter_mut().find(|i| i.id == id) {
                    i.done = match (&i.rule, on) {
                        (Some(_), true) => Some(i.done.map_or(day, |d| d.max(day))),
                        (Some(_), false) => Some(day.add_days(-1)),
                        (None, on) => on.then_some(today),
                    };
                });
            }
            Act::Remove { id } => {
                if self.changing == Some(id) {
                    self.changing = None;
                }
                if self.expanded == Some(id) {
                    self.expanded = None;
                }
                self.write(cx, move |b| b.items.retain(|i| i.id != id));
            }
            Act::Follow { address } => {
                if self.following {
                    return failed(t!("Um calendário já está sendo lido."));
                }
                let address = address.trim().to_owned();
                self.address.update(cx, |f, cx| f.set_value("", window, cx));
                self.follow(move || {
                    let text = plan::fetch(&address)?;
                    let name = url::Url::parse(&address).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_else(|| t!("Calendário").into());
                    Ok((Some(address), text, name))
                }, cx);
            }
            Act::Unfollow { id } => job(cx, move || plan::unfollow(id).and_then(|()| Plan::load()), |this, done, cx| match done {
                Ok(plan) => this.plan = Feed::Ready(Arc::new(plan)),
                Err(e) => say(cx, tf!("O calendário não saiu: {e}")),
            }),
            Act::Choose => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = asked.await && let Some(path) = paths.into_iter().next() {
                        let _ = this.update(cx, |this, cx| this.open(path, cx));
                    }
                }).detach();
            }
            Act::Warn(which) => {
                let Some((_, warn)) = WARNS.get(which).copied() else { return done() };
                self.write(cx, move |b| b.warn = warn);
            }
        }
        done()
    }
}

impl Planner {
    fn whose(&self, plan: &Plan, whose: Whose) -> Option<String> {
        match whose {
            Whose::Followed(id) => plan.book.followed.iter().find(|f| f.id == id).map(|f| f.name.clone()),
            Whose::Mine(id, _) => plan.book.items.iter().find(|i| i.id == id).and_then(|i| i.rule.as_ref()).map(words::rule_text),
        }
    }

    fn entry(&self, plan: &Plan, i: usize, e: &Entry, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mine_item = match e.whose {
            Whose::Mine(id, _) => plan.book.items.iter().find(|item| item.id == id),
            Whose::Followed(_) => None,
        };
        let mut parts: Vec<String> = [e.minute.map(|m| words::time_text(m, e.until)), self.whose(plan, e.whose)].into_iter().flatten().collect();
        if let Some(item) = mine_item && !item.subtasks.is_empty() {
            let done_count = item.subtasks.iter().filter(|s| s.done).count();
            let total = item.subtasks.len();
            parts.push(tf!("{done_count}/{total} subtarefas"));
        }
        let about = parts.join(", ");
        // On the page of the day a mark is about that day.
        let task = match e.whose {
            Whose::Mine(id, Some(on)) => Some((id, on)),
            _ => None,
        };
        let mine = if let Whose::Mine(id, _) = e.whose { Some(id) } else { None };
        let important = mine_item.is_some_and(|item| item.important);
        self.line(("entry", i), e.title.clone(), about, task, mine, important, false, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&self, id: (&'static str, usize), title: String, about: String, task: Option<(u32, bool)>, mine: Option<u32>, important: bool, show_todo_actions: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::get(cx);
        let off = task.is_some_and(|t| t.1);
        h_flex().id(id).w_full().min_h(px(48.)).px(space::MD).gap(space::MD).rounded(radius::MEDIUM).hover(|s| s.bg(p.hover))
            .child(match task {
                Some((id, on)) => div().child(Checkbox::new(("done", id as usize), tf!("Feito: {title}"), on).bare().on_change(pick(cx, move |on| Act::Done { id, on }))),
                None => div().w(px(3.)).h(px(24.)).rounded(radius::PILL).bg(p.text_muted),
            })
            .child(v_flex().flex_1().min_w_0()
                .child(h_flex().gap(space::XS).items_center()
                    .when(important && !show_todo_actions, |d| d.child(kit::Icon::new(IconName::Star).size(kit::tokens::icon::SM).text_color(p.accent)))
                    .child(typography::BODY.apply(div()).min_w_0().truncate().when(off, |d| d.line_through().text_color(p.text_muted)).child(title)))
                .when(!about.is_empty(), |d| d.child(typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(about))))
            .when_some(mine, |d, id| d
                .when(show_todo_actions, |d| d
                    .child(IconButton::new(("star", id as usize), IconName::Star, if important { t!("Desmarcar importante") } else { t!("Marcar importante") }).selected(important).on_click(press(cx, Act::ToggleImportant { id })))
                    .child(IconButton::new(("expand", id as usize), IconName::ListTree, t!("Detalhes e subtarefas")).selected(self.expanded == Some(id)).on_click(press(cx, Act::ExpandTask { id }))))
                .child(IconButton::new(("change", id as usize), IconName::Pencil, t!("Alterar")).on_click(press(cx, Act::Change { id })))
                .child(IconButton::new(("remove", id as usize), IconName::Trash, t!("Apagar")).on_click(press(cx, Act::Remove { id }))))
    }

    fn task_details(&self, plan: &Plan, item: &Item, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = Palette::get(cx);
        let id = item.id;
        let repeat_idx = match item.rule.as_ref().map(|r| r.unit) {
            Some(Unit::Day) => 1,
            Some(Unit::Week) => 2,
            Some(Unit::Month) => 3,
            _ => 0,
        };
        let mut list_names = vec![t!("Sem lista").to_owned()];
        let mut list_ids: Vec<Option<u32>> = vec![None];
        for l in &plan.book.lists {
            list_names.push(l.name.clone());
            list_ids.push(Some(l.id));
        }
        let chosen_list = list_ids.iter().position(|x| *x == item.list).unwrap_or(0);
        let sub_text = self.new_subtask.read(cx).value().to_string();

        let subtasks = v_flex().gap(space::XS).children(item.subtasks.iter().map(|s| {
            let sub_id = s.id;
            let done = s.done;
            let title = s.title.clone();
            h_flex().gap(space::SM).items_center()
                .child(Checkbox::new(("sub-done", sub_id as usize), tf!("Feito: {title}"), done).bare().on_change(pick(cx, move |on| Act::ToggleSubtask { task: id, sub: sub_id, on })))
                .child(typography::BODY.apply(div()).flex_1().min_w_0().truncate().when(done, |d| d.line_through().text_color(p.text_muted)).child(title))
                .child(IconButton::new(("sub-rm", sub_id as usize), IconName::X, t!("Remover subtarefa")).on_click(press(cx, Act::RemoveSubtask { task: id, sub: sub_id })))
        }).collect::<Vec<_>>());

        div().pl(px(36.)).pr(space::MD).pb(space::SM).child(
            v_flex().p(space::MD).gap(space::SM).rounded(radius::MEDIUM).bg(p.pane).border_1().border_color(p.border)
                .child(h_flex().gap(space::MD).items_center().justify_between()
                    .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Repetir")))
                    .child(Segmented::new(format!("repeat-{id}"), [t!("Nunca"), t!("Diária"), t!("Semanal"), t!("Mensal")], repeat_idx)
                        .on_select(pick(cx, move |kind| Act::SetRepeat { id, kind }))))
                .when(!plan.book.lists.is_empty(), |d| d.child(
                    h_flex().gap(space::MD).items_center().justify_between()
                        .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Lista")))
                        .child(div().w(px(200.)).child(Select::new(format!("task-list-{id}"), t!("Lista"), list_names, Some(chosen_list))
                            .on_select(pick(cx, move |i: usize| Act::SetTaskList { id, list: list_ids.get(i).copied().flatten() }))))))
                .when(!item.subtasks.is_empty(), |d| d.child(subtasks))
                .child(h_flex().gap(space::SM)
                    .child(div().flex_1().min_w_0().child(text_input(&self.new_subtask, cx)))
                    .child(Button::new(("add-sub", id as usize), t!("Adicionar")).disabled(sub_text.trim().is_empty()).on_click(press(cx, Act::AddSubtask { task: id }))))
        ).into_any_element()
    }

    fn task_about(&self, plan: &Plan, i: &Item) -> String {
        let mut parts = Vec::new();
        if let Some(d) = i.day {
            if d < self.today && !i.is_done_on(self.today) {
                parts.push(tf!("era para {}", words::day_text(d, self.today)));
            } else {
                parts.push(words::day_text(d, self.today));
            }
        }
        if let Some(rule) = &i.rule {
            parts.push(words::rule_text(rule));
        }
        if let Some(lid) = i.list && self.task_filter != TaskFilter::List(lid) && let Some(list) = plan.book.lists.iter().find(|l| l.id == lid) {
            parts.push(list.name.clone());
        }
        if !i.subtasks.is_empty() {
            let done_count = i.subtasks.iter().filter(|s| s.done).count();
            let total = i.subtasks.len();
            parts.push(tf!("{done_count}/{total} subtarefas"));
        }
        parts.join(", ")
    }

    fn page(&self, plan: &Plan, cx: &mut Context<Self>) -> gpui::AnyElement {
        let body = match self.page {
            0 => {
                let all = plan.between(self.day, self.day);
                if all.is_empty() {
                    return empty_state(IconName::CalendarDays, t!("Nada neste dia"), t!("Escreva acima o que é e quando."), cx).into_any_element();
                }
                v_flex().gap(space::XS).children(all.iter().enumerate().map(|(i, e)| self.entry(plan, i, e, cx)).collect::<Vec<_>>())
            }
            1 => {
                let all = plan.between(self.today, self.today.add_days(NEXT));
                if all.is_empty() {
                    return empty_state(IconName::CalendarDays, t!("Nada nos próximos dias"), t!("Escreva acima o que é e quando."), cx).into_any_element();
                }
                let days: BTreeSet<Date> = all.iter().map(|e| e.day).collect();
                v_flex().gap(space::MD).children(days.into_iter().map(|day| {
                    let of: Vec<_> = all.iter().enumerate().filter(|(_, e)| e.day == day).map(|(i, e)| {
                        // Here a mark would not say which day it is for.
                        let e = if self.item(match e.whose { Whose::Mine(id, _) => id, _ => 0 }).is_some_and(|i| i.rule.is_some()) {
                            Entry { whose: match e.whose { Whose::Mine(id, _) => Whose::Mine(id, None), w => w }, ..e.clone() }
                        } else {
                            e.clone()
                        };
                        self.entry(plan, i, &e, cx)
                    }).collect();
                    v_flex().child(section_label(words::day_text(day, self.today), cx)).children(of)
                }).collect::<Vec<_>>())
            }
            _ => {
                let all = plan.tasks_for(self.today, self.task_filter);
                if all.is_empty() {
                    return empty_state(IconName::ListChecks, t!("Nada por fazer"), t!("Uma tarefa sem dia fica aqui até ser feita."), cx).into_any_element();
                }
                let mut rows = Vec::new();
                for i in all {
                    let about = self.task_about(plan, i);
                    let done = i.is_done_on(self.today);
                    rows.push(self.line(("task", i.id as usize), i.title.clone(), about, Some((i.id, done)), Some(i.id), i.important, true, cx).into_any_element());
                    if self.expanded == Some(i.id) {
                        rows.push(self.task_details(plan, i, cx));
                    }
                }
                v_flex().gap(space::XS).children(rows)
            }
        };
        ScrollArea::new("page", body).into_any_element()
    }

    fn lists(&self, plan: &Plan, cx: &mut Context<Self>) -> gpui::Div {
        let p = Palette::get(cx);
        let list_name = self.new_list.read(cx).value().to_string();
        let count_badge = |n: usize| typography::CAPTION.apply(div()).text_color(p.text_muted).child(n.to_string());
        let all_count = plan.open_task_count(self.today, TaskFilter::All);
        let imp_count = plan.open_task_count(self.today, TaskFilter::Important);
        let custom = plan.book.lists.iter().map(|l| {
            let id = l.id;
            let n = plan.open_task_count(self.today, TaskFilter::List(id));
            ListRow::new(("list", id as usize), l.name.clone())
                .icon(IconName::List)
                .selected(self.page == 2 && self.task_filter == TaskFilter::List(id))
                .trailing(h_flex().gap(space::XS).items_center()
                    .child(count_badge(n))
                    .child(IconButton::new(("rm-list", id as usize), IconName::X, t!("Apagar lista")).on_click(press(cx, Act::RemoveList { id }))))
                .on_click(press(cx, Act::FilterList { id }))
        }).collect::<Vec<_>>();
        v_flex().gap(space::XS)
            .child(section_label(t!("Listas"), cx))
            .child(ListRow::new("filter-all", t!("Todas as tarefas"))
                .icon(IconName::ListChecks)
                .selected(self.page == 2 && self.task_filter == TaskFilter::All)
                .trailing(count_badge(all_count))
                .on_click(press(cx, Act::FilterAll)))
            .child(ListRow::new("filter-important", t!("Importantes"))
                .icon(IconName::Star)
                .selected(self.page == 2 && self.task_filter == TaskFilter::Important)
                .trailing(count_badge(imp_count))
                .on_click(press(cx, Act::FilterImportant)))
            .children(custom)
            .child(h_flex().gap(space::XS).pt(space::XS)
                .child(div().flex_1().min_w_0().child(text_input(&self.new_list, cx)))
                .child(IconButton::new("add-list", IconName::Plus, t!("Criar lista")).disabled(list_name.trim().is_empty()).on_click(press(cx, Act::AddList))))
    }

    fn calendars(&self, plan: &Plan, cx: &mut Context<Self>) -> gpui::Div {
        let address = self.address.read(cx).value().to_string();
        let warn = WARNS.iter().position(|w| w.1 == plan.book.warn).unwrap_or(1);
        let row = |f: &Followed, cx: &mut Context<Self>| {
            let id = f.id;
            ListRow::new(("calendar", id as usize), f.name.clone()).icon(IconName::CalendarDays)
                .trailing(IconButton::new(("unfollow", id as usize), IconName::X, t!("Deixar de seguir")).on_click(press(cx, Act::Unfollow { id })))
        };
        v_flex().gap(space::SM)
            // It is the dock that reminds.
            .when(offers(Need::Dock), |d| d
                .child(section_label(t!("Aviso dos compromissos"), cx))
                .child(Select::new("warn", t!("Aviso dos compromissos"), WARNS.map(|w| lang::say(w.0)), Some(warn)).on_select(pick(cx, Act::Warn))))
            .when(offers(Need::Dock) && !self.dock && plan.book.warn.is_some(), |d| d.child(muted(t!("O dock está fechado. Os avisos só chegam com ele aberto."), cx)))
            .child(section_label(t!("Calendários que você segue"), cx))
            .children(plan.book.followed.iter().map(|f| row(f, cx)).collect::<Vec<_>>())
            .child(text_input(&self.address, cx))
            .child(h_flex().gap(space::SM)
                .child(Button::new("follow", if self.following { t!("Lendo") } else { t!("Seguir endereço") }).disabled(self.following || address.trim().is_empty()).on_click(press(cx, Act::Follow { address })))
                .child(Button::new("choose", t!("Abrir arquivo")).kind(ButtonKind::Ghost).disabled(self.following).on_click(press(cx, Act::Choose))))
    }
}

impl Render for Planner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plan = self.plan.get().cloned();
        let marks = plan.as_ref().map(|p| p.marks(self.day)).unwrap_or_default();
        let month = Calendar::new("month", self.day, CalendarNames::user()).today(self.today).marked(move |d| marks.contains(&d))
            .on_select(pick(cx, |d: Date| Act::Day { year: d.year, month: d.month, day: d.day }));
        let side = column().child(ScrollArea::new("side", v_flex().gap(space::MD).child(month)
            .child(Button::new("today", t!("Hoje")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Today)))
            .children(plan.as_ref().map(|p| self.lists(p, cx)))
            .children(plan.as_ref().map(|p| self.calendars(p, cx)))));

        let text = self.new.read(cx).value();
        let told = words::read(&text, plan::now());
        let empty = text.trim().is_empty();
        // What was understood is seen before it is kept.
        let read = if empty {
            t!("Com hora é um compromisso. Sem hora é uma tarefa.").to_owned()
        } else {
            let when = words::when(&told, self.today);
            match (told.title.is_empty(), when.is_empty()) {
                (true, _) => tf!("{when}: falta dizer o que é"),
                (_, true) => tf!("Tarefa sem dia: {}", told.title),
                _ => format!("{}: {when}", told.title),
            }
        };
        let list = match &plan {
            Some(plan) => self.page(plan, cx),
            None => self.plan.show(IconName::CalendarDays, cx, |_| div()),
        };
        let heading = words::day_text(self.day, self.today);
        let page_title = match self.page {
            0 => capital(&heading),
            2 => match self.task_filter {
                TaskFilter::All => lang::say(PAGES[2]).to_owned(),
                TaskFilter::Important => t!("Importantes").to_owned(),
                TaskFilter::List(id) => plan
                    .as_ref()
                    .and_then(|p| p.book.lists.iter().find(|l| l.id == id))
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| lang::say(PAGES[2]).to_owned()),
            },
            _ => lang::say(PAGES[self.page]).to_owned(),
        };
        let main = column()
            .child(v_flex().gap(space::XS)
                .child(row().child(div().flex_1().child(text_input(&self.new, cx)))
                    .when(self.changing.is_some(), |d| d.child(Button::new("leave", t!("Cancelar")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Leave))))
                    .child(Button::new("add", if self.changing.is_some() { t!("Salvar") } else { t!("Adicionar") }).kind(ButtonKind::Primary).disabled(empty || told.title.is_empty()).on_click(press(cx, Act::Keep))))
                .child(muted(read, cx)))
            .child(row().child(typography::TITLE.apply(div()).flex_1().child(page_title))
                .child(Segmented::new("show", PAGES.map(lang::say), self.page).on_select(pick(cx, Act::Show))))
            .child(v_flex().flex_1().min_h_0().child(list));
        div().id("planner").size_full()
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| if let Some(path) = files.paths().iter().find(|p| is_calendar(p)) {
                this.open(path.clone(), cx);
            }))
            .child(Split::new("split", t!("Largura do calendário"), px(self.side), side, main).range(px(290.), px(420.)).on_resize(pick(cx, |w: gpui::Pixels| Act::Side(f32::from(w)))))
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

fn main() {
    suite::run::<Planner>();
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<super::Planner>().check)().unwrap();
    }

    #[test]
    fn a_list_tells_the_ids() {
        use super::*;
        let item = |id, day: Option<Date>, minute| Item { id, title: format!("i{id}"), day, minute, until: None, rule: None, done: None, list: None, subtasks: Vec::new(), important: false };
        let mut plan = Plan::default();
        plan.book.items = vec![item(3, Date::new(2026, 12, 26), Some(905)), item(4, None, None), item(5, Date::new(2027, 1, 1), None)];
        let all = listed(&plan, Date::new(2026, 12, 1).unwrap());
        assert_eq!(all.as_array().unwrap().iter().map(|e| e["id"].clone()).collect::<Vec<_>>(), [3, 4]);
        assert_eq!((&all[0]["day"], &all[0]["from"], &all[0]["done"], &all[1]["done"]), (&json!("2026-12-26"), &json!("15:05"), &json!(null), &json!(false)));
    }
}
