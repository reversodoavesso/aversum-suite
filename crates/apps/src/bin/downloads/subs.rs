//! The tab of the subscriptions: the rules, the page that edits one with a preview of what it would take, and the inbox of what they
//! found. A rule that is on is looked at every so often, also with the window closed.

use std::sync::atomic::AtomicBool;

use gpui::{AnyElement, App};
use kit::{Checkbox, Field, ScrollArea, Spinner, card, empty_state, text_input, tokens::typography};

use super::*;
use crate::{find::{Ask, Got, Hit}, rules::{Notice, Rule}};

/// Resolutions a rule may ask for.
const RESOLUTIONS: [&str; 4] = ["2160p", "1080p", "720p", "480p"];
const MB: u64 = 1024 * 1024;

pub struct RuleEdit {
    pub rule: Rule,
    pub is_new: bool,
    pub name: Entity<InputState>,
    pub term: Entity<InputState>,
    pub must: Entity<InputState>,
    pub never: Entity<InputState>,
    pub least: Entity<InputState>,
    pub most: Entity<InputState>,
    pub seeds: Entity<InputState>,
    pub every: Entity<InputState>,
    /// The preview: what was found, and whether the rule takes each.
    pub preview: Option<Vec<(Hit, Result<(), String>)>>,
    pub previewing: bool,
}

/// What the sources of a rule have now. Blocks: never on the thread of the window.
fn look_up(asks: Vec<Ask>, term: String) -> Vec<Hit> {
    let stop = AtomicBool::new(false);
    let (mut all, mut places) = (Vec::new(), HashMap::new());
    for ask in asks {
        match ask.search(&term, &stop) {
            Ok(found) => find::gather(&mut all, &mut places, found),
            Err(why) => eprintln!("subscription: {} did not answer: {}", ask.source.id, why.text()),
        }
    }
    all
}

fn number(text: &str) -> u64 {
    text.trim().parse().unwrap_or(0)
}

impl Downloads {
    /// Every source a rule asks.
    fn rule_asks(&self, rule: &Rule) -> Vec<Ask> {
        if rule.feeds.is_empty() {
            return self.seek.on().cloned().collect();
        }
        self.seek.asks.iter().filter(|a| rule.feeds.contains(&a.source.id) && !a.lacks_login()).cloned().collect()
    }

    /// Whether a subscription keeps the program going with the window closed.
    pub(crate) fn subscribed(&self) -> bool {
        !alone() && self.subs.rules.iter().any(|r| r.on && r.looks())
    }

    /// Looks at the rules whose time has come. Called every second; does something once a minute at the most.
    pub(crate) fn subscriptions(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        if now - self.subs_looked < 60_000 || self.seek.loading {
            return;
        }
        self.subs_looked = now;
        let due: Vec<u64> = self.subs.rules.iter().filter(|r| r.due(now) && r.looks()).map(|r| r.id).collect();
        for id in due {
            self.run_rule(id, cx);
        }
    }

    fn run_rule(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(rule) = self.subs.rule(id).cloned() else { return };
        if alone() || !self.running.insert(id) {
            return;
        }
        let asks = self.rule_asks(&rule);
        job(cx, move || look_up(asks, rule.term), move |this, hits, cx| {
            this.running.remove(&id);
            let now = now_ms();
            let Some(rule) = this.subs.rules.iter_mut().find(|r| r.id == id) else { return };
            rule.last = now;
            let new = rule.take_new(&hits);
            let (name, auto) = (rule.name.clone(), rule.auto);
            let mut notices: Vec<Notice> = new.iter().map(|&i| Notice::of(id, &hits[i], now)).collect();
            for (n, &i) in notices.iter_mut().zip(&new) {
                n.base = hits[i].base.clone();
                n.private = hits[i].private;
                if auto && rule_takes_alone(&hits[i]) {
                    n.taken = true;
                    this.fetch_hit(hits[i].clone(), true, cx);
                }
            }
            let count = notices.len();
            this.subs.tell(notices);
            this.keep();
            if count > 0 {
                let line = tn!(count, "1 novidade", "{} novidades", count);
                this.notice(&format!("rule{id}"), &name, &line, (t!("Ver"), "subs".into()), cx);
            }
        });
    }

