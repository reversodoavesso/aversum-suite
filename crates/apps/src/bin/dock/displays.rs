//! Monitor projection panel (`Win+P`): switch display topology via `SetDisplayConfig`.

use crate::{Kind, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window,
    div,
};
use kit::{
    FluentBuilder as _, IconName, ListRow, Palette,
    tokens::{space, typography},
    v_flex,
};
use rf_win::{
    control::display::{Topology, set_topology},
    dock::monitors::displays,
};

pub const WIDTH: f32 = 340.;
pub const HEIGHT: f32 = 280.;

fn center_x() -> f32 {
    win::screen().map_or(640., |s| s.left + s.width * 0.5)
}

pub fn toggle_at_center(cx: &mut App) {
    toggle(center_x(), cx);
}

pub fn toggle(x: f32, cx: &mut App) {
    toggle_panel(Kind::Displays, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Displays::new(window, cx)));
}

pub struct Displays {
    count: Option<usize>,
    focus: FocusHandle,
}

impl Displays {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let read = cx.background_spawn(async { displays().len() });
        cx.spawn(async move |this, cx| {
            let count = read.await;
            let _ = this.update(cx, |this, cx| {
                this.count = Some(count);
                cx.notify();
            });
        })
        .detach();
        Self { count: None, focus }
    }
}

impl Render for Displays {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let ways = [
            (t!("Só nesta tela"), IconName::Monitor, Topology::Internal),
            (t!("Duplicar"), IconName::Copy, Topology::Clone),
            (t!("Estender"), IconName::Columns2, Topology::Extend),
            (t!("Só na segunda tela"), IconName::Projector, Topology::External),
        ];
        let subtitle = match self.count {
            Some(1) => t!("Um monitor conectado").into(),
            Some(n) => tf!("{} monitores conectados", n),
            None => String::new(),
        };

        v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(typography::LABEL.apply(div()).child(t!("Projetar")))
            .when(!subtitle.is_empty(), |v| v.child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(subtitle)))
            .children(ways.into_iter().enumerate().map(|(i, (label, icon, mode))| {
                ListRow::new(("display-way", i), label).icon(icon).on_click(move |_, _, cx| {
                    close_panel(cx);
                    cx.background_executor()
                        .spawn(async move {
                            if let Err(e) = set_topology(mode) {
                                eprintln!("display topology: {e}");
                            }
                        })
                        .detach();
                })
            }))
    }
}
