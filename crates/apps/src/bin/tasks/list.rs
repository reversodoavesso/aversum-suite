//! The processes as programs: those of one file together, with what they cost in all.

use super::{Program, Tasks};
use gpui::{AnyElement, App, Entity, IntoElement, ParentElement, RenderImage, Styled, div, img, px};
use kit::{FluentBuilder as _, Icon, IconButton, IconName, Palette, h_flex, tokens::{icon, space, typography}};
use rf_win::tasks::{
    processes::{Pace, Process},
    services::{Service, State},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};
use suite::{Part, common::size_text};

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct Cost {
    /// 0 to 1.
    pub processor: f32,
    pub memory: u64,
    /// Bytes a second.
    pub moved: f64,
    /// 0 to 1.
    pub graphics: f32,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Member {
    pub pid: u32,
    pub started: i64,
    /// What it is among the others: the services it runs, or its file.
    pub about: String,
    pub cost: Cost,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub file: Option<PathBuf>,
    /// The costliest in memory first.
    pub members: Vec<Member>,
    pub cost: Cost,
}

/// A row: a program, or one of its processes when it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Group(String),
    Member(String, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub down: bool,
}

pub fn groups(
    processes: &[Process], paces: &HashMap<u32, Pace>, programs: &HashMap<(u32, i64), Program>, graphics: &HashMap<u32, f32>, services: &[Service],
) -> Vec<Group> {
    let mut runs: HashMap<u32, Vec<&str>> = HashMap::new();
    for s in services.iter().filter(|s| s.state == State::Running) {
        runs.entry(s.pid).or_default().push(&s.title);
    }
    let mut all: HashMap<String, Group> = HashMap::new();
    for p in processes {
        let program = programs.get(&(p.pid, p.started)).cloned().unwrap_or_else(|| Program { file: None, name: p.name.clone() });
        let key = program.file.as_ref().map_or_else(|| p.name.to_lowercase(), |f| f.to_string_lossy().to_lowercase());
        let pace = paces.get(&p.pid).copied().unwrap_or_default();
        let cost = Cost { processor: pace.processor, memory: p.memory, moved: pace.moved, graphics: graphics.get(&p.pid).copied().unwrap_or(0.) };
        let about = runs.get(&p.pid).map_or_else(|| p.name.clone(), |s| s.join(", "));
        let group = all.entry(key.clone()).or_insert_with(|| Group { key, name: program.name, file: program.file, members: Vec::new(), cost: Cost::default() });
        group.cost = Cost {
            processor: group.cost.processor + cost.processor, memory: group.cost.memory + cost.memory, moved: group.cost.moved + cost.moved,
            graphics: (group.cost.graphics + cost.graphics).min(1.),
        };
        group.members.push(Member { pid: p.pid, started: p.started, about, cost });
    }
    let mut all: Vec<Group> = all.into_values().collect();
    for g in &mut all {
        g.members.sort_by_key(|m| (std::cmp::Reverse(m.cost.memory), m.pid));
    }
    all
}

/// By its name, a file, a number or a service. `wanted` is folded.
pub fn holds(g: &Group, wanted: &str) -> bool {
    if wanted.is_empty() {
        return true;
    }
    let name = apps::fold(&g.name);
    wanted.split_whitespace().all(|w| name.contains(w) || g.key.contains(w) || g.members.iter().any(|m| apps::fold(&m.about).contains(w) || m.pid.to_string() == w))
}

/// Equal ones by name, so that they do not change places at every reading.
pub fn order(all: &mut [Group], sort: Sort) {
    all.sort_by(|a, b| {
        let by = match sort.column {
            1 => a.cost.processor.total_cmp(&b.cost.processor),
            2 => a.cost.memory.cmp(&b.cost.memory),
            3 => a.cost.moved.total_cmp(&b.cost.moved),
            4 => a.cost.graphics.total_cmp(&b.cost.graphics),
            5 => a.members.first().map(|m| m.pid).cmp(&b.members.first().map(|m| m.pid)),
            _ => apps::fold(&a.name).cmp(&apps::fold(&b.name)),
        };
        if sort.down { by.reverse() } else { by }.then_with(|| (apps::fold(&a.name), &a.key).cmp(&(apps::fold(&b.name), &b.key)))
    });
}

pub fn rows(all: &[Group], open: &HashSet<String>) -> Vec<Row> {
    all.iter().flat_map(|g| {
        let inside = (g.members.len() > 1 && open.contains(&g.key)).then(|| g.members.iter().map(|m| Row::Member(g.key.clone(), m.pid)));
        std::iter::once(Row::Group(g.key.clone())).chain(inside.into_iter().flatten())
    }).collect()
}

/// What a row shows.
pub struct Line {
    name: String,
    pub file: Option<PathBuf>,
    /// Whether it opens, and is open.
    opens: Option<bool>,
    inside: bool,
    cost: Cost,
    pid: Option<u32>,
}

pub fn line(row: &Row, all: &[Group], open: &HashSet<String>) -> Option<Line> {
    let (Row::Group(key) | Row::Member(key, _)) = row;
    let g = all.iter().find(|g| g.key == *key)?;
    Some(match row {
        Row::Group(_) => {
            let many = g.members.len() > 1;
            Line {
                name: if many { format!("{} ({})", g.name, g.members.len()) } else { g.name.clone() },
                file: g.file.clone(), opens: many.then(|| open.contains(key)), inside: false, cost: g.cost, pid: (!many).then(|| g.members[0].pid),
            }
        }
        Row::Member(_, pid) => {
            let m = g.members.iter().find(|m| m.pid == *pid)?;
            Line { name: m.about.clone(), file: None, opens: None, inside: true, cost: m.cost, pid: Some(m.pid) }
        }
    })
}

/// A share, with nothing for what rounds to nothing: a column of zeros hides the few that matter.
fn share(v: f32) -> String {
    if v < 0.0005 { String::new() } else { suite::common::decimals(&format!("{:.1}%", v * 100.)) }
}

pub fn cell(line: &Line, picture: Option<Arc<RenderImage>>, row: usize, column: usize, me: &Entity<Tasks>, cx: &mut App) -> AnyElement {
    let text = match column {
        0 => {
            let p = Palette::get(cx);
            let turn = line.opens.map(|open| {
                let me = me.clone();
                IconButton::new(("turn", row), if open { IconName::ChevronDown } else { IconName::ChevronRight }, if open { t!("Fechar") } else { t!("Abrir") }).on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    me.update(cx, |this, cx| this.send(super::Act::Open(row), window, cx));
                })
            });
            let picture = match picture {
                Some(i) => img(i).size(px(super::ICON)).into_any_element(),
                None => Icon::new(IconName::AppWindow).size(icon::LG).text_color(p.text_faint).into_any_element(),
            };
            return h_flex().gap(space::SM)
                .child(div().w(px(28.)).flex_shrink_0().children(turn))
                .when(!line.inside, |d| d.child(h_flex().w(px(super::ICON)).justify_center().flex_shrink_0().child(picture)))
                .child(typography::BODY.apply(div()).min_w_0().truncate().when(line.inside, |d| d.pl(space::LG).text_color(p.text_muted)).child(line.name.clone()))
                .into_any_element();
        }
        1 => share(line.cost.processor),
        2 => size_text(line.cost.memory),
        3 if line.cost.moved >= 1024. => format!("{}/s", size_text(line.cost.moved as u64)),
        4 => share(line.cost.graphics),
        5 => line.pid.map(|p| p.to_string()).unwrap_or_default(),
        _ => String::new(),
    };
    div().child(text).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, name: &str, memory: u64) -> Process {
        Process { pid, parent: 0, started: i64::from(pid), name: name.into(), busy: 0, memory, moved: 0, threads: 1, handles: 1, session: 1 }
    }

    fn sample() -> Vec<Group> {
        let all = [process(1, "web.exe", 10), process(2, "web.exe", 30), process(3, "notes.exe", 20), process(4, "host.exe", 5)];
        let programs = HashMap::from([
            ((1, 1), Program { file: Some("C:\\Web.exe".into()), name: "Navegador".into() }), ((2, 2), Program { file: Some("C:\\web.exe".into()), name: "Navegador".into() }),
        ]);
        let services = [Service { name: "spool".into(), title: "Impressão".into(), state: State::Running, pid: 4, stops: true }];
        groups(&all, &HashMap::from([(1, Pace { processor: 0.2, moved: 0. })]), &programs, &HashMap::new(), &services)
    }

    #[test]
    fn processes_of_one_file_are_one_program() {
        let mut g = sample();
        order(&mut g, Sort { column: 2, down: true });
        assert_eq!(g.iter().map(|g| (g.name.as_str(), g.cost.memory, g.members.len())).collect::<Vec<_>>(), [("Navegador", 40, 2), ("notes.exe", 20, 1), ("host.exe", 5, 1)]);
        assert_eq!(g[0].members.iter().map(|m| m.pid).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(rows(&g, &HashSet::new()).len(), 3);
        // A program of one process has nothing to open.
        assert_eq!(rows(&g, &g.iter().map(|g| g.key.clone()).collect()).len(), 5);
    }

    #[test]
    fn a_program_is_found_by_its_service_and_its_number() {
        let g = sample();
        let found = |w: &str| g.iter().filter(|g| holds(g, w)).map(|g| g.name.as_str()).collect::<Vec<_>>();
        assert_eq!(found("impressao"), ["host.exe"]);
        assert_eq!(found("2"), ["Navegador"]);
        assert!(found("nada").is_empty());
    }

    #[test]
    fn what_rounds_to_nothing_is_not_shown() {
        assert_eq!([0., 0.0004, 0.0123, 1.].map(share), ["", "", "1,2%", "100,0%"]);
    }
}
