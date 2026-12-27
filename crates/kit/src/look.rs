//! The look of the suite on a page: the same for the settings app and for any other that offers it. What is chosen goes to
//! [`crate::style`], so every app wears it at once.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Toggled, Window, div, px,
};
use rf_ui::{
    FluentBuilder, Icon, IconName, h_flex,
    input::{InputEvent, InputState},
    tokens::{icon, radius, space, typography},
    v_flex,
};

use crate::{
    Button, ButtonKind, Palette, Segmented, Select, SettingRow, Slider, Swatches, Switch, setting_group,
    controls::pressable, press::Press,
    style::{self, ACCENTS, Corners, Material, Motion},
    text_field, text_input,
    theme::{THEMES, Theme},
};

const CORNERS: [Corners; 3] = [Corners::Square, Corners::Soft, Corners::Round];
const MATERIALS: [Material; 3] = [Material::Glass, Material::Mica, Material::Solid];
const MOTIONS: [Motion; 3] = [Motion::System, Motion::On, Motion::Off];
const ACCENT_NAMES: [&str; 7] = [m!("Azul"), m!("Turquesa"), m!("Verde"), m!("Âmbar"), m!("Coral"), m!("Rosa"), m!("Violeta")];
/// Fonts that read well in an interface. Those not on this PC are left out.
const FONTS: [&str; 12] = [
    "Aptos", "Arial", "Atkinson Hyperlegible", "Bahnschrift", "Calibri", "Candara", "Inter", "Noto Sans", "Roboto", "Segoe UI", "Trebuchet MS",
    "Verdana",
];

type Pick = Rc<dyn Fn(&'static Theme, &mut Window, &mut App)>;

/// Choices that are better seen than told, as small pictures with their names. One is chosen.
#[derive(IntoElement)]
pub struct PictureCards {
    id: SharedString,
    label: SharedString,
    cards: Vec<(SharedString, SharedString, SharedString, AnyElement)>,
    selected: Option<usize>,
    select: Option<Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl PictureCards {
    /// `label` is the accessible name of the group.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, selected: Option<usize>) -> Self {
        Self { id: id.into(), label: label.into(), cards: Vec::new(), selected, select: None }
    }

    /// `key` names the card for programs. The picture gets 134 by 72 pixels.
    pub fn card(mut self, key: impl Into<SharedString>, name: impl Into<SharedString>, about: impl Into<SharedString>, picture: impl IntoElement) -> Self {
        self.cards.push((key.into(), name.into(), about.into(), picture.into_any_element()));
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

impl RenderOnce for PictureCards {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, cards, selected, select } = self;
        h_flex().id(id).role(Role::RadioGroup).aria_label(label).w_full().flex_wrap().gap(space::MD).children(cards.into_iter().enumerate().map(|(i, (key, name, about, picture))| {
            let on = selected == Some(i);
            pressable(key.into(), Role::RadioButton, name.clone(), false, &p)
                .aria_toggled(if on { Toggled::True } else { Toggled::False }).flex_col().items_start().w(px(148.)).p(px(6.)).gap(px(6.))
                .rounded(radius::LARGE).border_2().border_color(if on { p.accent } else { gpui::transparent_black() }).cursor_pointer()
                .hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed))
                .tooltip(move |_, cx| rf_ui::tooltip::text(about.clone(), cx))
                .when_some(select.clone(), |d, select| d.on_press(move |_, window, cx| select(i, window, cx)))
                .child(div().w_full().h(px(72.)).rounded(radius::MEDIUM).overflow_hidden().border_1().border_color(p.border).child(picture))
                .child(h_flex().gap(space::XS).px(px(2.)).child(typography::BODY.apply(div()).child(name))
                    .when(on, |d| d.child(Icon::new(IconName::Check).size(icon::XS).text_color(p.accent))))
        }))
    }
}

/// The themes as small windows in their own colours. One is chosen.
#[derive(IntoElement)]
pub struct ThemeCards {
    selected: &'static str,
    pick: Option<Pick>,
}

impl ThemeCards {
    /// `selected` is the id of a theme.
    pub fn new(selected: &'static str) -> Self {
        Self { selected, pick: None }
    }

