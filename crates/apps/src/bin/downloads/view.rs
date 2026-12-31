//! The window: what comes, what is ready, and the preferences.

use gpui::{ExternalPaths, InteractiveElement, uniform_list};
use kit::{Checkbox, ContextMenu, History, MenuButton, MenuItem, Palette, Piece, Pieces, Progress, ScrollArea, Select, empty_state, text_input, tokens::typography};

use super::*;
use crate::tree::Mark;

/// How many ticks the picture of the speed goes back.
pub const HISTORY: usize = 60;
const ROW: f32 = 36.;

fn heading(name: &str, about: String, action: Option<Button>, cx: &gpui::App) -> impl IntoElement + use<> {
    row().child(section_label(name.to_owned(), cx)).child(div().flex_1().child(muted(about, cx))).children(action)
}

impl Downloads {
    fn choice(&self, choice: &Choice, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tree = &choice.tree;
        let (many, chosen) = (choice.found.files.len(), tree.chosen().len());
        let size = size_text(tree.bytes());
        let words = if many == 1 { size } else { tn!(many, "{chosen} de 1 arquivo, {size}", "{chosen} de {many} arquivos, {size}") };
        let sorts = self.kept.sorts.all();
        let into = choice.into.clone().unwrap_or_else(|| self.kept.place(&choice.sort));
        let rows = tree.rows();
        let tall = (rows.len() as f32).min(9.) * ROW;
        let hashes = &choice.found.hashes;
        let numbers = match (&hashes.version, &hashes.v2) {
            (crate::swarm::Version::Hybrid, Some(v2)) => tf!("Híbrido (v1 e v2). Info hash v1 {}, v2 {v2}", hashes.v1),
            _ => tf!("Versão 1. Info hash {}", hashes.v1),
        };
        kit::card(cx)
            .child(typography::BODY.apply(div()).font_weight(gpui::FontWeight::SEMIBOLD).truncate().child(tf!("Baixar {}?", choice.found.name)))
            .child(muted(words, cx))
            .child(div().truncate().child(muted(numbers, cx)))
            .when(many > 1, |d| d
                .child(Checkbox::new("all", t!("Todos os arquivos"), chosen == many).mixed(chosen > 0 && chosen < many).on_change(pick(cx, |on| Act::All { on })))
                .child(uniform_list("files", rows.len(), cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                    let Some(tree) = this.choices.first().map(|c| &c.tree) else { return Vec::new() };
                    range.filter_map(|r| rows.get(r).copied()).filter(|n| *n < tree.nodes.len()).map(|n| {
                        let (node, mark) = (&tree.nodes[n], tree.mark(n));
                        ListRow::new(("node", n), node.name.clone())
                            .branch(node.depth, node.is_folder().then(|| tree.is_open(n)))
                            .on_toggle(pick(cx, move |open| Act::Fold { node: n, open }))
                            .leading(Checkbox::new(("mark", n), node.name.clone(), mark == Mark::All).mixed(mark == Mark::Some).bare().on_change(pick(cx, move |on| Act::Mark { node: n, on })))
                            .trailing(muted(size_text(node.bytes), cx))
                    }).collect::<Vec<_>>()
                })).h(px(tall))))
            .child(row()
                .child(div().w(px(180.)).child(Select::new("sort", t!("Categoria"), sorts.iter().map(|s| s.1.clone()), sorts.iter().position(|s| s.0 == choice.sort)).on_select(pick(cx, Act::Sort))))
                .child(div().flex_1().min_w_0().child(muted(tf!("Vai para {}", into.display()), cx)))
                .child(Button::new("into", t!("Outra pasta")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Into))))
            .children(choice.into.is_some().then(|| {
                let name = self.kept.sorts.name(&choice.sort).unwrap_or_default();
                Checkbox::new("always", tf!("Usar sempre esta pasta para {name}"), choice.always).on_change(pick(cx, |on| Act::Always { on }))
            }))
            .child(row().justify_end()
                .child(Button::new("drop", t!("Cancelar")).on_click(press(cx, Act::Drop)))
                .child(Button::new("take", t!("Baixar")).kind(ButtonKind::Primary).disabled(chosen == 0).on_click(press(cx, Act::Take))))
    }

    /// One that is still coming.
    fn coming(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::get(cx);
        let id = item.id.clone();
        let mut menu = vec![
            MenuItem::new(t!("Mostrar na pasta")).icon(IconName::FolderOpen).disabled(item.path.as_os_str().is_empty()).on_click(press(cx, Act::Show { id: id.clone() })),
            MenuItem::new(t!("Cancelar o download")).icon(IconName::X).on_click(press(cx, Act::Remove { id: id.clone() })),
        ];
        menu.extend(self.link_menu(item, cx));
        let turn = match item.state {
            State::Going | State::Checking => IconButton::new(("pause", i), IconName::Pause, t!("Parar")).on_click(press(cx, Act::Pause { id: id.clone() })),
            State::Queued => IconButton::new(("pause", i), IconName::Pause, t!("Tirar da fila")).on_click(press(cx, Act::Pause { id: id.clone() })),
            _ => IconButton::new(("resume", i), IconName::Play, t!("Continuar")).on_click(press(cx, Act::Resume { id: id.clone() })),
        };
        let watch = (self.player && item.watch.is_some()).then(|| IconButton::new(("watch", i), IconName::Video, t!("Assistir enquanto baixa")).on_click(press(cx, Act::Watch { id })));
        let part = if item.total > 0 { item.done as f32 / item.total as f32 } else { 0. };
        let bar = match &item.shape {
            _ if item.searching() && item.done == 0 => Progress::busy(("bar", i), t!("Procurando")).into_any_element(),
            Shape::Split(parts) if !parts.is_empty() => Pieces::split(("bar", i), t!("Baixado"), part, parts.iter().map(|s| {
                let long = (s.end - s.start).max(1) as f32;
                Piece { share: long, full: s.done as f32 / long, live: s.live }
            })).into_any_element(),
            Shape::Map(cells) if !cells.is_empty() => Pieces::map(("bar", i), t!("Baixado"), part, cells.clone()).into_any_element(),
            _ if item.total == 0 && item.state == State::Going => Progress::busy(("bar", i), t!("Baixando")).into_any_element(),
            _ => Progress::new(("bar", i), t!("Baixado"), part).into_any_element(),
        };
        v_flex().gap(space::XS).py(space::XS)
            .child(row()
                .child(kit::Icon::new(if item.torrent { IconName::Magnet } else { IconName::FileDown }).text_color(p.text_muted))
                .child(v_flex().flex_1().min_w_0()
                    .child(typography::BODY.apply(div()).truncate().child(item.name.clone()))
                    .child(muted(item.about(), cx)))
                .children(self.sort_of(item))
                .children(watch)
                .child(turn)
                .child(MenuButton::new(("more", i), t!("Mais ações"), menu).icon_only(IconName::Ellipsis)))
            .child(bar)
    }

    /// One that is whole, also while it is sent on.
    fn ready(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = item.id.clone();
        let (show, open) = (Act::Show { id: id.clone() }, Act::Start { id: id.clone() });
        let mut menu = vec![
            MenuItem::new(t!("Abrir")).icon(IconName::Play).disabled(item.missing).on_click(press(cx, open.clone())),
            MenuItem::new(t!("Mostrar na pasta")).icon(IconName::FolderOpen).disabled(item.missing).on_click(press(cx, show.clone())),
            MenuItem::new(t!("Tirar da lista")).icon(IconName::X).on_click(press(cx, Act::Remove { id: id.clone() })),
        ];
        menu.extend(self.ready_menu(item, cx));
        menu.extend(self.torrent_menu(item, cx));
        menu.extend([
            MenuItem::separator(),
            MenuItem::new(t!("Mandar para a Lixeira")).icon(IconName::Trash).keys("Del").danger().disabled(item.missing).on_click(press(cx, Act::Erase { id: id.clone() })),
        ]);
        let sharing = item.state == State::Sharing;
        let missing = item.missing;
        let click = cx.weak_entity();
        let line = ListRow::new(("ready", i), item.name.clone())
            .icon(if item.torrent { IconName::FolderDown } else { IconName::FileCheck })
            .subtitle(item.about())
            .selected(self.picked.as_deref() == Some(&item.id))
            .trailing(row().gap(space::XS)
                .children(self.sort_of(item))
                .children(sharing.then(|| IconButton::new(("stop", i), IconName::Pause, t!("Parar de enviar")).on_click(press(cx, Act::Pause { id: id.clone() }))))
                .children((!missing).then(|| IconButton::new(("show", i), IconName::FolderOpen, t!("Mostrar na pasta")).on_click(press(cx, show))))
                .child(IconButton::new(("forget", i), IconName::X, t!("Tirar da lista")).on_click(press(cx, Act::Remove { id: id.clone() }))))
            .on_click(move |e, window, cx| {
                let act = if e.click_count() >= 2 && !missing { open.clone() } else { Act::Pick { id: id.clone() } };
                let _ = click.update(cx, |this, cx| this.send(act, window, cx));
            });
        ContextMenu::new(("menu", i), tf!("Ações de {}", item.name), line, menu)
    }

    fn sort_of(&self, item: &Item) -> Option<Badge> {
        self.kept.sorts.name(&item.sort).map(|name| Badge::new(name, Tone::Neutral))
    }

    /// Which folder each category has.
    fn categories(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sorts = &self.kept.sorts;
        let mut rows = vec![SettingRow::new(t!("Uma pasta para cada categoria"), Button::new("sort-each", t!("Usar pastas")).disabled(sorts.all().iter().all(|s| s.0 == "other" || sorts.folder(&s.0).is_some())).on_click(press(cx, Act::SortEach)))
            .about(t!("Cada download vai para a pasta da sua categoria, dentro da pasta de downloads. As que você já escolheu não mudam.")).into_any_element()];
        for (n, (id, name)) in sorts.all().into_iter().enumerate() {
            let folder = sorts.folder(&id);
            let about = folder.map_or_else(|| t!("Na pasta de downloads").to_owned(), |f| f.display().to_string());
            let own = sorts.own.iter().any(|o| o.id == id);
            let drop = if own {
                Some(IconButton::new(("sort-forget", n), IconName::Trash, tf!("Apagar a categoria {name}")).on_click(press(cx, Act::SortForget { id: id.clone() })))
            } else {
                folder.map(|_| IconButton::new(("sort-back", n), IconName::Undo2, tf!("Voltar {name} para a pasta de downloads")).on_click(press(cx, Act::SortBack { id: id.clone() })))
            };
            let control = row().gap(space::XS).children(drop).child(Button::new(("sort-folder", n), t!("Mudar")).on_click(press(cx, Act::SortFolder { id })));
            rows.push(SettingRow::new(name, control).about(about).into_any_element());
        }
        let empty = self.sort_name.read(cx).value().trim().is_empty();
        v_flex().gap(space::SM)
            .child(kit::setting_group(t!("Categorias"), rows, cx))
            .child(row().child(div().flex_1().child(text_input(&self.sort_name, cx))).child(Button::new("sort-new", t!("Criar categoria")).disabled(empty).on_click(press(cx, Act::SortNew))))
    }

    fn preferences(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let speeds = LIMITS.map(|l| if l == 0 { t!("Sem limite").to_owned() } else { format!("{l} MB/s") });
        v_flex().gap(space::MD)
            .child(kit::setting_group(t!("Downloads"), [
                SettingRow::new(t!("Pasta"), Button::new("folder", t!("Mudar")).on_click(press(cx, Act::Folder))).about(self.kept.folder().display().to_string()).into_any_element(),
                SettingRow::new(t!("Velocidade"), Select::new("limit", t!("Velocidade"), speeds, Some(self.kept.limit)).on_select(pick(cx, Act::Limit))).into_any_element(),
                SettingRow::new(t!("Continuar com a janela fechada"), Switch::new("stay", t!("Continuar com a janela fechada"), !self.kept.quit).bare().on_change(pick(cx, |on| Act::Stay { on })))
                    .about(if HIDES { t!("O Downloads termina o que está baixando e depois fecha sozinho.") } else { t!("Fechar a janela só a minimiza. Feche de novo para parar os downloads e sair.") }).into_any_element(),
            ], cx))
            .child(self.queue_prefs(cx))
            .child(self.swarm_prefs(cx))
            .child(self.categories(cx))
            .child(kit::setting_group(t!("Torrents"), [
                SettingRow::new(t!("Enviar depois de pronto"), Select::new("share", t!("Enviar depois de pronto"), SHARES.map(|s| lang::say(s).to_owned()), Some(self.kept.sharing())).on_select(pick(cx, Act::Share)))
                    .about(t!("Enquanto um torrent baixa, partes dele são enviadas a outros, e quem participa vê o endereço deste PC na internet.")).into_any_element(),
                SettingRow::new(t!("Avisar quando um torrent começa e termina"), Switch::new("notices", t!("Avisar quando um torrent começa e termina"), !self.kept.quiet).bare().on_change(pick(cx, |on| Act::Notices { on }))).into_any_element(),
            ], cx))
            .child(kit::setting_group(t!("Busca"), [
                SettingRow::new(t!("Detalhes de catálogos abertos"), Switch::new("metadata", t!("Detalhes de catálogos abertos"), self.kept.metadata).bare().on_change(pick(cx, |on| Act::Metadata { on })))
                    .about(t!("Ligado, o botão Detalhes de um resultado pergunta o nome dele ao Wikidata, à Open Library ou ao MusicBrainz. Só o título vai, só quando você pede, e a resposta fica guardada neste PC.")).into_any_element(),
            ], cx))
    }
}

