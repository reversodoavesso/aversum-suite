//! What a right click on an app offers.

use crate::{Kind, bar::{Bar, TheBar}, close_panel, close_when_left, show_taskbar, taskbar_shown, toggle_panel};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, div, px,
};
use kit::{IconName, ListRow, Palette, ScrollArea, divider, section_label, tokens::space, v_flex};
use rf_win::dock::{
    model::{ClickAction, DockApp},
    winops,
};

const WIDTH: f32 = 264.;
const ROW: f32 = 32.;
const WINDOWS: usize = 6;

pub struct Menu {
    bar: Entity<Bar>,
    app: DockApp,
    windows: Vec<(isize, String)>,
    pinned: bool,
    focus: FocusHandle,
}

pub fn open(bar: Entity<Bar>, app: DockApp, x: f32, cx: &mut App) {
    let windows: Vec<_> =
        app.windows.iter().take(WINDOWS).map(|&w| (w, winops::window_title(w))).filter(|(_, t)| !t.is_empty()).collect();
    let pinned = bar.read(cx).is_pinned(&app);
    let rows = windows.len() + usize::from(app.launch.is_some()) * 2 + usize::from(app.running());
    let lines = usize::from(!windows.is_empty()) + usize::from(app.running());
    let height = 28. + rows as f32 * ROW + lines as f32 * 9. + 14.;
    toggle_panel(Kind::Menu, x, WIDTH, height, cx, |window, cx| {
        cx.new(|cx| {
            close_when_left(window, cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            Menu { bar, app, windows, pinned, focus }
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
            .child(list)
    }
}
