//! Keyboard layout switcher, microphone/camera in-use indicator, and safe USB drive removal
//! (shell roadmap row 1.15). All system queries and eject requests run off the UI thread.

use crate::{Kind, close_panel, close_when_left, toggle_panel};
use gpui::{
    App, AppContext, Context, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div,
};
use kit::{
    Banner, IconButton, IconName, ListRow, Palette, ScrollArea, SettingRow, Tone,
    tokens::{space, typography},
    v_flex,
};
use rf_win::{device_eject, drives, inputlang, sysstatus::inuse};

const WIDTH: f32 = 360.;
const HEIGHT: f32 = 440.;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub active_code: String,
    pub active_layout: isize,
    pub methods: Vec<inputlang::ImeTool>,
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
    pub removable: Vec<(char, String)>,
}

impl Global for Snapshot {}

/// Compact 3-letter uppercase indicator code for a keyboard layout handle (e.g. `PTB`, `ENG`).
pub fn compact_code(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| c.is_ascii_alphabetic()).take(3).collect();
    if cleaned.is_empty() {
        "KBD".into()
    } else {
        cleaned.to_ascii_uppercase()
    }
}

pub fn read_snapshot() -> Snapshot {
    let active_layout = inputlang::of_foreground().map_or(0, |(_, l)| l);
    let raw_code = if active_layout != 0 {
        inputlang::code(active_layout)
    } else {
        String::new()
    };
    let layouts = inputlang::layouts();
    let tools = inputlang::ime_tools_cached();
    let methods = inputlang::methods_of(&layouts, &tools, inputlang::layout_name);
    let used = inuse::read();
    let removable = drives::list_drives()
        .into_iter()
        .filter(|d| d.external || drives::is_removable(&d.root))
        .map(|d| {
            let name = if d.label.trim().is_empty() {
                format!("{}:", d.letter)
            } else {
                format!("{} ({}:)", d.label.trim(), d.letter)
            };
            (d.letter, name)
        })
        .collect();
    Snapshot {
        active_code: compact_code(&raw_code),
        active_layout,
        methods,
        microphone: used.microphone,
        camera: used.camera,
        removable,
    }
}

pub fn init(cx: &mut App) {
    if !cx.has_global::<Snapshot>() {
        cx.set_global(Snapshot::default());
    }
}

pub fn current(cx: &App) -> Snapshot {
    cx.try_global::<Snapshot>().cloned().unwrap_or_default()
}

pub fn update(snapshot: Snapshot, cx: &mut App) {
    cx.set_global(snapshot);
}

pub struct InputsPanel {
    snap: Snapshot,
    message: Option<(String, Tone)>,
    focus: FocusHandle,
}

pub fn toggle(x: f32, cx: &mut App) {
    toggle_panel(Kind::Inputs, x, WIDTH, HEIGHT, cx, |window, cx| {
        cx.new(|cx| {
            close_when_left(window, cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let initial = current(cx);
            let load = cx.background_spawn(async { read_snapshot() });
            cx.spawn(async move |this, cx| {
                let snap = load.await;
                let _ = this.update(cx, |this: &mut InputsPanel, cx| {
                    this.snap = snap.clone();
                    update(snap, cx);
                    cx.notify();
                });
            })
            .detach();
            InputsPanel { snap: initial, message: None, focus }
        })
    });
}

impl InputsPanel {
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let load = cx.background_spawn(async { read_snapshot() });
        cx.spawn(async move |this, cx| {
            let snap = load.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.snap = snap.clone();
                update(snap, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn switch_to(&mut self, tool: inputlang::ImeTool, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async move { inputlang::activate_tool(&tool) });
        cx.spawn(async move |this, cx| {
            let ok = task.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                if !ok {
                    this.message = Some((t!("Não foi possível trocar o idioma do teclado.").into(), Tone::Warning));
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn eject(&mut self, letter: char, cx: &mut Context<Self>) {
        let task = cx.background_spawn(async move { device_eject::eject(letter) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.message = Some(match res {
                    Ok(()) => (tf!("Unidade {letter}: pode ser removida com segurança."), Tone::Success),
                    Err(e) => (e.to_string(), Tone::Warning),
                });
                this.refresh(cx);
            });
        })
        .detach();
    }
}

impl Render for InputsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let used_text = |who: &[String]| {
            if who.is_empty() {
                t!("Ninguém está usando").to_string()
            } else {
                who.join(", ")
            }
        };
        let mut body = v_flex().gap(space::XS);
        if let Some((msg, tone)) = &self.message {
            body = body.child(Banner::new("inputs-msg", msg.clone(), *tone));
        }
        body = body.child(kit::section_label(t!("Teclado"), cx));
        if self.snap.methods.is_empty() {
            body = body.child(typography::CAPTION.apply(div()).px(space::SM).text_color(p.text_muted).child(t!("Nenhum idioma encontrado")));
        } else {
            for (i, m) in self.snap.methods.iter().enumerate() {
                let tool = m.clone();
                let active = m.layout != 0 && m.layout == self.snap.active_layout;
                let sub = inputlang::language_name(m.lang);
                body = body.child(
                    ListRow::new(("input-lang", i), m.name.clone())
                        .icon(IconName::Keyboard)
                        .subtitle(sub)
                        .checked(active)
                        .on_click(cx.listener(move |this, _, _, cx| this.switch_to(tool.clone(), cx))),
                );
            }
        }
        body = body
            .child(kit::section_label(t!("Em uso agora"), cx))
            .child(SettingRow::new(t!("Microfone"), div()).about(used_text(&self.snap.microphone)).icon(IconName::Mic))
            .child(SettingRow::new(t!("Câmera"), div()).about(used_text(&self.snap.camera)).icon(IconName::Camera))
            .child(kit::section_label(t!("Unidades para remover"), cx));
        if self.snap.removable.is_empty() {
            body = body.child(typography::CAPTION.apply(div()).px(space::SM).text_color(p.text_muted).child(t!("Nenhuma")));
        } else {
            for &(letter, ref name) in &self.snap.removable {
                let btn = IconButton::new(("eject-drive", letter as usize), IconName::Eject, t!("Remover com segurança"))
                    .on_click(cx.listener(move |this, _, _, cx| this.eject(letter, cx)));
                body = body.child(SettingRow::new(name.clone(), btn).icon(IconName::Usb));
            }
        }
        v_flex()
            .size_full()
            .p(space::SM)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(ScrollArea::new("inputs-scroll", body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_code_formats_short_uppercase_labels() {
        assert_eq!(compact_code("pt-BR"), "PTB");
        assert_eq!(compact_code("eng"), "ENG");
        assert_eq!(compact_code(""), "KBD");
        assert_eq!(compact_code("123"), "KBD");
    }
}
