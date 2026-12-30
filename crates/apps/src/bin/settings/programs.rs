//! The programs: what is installed, new versions, what can be installed, and what opens what.

use super::*;
use rf_win::control::{
    features::{self, OptionalFeature},
    programs::{self, Program},
    winget::{self, Offer},
};
use suite::common::size_text;

/// Kinds of file, by one of each.
const KINDS: [(&str, &str, IconName); 7] = [
    ("html", m!("Páginas da web"), IconName::Globe),
    ("pdf", "PDF", IconName::File),
    ("jpg", m!("Imagens"), IconName::Image),
    ("mp4", m!("Vídeos"), IconName::Video),
    ("mp3", m!("Músicas"), IconName::Music),
    ("txt", m!("Textos"), IconName::FileText),
    ("zip", m!("Compactados"), IconName::Archive),
];

pub struct Programs {
    view: usize,
    field: Entity<InputState>,
    all: Feed<Vec<Program>>,
    /// Being read for the first time.
    reading: bool,
    /// `None` until it is looked for.
    updates: Option<Feed<Vec<Offer>>>,
    found: Option<Feed<Vec<Offer>>>,
    features: Option<Feed<Vec<OptionalFeature>>>,
    /// What opens each of [`KINDS`].
    openers: Vec<String>,
    /// By its identifier.
    chosen: Option<String>,
    /// What is being installed or taken away: one at a time, as Windows' installer wants it.
    busy: Option<String>,
    _field: gpui::Subscription,
}

impl Programs {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Settings>) -> Self {
        let field = text_field(t!("Buscar aplicativo"), window, cx);
        let _field = cx.observe(&field, |_, _, cx| cx.notify());
        Self { view: 0, field, all: Feed::Loading, reading: false, updates: None, found: None, features: None, openers: Vec::new(), chosen: None, busy: None, _field }
    }

    fn text(&self, cx: &gpui::App) -> String {
        self.field.read(cx).value().trim().to_owned()
    }

    fn installed(&self, cx: &gpui::App) -> Vec<&Program> {
        let wanted = apps::fold(&self.text(cx));
        self.all.get().into_iter().flatten().filter(|p| {
            let all = apps::fold(&format!("{} {}", p.name, p.maker));
            wanted.split_whitespace().all(|w| all.contains(w))
        }).collect()
    }

    fn offers(&self) -> &[Offer] {
        let feed = if self.view == 1 { &self.updates } else { &self.found };
        feed.as_ref().and_then(|f| f.get()).map_or(&[], |v| v.as_slice())
    }

    fn filtered_features(&self, cx: &gpui::App) -> Vec<&OptionalFeature> {
        let wanted = apps::fold(&self.text(cx));
        self.features.as_ref().and_then(|f| f.get()).into_iter().flatten().filter(|f| {
            let all = apps::fold(&format!("{} {}", f.caption, f.name));
            wanted.split_whitespace().all(|w| all.contains(w))
        }).collect()
    }

    /// The identifiers of the rows on screen.
    fn ids(&self, cx: &gpui::App) -> Vec<String> {
        match self.view {
            0 => self.installed(cx).iter().map(|p| p.id.clone()).collect(),
            4 => self.filtered_features(cx).iter().map(|f| f.name.clone()).collect(),
            _ => self.offers().iter().map(|o| o.id.clone()).collect(),
        }
    }
}

/// `20260131` as people here write it.
fn date(kept: &str) -> String {
    match (kept.len(), kept.get(..4), kept.get(4..6), kept.get(6..8)) {
        (8, Some(y), Some(m), Some(d)) if kept.bytes().all(|b| b.is_ascii_digit()) => format!("{d}/{m}/{y}"),
        _ => String::new(),
    }
}

impl Settings {
    pub(super) fn enter_programs(&mut self, cx: &mut Context<Self>) {
        self.read_programs(cx);
        job(cx, || {
            KINDS.iter().map(|k| rf_win::fileinfo::opens_with(Path::new(&format!("x.{}", k.0))).unwrap_or_default()).collect()
        }, |this, openers, _| this.programs.openers = openers);
    }

    fn read_programs(&mut self, cx: &mut Context<Self>) {
        self.programs.reading = true;
        job(cx, programs::list, |this, all, _| (this.programs.all, this.programs.reading) = (Feed::Ready(all), false));
    }

