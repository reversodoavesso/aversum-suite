//! The tabs of the search, of what is shared and of the sources.

use dredgr_engine::definition::Privacy;
use gpui::{AnyElement, ObjectFit, StyledImage, img, uniform_list};
use kit::{Banner, Checkbox, Chips, Disclosure, Field, MenuButton, MenuItem, Palette, Progress, ScrollArea, Select, Spinner, card, empty_state, password_field, setting_group, text_input, tokens::typography};

use super::*;
use crate::{find::{Ask, Fault, Hit, How, Kind, Order, SIZES}, seek::{Edit, Pane, Shown}, sources::Asks};

/// How tall a source that did not answer is.
const FAULT: f32 = 56.;

fn words(all: impl IntoIterator<Item = &'static str>, first: Option<&'static str>) -> Vec<String> {
    first.map(str::to_owned).into_iter().chain(all.into_iter().map(|w| lang::say(w).to_owned())).collect()
}

fn size_name(n: usize) -> String {
    let gb = |b: u64| size_text(b);
    match SIZES[n] {
        (0, u64::MAX) => t!("Qualquer tamanho").into(),
        (0, to) => tf!("Até {}", gb(to)),
        (from, u64::MAX) => tf!("Mais de {}", gb(from)),
        (from, to) => tf!("{} a {}", gb(from), gb(to)),
    }
}

fn day(at: i64) -> Option<String> {
    let at = jiff::Timestamp::from_second(at).ok().filter(|_| at > 0)?.to_zoned_datetime(jiff::tz::TimeZone::system());
    let day = kit::Date { year: i32::from(at.year()), month: at.month() as u8, day: at.day() as u8 };
    Some(apps::words::day_text(day, apps::plan::now().0))
}

impl Hit {
    fn icon(&self) -> IconName {
        match self.kind() {
            Kind::Video => IconName::Film,
            Kind::Music => IconName::Music,
            Kind::Program => IconName::Package,
            Kind::Game => IconName::Play,
            Kind::Book => IconName::BookOpen,
            Kind::Other => IconName::File,
        }
    }

    fn about(&self) -> String {
        let seeds = self.seeds.map(|n| match usize::try_from(n).unwrap_or(usize::MAX) {
            0 => t!("ninguém enviando").to_owned(),
            n => tn!(n, "1 pessoa enviando", "{} pessoas enviando", n),
        });
        let from = match self.also.len() {
            0 => self.from.clone(),
            n => tn!(n, "{} e mais 1 fonte", "{} e mais {n} fontes", self.from),
        };
        [self.size.map(size_text), seeds, day(self.at), Some(from)].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

fn host(address: &str) -> String {
    url::Url::parse(address).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned())).unwrap_or_default()
}

impl Downloads {
    pub(crate) fn search_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.seek;
        let term = s.field.read(cx).value().trim().to_owned();
        let going = s.left > 0;
        let turn = if going {
            Button::new("halt", t!("Parar")).icon(IconName::X).on_click(press(cx, Act::Halt))
        } else {
            Button::new("find", t!("Buscar")).kind(ButtonKind::Primary).disabled(term.is_empty()).on_click(press(cx, Act::Find { term }))
        };
        let subscribe = (!s.term.is_empty() && !going).then(|| Button::new("subscribe", t!("Assinar")).icon(IconName::Rss).on_click(press(cx, Act::Subscribe)));
        let head = row().child(div().flex_1().child(search_field(&s.field, t!("Limpar"), cx))).child(turn).children(subscribe);
        if s.asked == 0 {
            let on = s.on().count();
            let next = if s.loading { String::new() } else { tn!(on, "A busca vai a 1 fonte. Em Fontes você acrescenta outras.", "A busca vai a {} fontes. Em Fontes você muda quais.", on) };
            return v_flex().flex_1().min_h_0().gap(space::MD).child(head)
                .child(v_flex().flex_1().justify_center().child(empty_state(IconName::Search, t!("Busque em várias fontes de uma vez"), next, cx))
                    .child(row().justify_center().child(Button::new("to-sources", t!("Ver as fontes")).on_click(press(cx, Act::Go(seek::SOURCES))))))
                .into_any_element();
        }