    pub fn on_select(mut self, pick: impl Fn(&'static Theme, &mut Window, &mut App) + 'static) -> Self {
        self.pick = Some(Rc::new(pick));
        self
    }
}

impl RenderOnce for ThemeCards {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let pick = self.pick;
        let cards = PictureCards::new("themes", t!("Tema"), THEMES.iter().position(|t| t.id == self.selected));
        THEMES.iter().fold(cards, |cards, t| {
            let own = Palette::with(t, p.dark, None, 0);
            let line = |w: f32, ink| div().w(px(w)).h(px(4.)).rounded_full().bg(ink);
            let small = h_flex().size_full().bg(own.window)
                .child(v_flex().h_full().w(px(34.)).p(px(8.)).gap(px(6.)).justify_start().bg(own.pane).children([18., 14., 16.].map(|w| line(w, own.text_faint))))
                .child(v_flex().flex_1().h_full().p(px(8.)).gap(px(6.)).justify_start()
                    .child(line(44., own.text))
                    .child(v_flex().w_full().flex_1().p(px(7.)).gap(px(6.)).rounded(radius::SMALL).bg(own.card).justify_center()
                        .child(line(34., own.text_muted)).child(line(22., own.accent))));
            cards.card(format!("theme-{}", t.id), lang::say(t.name), lang::say(t.about), small)
        })
        .when_some(pick, |c, pick| c.on_select(move |i, window, cx| pick(&THEMES[i], window, cx)))
    }
}

/// `#4C9AFF`, `4c9aff` or nothing for none. An error for any other text.
fn color(text: &str) -> Result<Option<u32>, ()> {
    let t = text.trim().trim_start_matches('#');
    match t.len() {
        0 => Ok(None),
        6 if t.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(t, 16).map(Some).map_err(drop),
        _ => Err(()),
    }
}

fn written(accent: Option<u32>) -> String {
    accent.map(|c| format!("#{c:06X}")).unwrap_or_default()
}

/// Theme, colour, material, corners, font, text size and motion, in groups. Put it in a page that scrolls.
pub struct LookPanel {
    accent: Entity<InputState>,
    fonts: Vec<SharedString>,
    _typed: Subscription,
}

impl LookPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let accent = text_field("#RRGGBB", window, cx);
        accent.update(cx, |f, cx| f.set_value(written(style::current().accent), window, cx));
        let _typed = cx.subscribe(&accent, |_, field, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                if let Ok(c) = color(&field.read(cx).value()) {
                    // Later: the field may be changing because the look did.
                    cx.defer(move |cx| style::set(cx, |s| s.accent = c));
                }
                cx.notify();
            }
        });
        let now = style::current().font;
        let mut fonts: Vec<SharedString> = FONTS.iter().filter_map(|f| rf_ui::theme::installed_font(cx, f)).collect();
        // One written by hand into the file is a choice too.
        if let Some(own) = now.filter(|f| !fonts.iter().any(|x| x.as_str() == f.as_str())).and_then(|f| rf_ui::theme::installed_font(cx, &f)) {
            fonts.push(own);
        }
        Self { accent, fonts, _typed }
    }

    fn set_accent(&mut self, to: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.accent.update(cx, |f, cx| f.set_value(written(to), window, cx));
        cx.defer(move |cx| style::set(cx, |s| s.accent = to));
    }
}

