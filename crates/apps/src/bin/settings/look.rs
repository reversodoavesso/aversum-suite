//! The wallpaper, light and dark, and the look of the suite.

use super::*;
use gpui::{ObjectFit, PathPromptOptions, StyledImage, img};
use kit::{
    Palette, Select, style,
    tokens::radius,
};
use rf_win::{
    control::picture::{self, Fill},
    sysstatus::toggles,
};

const FILLS: [&str; 6] = [m!("Preencher"), m!("Ajustar"), m!("Esticar"), m!("Centralizar"), m!("Lado a lado"), m!("Estender pelos monitores")];

impl Settings {
    pub(super) fn enter_look(&mut self, cx: &mut Context<Self>) {
        self.read_picture(cx);
        job(cx, toggles::is_dark, |this, dark, _| this.dark = dark);
    }

    fn read_picture(&mut self, cx: &mut Context<Self>) {
        job(cx, picture::read, |this, now, _| this.picture = now.map_err(|e| eprintln!("no wallpaper: {e}")).ok());
    }

    pub(super) fn look_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::Dark(on) => {
                self.dark = on;
                job(cx, move || toggles::set_dark(on), |_, (), _| {});
            }
            Act::Text(i) => style::set(cx, |s| s.text = style::TEXT[i.min(style::TEXT.len() - 1)]),
            Act::ChoosePicture => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Usar como papel de parede").into()) });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(files))) = asked.await else { return };
                    let Some(file) = files.into_iter().next() else { return };
                    let _ = this.update(cx, |this, cx| this.look_act(Act::Picture { file: file.to_string_lossy().into_owned() }, cx));
                })
                .detach();
            }
            Act::Picture { file } => self.change(cx, move || {
                // Windows takes any file and shows black for one it cannot read.
                match rf_win::desktop::wallpaper::file_type(Path::new(&file)) {
                    Some(_) => picture::set_file(Path::new(&file)),
                    None => Err("not a picture".into()),
                }
            }, Self::read_picture),
            Act::Fill(i) => self.change(cx, move || picture::set_fill(Fill::ALL[i.min(5)]), Self::read_picture),
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn look_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::get(cx);
        let mut groups = Vec::new();
        if let Some(picture) = &self.picture {
            let shown = div().w(px(192.)).h(px(108.)).flex_shrink_0().rounded(radius::MEDIUM).overflow_hidden().bg(p.hover)
                .children(picture.file.clone().map(|f| img(f).size_full().object_fit(ObjectFit::Cover).rounded(radius::MEDIUM)));
            let name = picture.file.as_ref().and_then(|f| f.file_name()).map_or(t!("Cor lisa ou uma imagem por monitor").into(), |n| n.to_string_lossy().into_owned());
            let choice = h_flex().w_full().gap(space::LG).child(shown).child(
                v_flex().flex_1().min_w_0().gap(space::SM)
                    .child(typography::BODY.apply(div()).truncate().child(name))
                    .child(h_flex().child(Button::new("choose-picture", t!("Escolher imagem")).icon(IconName::Image).on_click(press(cx, Act::ChoosePicture)))),
            );
            groups.push(setting_group(t!("Papel de parede"), [
                choice.into_any_element(),
                SettingRow::new(t!("Encaixe"), Select::new("fill", t!("Encaixe"), FILLS.map(lang::say), Fill::ALL.iter().position(|f| *f == picture.fill)).on_select(pick(cx, Act::Fill))).into_any_element(),
            ], cx).into_any_element());
        }
        groups.push(setting_group(t!("Windows e aplicativos"), [
            SettingRow::new(t!("Modo escuro"), Switch::new("dark", t!("Modo escuro"), self.dark).bare().on_change(pick(cx, Act::Dark))).icon(IconName::Moon).into_any_element(),
        ], cx).into_any_element());

        groups.push(self.looks.clone().into_any_element());
        groups
    }

    /// On the page of accessibility too.
    pub(super) fn text_row(&self, cx: &Context<Self>) -> AnyElement {
        let now = style::current().text;
        // No choice is marked when another app set a size between these.
        SettingRow::new(t!("Tamanho do texto"), Segmented::new("text", style::TEXT.map(|t| format!("{t}%")), style::TEXT.iter().position(|t| *t == now).unwrap_or(usize::MAX)).on_select(pick(cx, Act::Text))).into_any_element()
    }
}
