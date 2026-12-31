//! The page of the trackers: the user's list, public lists to fetch into it, a test of which answer, when they are added to torrents,
//! and the trackers that have one torrent. Nothing is written down until the user saves, but what goes to a torrent goes at once.

use gpui::{AnyElement, App, AppContext, ClipboardItem};
use kit::{Field, MenuButton, MenuItem, ScrollArea, Select, card, text_area, text_input, tokens::typography};

use super::*;
use crate::{sources::TrackerPolicy, trackers::{Scrape, TrackerProbe}};

const POLICIES: [(TrackerPolicy, &str); 3] = [
    (TrackerPolicy::Always, m!("Acrescentar sempre")),
    (TrackerPolicy::WhenMissing, m!("Só quando o torrent não traz nenhum")),
    (TrackerPolicy::Never, m!("Nunca acrescentar")),
];

pub struct Tracking {
    pub field: Entity<InputState>,
    pub policy: TrackerPolicy,
    pub probes: Vec<TrackerProbe>,
    pub probing: bool,
    pub fetching: bool,
    /// A torrent of the list, by id. None is the magnet link of `target`.
    pub torrent: Option<String>,
    pub target: Entity<InputState>,
    pub scrapes: Vec<Scrape>,
    pub scraping: bool,
}

impl Tracking {
    pub fn new(kept: &sources::Kept, window: &mut Window, cx: &mut Context<Downloads>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("udp://").rows(10));
        field.update(cx, |f, cx| f.set_value(kept.trackers.join("\n"), window, cx));
        let target = text_field(t!("Link magnet ou número do torrent"), window, cx);
        Self { field, policy: kept.tracker_policy, probes: Vec::new(), probing: false, fetching: false, torrent: None, target, scrapes: Vec::new(), scraping: false }
    }

    fn lines(&self, cx: &App) -> Vec<String> {
        trackers::parse_public_lines(&self.field.read(cx).value(), trackers::MAX_TRACKERS)
    }
}

/// The trackers a magnet link names.
fn of_magnet(link: &str) -> Vec<String> {
    url::Url::parse(link).map(|u| u.query_pairs().filter(|(k, _)| k == "tr").map(|(_, v)| v.into_owned()).collect()).unwrap_or_default()
}

impl Downloads {
    fn tracking(&mut self) -> Option<&mut Tracking> {
        match &mut self.seek.pane {
            Some(seek::Pane::Trackers(t)) => Some(t),
            _ => None,
        }
    }

    /// The torrents of the list that a tracker may be given.
    fn trackable(&self) -> Vec<&Item> {
        self.items.iter().filter(|i| i.torrent && !i.mine).collect()
    }