        let f = &s.filter;
        let finders = s.finders();
        let from = f.source.as_ref().and_then(|id| finders.iter().position(|(i, _)| i == id)).map_or(0, |i| i + 1);
        let half = |e: Select| div().flex_1().min_w(px(150.)).child(e);
        let filters = h_flex().flex_wrap().gap(space::SM)
            .child(half(Select::new("kind", t!("Tipo"), words(Kind::ALL.map(|k| k.1), Some(t!("Todos os tipos"))), Some(f.kind.and_then(|k| Kind::ALL.iter().position(|a| a.0 == k)).map_or(0, |i| i + 1))).on_select(pick(cx, Act::Kind))))
            .child(half(Select::new("size", t!("Tamanho"), (0..SIZES.len()).map(size_name), Some(f.size)).on_select(pick(cx, Act::Size))))
            .child(half(Select::new("from", t!("Fonte"), std::iter::once(t!("Todas as fontes").to_owned()).chain(finders.iter().map(|f| f.1.clone())), Some(from)).on_select(pick(cx, Act::From))))
            .child(half(Select::new("order", t!("Ordem"), words(Order::ALL.map(|o| o.1), None), Order::ALL.iter().position(|o| o.0 == f.order)).on_select(pick(cx, Act::Order))))
            .child(Checkbox::new("alive", t!("Só o que alguém envia"), f.alive).on_change(pick(cx, |on| Act::Alive { on })))
            .child(Checkbox::new("group", t!("Juntar o mesmo release"), s.grouped).on_change(pick(cx, |on| Act::Group { on })));

        let answered = s.asked - s.left.min(s.asked);
        let hidden = s.hits.len() - s.shown.len();
        let count = tn!(s.shown.len(), "1 resultado", "{} resultados", s.shown.len());
        let count = if hidden > 0 { tf!("{count}, {hidden} escondidos pelos filtros") } else { count };
        let status = row()
            .child(section_label(count, cx))
            .child(div().flex_1())
            .children(going.then(|| muted(tf!("{answered} de {} fontes responderam", s.asked), cx)))
            .children(going.then(|| div().w(px(120.)).child(Progress::new("answers", t!("Fontes que responderam"), answered as f32 / s.asked.max(1) as f32))));