    /// Takes something that was found: it is read and, with `auto`, started with all its files.
    pub(crate) fn fetch_hit(&mut self, hit: Hit, auto: bool, cx: &mut Context<Self>) {
        let Some(ask) = self.seek.ask(&hit.source).cloned() else {
            if let Some(m) = hit.magnet.clone() {
                self.look(Wish { from: torrent::Given::Text(m), into: None, private: hit.private, sort: None, auto }, cx);
            }
            return;
        };
        let (private, sort) = (hit.private, sort::of_kind(hit.kind(), &hit.title).map(str::to_owned));
        job(cx, move || ask.fetch(&hit), move |this, got, cx| match got {
            Ok(Got::Magnet(m)) => this.look(Wish { from: torrent::Given::Text(m), into: None, private, sort, auto }, cx),
            Ok(Got::File(b)) => this.look(Wish { from: torrent::Given::Bytes(b), into: None, private, sort, auto }, cx),
            Err(why) => cx.emit(Note::Refused(Refusal::Failed(why.text()))),
        });
    }

    fn rule_edit(&mut self, rule: Rule, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let set = |text: String, hint: &str, window: &mut Window, cx: &mut Context<Self>| {
            let field = text_field(hint.to_owned(), window, cx);
            field.update(cx, |f, cx| f.set_value(text, window, cx));
            field
        };
        let size = |n: u64| if n == 0 { String::new() } else { (n / MB).to_string() };
        let edit = RuleEdit {
            name: set(rule.name.clone(), t!("Nome"), window, cx),
            term: set(rule.term.clone(), t!("O que procurar"), window, cx),
            must: set(rule.must.join(", "), t!("Separadas por vírgula"), window, cx),
            never: set(rule.never.join(", "), t!("Separadas por vírgula"), window, cx),
            least: set(size(rule.least), "MB", window, cx),
            most: set(size(rule.most), "MB", window, cx),
            seeds: set(if rule.seeds == 0 { String::new() } else { rule.seeds.to_string() }, "0", window, cx),
            every: set(rule.every.to_string(), "60", window, cx),
            rule, is_new, preview: None, previewing: false,
        };
        self.rule = Some(edit);
        self.tab = seek::SUBS;
    }

    /// The rule as the page has it now.
    fn rule_of(&self, e: &RuleEdit, cx: &App) -> Rule {
        let text = |f: &Entity<InputState>| f.read(cx).value().to_string();
        let mut rule = e.rule.clone();
        rule.name = text(&e.name).trim().to_owned();
        rule.term = text(&e.term).split_whitespace().collect::<Vec<_>>().join(" ");
        if rule.name.is_empty() {
            rule.name = rule.term.clone();
        }
        rule.must = rules::words(&text(&e.must));
        rule.never = rules::words(&text(&e.never));
        rule.least = number(&text(&e.least)) * MB;
        rule.most = number(&text(&e.most)) * MB;
        rule.seeds = number(&text(&e.seeds));
        rule.every = (number(&text(&e.every)) as u32).max(rules::EVERY_LEAST);
        rule
    }

