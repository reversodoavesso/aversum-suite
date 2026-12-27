//! Every window at once, and groups of windows that show one at a time.
//!
//! Windows tells only which of its own desktops a window is on. These groups are ours: changing to another one hides the windows
//! of the first. That works on every version, and `restore` must give all of them back if the suite ends.

use std::collections::BTreeMap;

use suite::prelude::*;
use rf_win::tasklist::{self, Task};

acts! {
    List,
    Go { desktop: usize },
    Add,
    Remove { desktop: usize },
    Send { window: i64, desktop: usize },
}

/// Which window is in which group. It knows no Windows, and only says what to hide and what to show.
#[derive(Debug, PartialEq, Eq)]
pub struct Desktops {
    count: usize,
    current: usize,
    of: BTreeMap<i64, usize>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub hide: Vec<i64>,
    pub show: Vec<i64>,
}

impl Default for Desktops {
    fn default() -> Self {
        Self { count: 1, current: 0, of: BTreeMap::new() }
    }
}

impl Desktops {
    fn on(&self, desktop: usize) -> Vec<i64> {
        self.of.iter().filter(|(_, d)| **d == desktop).map(|(w, _)| *w).collect()
    }

    /// New windows belong where the user is. The hidden ones are not in `open`, so nothing is dropped here.
    pub fn see(&mut self, open: &[i64]) {
        for &window in open {
            self.of.entry(window).or_insert(self.current);
        }
    }

    pub fn closed(&mut self, window: i64) {
        self.of.remove(&window);
    }

    pub fn add(&mut self) -> usize {
        self.count += 1;
        self.count - 1
    }

    pub fn go(&mut self, desktop: usize) -> Change {
        if desktop >= self.count || desktop == self.current {
            return Change::default();
        }
        let change = Change { hide: self.on(self.current), show: self.on(desktop) };
        self.current = desktop;
        change
    }

    pub fn send(&mut self, window: i64, desktop: usize) -> Change {
        if desktop >= self.count {
            return Change::default();
        }
        let from = self.of.insert(window, desktop).unwrap_or(self.current);
        match (from == self.current, desktop == self.current) {
            (true, false) => Change { hide: vec![window], show: vec![] },
            (false, true) => Change { hide: vec![], show: vec![window] },
            _ => Change::default(),
        }
    }

    /// Its windows go to the one before it, or after it for the first. The last one stays.
    pub fn remove(&mut self, desktop: usize) -> Change {
        if self.count == 1 || desktop >= self.count {
            return Change::default();
        }
        let shown = self.on(self.current);
        for of in self.of.values_mut().filter(|d| **d > desktop || (**d == desktop && desktop > 0)) {
            *of -= 1;
        }
        if self.current > desktop || (self.current == desktop && desktop > 0) {
            self.current -= 1;
        }
        self.count -= 1;
        Change { hide: vec![], show: self.on(self.current).into_iter().filter(|w| !shown.contains(w)).collect() }
    }

    /// Everything that is hidden, for when the suite ends.
    pub fn restore(&self) -> Vec<i64> {
        self.of.iter().filter(|(_, d)| **d != self.current).map(|(w, _)| *w).collect()
    }
}

pub struct Overview {
    windows: Feed<Vec<Task>>,
    desktops: Desktops,
}

impl EventEmitter<Note> for Overview {}

impl Part for Overview {
    type Act = Act;
    const INFO: Info = Info::panel("overview", "Visão geral", IconName::LayoutGrid, Group::Windows, 720., 520.)
        .step("2.5 2.6", "The groups are here and tested. rf-win: tasklist (in use here), dc_thumb for live pictures, dock/winmove. Hiding needs the guard to restore")
        .commands(&[
            Command::read("list", "Lists the desktops and the windows on each"),
            Command::change("go", "Changes to a desktop, counted from 0").with(r#"{"desktop":1}"#),
            Command::change("add", "Makes a new desktop"),
            Command::change("remove", "Removes a desktop. Its windows go to the one before").with(r#"{"desktop":1}"#),
            Command::change("send", "Sends a window to a desktop").with(r#"{"window":65552,"desktop":1}"#),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, tasklist::tasks, |this, read, _| {
            this.desktops.see(&read.iter().map(|t| t.hwnd as i64).collect::<Vec<_>>());
            this.windows = Feed::Ready(read);
        });
        Self { windows: Feed::Loading, desktops: Desktops::default() }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::List => Ok((0..self.desktops.count).map(|d| serde_json::json!({ "desktop": d, "current": d == self.desktops.current, "windows": self.desktops.on(d) })).collect()),
            // Nothing carries the change out yet, so the groups stay as they are.
            _ => later(),
        }
    }
}

impl Render for Overview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = (0..self.desktops.count).map(|d| Button::new(("desktop", d), format!("Área {}", d + 1)).on_click(press(cx, Act::Go { desktop: d })));
        let list = self.windows.show(IconName::LayoutGrid, cx, |windows| {
            page(h_flex().flex_wrap().children(windows.iter().map(|t| {
                kit::card(cx).w(px(200.)).h(px(110.)).p(space::SM).child(div().truncate().child(t.title.clone()))
            })))
        });
        column().child(row().children(tabs).child(Button::new("add", "Nova área").icon(IconName::Plus).on_click(press(cx, Act::Add)))).child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Desktops {
        let mut d = Desktops::default();
        d.see(&[1, 2]);
        d.add();
        d
    }

    #[test]
    fn changing_hides_one_group_and_shows_the_other() {
        let mut d = two();
        assert_eq!(d.send(2, 1), Change { hide: vec![2], show: vec![] });
        assert_eq!(d.go(1), Change { hide: vec![1], show: vec![2] });
        d.see(&[3]);
        assert_eq!(d.go(0), Change { hide: vec![2, 3], show: vec![1] });
        assert_eq!(d.go(9), Change::default());
    }

    #[test]
    fn no_window_is_lost_with_its_desktop() {
        let mut d = two();
        d.send(2, 1);
        assert_eq!(d.restore(), [2]);
        assert_eq!(d.remove(1), Change { hide: vec![], show: vec![2] });
        assert!(d.restore().is_empty());
        assert_eq!(d.remove(0), Change::default());

        let mut d = two();
        d.send(2, 1);
        assert_eq!(d.remove(0).show, [2]);
        assert_eq!((d.current, d.on(0)), (0, vec![1, 2]));
    }
}