impl Render for Downloads {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let typed = !self.field.read(cx).value().trim().is_empty();
        let choice = self.choices.first().map(|c| self.choice(c, cx).into_any_element());
        let there = self.there();
        // All again when there is nothing to choose between any more: the choice is not shown then.
        let among = self.among.as_ref().filter(|_| there.len() > 1).and_then(|a| there.iter().position(|s| s.0 == *a));
        let shown = |i: &&Item| !i.mine && among.is_none_or(|n| there[n].0 == i.sort || (i.sort.is_empty() && !i.ready()));
        let coming: Vec<&Item> = self.items.iter().filter(|i| !i.ready()).filter(shown).collect();
        let mut ready: Vec<&Item> = self.items.iter().filter(|i| i.ready()).filter(shown).collect();
        ready.sort_by_key(|i| (i.state != State::Sharing, std::cmp::Reverse(i.ended)));
        let reading = self.looking > 0 || !self.waiting.is_empty();

        let down: u64 = coming.iter().map(|i| i.down).sum();
        let top = self.speeds.iter().copied().max().unwrap_or(0) as f32 * 1.35;
        // A slow download stays low in the picture.
        let top = top.max(1024. * 1024.);
        let speed = (!self.speeds.is_empty()).then(|| {
            let values: Vec<f32> = self.speeds.iter().map(|s| *s as f32 / top).collect();
            v_flex().gap(space::XS)
                .child(row().child(section_label(t!("Velocidade"), cx)).child(div().flex_1()).child(typography::TITLE.apply(div()).child(format!("{}/s", size_text(down)))))
                .child(div().h(px(56.)).child(History::new("speed", t!("Velocidade no último minuto"), values, HISTORY, move |back, v| {
                    let when = if back == 0 { t!("agora").to_owned() } else { tf!("há {back} s") };
                    tf!("{}/s, {when}", size_text((v * top) as u64)).into()
                })))
        });