    /// The installed programs, for one that asks. They are read with their page, or now.
    pub(super) fn listed(&mut self, cx: &mut Context<Self>) -> Result<&[Program], Refusal> {
        if self.programs.all.get().is_none() {
            if !self.programs.reading {
                self.read_programs(cx);
            }
            return failed(t!("Ainda está sendo lido. Peça de novo em um instante."));
        }
        Ok(self.programs.all.get().map_or(&[], |all| all))
    }

    fn look_for_updates(&mut self, cx: &mut Context<Self>) {
        self.programs.updates = Some(Feed::Loading);
        job(cx, winget::updates, |this, all, _| this.programs.updates = Some(offers(all)));
    }

    fn get_program(&mut self, id: String, update: bool, cx: &mut Context<Self>) {
        self.programs.busy = Some(id.clone());
        job(cx, move || winget::get(&id, update), move |this, done, cx| {
            this.programs.busy = None;
            match done {
                Ok(()) => {
                    this.read_programs(cx);
                    if update {
                        this.look_for_updates(cx);
                    }
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O winget não terminou: {e}").into()))),
            }
        });
    }

    fn read_features(&mut self, cx: &mut Context<Self>) {
        self.programs.features = Some(Feed::Loading);
        job(cx, features::list, |this, done, _| {
            this.programs.features = Some(match done {
                Ok(all) => Feed::Ready(all),
                Err(e) => {
                    eprintln!("features: {e}");
                    Feed::Failed(t!("Não foi possível ler os recursos do Windows.").into())
                }
            });
        });
    }

    pub(super) fn programs_act(&mut self, act: Act, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::ProgramsView(view) => {
                self.programs.view = view.min(4);
                self.programs.chosen = None;
                if self.programs.view == 4 && self.programs.features.is_none() {
                    self.read_features(cx);
                }
            }
            Act::ChooseProgram(row) => self.programs.chosen = self.programs.ids(cx).get(row).cloned(),
            Act::Programs => return Ok(self.listed(cx)?.iter().map(|p| serde_json::json!({ "id": p.id, "name": p.name, "version": p.version, "maker": p.maker })).collect()),
            Act::RefreshFeatures => self.read_features(cx),
            _ if self.programs.busy.is_some() => return Err(Refusal::Failed(t!("Espere o outro aplicativo terminar.").into())),
            Act::ToggleFeature { name, enable } => {
                self.programs.busy = Some(name.clone());
                job(cx, move || features::set_enabled(&name, enable), move |this, done, cx| {
                    this.programs.busy = None;
                    match done {
                        Ok(_) => cx.emit(Note::Done(t!("Recurso atualizado. Pode ser necessário reiniciar o computador.").into())),
                        Err(e) if e == "declined" => cx.emit(Note::Refused(Refusal::Failed(t!("Ação cancelada pelo usuário.").into()))),
                        Err(e) => {
                            eprintln!("dism failed: {e}");
                            cx.emit(Note::Refused(Refusal::Failed(t!("O DISM não conseguiu alterar o recurso.").into())));
                        }
                    }
                    this.read_features(cx);
                });
            }
            Act::Uninstall { id } => {
                let Some(way) = self.listed(cx)?.iter().find(|p| p.id == id).map(|p| p.way.clone()) else { return Err(Refusal::Unknown(id)) };
                self.programs.busy = Some(id);
                job(cx, move || programs::uninstall(&way), |this, done, cx| {
                    this.programs.busy = None;
                    if let Err(e) = done {
                        cx.emit(Note::Refused(Refusal::Failed(tf!("Não foi desinstalado: {e}").into())));
                    }
                    this.read_programs(cx);
                });
            }
            Act::LookForUpdates => self.look_for_updates(cx),
            Act::FindProgram { name } => {
                self.programs.found = Some(Feed::Loading);
                self.programs.chosen = None;
                job(cx, move || winget::find(&name), |this, all, _| this.programs.found = Some(offers(all)));
            }
            Act::UpdateProgram { id } | Act::InstallProgram { id } if !winget::is_id(&id) => return Err(Refusal::Unknown(id)),
            Act::UpdateProgram { id } => self.get_program(id, true, cx),
            Act::InstallProgram { id } => self.get_program(id, false, cx),
            _ => {}
        }
        done()
    }

