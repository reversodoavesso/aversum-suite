//! What a right click on an app offers.

use crate::{Kind, bar::{Bar, TheBar}, close_panel, close_when_left, show_taskbar, taskbar_shown, toggle_panel};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, div, px,
};
use kit::{IconName, ListRow, Palette, ScrollArea, divider, section_label, tokens::space, v_flex};
use rf_win::{
    dock::{
        model::{ClickAction, DockApp},
        winops,
    },
    jumplists::{self, AppKey, JumpItem, JumpList, JumpTarget},
};

const WIDTH: f32 = 280.;
const ROW: f32 = 32.;
const WINDOWS: usize = 6;
const JUMP_LIMIT: usize = 6;

pub struct Menu {
    bar: Entity<Bar>,
    app: DockApp,
    windows: Vec<(isize, String)>,
    jumps: Option<JumpList>,
    pinned: bool,
    focus: FocusHandle,
}

/// Flattens a jump list into labelled sections suitable for rendering in a menu.
pub fn jump_sections(list: &JumpList) -> Vec<(String, Vec<JumpItem>)> {
    let mut out = Vec::new();
    let keep = |items: &[JumpItem]| -> Vec<JumpItem> {
        items.iter().filter(|i| !matches!(i.target, JumpTarget::Separator)).cloned().collect()
    };
    let pinned = keep(&list.pinned);
    if !pinned.is_empty() {
        out.push((t!("Fixados").to_string(), pinned));
    }
    for cat in &list.custom {
        let items = keep(&cat.items);
        if !items.is_empty() {
            out.push((cat.name.clone(), items));
        }
    }
    let auto = keep(list.automatic());
    if !auto.is_empty() {
        let title = if matches!(list.which, jumplists::Which::Frequent) {
            t!("Frequentes")
        } else {
            t!("Recentes")
        };
        out.push((title.to_string(), auto));
    }
    let tasks = keep(&list.tasks);
    if !tasks.is_empty() {
        out.push((t!("Tarefas").to_string(), tasks));
    }
    out
}

fn jump_icon(item: &JumpItem) -> IconName {
    match &item.target {
        JumpTarget::File(_) => IconName::FileText,
        JumpTarget::Link { .. } => IconName::Play,
        JumpTarget::Separator => IconName::Minus,
    }
}

