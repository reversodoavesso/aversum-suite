//! The disks and how each is divided. Nothing here changes one.

use super::*;
use kit::{Portion, Portions, ScrollArea};
use rf_win::admin::disks::{Disk, Kind, Part};
use suite::common::size_text;

fn kind(k: Kind) -> &'static str {
    match k {
        Kind::Data => t!("Dados"),
        Kind::Start => t!("Inicialização"),
        Kind::Recovery => t!("Recuperação"),
        Kind::Reserved => t!("Reservada do Windows"),
        Kind::Other => t!("De outro sistema"),
    }
}

fn name(p: &Part) -> String {
    match &p.volume {
        Some(v) if v.label.is_empty() => format!("{}:", v.letter),
        Some(v) => format!("{} ({}:)", v.label, v.letter),
        None => kind(p.kind).into(),
    }
}

/// Room between or after the partitions that is worth showing: less is only how they are lined up.
const GAP: u64 = 16 * 1024 * 1024;

/// The partitions with the free room between them (`None`).
fn pieces(d: &Disk) -> Vec<(u64, Option<&Part>)> {
    let mut all = Vec::new();
    let mut at = 0;
    for p in &d.parts {
        if p.from.saturating_sub(at) >= GAP {
            all.push((p.from - at, None));
        }
        all.push((p.size, Some(p)));
        at = p.from + p.size;
    }
    if d.size.saturating_sub(at) >= GAP {
        all.push((d.size - at, None));
    }
    all
}

pub fn told(all: &[Disk]) -> serde_json::Value {
    all.iter().map(|d| serde_json::json!({
        "number": d.number, "model": d.model, "size": d.size, "bus": d.bus,
        "parts": d.parts.iter().map(|p| serde_json::json!({ "number": p.number, "name": name(p), "size": p.size, "kind": format!("{:?}", p.kind) })).collect::<Vec<_>>(),
    })).collect()
}

impl Admin {
    pub(super) fn disks_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let list = self.disks.show(IconName::HardDrive, cx, |all| {
            let cards = all.iter().map(|d| {
                let pieces = pieces(d);
                let number = d.number;
                let about = [size_text(d.size), d.bus.into(), if d.gpt { "GPT" } else { "MBR" }.into(), if d.removable { t!("removível").into() } else { String::new() }];
                let about = about.into_iter().filter(|s: &String| !s.is_empty()).collect::<Vec<_>>().join(", ");
                let parts = pieces.iter().map(|(size, part)| {
                    let full = part.and_then(|p| p.volume.as_ref()).map_or(0., |v| v.used_fraction());
                    Portion::new(*size as f32, part.map_or(t!("Livre").into(), name), size_text(*size)).full(full)
                });
                let chosen = self.part.filter(|p| p.0 == number).map(|p| p.1);
                let more = chosen.and_then(|i| pieces.get(i)).map(|(size, part)| match part {
                    None => muted(tf!("{} sem partição", size_text(*size)), cx).into_any_element(),
                    Some(p) => {
                        let volume = p.volume.as_ref().map(|v| tf!(", {}, {} livres de {}", v.fs, size_text(v.free), size_text(v.total))).unwrap_or_default();
                        let label = muted(tf!("Partição {}, {}{volume}", p.number, kind(p.kind)), cx);
                        if let Some(v) = &p.volume {
                            let letter = v.letter;
                            h_flex()
                                .gap(space::SM)
                                .items_center()
                                .child(label.flex_1())
                                .child(
                                    Button::new(("optimize", letter as usize), t!("Otimizar / TRIM"))
                                        .icon(IconName::Sparkles)
                                        .disabled(self.busy)
                                        .on_click(press(cx, Act::OptimizeVolume { letter })),
                                )
                                .into_any_element()
                        } else {
                            label.into_any_element()
                        }
                    }
                });
                card(cx).gap(space::SM)
                    .child(h_flex().gap(space::SM).child(typography::LABEL.apply(div()).flex_1().min_w_0().truncate().child(if d.model.is_empty() { tf!("Disco {number}") } else { d.model.clone() })).child(muted(about, cx)))
                    .child(Portions::new(SharedString::from(format!("disk-{number}")), tf!("Partições do disco {number}"), parts).selected(chosen).on_select(pick(cx, move |part| Act::SelectPart { disk: number, part })))
                    .children(more)
            });
            ScrollArea::new("disks", v_flex().gap(space::MD).children(cards))
        });
        vec![list, muted(t!("Só leitura. Criar, apagar e formatar partições fica com o Gerenciamento de Disco do Windows."), cx).flex_shrink_0().into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_room_is_shown_where_it_is() {
        const MB: u64 = 1024 * 1024;
        let part = |from, size| Part { number: 1, from: from * MB, size: size * MB, kind: Kind::Data, volume: None };
        let disk = Disk { number: 0, model: String::new(), size: 1000 * MB, bus: "", gpt: true, removable: false, parts: vec![part(1, 99), part(300, 699)] };
        assert_eq!(pieces(&disk).iter().map(|p| (p.0 / MB, p.1.is_some())).collect::<Vec<_>>(), [(99, true), (200, false), (699, true)]);
    }
}