    /// Its lists scroll by themselves.
    pub(super) fn programs_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = &self.programs;
        let views = Segmented::new("programs-view", [t!("Instalados"), t!("Atualizações"), t!("Instalar"), t!("App padrão"), t!("Recursos do Windows")], this.view).on_select(pick(cx, Act::ProgramsView));
        let field = || search_field(&this.field, t!("Limpar"), cx);
        let text = this.text(cx);
        let mut top = h_flex().flex_shrink_0().gap(space::SM).flex_wrap().child(views);
        if this.view == 0 || this.view == 2 || this.view == 4 {
            top = top.child(div().flex_1().min_w(px(180.)).child(field()));
        }
        match this.view {
            1 => top = top.child(Button::new("look-for-updates", t!("Procurar")).disabled(matches!(this.updates, Some(Feed::Loading))).on_click(press(cx, Act::LookForUpdates))),
            2 => top = top.child(Button::new("find-program", t!("Buscar")).disabled(text.is_empty() || matches!(this.found, Some(Feed::Loading))).on_click(press(cx, Act::FindProgram { name: text }))),
            4 => top = top.child(Button::new("refresh-features", t!("Atualizar")).icon(IconName::RefreshCw).disabled(matches!(this.features, Some(Feed::Loading))).on_click(press(cx, Act::RefreshFeatures))),
            _ => {}
        }
        let at = this.chosen.as_ref().and_then(|id| this.ids(cx).iter().position(|i| i == id));
        let id = this.chosen.clone().filter(|_| at.is_some()).unwrap_or_default();
        let idle = at.is_some() && this.busy.is_none();
        let offers = |feed: &Option<Feed<Vec<Offer>>>, title: &'static str, next: &'static str, none: &'static str, cx: &mut Context<Self>| match feed {
            None => empty_state(IconName::Download, title, next, cx).into_any_element(),
            Some(Feed::Ready(all)) if all.is_empty() => empty_state(IconName::Check, none, "", cx).into_any_element(),
            Some(feed) => feed.show(IconName::Download, cx, |all| {
                let rows = all.iter().map(|o| vec![o.name.clone().into(), o.new.clone().into(), o.now.clone().into(), o.id.clone().into()]).collect();
                table("offers", title, &[(t!("Nome"), 0.), (t!("Versão"), 120.), (t!("Instalada"), 120.), (t!("Identificação"), 200.)], rows, at, pick(cx, Act::ChooseProgram))
            }),
        };
        let (body, button) = match this.view {
            0 => (
                this.all.show(IconName::Package, cx, |_| {
                    let rows = this.installed(cx).iter().map(|p| {
                        let size = if p.size > 0 { size_text(p.size) } else { String::new() };
                        vec![p.name.clone().into(), p.maker.clone().into(), p.version.clone().into(), size.into(), date(&p.installed).into()]
                    }).collect();
                    table("programs", t!("Aplicativos instalados"), &[(t!("Nome"), 0.), (t!("De quem"), 150.), (t!("Versão"), 110.), (t!("Tamanho"), 84.), (t!("Desde"), 96.)], rows, at, pick(cx, Act::ChooseProgram))
                }),
                Some(Button::new("uninstall", t!("Desinstalar")).kind(ButtonKind::Danger).disabled(!idle).on_click(press(cx, Act::Uninstall { id }))),
            ),
            1 => (
                offers(&this.updates, t!("Novas versões"), t!("O winget, do Windows, procura versões novas do que está instalado."), t!("Tudo está atualizado"), cx),
                Some(Button::new("update-program", t!("Atualizar")).disabled(!idle).on_click(press(cx, Act::UpdateProgram { id }))),
            ),
            2 => (
                offers(&this.found, t!("Aplicativos novos"), t!("Busque pelo nome no catálogo do winget, do Windows."), t!("Nada com esse nome"), cx),
                Some(Button::new("install-program", t!("Instalar")).disabled(!idle).on_click(press(cx, Act::InstallProgram { id }))),
            ),
            3 => {
                let rows = KINDS.iter().zip(this.openers.iter().map(Some).chain(std::iter::repeat(None))).map(|(&(kind, name, icon), opener)| {
                    let now = match opener { None => "", Some(o) if o.is_empty() => t!("Nenhum aplicativo"), Some(o) => o };
                    SettingRow::new(lang::say(name), muted(now.to_owned(), cx).text_right()).about(format!(".{kind}")).icon(icon).into_any_element()
                });
                let choose = SettingRow::new(t!("Mudar o app padrão"), Button::new("choose-default", t!("Abrir no Windows")).on_click(press(cx, Act::OpenInWindows { page: "ms-settings:defaultapps".into() })))
                    .about(t!("O Windows só aceita a troca feita por você, na página dele"));
                (kit::ScrollArea::new("defaults", v_flex().child(setting_group(t!("O que abre o quê"), rows.chain([choose.into_any_element()]).collect::<Vec<_>>(), cx))).into_any_element(), None)
            }
            _ => {
                let selected_feature = this.chosen.as_ref().and_then(|name| {
                    this.features.as_ref().and_then(|f| f.get()).and_then(|all| all.iter().find(|x| x.name == *name))
                });
                let button = Some(match selected_feature {
                    Some(feat) => {
                        let enable = !feat.enabled;
                        Button::new("toggle-feature", if enable { t!("Ativar recurso") } else { t!("Desativar recurso") })
                            .kind(if enable { ButtonKind::Primary } else { ButtonKind::Secondary })
                            .disabled(this.busy.is_some())
                            .on_click(press(cx, Act::ToggleFeature { name: feat.name.clone(), enable }))
                    }
                    None => Button::new("toggle-feature", t!("Ativar recurso")).disabled(true),
                });
                let body = match &this.features {
                    None => empty_state(IconName::SlidersHorizontal, t!("Recursos do Windows"), t!("Carregando recursos opcionais do sistema."), cx).into_any_element(),
                    Some(feed) => feed.show(IconName::SlidersHorizontal, cx, |_| {
                        let list = this.filtered_features(cx);
                        if list.is_empty() {
                            return empty_state(IconName::Search, t!("Nenhum recurso"), t!("Tente outro nome."), cx).into_any_element();
                        }
                        let rows = list.iter().map(|f| {
                            vec![
                                f.caption.clone().into(),
                                f.name.clone().into(),
                                if f.enabled { t!("Ativado") } else { t!("Desativado") }.into(),
                            ]
                        }).collect();
                        table(
                            "features",
                            t!("Recursos do Windows"),
                            &[(t!("Nome"), 0.), (t!("Identificação"), 240.), (t!("Estado"), 110.)],
                            rows,
                            at,
                            pick(cx, Act::ChooseProgram),
                        ).into_any_element()
                    }),
                };
                (body, button)
            }
        };
        let busy = this.busy.is_some().then(|| h_flex().gap(space::SM).child(Spinner::new(t!("Trabalhando"))).child(muted(t!("Trabalhando. O instalador pode pedir algo em outra janela."), cx)));
        let foot = button.map(|b| h_flex().flex_shrink_0().gap(space::SM).child(div().flex_1().children(busy)).child(b).into_any_element());
        let body = v_flex().flex_1().min_h_0().child(body).on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
            let id = this.programs.chosen.clone().filter(|id| this.programs.view == 0 && this.programs.busy.is_none() && this.programs.ids(cx).contains(id));
            if e.keystroke.key == "delete" && !e.keystroke.modifiers.modified() && let Some(id) = id {
                cx.stop_propagation();
                this.send(Act::Uninstall { id }, window, cx);
            }
        }));
        [top.into_any_element(), body.into_any_element()].into_iter().chain(foot).collect()
    }
}

fn offers(read: Result<Vec<Offer>, String>) -> Feed<Vec<Offer>> {
    match read {
        Ok(all) => Feed::Ready(all),
        Err(e) => {
            eprintln!("winget: {e}");
            Feed::Failed(t!("O winget não respondeu. Ele vem com o Instalador de Aplicativo, do Windows.").into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::date;

    #[test]
    fn a_date_that_is_not_one_is_not_shown() {
        assert_eq!([date("20260131"), date("1/31/2026"), date(""), date("abcdefgh")], ["31/01/2026", "", "", ""]);
    }
}