        let list = if s.shown.is_empty() {
            let (title, next) = match (going, s.hits.is_empty(), s.faults.len() == s.asked) {
                (true, ..) => (t!("Procurando"), String::new()),
                (_, false, _) => (t!("Os filtros esconderam tudo"), t!("Mude os filtros acima para ver o que foi encontrado.").to_owned()),
                (_, _, true) => (t!("Nenhuma fonte respondeu"), t!("Veja abaixo o motivo de cada uma.").to_owned()),
                _ => (t!("Nada foi encontrado"), t!("Tente menos palavras, ou ligue mais fontes.").to_owned()),
            };
            v_flex().flex_1().min_h_0().justify_center().child(empty_state(if going { IconName::Search } else { IconName::SearchX }, title, next, cx)).into_any_element()
        } else {
            uniform_list("hits", s.rows.len(), cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|n| this.seek.rows.get(n).copied()).map(|shown| this.hit(shown, cx)).collect::<Vec<_>>()
            })).flex_1().min_h_0().into_any_element()
        };

        let faults = (!s.faults.is_empty()).then(|| {
            let title = tn!(s.faults.len(), "1 fonte não respondeu", "{} fontes não responderam", s.faults.len());
            let shown = Disclosure::new("faults", title, s.faults_open).on_toggle(pick(cx, |open| Act::Faults { open }));
            if !s.faults_open {
                return shown;
            }
            let rows = s.faults.iter().enumerate().map(|(i, (id, name, why))| self.fault(i, id, name, why, cx)).collect::<Vec<_>>();
            let tall = px((rows.len() as f32 * FAULT).min(FAULT * 3.));
            shown.content(div().h(tall).child(ScrollArea::new("faults-list", v_flex().children(rows))))
        });
        let details = s.details.as_ref().map(|(at, got)| {
            let title = s.hits.get(*at).map(|h| h.title.clone()).unwrap_or_default();
            let inside = match got {
                None => muted(t!("Perguntando aos catálogos abertos..."), cx).into_any_element(),
                Some(Ok(None)) => muted(t!("Os catálogos abertos não conhecem este título."), cx).into_any_element(),
                Some(Err(why)) => muted(tf!("O catálogo não respondeu: {why}"), cx).into_any_element(),
                Some(Ok(Some(m))) => {
                    let page = m.page.clone();
                    v_flex().gap(space::XS)
                        .child(typography::BODY.apply(div()).child(match m.year { Some(y) => format!("{} ({y})", m.title), None => m.title.clone() }))
                        .children((!m.about.is_empty()).then(|| muted(m.about.clone(), cx)))
                        .child(row().child(muted(tf!("Fonte: {}", m.credit), cx)).child(div().flex_1())
                            .child(Button::new("meta-page", t!("Abrir no catálogo")).kind(ButtonKind::Ghost).icon(IconName::ExternalLink).on_click(move |_, _, cx| cx.open_url(&page))))
                        .into_any_element()
                }
            };
            card(cx).child(v_flex().gap(space::XS).child(section_label(title, cx)).child(inside))
        });
        v_flex().flex_1().min_h_0().gap(space::SM).child(head).child(filters).child(status).children(details).child(list).children(faults).into_any_element()
    }

    fn fault(&self, i: usize, id: &str, name: &str, why: &Fault, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let robots = matches!(why, Fault::Robots(_));
        row().h(px(FAULT)).pr(space::MD)
            .child(v_flex().flex_1().min_w_0().child(typography::BODY.apply(div()).truncate().child(name.to_owned())).child(muted(why.text(), cx)))
            .children(robots.then(|| Button::new(("site", i), t!("Abrir no navegador")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Site { id: id.to_owned() }))))
            .child(IconButton::new(("fix", i), IconName::Settings, tf!("Configurar {name}")).on_click(press(cx, Act::Source { id: id.to_owned() })))
    }

    fn hit(&self, shown: Shown, cx: &mut Context<Self>) -> AnyElement {
        let at = shown.hit;
        let h = &self.seek.hits[at];
        let taking = self.seek.taking.contains(&at);
        let click = cx.weak_entity();
        let group = self.seek.groups.get(shown.group).filter(|_| shown.first);
        let many = group.filter(|g| g.sources.len() > 1 || g.members.len() > 1).map(|g| {
            let open = self.seek.open.contains(&g.first);
            let text = tn!(g.sources.len(), "Em 1 fonte", "Em {} fontes", g.sources.len());
            Button::new(("expand", at), text).kind(ButtonKind::Ghost).icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }).on_click(press(cx, Act::Expand { hit: at }))
        });
        let traits = crate::release::Release::parse(&h.title).traits();
        let about = if traits.is_empty() { h.about() } else { format!("{} · {traits}", h.about()) };
        let item = ListRow::new(("hit", at), h.title.clone())
            .icon(h.icon())
            .subtitle(about)
            .trailing(row().gap(space::XS)
                .children(many)
                .children(h.verified.then(|| Badge::new(t!("Fonte verificada"), Tone::Success)))
                .children(h.rights.clone().map(|r| Badge::new(r, Tone::Neutral)))
                .children(h.private.then(|| Badge::new(t!("Privado"), Tone::Neutral)))
                .children(self.kept.metadata.then(|| IconButton::new(("details", at), IconName::Info, t!("Detalhes")).on_click(press(cx, Act::Details { hit: at }))))
                .children(h.page.is_some().then(|| IconButton::new(("page", at), IconName::ExternalLink, t!("Abrir a página")).on_click(press(cx, Act::Page { hit: at }))))
                .child(if taking { div().w(px(32.)).child(Spinner::new(t!("Lendo o torrent"))).into_any_element() } else { IconButton::new(("get", at), IconName::Download, t!("Baixar")).on_click(press(cx, Act::Get { hit: at })).into_any_element() }))
            .on_click(move |e, window, cx| if e.click_count() >= 2 {
                let _ = click.update(cx, |this, cx| this.send(Act::Get { hit: at }, window, cx));
            });
        // The others of the same release are under the first.
        if shown.first { item.into_any_element() } else { div().pl(space::LG).child(item).into_any_element() }
    }

    pub(crate) fn share_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let mine: Vec<&Item> = self.items.iter().filter(|i| i.mine).collect();
        let head = row()
            .child(div().flex_1().min_w_0().child(muted(t!("Os arquivos saem direto deste PC, e só enquanto este app está aberto. Quem tiver o link pode baixar e vê o endereço deste PC na internet."), cx)))
            .child(Button::new("give-files", t!("Compartilhar arquivos")).icon(IconName::Share2).kind(ButtonKind::Primary).on_click(press(cx, Act::Give { folder: false })))
            .child(Button::new("give-folder", t!("Uma pasta")).on_click(press(cx, Act::Give { folder: true })));
        let making = self.give.making.iter().enumerate().map(|(i, path)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            v_flex().gap(space::XS).child(typography::BODY.apply(div()).truncate().child(tf!("Preparando {name}"))).child(Progress::busy(("making", i), t!("Preparando")))
        }).collect::<Vec<_>>();
        let nothing = mine.is_empty() && making.is_empty() && !self.give.starting;
        let near = self.nearby;
        let rows = mine.into_iter().enumerate().map(|(i, item)| {
            let id = item.id.clone();
            let whole = matches!(item.state, State::Sharing | State::Whole | State::Checking);
            let state = match &item.state {
                State::Checking => t!("Conferindo os arquivos").to_owned(),
                State::Sharing => {
                    let (whom, sent) = (tn!(item.peers, "1 pessoa ligada", "{} pessoas ligadas", item.peers), size_text(item.sent));
                    if item.up > 0 { tf!("{}, {whom}, enviando {}/s, {sent} enviados", size_text(item.total), size_text(item.up)) } else { tf!("{}, {whom}, {sent} enviados", size_text(item.total)) }
                }
                State::Whole => tf!("{}, parado", size_text(item.total)),
                _ => t!("Os arquivos mudaram ou saíram do lugar. Tire da lista e compartilhe de novo.").to_owned(),
            };
            let on = matches!(item.state, State::Sharing | State::Checking);
            let mut menu = vec![
                MenuItem::new(t!("Salvar o arquivo .torrent")).icon(IconName::Save).on_click(press(cx, Act::SaveFile { id: id.clone() })),
                MenuItem::new(t!("Mostrar na pasta")).icon(IconName::FolderOpen).on_click(press(cx, Act::Show { id: id.clone() })),
            ];
            if near {
                menu.push(MenuItem::new(t!("Enviar a um aparelho por perto")).icon(IconName::Send).on_click(press(cx, Act::Near { id: id.clone() })));
            }
            menu.extend([MenuItem::separator(), MenuItem::new(t!("Tirar da lista")).icon(IconName::X).on_click(press(cx, Act::Remove { id: id.clone() }))]);
            let (pause, resume) = (Act::Pause { id: id.clone() }, Act::Resume { id: id.clone() });
            row().py(space::XS)
                .child(kit::Icon::new(if item.many { IconName::Folder } else { IconName::File }).text_color(p.text_muted))
                .child(v_flex().flex_1().min_w_0().child(typography::BODY.apply(div()).truncate().child(item.name.clone())).child(muted(state, cx)))
                .child(Button::new(("copy", i), t!("Copiar o link")).icon(IconName::Copy).disabled(!whole).on_click(press(cx, Act::CopyLink { id })))
                .child(Switch::new(("give", i), t!("Compartilhar"), on).bare().disabled(!whole).on_change(pick(cx, move |on| if on { resume.clone() } else { pause.clone() })))
                .child(MenuButton::new(("mine", i), t!("Mais ações"), menu).icon_only(IconName::Ellipsis))
                .into_any_element()
        }).collect::<Vec<_>>();
        let door = setting_group(t!("Ligações"), [
            SettingRow::new(t!("Aceitar que outros liguem para este PC"), Switch::new("accept", t!("Aceitar que outros liguem para este PC"), self.kept.accept).bare().on_change(pick(cx, |on| Act::Accept { on })))
                .about(t!("Desligado, só baixa de você quem também aceita ligações. Ligado, o app pede uma porta ao roteador, e o Windows pode perguntar se o firewall deixa.")).into_any_element(),
        ], cx);
        let body = v_flex().gap(space::MD)
            .children(making)
            .when(nothing, |d| d.child(div().h(px(260.)).child(empty_state(IconName::Share2, t!("Nada compartilhado"), t!("Escolha arquivos ou uma pasta, e mande o link a quem quiser. Eles não saem do lugar."), cx))))
            .when(!rows.is_empty(), |d| d.child(v_flex().children(rows)))
            .child(door);
        v_flex().flex_1().min_h_0().gap(space::MD).child(head).child(ScrollArea::new("share-page", body)).into_any_element()
    }

    pub(crate) fn sources_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.seek.pane {
            Some(Pane::Source(e)) => return self.source_page(e, cx),
            Some(Pane::Trackers(t)) => return self.tracking_page(t, cx),
            None => {}
        }
        let s = &self.seek;
        let on = s.on().count();
        let head = h_flex().flex_wrap().gap(space::SM)
            .child(div().flex_1().child(section_label(tn!(s.asks.len(), "{on} de 1 fonte ligada", "{on} de {} fontes ligadas", s.asks.len()), cx)))
            .child(Button::new("test-all", t!("Testar as ligadas")).disabled(on == 0 || !s.testing.is_empty()).on_click(press(cx, Act::TestAll)))
            .child(Button::new("trackers", t!("Rastreadores")).on_click(press(cx, Act::OpenTrackers)))
            .child(Button::new("new-feed", t!("Adicionar endereço")).on_click(press(cx, Act::NewFeed)))
            .child(Button::new("import", t!("Importar definições")).kind(ButtonKind::Primary).on_click(press(cx, Act::Import)));
        let list = uniform_list("sources", s.asks.len(), cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
            range.filter_map(|i| this.seek.asks.get(i).map(|a| this.source(i, a, cx))).collect::<Vec<_>>()
        })).flex_1().min_h_0();
        // Feeds of what may be shared freely, that come with the program and are off until the user adds them.
        let missing: Vec<_> = crate::sources::CATALOG.iter().filter(|c| s.ask(c.id).is_none()).collect();
        let catalog = (!missing.is_empty()).then(|| {
            let rows = missing.into_iter().enumerate().map(|(i, c)| {
                let id = c.id.to_owned();
                ListRow::new(("catalog", i), c.name).icon(IconName::BookOpen).subtitle(lang::say(c.about).to_owned())
                    .trailing(row().gap(space::XS).child(Badge::new(t!("Verificada"), Tone::Success)).child(Button::new(("catalog-add", i), t!("Adicionar")).on_click(press(cx, Act::CatalogAdd { id }))))
                    .into_any_element()
            }).collect::<Vec<_>>();
            Disclosure::new("catalog", t!("Catálogo verificado: conteúdo de livre distribuição"), true)
                .content(v_flex().child(muted(t!("Estes feeds vêm com o app e só são acessados depois que você os adiciona."), cx)).children(rows))
        });
        v_flex().flex_1().min_h_0().gap(space::SM)
            .child(muted(t!("Uma fonte é um site onde a busca procura. Importe definições no formato Cardigann (.yml), ou adicione o endereço Torznab de um programa que já reúne sites."), cx))
            .child(head)
            .child(list)
            .children(catalog)
            .into_any_element()
    }

    /// How a source is, in a few words, and whether that is good.
    fn health(&self, ask: &Ask) -> (String, Tone) {
        let id = &ask.source.id;
        if self.seek.testing.contains(id) {
            return (t!("Testando").into(), Tone::Neutral);
        }
        if ask.lacks_login() {
            return (t!("Precisa da sua conta no site").into(), Tone::Warning);
        }
        match (self.seek.went.get(id), &ask.source.checked) {
            (Some(Ok(0)), _) => (t!("Respondeu, sem resultados").into(), Tone::Success),
            (Some(Ok(n)), _) => (tn!(*n, "Funciona: 1 resultado", "Funciona: {} resultados", n), Tone::Success),
            (Some(Err(why)), _) => (why.text(), Tone::Danger),
            // What the last test said, also when it was before this start of the program.
            (None, Some(c)) if c.found.is_some() => (tf!("Funcionou no teste de {}", when_text(c.at)), Tone::Success),
            (None, Some(c)) => (tf!("Falhou no teste de {}: {}", when_text(c.at), c.fault), Tone::Danger),
            (None, None) => (String::new(), Tone::Neutral),
        }
    }

    fn source(&self, i: usize, ask: &Ask, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = ask.source.id.clone();
        let (health, tone) = self.health(ask);
        let (kind, site) = match &ask.how {
            How::Site(d) => (
                match d.definition.privacy {
                    Some(Privacy::Private) => t!("Privado"),
                    Some(Privacy::SemiPrivate) => t!("Semiprivado"),
                    _ => t!("Público"),
                },
                host(if ask.source.address.is_empty() { d.definition.links.first().map_or("", |l| l) } else { &ask.source.address }),
            ),
            How::Feed => (if ask.source.feed_kind == "rss" { "RSS" } else { "Torznab" }, host(&ask.source.address)),
        };
        let origin = if crate::sources::verified(&id) { Badge::new(t!("Verificada"), Tone::Success) } else { Badge::new(t!("Adicionada por você"), Tone::Neutral) };
        let open = Act::Source { id: id.clone() };
        ListRow::new(("source", i), ask.name.clone())
            .icon(if matches!(ask.how, How::Feed) { IconName::Link } else { IconName::Globe })
            .subtitle([kind.to_owned(), site].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", "))
            .trailing(row()
                .child(origin)
                .children((!health.is_empty()).then(|| Badge::new(health, tone)))
                .child(Switch::new(("use", i), tf!("Usar {}", ask.name), !ask.source.off).bare().on_change(pick(cx, move |on| Act::Use { id: id.clone(), on }))))
            .on_click(press(cx, open))
    }

    fn source_page(&self, e: &Edit, cx: &mut Context<Self>) -> AnyElement {
        let id = e.source.id.clone();
        let ask = self.seek.ask(&id);
        let title = ask.map(|a| a.name.clone()).unwrap_or_else(|| t!("Novo endereço").into());
        let (health, tone) = ask.map(|a| self.health(a)).unwrap_or_default();
        let testing = self.seek.testing.contains(&id);
        let robots = matches!(self.seek.went.get(&id), Some(Err(Fault::Robots(_))));
        let captcha = matches!(self.seek.went.get(&id), Some(Err(Fault::Captcha)));
        let head = row()
            .child(IconButton::new("back", IconName::ArrowLeft, t!("Voltar às fontes")).on_click(press(cx, Act::Back)))
            .child(typography::TITLE.apply(div()).flex_1().min_w_0().truncate().child(title))
            .children(ask.is_some().then(|| Button::new("site", t!("Abrir o site")).icon(IconName::ExternalLink).kind(ButtonKind::Ghost).on_click(press(cx, Act::Site { id: id.clone() }))))
            .children(ask.is_some().then(|| Button::new("test", t!("Testar")).disabled(testing).on_click(press(cx, Act::Test { id: id.clone() }))));
        let status = (!health.is_empty()).then(|| {
            let banner = Banner::new("health", health, tone);
            if robots { banner.action(Button::new("robots", t!("Abrir no navegador")).on_click(press(cx, Act::Site { id: id.clone() }))) } else { banner }
        });

        let mut fields: Vec<AnyElement> = Vec::new();
        let links: Vec<String> = match ask.map(|a| &a.how) {
            Some(How::Site(d)) => {
                let d = &d.definition;
                if !d.description.is_empty() {
                    fields.push(muted(d.description.clone(), cx).into_any_element());
                }
                d.links.clone()
            }
            _ => Vec::new(),
        };
        if e.source.feed {
            fields.push(Field::new(t!("Nome"), text_input(&e.name, cx)).into_any_element());
            fields.push(Field::new(t!("Endereço"), text_input(&e.address, cx)).hint(t!("O endereço Torznab que o outro programa mostra, como http://localhost:9696/1/api.")).into_any_element());
        } else {
            let own = links.len() + 1;
            let options = std::iter::once(t!("Escolher sozinho").to_owned()).chain(links.iter().cloned()).chain([t!("Outro endereço").to_owned()]);
            fields.push(Field::new(t!("Endereço"), Select::new("address", t!("Endereço"), options, Some(e.which)).on_select(pick(cx, Act::Address))).into_any_element());
            if e.which >= own {
                fields.push(Field::new(t!("Outro endereço"), text_input(&e.address, cx)).hint(t!("Seu login vai para este endereço. Use só um que seja mesmo do site.")).into_any_element());
            }
        }
        let rows = ask.map(Ask::rows).unwrap_or_else(|| Ask { source: e.source.clone(), how: How::Feed, name: String::new(), sessions: Default::default(), cats: Vec::new() }.rows());
        for (i, r) in rows.into_iter().enumerate() {
            let now = e.source.values.get(&r.name).cloned().unwrap_or_else(|| r.default.clone());
            let field = e.fields.iter().find(|f| f.0 == r.name).map(|f| &f.1);
            let name = r.name.clone();
            fields.push(match r.asks {
                Asks::Text => Field::new(r.label, div().children(field.map(|f| text_input(f, cx)))).into_any_element(),
                Asks::Secret => {
                    let clear = e.source.secrets.0.contains_key(&r.name).then(|| IconButton::new(("unset", i), IconName::Trash, tf!("Apagar: {}", r.label)).on_click(press(cx, Act::Unset { name })));
                    Field::new(r.label, row().child(div().flex_1().children(field.map(|f| password_field(f, cx)))).children(clear)).into_any_element()
                }
                Asks::Switch => Switch::new(("set", i), r.label, now == "true").on_change(pick(cx, move |on: bool| Act::Set { name: name.clone(), value: on.to_string() })).into_any_element(),
                Asks::One(options) => {
                    let at = options.iter().position(|o| o.0 == now);
                    let names: Vec<String> = options.iter().map(|o| o.1.clone()).collect();
                    Field::new(r.label.clone(), Select::new(("set", i), r.label, names, at).on_select(pick(cx, move |n: usize| Act::Set { name: name.clone(), value: options.get(n).map(|o| o.0.clone()).unwrap_or_default() }))).into_any_element()
                }
                Asks::Many(options) => {
                    let on: Vec<String> = now.split(',').filter(|v| !v.is_empty()).map(str::to_owned).collect();
                    let chips: Vec<(String, bool)> = options.iter().map(|o| (o.1.clone(), on.contains(&o.0))).collect();
                    Field::new(r.label.clone(), Chips::new(format!("set-{i}"), r.label, chips).on_toggle(pick(cx, move |n: usize| {
                        let value = options.iter().enumerate().filter(|(i, o)| on.contains(&o.0) != (*i == n)).map(|(_, o)| o.0.clone()).collect::<Vec<_>>().join(",");
                        Act::Set { name: name.clone(), value }
                    }))).into_any_element()
                }
                Asks::Told(text) => v_flex().child(typography::BODY.apply(div()).child(r.label)).child(muted(text, cx)).into_any_element(),
            });
        }
        let asks_picture = captcha.then(|| card(cx)
            .child(muted(t!("Este site pede o texto de uma imagem para entrar."), cx))
            .children(e.picture.clone().map(|p| img(p).h(px(80.)).object_fit(ObjectFit::Contain)))
            .child(row()
                .child(div().flex_1().child(text_input(&e.answer, cx)))
                .child(Button::new("picture", t!("Outra imagem")).on_click(press(cx, Act::Picture)))
                .child(Button::new("answer", t!("Entrar")).kind(ButtonKind::Primary).disabled(e.answer.read(cx).value().trim().is_empty()).on_click(press(cx, Act::Answer)))));
        let kept = e.fields.iter().any(|f| f.0 != "username") && !HIDES;
        let ours = sources::is_ours(&id);
        let body = v_flex().gap(space::MD).children(status).children(asks_picture).children(fields)
            .when(kept, |d| d.child(muted(t!("Neste sistema, senhas e chaves não são guardadas: valem até o app fechar."), cx)))
            .child(row()
                .children((!ours && !e.is_new).then(|| Button::new("forget", t!("Tirar esta fonte")).kind(ButtonKind::Danger).on_click(press(cx, Act::Forget { id }))))
                .child(div().flex_1())
                .child(Button::new("save", t!("Salvar")).kind(ButtonKind::Primary).on_click(press(cx, Act::Save))));
        v_flex().flex_1().min_h_0().gap(space::MD).child(head).child(ScrollArea::new("source-page", body)).into_any_element()
    }
}
