//! The appearance panel. What is chosen here shows in every app of the suite at once.

use crate::{Kind, bar::Bar, close_panel, close_when_left, quick, toggle_panel};
use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div, px,
};
use kit::{
    Button, ButtonKind, IconButton, IconName, Palette, Segmented, Select, Slider, Swatches, h_flex,
    style::{self, Corners},
    theme::THEMES,
    tokens::{space, typography},
    v_flex,
};
use rf_win::sysstatus::toggles;

pub const HEIGHT: f32 = 448.;
const NAMES: [&str; 7] = [m!("Azul"), m!("Turquesa"), m!("Verde"), m!("Âmbar"), m!("Coral"), m!("Rosa"), m!("Violeta")];
const CORNERS: [Corners; 3] = [Corners::Square, Corners::Soft, Corners::Round];

pub struct Look {
    bar: Entity<Bar>,
    /// Where the quick settings stand, to go back to them.
    x: f32,
    focus: FocusHandle,
}

impl Look {
    pub fn new(bar: Entity<Bar>, x: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { bar, x, focus }
    }
}

fn row(label: &'static str, control: impl IntoElement) -> Div {
    h_flex().justify_between().gap(space::MD).child(typography::BODY.apply(div()).flex_shrink_0().child(label)).child(control)
}

impl Render for Look {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let now = style::current();

        let (bar, x) = (self.bar.clone(), self.x);
        let head = h_flex().gap(space::SM)
            .child(IconButton::new("back", IconName::ChevronLeft, t!("Voltar")).on_click(move |_, _, cx| {
                let bar = bar.clone();
                cx.defer(move |cx| {
                    toggle_panel(Kind::Quick, x, quick::WIDTH, quick::HEIGHT, cx, |window, cx| cx.new(|cx| quick::Quick::new(bar, x, window, cx)));
                });
            }))
            .child(typography::LABEL.apply(div()).child(t!("Aparência")));

        let mode = Segmented::new("mode", [t!("Claro"), t!("Escuro")], usize::from(p.dark))
            .on_select(|i, _, cx| cx.background_spawn(async move { toggles::set_dark(i == 1) }).detach());

        let themes = Select::new("theme", t!("Tema"), THEMES.iter().map(|t| lang::say(t.name)), THEMES.iter().position(|t| t.id == now.theme().id))
            .on_select(|i, _, cx| style::set(cx, |s| s.theme = THEMES[i].id.into()));

        let clear = h_flex().gap(space::SM)
            .child(Slider::new("clear", t!("Transparência"), f32::from(now.clear) / 100.)
                .on_change(|v, _, cx| style::set(cx, |s| s.clear = (v * 100.).round() as u8)))
            .child(typography::CAPTION.apply(div()).w(px(40.)).flex_shrink_0().text_right().text_color(p.text_muted).child(format!("{}%", now.clear)));

        let colors = std::iter::once((None, t!("A do tema"))).chain(style::ACCENTS.into_iter().map(Some).zip(NAMES.map(lang::say))).map(|(c, n)| (Palette::new(p.dark, c).accent, n));
        // None is marked while a colour typed in the file manager is in use.
        let accent = match now.accent {
            None => Some(0),
            Some(c) => style::ACCENTS.iter().position(|a| *a == c).map(|i| i + 1),
        };
        let swatches = Swatches::new("accent", t!("Cor de destaque"), colors, accent)
            .on_select(|i, _, cx| style::set(cx, |s| s.accent = i.checked_sub(1).map(|i| style::ACCENTS[i])));

        let corners = Segmented::new("corners", [t!("Retos"), t!("Suaves"), t!("Redondos")], CORNERS.iter().position(|c| *c == now.corners).unwrap_or(1))
            .on_select(|i, _, cx| style::set(cx, |s| s.corners = CORNERS[i]));
        // No choice is marked when another app set a size between these.
        let text = Segmented::new("text", style::TEXT.map(|t| format!("{t}%")), style::TEXT.iter().position(|t| *t == now.text).unwrap_or(usize::MAX))
            .on_select(|i, _, cx| style::set(cx, |s| s.text = style::TEXT[i]));

        v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::LG)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(head)
            .child(row(t!("Modo"), mode))
            .child(row(t!("Tema"), themes))
            .child(v_flex().gap(space::XS).child(typography::BODY.apply(div()).child(t!("Transparência"))).child(clear))
            .child(v_flex().gap(space::SM).child(typography::BODY.apply(div()).child(t!("Cor de destaque"))).child(swatches))
            .child(row(t!("Cantos"), corners))
            .child(row(t!("Texto"), text))
            .child(div().flex_1())
            .child(h_flex().justify_between()
                .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Vale para todos os apps")))
                .child(Button::new("reset", t!("Restaurar padrão")).kind(ButtonKind::Ghost)
                    .on_click(|_, _, cx| style::reset(cx))))
    }
}
