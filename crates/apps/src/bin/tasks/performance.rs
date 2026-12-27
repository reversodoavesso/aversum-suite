//! The last minute of the machine, one line for each thing.

use super::*;
use gpui::{InteractiveElement, StatefulInteractiveElement};
use kit::{History, card, tokens::typography};
use std::{collections::VecDeque, rc::Rc};

/// The readings of the last minute, the newest last.
#[derive(Default)]
pub struct Kept(VecDeque<Reading>);

impl Kept {
    pub fn push(&mut self, r: &Reading) {
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(r.clone());
    }

    fn of(&self, value: impl Fn(&Reading) -> f32) -> Rc<[f32]> {
        self.0.iter().map(value).collect()
    }
}

/// The top of a line of speeds: the next of 1, 2, 5, 10… of the largest, so that it seldom moves.
fn top_of(most: f64) -> f64 {
    let least = 1_000_000.;
    if most <= least {
        return least;
    }
    let ten = 10f64.powf(most.log10().floor());
    [1., 2., 5., 10.].into_iter().map(|k| k * ten).find(|t| *t >= most).unwrap_or(10. * ten)
}

/// Megabits, as a connection is sold.
fn bits(bytes: f64) -> String {
    let mb = bytes * 8. / 1e6;
    if mb < 10. { suite::common::decimals(&format!("{mb:.1} Mb/s")) } else { format!("{mb:.0} Mb/s") }
}

fn ago(back: usize) -> String {
    if back == 0 { t!("agora").into() } else { tf!("há {back} s") }
}

struct Panel {
    id: SharedString,
    title: String,
    now: String,
    about: String,
    values: Rc<[f32]>,
    say: Box<dyn Fn(f32) -> String>,
}

impl Tasks {
    pub(super) fn performance_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(now) = self.now.as_ref().map(|n| &n.system) else {
            return h_flex().size_full().justify_center().child(kit::Spinner::new(t!("Lendo"))).into_any_element();
        };
        let percent = |v: f32| format!("{:.0}%", v * 100.);
        let whole = || Box::new(move |v: f32| percent(v)) as Box<dyn Fn(f32) -> String>;
        let h = &self.history;
        let memory = now.memory;
        let mut all = vec![
            Panel { id: "processor".into(), title: t!("Processador").into(), now: percent(now.processor), about: tn!(now.processors.len(), "1 processador lógico", "{} processadores lógicos", now.processors.len()), values: h.of(|r| r.processor), say: whole() },
            Panel {
                id: "memory".into(), title: t!("Memória").into(), now: percent(now.memory_used as f32 / memory.max(1) as f32), about: tf!("{} de {}", size_text(now.memory_used), size_text(memory)),
                values: h.of(|r| r.memory_used as f32 / r.memory.max(1) as f32), say: Box::new(move |v| size_text((f64::from(v) * memory as f64) as u64)),
            },
        ];
        if let Some(v) = now.graphics {
            all.push(Panel { id: "graphics".into(), title: t!("Placa de vídeo").into(), now: percent(v), about: t!("A parte mais ocupada dela").into(), values: h.of(|r| r.graphics.unwrap_or(0.)), say: whole() });
        }
        for d in &now.disks {
            let n = d.number;
            all.push(Panel {
                id: format!("disk-{n}").into(), title: if now.disks.len() > 1 { tf!("Disco {n}") } else { t!("Disco").into() }, now: percent(d.active),
                about: tf!("Lê {}/s, grava {}/s", size_text(d.read as u64), size_text(d.written as u64)),
                values: h.of(move |r| r.disks.iter().find(|d| d.number == n).map_or(0., |d| d.active)), say: whole(),
            });
        }
        // Both on one scale, to be held against each other.
        let top = top_of(h.0.iter().map(|r| r.received.max(r.sent)).fold(0., f64::max));
        let speed = || Box::new(move |v: f32| bits(f64::from(v) * top)) as Box<dyn Fn(f32) -> String>;
        let about = tf!("O alto da linha é {}", bits(top));
        all.push(Panel { id: "received".into(), title: t!("Rede, recebendo").into(), now: bits(now.received), about: about.clone(), values: h.of(|r| (r.received / top) as f32), say: speed() });
        all.push(Panel { id: "sent".into(), title: t!("Rede, enviando").into(), now: bits(now.sent), about, values: h.of(|r| (r.sent / top) as f32), say: speed() });

        let cards = all.into_iter().map(|p| {
            let say = p.say;
            card(cx).flex_1().min_w(px(320.)).gap(space::SM)
                .child(h_flex().justify_between().gap(space::SM)
                    .child(v_flex().min_w_0().child(typography::LABEL.apply(div()).child(p.title.clone())).child(muted(p.about, cx).truncate()))
                    .child(typography::TITLE.apply(div()).flex_shrink_0().child(p.now)))
                .child(div().h(px(88.)).child(History::new(p.id, p.title, p.values, KEPT, move |back, v| format!("{}, {}", say(v), ago(back)).into())))
        });
        div().id("performance").size_full().overflow_y_scroll().child(h_flex().w_full().flex_wrap().items_stretch().gap(space::MD).children(cards)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_of_the_network_moves_in_steps() {
        assert_eq!([0., 900_000., 1_500_000., 4_000_000., 6_000_000., 10_000_000.].map(top_of), [1e6, 1e6, 2e6, 5e6, 1e7, 1e7]);
    }

    #[test]
    fn only_a_minute_is_kept() {
        let mut kept = Kept::default();
        for i in 0..KEPT + 5 {
            kept.push(&Reading { processor: i as f32, ..Default::default() });
        }
        let values = kept.of(|r| r.processor);
        assert_eq!((values.len(), values[0], values[KEPT - 1]), (KEPT, 5., (KEPT + 4) as f32));
    }
}