pub fn open(bar: Entity<Bar>, app: DockApp, x: f32, cx: &mut App) {
    let windows: Vec<_> =
        app.windows.iter().take(WINDOWS).map(|&w| (w, winops::window_title(w))).filter(|(_, t)| !t.is_empty()).collect();
    let pinned = bar.read(cx).is_pinned(&app);
    let rows = windows.len() + usize::from(app.launch.is_some()) * 2 + usize::from(app.running());
    let lines = usize::from(!windows.is_empty()) + usize::from(app.running());
    let height = (28. + rows as f32 * ROW + lines as f32 * 9. + 14.).min(540.);
    let key = AppKey::from_dock_app(&app);
    toggle_panel(Kind::Menu, x, WIDTH, height, cx, |window, cx| {
        cx.new(|cx| {
            close_when_left(window, cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            if !key.is_empty() {
                let load = cx.background_spawn(async move { jumplists::read(&key, JUMP_LIMIT) });
                cx.spawn(async move |this, cx| {
                    let list = load.await;
                    if !list.is_empty() {
                        let _ = this.update(cx, |this: &mut Menu, cx| {
                            this.jumps = Some(list);
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            Menu { bar, app, windows, jumps: None, pinned, focus }
        })
    });
}

/// A list of things to do, with nothing else in it.
pub struct Choices {
    title: SharedString,
    rows: Box<dyn Fn(&App) -> Vec<gpui::AnyElement>>,
    focus: FocusHandle,
}

fn choices(kind: Kind, title: impl Into<SharedString>, x: f32, count: usize, rows: impl Fn(&App) -> Vec<gpui::AnyElement> + 'static, cx: &mut App) {
    let title = title.into();
    let height = 28. + count as f32 * ROW + 14.;
    toggle_panel(kind, x, WIDTH, height, cx, |window, cx| {
        cx.new(|cx| {
            close_when_left(window, cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            Choices { title, rows: Box::new(rows), focus }
        })
    });
}

/// The apps that found no place on the bar.
pub fn open_rest(bar: Entity<Bar>, x: f32, cx: &mut App) {
    let rest = bar.read(cx).rest(cx);
    choices(Kind::More, t!("Mais apps"), x, rest.len(), move |cx| {
        rest.iter().map(|app| {
            let picture = bar.read(cx).picture(app, 20.)();
            let app = app.clone();
            ListRow::new(SharedString::from(format!("rest-{}", app.key)), app.name.clone()).leading(div().size(px(20.)).child(picture))
                .selected(app.active).on_click(move |_, _, cx| Bar::press(&app, cx)).into_any_element()
        }).collect()
    }, cx);
}

/// What a right click beside the apps offers.
pub fn open_dock(x: f32, cx: &mut App) {
    let taskbar = taskbar_shown(cx);
    let ours = crate::our_settings().is_some();
    let Some(bar) = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade()) else { return };
    choices(Kind::Menu, t!("Dock"), x, 7 + usize::from(ours) + usize::from(taskbar.is_some()), move |cx| {
        // What the dock does in the place of Windows, each with its mark.
        let turn = |id: &'static str, label: &'static str, icon, which: fn(&mut apps::Settings) -> &mut bool| {
            let on = *which(&mut bar.read(cx).settings.clone());
            let bar = bar.clone();
            ListRow::new(id, label).icon(icon).checked(on).on_click(move |_, _, cx| {
                close_panel(cx);
                bar.update(cx, |bar, cx| bar.choose(move |s| *which(s) = !on, cx));
            }).into_any_element()
        };
        let run = |id: &'static str, label: &'static str, icon, does: fn(&mut App)| {
            ListRow::new(id, label).icon(icon).on_click(move |_, _, cx| {
                close_panel(cx);
                does(cx);
            }).into_any_element()
        };
        let mut rows = vec![
            run("task-manager", t!("Gerenciador de Tarefas"), IconName::Activity, crate::open_tasks),
            run("settings", t!("Ajustes do PC"), IconName::Settings, |cx| crate::open_settings("display", cx)),
            turn("keys", t!("Tecla Windows no dock"), IconName::Keyboard, |s| &mut s.keys),
            turn("switcher", t!("Alt+Tab do dock"), IconName::AppWindow, |s| &mut s.switcher),
            turn("snap", t!("Encaixar janelas"), IconName::Columns2, |s| &mut s.snap),
            turn("tray-icons", t!("Ícones em segundo plano"), IconName::ChevronsUp, |s| &mut s.tray),
        ];
        if ours {
            rows.insert(2, run("look", t!("Estilo do dock"), IconName::Palette, |cx| crate::open_settings("dock", cx)));
        }
        match taskbar {
            Some(false) => rows.push(run("taskbar", t!("Mostrar a barra do Windows"), IconName::PanelBottom, |cx| show_taskbar(true, cx))),
            Some(true) => rows.push(run("taskbar", t!("Esconder a barra do Windows"), IconName::PanelBottom, |cx| show_taskbar(false, cx))),
            None => {}
        }
        rows.push(run("quit", t!("Fechar o dock"), IconName::X, |cx| cx.quit()));
        rows
    }, cx);
}

impl Render for Choices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        div()
            .size_full()
            .p(space::XS)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(ScrollArea::new("choices", v_flex().child(section_label(self.title.clone(), cx)).children((self.rows)(cx))))
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let line = |cx: &App| div().py(space::XS).child(divider(cx));
        let mut list = v_flex().child(section_label(self.app.name.clone(), cx).truncate());
        for (i, (window, title)) in self.windows.iter().enumerate() {
            let window = *window;
            list = list.child(ListRow::new(("window", i), title.clone()).icon(IconName::AppWindow).on_click(move |_, _, cx| {
                close_panel(cx);
                Bar::act(ClickAction::Raise(window), None, cx);
            }));
        }
        if !self.windows.is_empty() {
            list = list.child(line(cx));
        }
        if let Some(jumps) = &self.jumps {
            for (si, (title, items)) in jump_sections(jumps).into_iter().enumerate() {
                list = list.child(section_label(title, cx));
                for (ii, item) in items.into_iter().enumerate() {
                    let open_item = item.clone();
                    list = list.child(
                        ListRow::new(("jump", si * 64 + ii), item.title.clone())
                            .icon(jump_icon(&item))
                            .on_click(move |_, _, cx| {
                                close_panel(cx);
                                let open_item = open_item.clone();
                                cx.background_spawn(async move {
                                    if let Err(e) = jumplists::open(&open_item) {
                                        eprintln!("jump item did not open: {e:#}");
                                    }
                                })
                                .detach();
                            }),
                    );
                }
                list = list.child(line(cx));
            }
        }
        if let Some(start) = self.app.launch.clone() {
            let label = if self.app.running() { t!("Abrir outra janela") } else { t!("Abrir") };
            list = list.child(ListRow::new("open", label).icon(IconName::Plus).on_click(move |_, _, cx| {
                close_panel(cx);
                Bar::act(ClickAction::Start, Some(start.clone()), cx);
            }));
            let (bar, app) = (self.bar.clone(), self.app.clone());
            let (label, icon) = if self.pinned { (t!("Desafixar do dock"), IconName::PinOff) } else { (t!("Fixar no dock"), IconName::Pin) };
            list = list.child(ListRow::new("pin", label).icon(icon).on_click(move |_, _, cx| {
                close_panel(cx);
                bar.update(cx, |bar, cx| bar.toggle_pin(&app, cx));
            }));
        }
        if self.app.running() {
            let label = if self.app.windows.len() > 1 { t!("Fechar todas as janelas") } else { t!("Fechar") };
            // Remembered with their process now: a handle can belong to another program later.
            let windows = winops::refs(&self.app.windows);
            list = list.child(line(cx)).child(ListRow::new("close", label).icon(IconName::X).on_click(move |_, _, cx| {
                close_panel(cx);
                let windows = windows.clone();
                cx.background_spawn(async move {
                    for w in windows {
                        winops::close_window(w);
                    }
                })
                .detach();
            }));
        }
        div()
            .size_full()
            .p(space::XS)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(ScrollArea::new("app-menu-scroll", list))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> JumpItem {
        JumpItem { title: title.into(), icon: None, target: JumpTarget::File(title.into()) }
    }

    #[test]
    fn jump_sections_respects_automatic_choice_and_drops_separators() {
        let mut jl = JumpList {
            pinned: vec![item("Pinned")],
            recent: vec![item("Recent")],
            frequent: vec![item("Frequent")],
            tasks: vec![item("New"), JumpItem { title: "".into(), icon: None, target: JumpTarget::Separator }],
            which: jumplists::Which::Frequent,
            ..Default::default()
        };
        let s = jump_sections(&jl);
        assert_eq!(s.len(), 3);
        assert_eq!(s[1].1[0].title, "Frequent");
        assert_eq!(s[2].1.len(), 1);
        jl.which = jumplists::Which::Neither;
        assert_eq!(jump_sections(&jl).len(), 2);
    }
}