    pub(crate) fn tracking_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let Some(t) = self.tracking() else { return done() };
        match act {
            Act::TrackersList(which) => {
                let Some(list) = trackers::CURATED_LISTS.get(which) else { return done() };
                t.fetching = true;
                let id = list.id.to_owned();
                let work = cx.background_spawn(async move { trackers::fetch_curated(&[id], alone()) });
                cx.spawn_in(window, async move |this, cx| {
                    let got = work.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        let Some(t) = this.tracking() else { return };
                        t.fetching = false;
                        match got {
                            Ok(got) => {
                                let field = t.field.clone();
                                let had = t.lines(cx);
                                // Only into the field: it is written down when the user saves.
                                let (all, added) = trackers::merge_trackers(&had, &got.trackers, trackers::MAX_TRACKERS);
                                field.update(cx, |f, cx| f.set_value(all.join("\n"), window, cx));
                                cx.emit(Note::Done(tn!(added, "1 rastreador novo. Salve para guardar.", "{} rastreadores novos. Salve para guardar.", added).into()));
                            }
                            Err(why) => cx.emit(Note::Refused(Refusal::Failed(tf!("A lista não veio: {}", suite::door::redact_text(&why))))),
                        }
                        cx.notify();
                    });
                }).detach();
            }
            Act::TrackersProbe => {
                let all = t.lines(cx);
                if all.is_empty() {
                    return failed(t!("Não há rastreadores para testar."));
                }
                t.probing = true;
                job(cx, move || trackers::probe_trackers(&all, 2500, alone()), |this, probes, _| if let Some(t) = this.tracking() {
                    (t.probing, t.probes) = (false, probes);
                });
            }
            Act::TrackersDropDead => {
                let dead: Vec<String> = t.probes.iter().filter(|p| !p.alive).map(|p| p.url.clone()).collect();
                let kept: Vec<String> = t.lines(cx).into_iter().filter(|l| !dead.contains(&suite::door::redact_text(l))).collect();
                t.probes.retain(|p| p.alive);
                let field = t.field.clone();
                field.update(cx, |f, cx| f.set_value(kept.join("\n"), window, cx));
            }
            Act::TrackersPolicy(which) => t.policy = POLICIES.get(which).map_or(TrackerPolicy::Always, |p| p.0),
            Act::TrackersTarget(which) => {
                let id = which.checked_sub(1).and_then(|n| self.trackable().get(n).map(|i| i.id.clone()));
                if let Some(t) = self.tracking() {
                    (t.torrent, t.scrapes) = (id, Vec::new());
                }
            }
            Act::TrackersFind => {
                let mut all = t.lines(cx);
                let (hash, own) = match t.torrent.clone() {
                    Some(id) => {
                        let Some((hash, own, _)) = self.engine.as_ref().and_then(|e| e.tracked(&id)) else { return failed(t!("Este torrent não está mais na lista.")) };
                        (hash, own)
                    }
                    None => {
                        let text = t.target.read(cx).value().trim().to_owned();
                        let Some(hash) = find::hash_of(&text) else { return failed(t!("Cole um link magnet ou o número de 40 letras do torrent.")) };
                        (hash, of_magnet(&text))
                    }
                };
                let (merged, _) = trackers::merge_trackers(&own, &all, trackers::MAX_TEST_BATCH);
                all = merged;
                let Some(t) = self.tracking() else { return done() };
                t.scraping = true;
                job(cx, move || trackers::scrape(&all, &hash, 2500, alone()), |this, got, cx| {
                    let Some(t) = this.tracking() else { return };
                    t.scraping = false;
                    match got {
                        Ok(all) => t.scrapes = all,
                        Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
                    }
                });
            }
            Act::TrackersApply => {
                let good: Vec<String> = t.scrapes.iter().filter(|s| s.good()).map(|s| s.url.clone()).collect();
                if good.is_empty() {
                    return failed(t!("Nenhum rastreador disse ter quem envie este torrent."));
                }
                match t.torrent.clone() {
                    Some(id) => {
                        let Some(engine) = self.engine.clone() else { return failed(t!("Os torrents não funcionam agora.")) };
                        job(cx, move || engine.retrack(&id, &good), |this, done, cx| {
                            match done {
                                Ok(n) => cx.emit(Note::Done(tn!(n, "1 rastreador acrescentado ao torrent.", "{} rastreadores acrescentados ao torrent.", n).into())),
                                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
                            }
                            this.tick(cx);
                        });
                    }
                    None => {
                        let text = t.target.read(cx).value().trim().to_owned();
                        let Some(hash) = find::hash_of(&text) else { return done() };
                        let base = if text.starts_with("magnet:") { text } else { find::magnet(&hash, "") };
                        cx.write_to_clipboard(ClipboardItem::new_string(find::with_trackers(base, &good)));
                        cx.emit(Note::Done(t!("Link magnet com os rastreadores bons copiado").into()));
                    }
                }
            }
            _ => {}
        }
        done()
    }

    pub(crate) fn tracking_page(&self, t: &Tracking, cx: &mut Context<Self>) -> AnyElement {
        let lists = trackers::CURATED_LISTS.iter().enumerate().map(|(i, l)| MenuItem::new(l.label).on_click(press(cx, Act::TrackersList(i)))).collect::<Vec<_>>();
        let alive = t.probes.iter().filter(|p| p.alive).count();
        let tools = h_flex().flex_wrap().gap(space::SM)
            .child(MenuButton::new("lists", if t.fetching { t!("Buscando...") } else { t!("Buscar listas públicas") }, lists))
            .child(Button::new("probe", if t.probing { t!("Testando...") } else { t!("Testar") }).disabled(t.probing).on_click(press(cx, Act::TrackersProbe)))
            .child(Button::new("drop-dead", t!("Tirar os que não responderam")).disabled(alive == t.probes.len()).on_click(press(cx, Act::TrackersDropDead)));
        let probes = (!t.probes.is_empty()).then(|| {
            let rows = t.probes.iter().map(|p| {
                let state = match (p.alive, p.latency_ms) {
                    (true, Some(ms)) => Badge::new(tf!("{ms} ms"), Tone::Success),
                    _ => Badge::new(t!("Não respondeu"), Tone::Danger),
                };
                row().py(px(2.)).child(div().flex_1().min_w_0().truncate().child(p.url.clone())).child(state).into_any_element()
            }).collect::<Vec<_>>();
            v_flex().gap(space::XS).child(section_label(tf!("{alive} de {} responderam", t.probes.len()), cx)).children(rows)
        });
        let policy = POLICIES.iter().position(|p| p.0 == t.policy);
        let torrents = self.trackable();
        let target = t.torrent.as_ref().and_then(|id| torrents.iter().position(|i| i.id == *id)).map_or(0, |n| n + 1);
        let choices = std::iter::once(t!("Um link magnet").to_owned()).chain(torrents.iter().map(|i| i.name.clone()));
        let found = t.scrapes.iter().filter(|s| s.good()).count();
        let scrapes = (!t.scrapes.is_empty()).then(|| {
            let rows = t.scrapes.iter().map(|s| {
                let said = match (&s.error, s.seeders, s.leechers) {
                    (None, Some(seeds), Some(peers)) => Badge::new(tf!("{seeds} enviando, {peers} baixando"), if seeds > 0 { Tone::Success } else { Tone::Neutral }),
                    _ => Badge::new(t!("Não respondeu"), Tone::Danger),
                };
                row().py(px(2.)).child(div().flex_1().min_w_0().truncate().child(s.url.clone())).child(said).into_any_element()
            }).collect::<Vec<_>>();
            let apply = if t.torrent.is_some() { t!("Aplicar ao torrent") } else { t!("Copiar o link com eles") };
            v_flex().gap(space::XS)
                .child(row().child(div().flex_1().child(section_label(tn!(found, "1 rastreador tem quem envie", "{} rastreadores têm quem envie", found), cx)))
                    .child(Button::new("apply", apply).kind(ButtonKind::Primary).disabled(found == 0).on_click(press(cx, Act::TrackersApply))))
                .children(rows)
        });
        let body = v_flex().gap(space::MD)
            .child(Field::new(t!("Um endereço por linha"), card(cx).child(text_area(&t.field))).hint(t!("Eles ajudam a achar quem tem um arquivo. São usados nos torrents públicos e no que você compartilha, nunca nos de sites privados.")))
            .child(tools)
            .children(probes)
            .child(kit::setting_group(t!("Torrents públicos"), [
                SettingRow::new(t!("Acrescentar estes rastreadores"), Select::new("policy", t!("Acrescentar estes rastreadores"), POLICIES.map(|p| lang::say(p.1).to_owned()), policy).on_select(pick(cx, Act::TrackersPolicy)))
                    .about(t!("Um torrent de site privado nunca recebe rastreadores de fora.")).into_any_element(),
            ], cx))
            .child(v_flex().gap(space::SM)
                .child(typography::TITLE.apply(div()).child(t!("Rastreadores para um torrent")))
                .child(muted(t!("Pergunta a cada rastreador quantos têm o torrent. Os bons podem ir para o link magnet ou para um torrent da lista, sem perder o que já veio."), cx))
                .child(row()
                    .child(div().w(px(220.)).child(Select::new("target", t!("Torrent"), choices, Some(target)).on_select(pick(cx, Act::TrackersTarget))))
                    .children(t.torrent.is_none().then(|| div().flex_1().child(text_input(&t.target, cx))))
                    .child(Button::new("find-trackers", if t.scraping { t!("Perguntando...") } else { t!("Perguntar") }).disabled(t.scraping).on_click(press(cx, Act::TrackersFind))))
                .children(scrapes));
        v_flex().flex_1().min_h_0().gap(space::MD)
            .child(row().child(IconButton::new("back", IconName::ArrowLeft, t!("Voltar às fontes")).on_click(press(cx, Act::Back))).child(typography::TITLE.apply(div()).child(t!("Rastreadores"))))
            .child(ScrollArea::new("trackers-page", body))
            .child(row().justify_end().child(Button::new("cancel", t!("Cancelar")).on_click(press(cx, Act::Back))).child(Button::new("save-trackers", t!("Salvar")).kind(ButtonKind::Primary).on_click(press(cx, Act::SaveTrackers))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_magnet_names_its_trackers() {
        assert_eq!(of_magnet("magnet:?xt=urn:btih:00&tr=udp%3A%2F%2Fa.example%3A1%2Fannounce&tr=http%3A%2F%2Fb.example%2Fannounce"), ["udp://a.example:1/announce", "http://b.example/announce"]);
        assert!(of_magnet("nada").is_empty());
    }
}
