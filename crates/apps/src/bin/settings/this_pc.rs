//! What this PC is, and the room on its drives.

use super::*;
use gpui::ClipboardItem;
use rf_win::{control::this_pc, drives};

/// What the page shows, and what is copied.
fn facts(pc: &ThisPc) -> Vec<(&'static str, String)> {
    let model = format!("{} {}", pc.maker, pc.model).trim().to_owned();
    let (days, hours, minutes) = (pc.up / 86400, pc.up / 3600 % 24, pc.up / 60 % 60);
    let up = if days > 0 { tf!("{days} d {hours} h") } else { tf!("{hours} h {minutes:02} min") };
    let mut all = vec![
        (t!("Nome"), pc.name.clone()),
        (t!("Modelo"), model),
        ("Windows", tf!("{} {}, compilação {}", pc.edition, pc.version, pc.build)),
        (t!("Processador"), tf!("{}, {} threads", pc.processor, pc.threads)),
        (t!("Memória"), size_text(pc.memory)),
    ];
    all.extend(pc.graphics.iter().map(|g| (t!("Placa de vídeo"), g.clone())));
    all.push((t!("Ligado há"), up));
    all.retain(|(_, value)| !value.is_empty());
    all
}

impl Settings {
    pub(super) fn enter_this_pc(&mut self, cx: &mut Context<Self>) {
        job(cx, this_pc::read, |this, pc, _| this.pc = Feed::Ready(pc));
        job(cx, drives::list_drives, |this, all, _| this.drives = Feed::Ready(all));
    }

    pub(super) fn copy_about(&mut self, cx: &mut Context<Self>) {
        // (asked for by a program, the page may not have been open)
        let text = facts(&self.pc.get().cloned().unwrap_or_else(this_pc::read)).into_iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>().join("\r\n");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    pub(super) fn this_pc_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        if let Some(pc) = self.pc.get() {
            let mut rows: Vec<_> = facts(pc).into_iter().map(|(name, value)| fact(name, value, cx)).collect();
            rows.push(h_flex().child(Button::new("copy", t!("Copiar")).icon(IconName::Copy).on_click(press(cx, Act::CopyAbout))).into_any_element());
            groups.push(setting_group(t!("Este PC"), rows, cx).into_any_element());
        }
        let drives: Vec<_> = self.drives.get().into_iter().flatten().filter(|v| v.total > 0).map(|v| {
            let used = kit::Progress::new(("used", v.letter as usize), tf!("Usado em {}", drive_name(v)), v.used_fraction());
            SettingRow::new(drive_name(v), div().w(px(200.)).child(used)).about(tf!("{} livres de {}", size_text(v.free), size_text(v.total))).icon(IconName::HardDrive).into_any_element()
        }).collect();
        if !drives.is_empty() {
            groups.push(setting_group(t!("Armazenamento"), drives, cx).into_any_element());
        }
        groups
    }
}
