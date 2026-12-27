//! The small signs beside the clock: keyboard layout, microphone and camera in use, drives to remove.

use suite::prelude::*;
use rf_win::{drives, inputlang};

acts! {
    Read,
    Layout { id: i64 },
    Eject { letter: char },
}

struct Now {
    layouts: Vec<(isize, String, String)>,
    microphone: Vec<String>,
    camera: Vec<String>,
    removable: Vec<(char, String)>,
}

pub struct Inputs {
    now: Feed<Now>,
}

impl EventEmitter<Note> for Inputs {}

fn read() -> Now {
    let used = rf_win::sysstatus::inuse::read();
    let removable = drives::list_drives().into_iter().filter(|d| d.external || drives::is_removable(&d.root));
    Now {
        layouts: inputlang::layouts().into_iter().map(|l| (l, inputlang::layout_name(l), inputlang::language_name(inputlang::lang_id(l)))).collect(),
        microphone: used.microphone,
        camera: used.camera,
        removable: removable.map(|d| (d.letter, drive_name(&d))).collect(),
    }
}

impl Part for Inputs {
    type Act = Act;
    const INFO: Info = Info::panel("inputs", "Teclado e aparelhos", IconName::Keyboard, Group::Shell, 380., 480.)
        .step("1.15", "rf-win: inputlang, sysstatus/inuse, drives (all in use here), device_eject")
        .commands(&[
            Command::read("read", "Reads the keyboard layouts, who uses microphone and camera, and the drives to remove"),
            Command::change("layout", "Changes the keyboard layout of the window in front").with(r#"{"id":68486166}"#),
            Command::change("eject", "Removes a drive safely").with(r#"{"letter":"E"}"#),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, read, |this, read, _| this.now = Feed::Ready(read));
        Self { now: Feed::Loading }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Read => {
                let Some(now) = self.now.get() else { return Err(Refusal::Failed("Ainda lendo.".into())) };
                Ok(serde_json::json!({ "layouts": now.layouts, "microphone": now.microphone, "camera": now.camera, "removable": now.removable }))
            }
            _ => later(),
        }
    }
}

impl Render for Inputs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let used = |who: &[String]| if who.is_empty() { "Ninguém está usando".to_string() } else { who.join(", ") };
        v_flex().size_full().min_h_0().child(self.now.show(IconName::Keyboard, cx, |now| {
            page(v_flex()
                .child(section_label("Teclado", cx))
                .children(now.layouts.iter().enumerate().map(|(i, (id, name, language))| {
                    ListRow::new(("layout", i), name.clone()).icon(IconName::Keyboard).subtitle(language.clone()).on_click(press(cx, Act::Layout { id: *id as i64 }))
                }))
                .child(section_label("Em uso agora", cx))
                .child(SettingRow::new("Microfone", div()).about(used(&now.microphone)).icon(IconName::Mic))
                .child(SettingRow::new("Câmera", div()).about(used(&now.camera)).icon(IconName::Camera))
                .child(section_label("Unidades para remover", cx))
                .when(now.removable.is_empty(), |d| d.child(muted("Nenhuma", cx)))
                .children(now.removable.iter().map(|(letter, name)| {
                    let eject = IconButton::new(("eject", *letter as usize), IconName::Eject, "Remover com segurança").on_click(press(cx, Act::Eject { letter: *letter }));
                    SettingRow::new(name.clone(), eject).icon(IconName::Usb)
                })))
        }))
    }
}