impl Render for LookPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let now = style::current();
        let look = now.theme();
        let me = cx.entity();

        let own = Palette::with(look, p.dark, None, now.clear).accent;
        let colors = std::iter::once((own, t!("A do tema")))
            .chain(ACCENTS.into_iter().zip(ACCENT_NAMES.map(lang::say)).map(|(c, n)| (Palette::with(look, p.dark, Some(c), now.clear).accent, n)));
        let at = match now.accent {
            None => Some(0),
            Some(c) => ACCENTS.iter().position(|a| *a == c).map(|i| i + 1),
        };
        let swatches = Swatches::new("accent", t!("Cor de destaque"), colors, at).on_select(move |i, window, cx| {
            me.update(cx, |this, cx| this.set_accent(i.checked_sub(1).and_then(|i| ACCENTS.get(i).copied()), window, cx));
        });
        let wrong = color(&self.accent.read(cx).value()).is_err();
        let accent = h_flex().gap(space::MD).child(swatches).child(div().w(px(112.)).child(text_input(&self.accent, cx)));

        let clear = f32::from(now.clear) / 100.;
        let glass = h_flex().gap(space::SM)
            .child(div().w(px(200.)).child(Slider::new("clear", t!("Transparência"), clear).on_change(|v, _, cx| style::set(cx, |s| s.clear = (v.clamp(0., 1.) * 100.).round() as u8))))
            .child(typography::CAPTION.apply(div()).w(px(40.)).text_right().text_color(p.text_muted).child(format!("{}%", now.clear)));

        let font = now.font.as_ref().and_then(|f| self.fonts.iter().position(|x| x.as_str() == f.as_str())).map_or(0, |i| i + 1);
        let fonts = self.fonts.clone();
        let named = std::iter::once(SharedString::from(t!("Do Windows"))).chain(fonts.iter().cloned());

        let mut paint: Vec<AnyElement> = vec![
            SettingRow::new(t!("Cor de destaque"), accent).about(if wrong { t!("Escreva seis dígitos, como #4C9AFF") } else { t!("Marca o que está ligado, escolhido ou em foco") }).into_any_element(),
        ];
        if !look.solid {
            paint.push(SettingRow::new(t!("Material"), Segmented::new("material", [t!("Vidro"), "Mica", t!("Sólido")], MATERIALS.iter().position(|m| *m == now.material).unwrap_or(0))
                .on_select(|i, _, cx| style::set(cx, |s| s.material = MATERIALS[i.min(2)])))
                .about(match now.material {
                    Material::Glass => t!("Mostra, desfocado, o que está atrás da janela"),
                    Material::Mica => t!("Só o tom do papel de parede. Mais calmo e mais leve"),
                    Material::Solid => t!("Nada aparece atrás da janela"),
                }).into_any_element());
            if now.material != Material::Solid {
                paint.push(SettingRow::new(t!("Transparência"), glass).into_any_element());
            }
        }
        paint.push(SettingRow::new(t!("Cantos"), Segmented::new("corners", [t!("Retos"), t!("Suaves"), t!("Redondos")], CORNERS.iter().position(|c| *c == now.corners).unwrap_or(1))
            .on_select(|i, _, cx| style::set(cx, |s| s.corners = CORNERS[i.min(2)]))).into_any_element());

        v_flex().w_full().gap(space::LG)
            .child(setting_group(t!("Tema"), [ThemeCards::new(look.id).on_select(|t, _, cx| style::set(cx, |s| s.theme = t.id.into())).into_any_element()], cx))
            .child(setting_group(t!("Cores e material"), paint, cx))
            .child(setting_group(t!("Texto e movimento"), [
                SettingRow::new(t!("Fonte"), Select::new("font", t!("Fonte"), named, Some(font))
                    .on_select(move |i, _, cx| { let to = i.checked_sub(1).and_then(|i| fonts.get(i)).map(ToString::to_string); style::set(cx, |s| s.font = to) })).into_any_element(),
                // No choice is marked when another app set a size between these.
                SettingRow::new(t!("Tamanho do texto"), Segmented::new("text", style::TEXT.map(|t| format!("{t}%")), style::TEXT.iter().position(|t| *t == now.text).unwrap_or(usize::MAX))
                    .on_select(|i, _, cx| style::set(cx, |s| s.text = style::TEXT[i.min(style::TEXT.len() - 1)]))).into_any_element(),
                SettingRow::new(t!("Animações"), Segmented::new("motion", [t!("Como o Windows"), t!("Ligadas"), t!("Desligadas")], MOTIONS.iter().position(|m| *m == now.motion).unwrap_or(0))
                    .on_select(|i, _, cx| style::set(cx, |s| s.motion = MOTIONS[i.min(2)]))).into_any_element(),
                SettingRow::new(t!("Barras de rolagem sempre à vista"), Switch::new("bars", t!("Barras de rolagem sempre à vista"), now.bars).bare()
                    .on_change(|on, _, cx| style::set(cx, |s| s.bars = on))).into_any_element(),
            ], cx))
            .child(h_flex().justify_between()
                .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Vale para todos os apps da suíte")))
                .child(Button::new("look-reset", t!("Restaurar padrão")).kind(ButtonKind::Ghost).on_click(cx.listener(|this, _, window, cx| {
                    this.set_accent(None, window, cx);
                    cx.defer(style::reset);
                }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_six_digits_or_nothing() {
        assert_eq!(color(" #4C9AFF "), Ok(Some(0x4C9AFF)));
        assert_eq!(color("4c9aff"), Ok(Some(0x4C9AFF)));
        assert_eq!(color(""), Ok(None));
        for bad in ["#4C9AF", "azul", "#+4C9AF", "é4C9A"] {
            assert_eq!(color(bad), Err(()), "{bad}");
        }
        assert_eq!(color(&written(Some(0x0A0B0C))), Ok(Some(0x0A0B0C)));
    }
}