        let count = match self.items.iter().filter(|i| !i.ready() && !i.mine).count() {
            0 => t!("Downloads").to_owned(),
            n => format!("{} ({n})", t!("Downloads")),
        };
        let subs = match self.subs.unread() {
            0 => t!("Assinaturas").to_owned(),
            n => format!("{} ({n})", t!("Assinaturas")),
        };
        let tabs = kit::Tabs::new("tabs", if self.prefs { usize::MAX } else { self.tab })
            .tab_with(IconName::Search, t!("Buscar")).tab_with(IconName::Download, count).tab_with(IconName::Share2, t!("Compartilhar")).tab_with(IconName::Globe, t!("Fontes de busca")).tab_with(IconName::Rss, subs)
            .on_select(pick(cx, Act::Go));
        let prefs = if self.prefs { (IconName::ArrowLeft, t!("Voltar")) } else { (IconName::Settings, t!("Preferências")) };
        let window = column().id("drop-here").drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(p.hover))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.drop_in(files.paths(), cx)))
            .child(row().child(div().flex_1().child(tabs)).child(IconButton::new("prefs", prefs.0, prefs.1).on_click(press(cx, Act::Prefs))));
        let reads = reading.then(|| v_flex().gap(space::XS).child(muted(t!("Lendo o torrent. De um link magnet, isso pode levar um minuto."), cx)).child(Progress::busy("reading", t!("Lendo o torrent"))));
        if self.prefs {
            return window.child(ScrollArea::new("page", self.preferences(cx)));
        }
        if self.tab != seek::LIST {
            let page = match self.tab {
                seek::SHARE => self.share_tab(cx),
                seek::SOURCES => self.sources_tab(cx),
                seek::SUBS => self.subs_tab(cx),
                _ => self.search_tab(cx),
            };
            // What was asked for from the results is answered here, and the results stay.
            return window.children(choice).children(reads).child(page);
        }
        let body = {
            let nothing = coming.is_empty() && ready.is_empty() && choice.is_none() && !reading && !self.starting;
            let about = match ready.len() {
                0 => String::new(),
                n => {
                    let size = size_text(ready.iter().map(|i| i.total).sum());
                    let free = self.free.map(|f| tf!(", {} livres no disco", size_text(f))).unwrap_or_default();
                    format!("{n}, {size}{free}")
                }
            };
            // It would also take off what is not shown.
            let clear = (!ready.is_empty() && among.is_none()).then(|| Button::new("clear", t!("Limpar a lista")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Clear)));
            let count = if coming.is_empty() { String::new() } else { coming.len().to_string() };
            let which = match self.after {
                None => 0,
                Some(system::after::After::Sleep) => 1,
                Some(system::after::After::ShutDown) => 2,
            };
            let after = MenuButton::new("after", t!("Ao terminar"), [t!("Não fazer nada"), t!("Suspender o PC"), t!("Desligar o PC")].into_iter().enumerate()
                .map(|(n, label)| MenuItem::new(label).checked(n == which).on_click(press(cx, Act::After(n)))).collect()).compact();
            v_flex().gap(space::MD)
                .children(self.queue_banners(cx))
                .children(choice)
                .children(speed)
                .children(reads)
                .when(nothing, |d| d.child(div().h(px(320.)).child(empty_state(IconName::Download, t!("Nenhum download"), t!("Cole um endereço ou um link magnet acima, ou solte aqui um arquivo .torrent."), cx))))
                .when(!coming.is_empty(), |d| d.child(v_flex().child(row().child(div().flex_1().child(heading(t!("Baixando"), count, None, cx))).child(after))
                    .children(coming.iter().enumerate().map(|(i, item)| self.coming(i, item, cx).into_any_element()).collect::<Vec<_>>())))
                .when(!ready.is_empty(), |d| d.child(v_flex().id("ready-list").child(heading(t!("Prontos"), about, clear, cx))
                    .children(ready.iter().enumerate().map(|(i, item)| self.ready(i, item, cx).into_any_element()).collect::<Vec<_>>())
                    .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                        let whole = this.picked.clone().filter(|id| this.items.iter().any(|i| i.id == *id && i.ready() && !i.missing));
                        if e.keystroke.key == "delete" && !e.keystroke.modifiers.modified() && let Some(id) = whole {
                            cx.stop_propagation();
                            this.send(Act::Erase { id }, window, cx);
                        }
                    }))))
                .into_any_element()
        };
        let sorts = std::iter::once(t!("Categoria automática").to_owned()).chain(self.kept.sorts.all().into_iter().map(|s| s.1));
        let next = self.next.as_ref().and_then(|n| self.kept.sorts.all().iter().position(|s| s.0 == *n)).map_or(0, |n| n + 1);
        window
            .child(row()
                .child(div().flex_1().child(text_input(&self.field, cx)))
                .child(div().w(px(210.)).child(Select::new("next", t!("Categoria"), sorts, Some(next)).on_select(pick(cx, Act::Next))))
                .child(Button::new("add", t!("Baixar")).kind(ButtonKind::Primary).disabled(!typed).on_click(cx.listener(|this, _, window, cx| this.from_field(window, cx))))
                .children(self.ytdlp().filter(|_| typed).map(|_| Button::new("grab", t!("Vídeo da página")).icon(IconName::Video).on_click(press(cx, Act::Grab))))
                .child(IconButton::new("open", IconName::FolderOpen, t!("Abrir um arquivo .torrent")).on_click(press(cx, Act::Open))))
            .children((there.len() > 1).then(|| h_flex().child(div().w(px(210.)).child(Select::new("among", t!("Mostrar"), std::iter::once(t!("Todas as categorias").to_owned()).chain(there.iter().map(|s| s.1.clone())), Some(among.map_or(0, |n| n + 1))).on_select(pick(cx, Act::Among))))))
            .child(ScrollArea::new("page", body))
    }
}
