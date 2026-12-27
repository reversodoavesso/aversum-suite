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
        let rows = tree.rows();
        let tall = (rows.len() as f32).min(9.) * ROW;
        kit::card(cx)
            .child(typography::BODY.apply(div()).font_weight(gpui::FontWeight::SEMIBOLD).truncate().child(tf!("Baixar {}?", choice.found.name)))
            .child(muted(words, cx))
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
            .child(row().justify_end()
                .child(Button::new("drop", t!("Cancelar")).on_click(press(cx, Act::Drop)))
                .child(Button::new("take", t!("Baixar")).kind(ButtonKind::Primary).disabled(chosen == 0).on_click(press(cx, Act::Take))))
    }

    /// One that is still coming.
    fn coming(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::get(cx);
        let id = item.id.clone();
        let menu = vec![
            MenuItem::new(t!("Mostrar na pasta")).icon(IconName::FolderOpen).disabled(item.path.as_os_str().is_empty()).on_click(press(cx, Act::Show { id: id.clone() })),
            MenuItem::new(t!("Cancelar o download")).icon(IconName::X).on_click(press(cx, Act::Remove { id: id.clone() })),
        ];
        let turn = match item.state {
            State::Going | State::Checking => IconButton::new(("pause", i), IconName::Pause, t!("Parar")).on_click(press(cx, Act::Pause { id: id.clone() })),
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
                .children(watch)
                .child(turn)
                .child(MenuButton::new(("more", i), t!("Mais ações"), menu).icon_only(IconName::Ellipsis)))
            .child(bar)
    }

    /// One that is whole, also while it is sent on.
    fn ready(&self, i: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = item.id.clone();
        let (show, open) = (Act::Show { id: id.clone() }, Act::Start { id: id.clone() });
        let menu = vec![
            MenuItem::new(t!("Abrir")).icon(IconName::Play).disabled(item.missing).on_click(press(cx, open.clone())),
            MenuItem::new(t!("Mostrar na pasta")).icon(IconName::FolderOpen).disabled(item.missing).on_click(press(cx, show.clone())),
            MenuItem::new(t!("Tirar da lista")).icon(IconName::X).on_click(press(cx, Act::Remove { id: id.clone() })),
            MenuItem::separator(),
            MenuItem::new(t!("Mandar para a Lixeira")).icon(IconName::Trash).keys("Del").danger().disabled(item.missing).on_click(press(cx, Act::Erase { id: id.clone() })),
        ];
        let sharing = item.state == State::Sharing;
        let missing = item.missing;
        let click = cx.weak_entity();
        let line = ListRow::new(("ready", i), item.name.clone())
            .icon(if item.torrent { IconName::FolderDown } else { IconName::FileCheck })
            .subtitle(item.about())
            .selected(self.picked.as_deref() == Some(&item.id))
            .trailing(row().gap(space::XS)
                .children(sharing.then(|| IconButton::new(("stop", i), IconName::Pause, t!("Parar de enviar")).on_click(press(cx, Act::Pause { id: id.clone() }))))
                .children((!missing).then(|| IconButton::new(("show", i), IconName::FolderOpen, t!("Mostrar na pasta")).on_click(press(cx, show))))
                .child(IconButton::new(("forget", i), IconName::X, t!("Tirar da lista")).on_click(press(cx, Act::Remove { id: id.clone() }))))
            .on_click(move |e, window, cx| {
                let act = if e.click_count() >= 2 && !missing { open.clone() } else { Act::Pick { id: id.clone() } };
                let _ = click.update(cx, |this, cx| this.send(act, window, cx));
            });
        ContextMenu::new(("menu", i), tf!("Ações de {}", item.name), line, menu)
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
            .child(kit::setting_group(t!("Torrents"), [
                SettingRow::new(t!("Enviar depois de pronto"), Select::new("share", t!("Enviar depois de pronto"), SHARES.map(|s| lang::say(s).to_owned()), Some(self.kept.sharing())).on_select(pick(cx, Act::Share)))
                    .about(t!("Enquanto um torrent baixa, partes dele são enviadas a outros, e quem participa vê o endereço deste PC na internet.")).into_any_element(),
                SettingRow::new(t!("Avisar quando um torrent começa e termina"), Switch::new("notices", t!("Avisar quando um torrent começa e termina"), !self.kept.quiet).bare().on_change(pick(cx, |on| Act::Notices { on }))).into_any_element(),
            ], cx))
    }
}

impl Render for Downloads {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let typed = !self.field.read(cx).value().trim().is_empty();
        let choice = self.choices.first().map(|c| self.choice(c, cx).into_any_element());
        let coming: Vec<&Item> = self.items.iter().filter(|i| !i.ready()).collect();
        let mut ready: Vec<&Item> = self.items.iter().filter(|i| i.ready()).collect();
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

        let body = if self.prefs { self.preferences(cx).into_any_element() } else {
            let nothing = coming.is_empty() && ready.is_empty() && choice.is_none() && !reading && !self.starting;
            let about = match ready.len() {
                0 => String::new(),
                n => {
                    let size = size_text(ready.iter().map(|i| i.total).sum());
                    let free = self.free.map(|f| tf!(", {} livres no disco", size_text(f))).unwrap_or_default();
                    format!("{n}, {size}{free}")
                }
            };
            let clear = (!ready.is_empty()).then(|| Button::new("clear", t!("Limpar a lista")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Clear)));
            let count = if coming.is_empty() { String::new() } else { coming.len().to_string() };
            v_flex().gap(space::MD)
                .children(choice)
                .children(speed)
                .when(reading, |d| d.child(v_flex().gap(space::XS).child(muted(t!("Lendo o torrent. De um link magnet, isso pode levar um minuto."), cx)).child(Progress::busy("reading", t!("Lendo o torrent")))))
                .when(nothing, |d| d.child(div().h(px(320.)).child(empty_state(IconName::Download, t!("Nenhum download"), t!("Cole um endereço ou um link magnet acima, ou solte aqui um arquivo .torrent."), cx))))
                .when(!coming.is_empty(), |d| d.child(v_flex().child(heading(t!("Baixando"), count, None, cx))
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
        let prefs = if self.prefs { (IconName::ArrowLeft, t!("Voltar à lista")) } else { (IconName::Settings, t!("Preferências")) };
        column().id("drop-here").drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(p.hover))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.drop_in(files.paths(), cx)))
            .child(row()
                .child(div().flex_1().child(text_input(&self.field, cx)))
                .child(Button::new("add", t!("Baixar")).kind(ButtonKind::Primary).disabled(!typed).on_click(cx.listener(|this, _, window, cx| this.from_field(window, cx))))
                .child(IconButton::new("open", IconName::FolderOpen, t!("Abrir um arquivo .torrent")).on_click(press(cx, Act::Open)))
                .child(IconButton::new("prefs", prefs.0, prefs.1).on_click(press(cx, Act::Prefs))))
            .child(ScrollArea::new("page", body))
    }
}
