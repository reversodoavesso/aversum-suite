//! What this PC is, the room on its drives, and disk cleanup (`cleanmgr.exe` parity).

use super::*;
use gpui::ClipboardItem;
use rf_win::{control::{cleanup, this_pc}, drives};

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
        self.scan_cleanup(cx);
    }

    fn scan_cleanup(&mut self, cx: &mut Context<Self>) {
        job(cx, cleanup::scan, |this, scan, _| {
            this.cleanup = Some(scan);
            this.cleaning = false;
        });
    }

    pub(super) fn this_pc_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::ScanCleanup => {
                self.cleanup = None;
                self.scan_cleanup(cx);
            }
            Act::CleanTemp => {
                if self.cleaning {
                    return;
                }
                self.cleaning = true;
                job(cx, cleanup::clean_temp, |this, (freed, files), cx| {
                    this.cleaning = false;
                    cx.emit(Note::Done(tf!("Arquivos temporários limpos: {} ({files} arquivos)", size_text(freed)).into()));
                    this.scan_cleanup(cx);
                });
            }
            Act::EmptyRecycle => {
                if self.cleaning {
                    return;
                }
                self.cleaning = true;
                job(cx, cleanup::empty_recycle_bin, |this, res, cx| {
                    this.cleaning = false;
                    match res {
                        Ok(()) => cx.emit(Note::Done(t!("Lixeira esvaziada").into())),
                        Err(e) => {
                            eprintln!("empty recycle bin failed: {e}");
                            cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível esvaziar a Lixeira.").into())));
                        }
                    }
                    this.scan_cleanup(cx);
                });
            }
            _ => {}
        }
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
        let cleanup_rows = match self.cleanup {
            None => vec![SettingRow::new(t!("Analisando espaço"), Spinner::new(t!("Lendo"))).into_any_element()],
            Some(c) => vec![
                SettingRow::new(
                    t!("Arquivos temporários"),
                    Button::new("clean-temp", t!("Limpar temporários"))
                        .disabled(self.cleaning || c.temp_files == 0)
                        .on_click(press(cx, Act::CleanTemp)),
                )
                .about(tf!("{} em {} arquivos", size_text(c.temp_bytes), c.temp_files))
                .icon(IconName::Trash)
                .into_any_element(),
                SettingRow::new(
                    t!("Lixeira"),
                    Button::new("empty-recycle", t!("Esvaziar lixeira"))
                        .disabled(self.cleaning || c.recycle_items == 0)
                        .on_click(press(cx, Act::EmptyRecycle)),
                )
                .about(tf!("{} em {} itens", size_text(c.recycle_bytes), c.recycle_items))
                .icon(IconName::Trash)
                .into_any_element(),
                fact(t!("Cache de miniaturas"), size_text(c.thumb_bytes), cx),
                h_flex()
                    .child(
                        Button::new("scan-cleanup", t!("Analisar novamente"))
                            .kind(ButtonKind::Ghost)
                            .icon(IconName::RefreshCw)
                            .disabled(self.cleaning)
                            .on_click(press(cx, Act::ScanCleanup)),
                    )
                    .into_any_element(),
            ],
        };
        groups.push(setting_group(t!("Limpeza de disco"), cleanup_rows, cx).into_any_element());
        groups
    }
}