    pub(crate) fn subs_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Subscribe => {
                let term = self.seek.term.clone();
                let rule = Rule { id: self.subs.next_id(), name: term.clone(), term, ..Rule::default() };
                self.rule_edit(rule, true, window, cx);
            }
            Act::RuleNew => self.rule_edit(Rule { id: self.subs.next_id(), ..Rule::default() }, true, window, cx),
            Act::RuleEdit { id } => if let Some(rule) = self.subs.rule(id).cloned() {
                self.rule_edit(rule, false, window, cx);
            },
            Act::RuleClose => self.rule = None,
            Act::RuleSave => if let Some(e) = &self.rule {
                let rule = self.rule_of(e, cx);
                if !rule.looks() {
                    return failed(t!("Escreva o que procurar, ou escolha pelo menos uma fonte."));
                }
                match self.subs.rules.iter_mut().find(|r| r.id == rule.id) {
                    Some(old) => *old = rule,
                    None => self.subs.rules.push(rule),
                }
                self.rule = None;
                self.keep();
            },
            Act::RuleForget { id } => {
                self.subs.rules.retain(|r| r.id != id);
                self.subs.inbox.retain(|n| n.rule != id);
                self.rule = None;
                self.keep();
            }
            Act::RuleOn { id, on } => if let Some(r) = self.subs.rules.iter_mut().find(|r| r.id == id) {
                r.on = on;
                self.keep();
            },
            Act::RuleRun { id } => {
                if alone() {
                    return failed(t!("Sem rede neste modo de teste."));
                }
                self.run_rule(id, cx);
            }
            Act::RuleRes { which, on } => if let (Some(e), Some(r)) = (&mut self.rule, RESOLUTIONS.get(which)) {
                e.rule.resolutions.retain(|x| x != r);
                if on {
                    e.rule.resolutions.push((*r).to_owned());
                }
            },
            Act::RuleFeed { id, on } => if let Some(e) = &mut self.rule {
                e.rule.feeds.retain(|f| *f != id);
                if on {
                    e.rule.feeds.push(id);
                }
            },
            Act::RuleAuto { on } => if let Some(e) = &mut self.rule {
                e.rule.auto = on;
            },
            Act::RulePreview => {
                let Some(e) = &self.rule else { return done() };
                let rule = self.rule_of(e, cx);
                if !rule.looks() {
                    return failed(t!("Escreva o que procurar, ou escolha pelo menos uma fonte."));
                }
                if alone() {
                    return failed(t!("Sem rede neste modo de teste."));
                }
                let asks = self.rule_asks(&rule);
                if let Some(e) = &mut self.rule {
                    e.previewing = true;
                }
                job(cx, move || {
                    let hits = look_up(asks, rule.term.clone());
                    let verdicts = rule.dry_run(&hits);
                    hits.into_iter().zip(verdicts).collect::<Vec<_>>()
                }, |this, preview, _| if let Some(e) = &mut this.rule {
                    (e.previewing, e.preview) = (false, Some(preview));
                });
            }
            Act::NoticeGet { at } => if let Some(n) = self.subs.inbox.get_mut(at) {
                n.taken = true;
                n.read = true;
                let hit = Hit { title: n.title.clone(), size: n.size, magnet: n.magnet.clone(), link: n.link.clone(), source: n.source.clone(), from: n.from.clone(), base: n.base.clone(), private: n.private, hash: n.magnet.as_deref().and_then(find::hash_of), ..Hit::default() };
                self.keep();
                self.fetch_hit(hit, false, cx);
            },
            Act::NoticeRead => {
                self.subs.inbox.iter_mut().for_each(|n| n.read = true);
                self.keep();
            }
            Act::NoticeClear => {
                self.subs.inbox.clear();
                self.keep();
            }
            _ => {}
        }
        done()
    }

    pub(crate) fn subs_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(e) = &self.rule {
            return self.rule_page(e, cx);
        }
        let head = row()
            .child(div().flex_1().min_w_0().child(muted(t!("Uma assinatura repete uma busca ou lê feeds de tempos em tempos e avisa o que for novo. Com alguma ligada, o Downloads continua em segundo plano depois que você fecha a janela."), cx)))
            .child(Button::new("rule-new", t!("Nova assinatura")).icon(IconName::Plus).kind(ButtonKind::Primary).on_click(press(cx, Act::RuleNew)));
        let rules = self.subs.rules.iter().enumerate().map(|(i, r)| {
            let id = r.id;
            let every = tf!("a cada {} min", r.every.max(rules::EVERY_LEAST));
            let what = if r.term.is_empty() { tn!(r.feeds.len(), "1 feed", "{} feeds", r.feeds.len()) } else { tf!("busca \"{}\"", r.term) };
            let last = if r.last > 0 { tf!("última vez {}", when_text(r.last)) } else { t!("ainda não verificada").to_owned() };
            let auto = r.auto.then(|| Badge::new(t!("Baixa sozinha"), Tone::Warning));
            let running = self.running.contains(&id);
            ListRow::new(("rule", i), r.name.clone())
                .icon(IconName::Rss)
                .subtitle([what, every, last].join(", "))
                .trailing(row().gap(space::XS)
                    .children(auto)
                    .child(if running { div().w(px(32.)).child(Spinner::new(t!("Verificando"))).into_any_element() } else { IconButton::new(("rule-run", i), IconName::RefreshCw, t!("Verificar agora")).on_click(press(cx, Act::RuleRun { id })).into_any_element() })
                    .child(Switch::new(("rule-on", i), tf!("Ligar {}", r.name), r.on).bare().on_change(pick(cx, move |on| Act::RuleOn { id, on }))))
                .on_click(press(cx, Act::RuleEdit { id }))
                .into_any_element()
        }).collect::<Vec<_>>();
        let unread = self.subs.unread();
        let inbox = self.subs.inbox.iter().enumerate().take(100).map(|(at, n)| {
            let rule = self.subs.rule(n.rule).map(|r| r.name.clone()).unwrap_or_default();
            let about = [n.size.map(size_text), Some(n.from.clone()).filter(|f| !f.is_empty()), Some(rule).filter(|r| !r.is_empty()), Some(when_text(n.at))].into_iter().flatten().collect::<Vec<_>>().join(", ");
            let take = if n.taken { Badge::new(t!("Baixado"), Tone::Success).into_any_element() } else { IconButton::new(("notice-get", at), IconName::Download, t!("Baixar")).on_click(press(cx, Act::NoticeGet { at })).into_any_element() };
            ListRow::new(("notice", at), n.title.clone()).icon(if n.read { IconName::Bell } else { IconName::BellDot }).subtitle(about).trailing(take).into_any_element()
        }).collect::<Vec<_>>();
        let body = v_flex().gap(space::MD)
            .when(rules.is_empty(), |d| d.child(div().h(px(200.)).child(empty_state(IconName::Rss, t!("Nenhuma assinatura"), t!("Busque algo e toque em Assinar, ou crie uma aqui."), cx))))
            .when(!rules.is_empty(), |d| d.child(v_flex().children(rules)))
            .when(!inbox.is_empty(), |d| d.child(v_flex().gap(space::XS)
                .child(row().child(div().flex_1().child(section_label(tn!(unread, "Avisos: 1 novo", "Avisos: {} novos", unread), cx)))
                    .child(Button::new("notice-read", t!("Marcar como lidos")).kind(ButtonKind::Ghost).disabled(unread == 0).on_click(press(cx, Act::NoticeRead)))
                    .child(Button::new("notice-clear", t!("Limpar")).kind(ButtonKind::Ghost).on_click(press(cx, Act::NoticeClear))))
                .children(inbox)));
        v_flex().flex_1().min_h_0().gap(space::MD).child(head).child(ScrollArea::new("subs-page", body)).into_any_element()
    }

    fn rule_page(&self, e: &RuleEdit, cx: &mut Context<Self>) -> AnyElement {
        let id = e.rule.id;
        let title = if e.is_new { t!("Nova assinatura").to_owned() } else { e.rule.name.clone() };
        let field = |label: &str, input: &Entity<InputState>, cx: &mut Context<Self>| Field::new(label.to_owned(), text_input(input, cx));
        let half = |el: Field| div().flex_1().min_w(px(180.)).child(el);
        let resolutions = h_flex().flex_wrap().gap(space::MD).children(RESOLUTIONS.iter().enumerate().map(|(which, r)| {
            Checkbox::new(("res", which), *r, e.rule.resolutions.iter().any(|x| x == r)).on_change(pick(cx, move |on| Act::RuleRes { which, on }))
        }));
        let feeds = h_flex().flex_wrap().gap(space::MD).children(self.seek.asks.iter().enumerate().map(|(i, a)| {
            let id = a.source.id.clone();
            Checkbox::new(("feed", i), a.name.clone(), e.rule.feeds.contains(&a.source.id)).on_change(pick(cx, move |on| Act::RuleFeed { id: id.clone(), on }))
        }));
        let preview = e.preview.as_ref().map(|all| {
            let taken = all.iter().filter(|p| p.1.is_ok()).count();
            let rows = all.iter().take(80).map(|(h, verdict)| {
                let badge = match verdict {
                    Ok(()) => Badge::new(t!("Seria avisado"), Tone::Success),
                    Err(why) => Badge::new(why.clone(), Tone::Neutral),
                };
                row().py(px(2.)).child(div().flex_1().min_w_0().truncate().child(h.title.clone())).child(badge).into_any_element()
            }).collect::<Vec<_>>();
            v_flex().gap(space::XS).child(section_label(tf!("{taken} de {} seriam avisados agora", all.len()), cx)).children(rows)
        });
        let body = v_flex().gap(space::MD)
            .child(h_flex().flex_wrap().gap(space::MD).child(half(field(t!("Nome"), &e.name, cx))).child(half(field(t!("Busca"), &e.term, cx))))
            .child(h_flex().flex_wrap().gap(space::MD).child(half(field(t!("Precisa ter as palavras"), &e.must, cx))).child(half(field(t!("Não pode ter as palavras"), &e.never, cx))))
            .child(h_flex().flex_wrap().gap(space::MD)
                .child(half(field(t!("Tamanho mínimo (MB)"), &e.least, cx))).child(half(field(t!("Tamanho máximo (MB)"), &e.most, cx)))
                .child(half(field(t!("Mínimo de pessoas enviando"), &e.seeds, cx))).child(half(field(t!("Verificar a cada (minutos)"), &e.every, cx))))
            .child(v_flex().gap(space::XS).child(section_label(t!("Resolução (nenhuma marcada: qualquer)"), cx)).child(resolutions))
            .child(v_flex().gap(space::XS).child(section_label(t!("Só nestas fontes (nenhuma marcada: as ligadas)"), cx)).child(feeds))
            .child(kit::setting_group(t!("Ao achar algo novo"), [
                SettingRow::new(t!("Baixar sozinho"), Switch::new("rule-auto", t!("Baixar sozinho"), e.rule.auto).bare().on_change(pick(cx, |on| Act::RuleAuto { on })))
                    .about(t!("Desligado, só avisa. Ligado, baixa tudo o que a regra aceitar, com todos os arquivos. O que é de site privado sempre espera por você.")).into_any_element(),
            ], cx))
            .child(card(cx).child(v_flex().gap(space::SM)
                .child(row().child(div().flex_1().child(typography::TITLE.apply(div()).child(t!("Pré-visualização"))))
                    .child(Button::new("rule-preview", if e.previewing { t!("Buscando...") } else { t!("Ver o que a regra pegaria") }).disabled(e.previewing).on_click(press(cx, Act::RulePreview))))
                .child(muted(t!("Busca agora e mostra o que seria avisado e por que o resto ficou de fora. Nada é baixado nem guardado."), cx))
                .children(preview)));
        v_flex().flex_1().min_h_0().gap(space::MD)
            .child(row().child(IconButton::new("back", IconName::ArrowLeft, t!("Voltar às assinaturas")).on_click(press(cx, Act::RuleClose))).child(typography::TITLE.apply(div()).flex_1().truncate().child(title)))
            .child(ScrollArea::new("rule-page", body))
            .child(row()
                .children((!e.is_new).then(|| Button::new("rule-forget", t!("Excluir")).kind(ButtonKind::Ghost).on_click(press(cx, Act::RuleForget { id }))))
                .child(div().flex_1())
                .child(Button::new("rule-close", t!("Cancelar")).on_click(press(cx, Act::RuleClose)))
                .child(Button::new("rule-save", t!("Salvar")).kind(ButtonKind::Primary).on_click(press(cx, Act::RuleSave))))
            .into_any_element()
    }
}

/// Whether a rule may take a hit by itself: never one of a private site.
fn rule_takes_alone(hit: &Hit) -> bool {
    !hit.private && (hit.magnet.is_some() || hit.hash.is_some() || hit.link.is_some())
}

