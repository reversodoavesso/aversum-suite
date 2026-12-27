//! The programs of the suite once it is installed: open, bring, take away, and the new versions. The wizard is for the first time, and for
//! what takes the place of Windows.

use apps::updates::{self, Choice, Shelf};
use gpui::{AnyElement, ElementId, PathPromptOptions};
use kit::{Answer, Banner, Dialog, MenuButton, MenuItem, ScrollArea, Spinner, Tabs, empty_state, setting_group, tokens::typography};
use suite::prelude::*;

use super::{
    catalog::{self, Beside, GROUPS, Item},
    pack::Pack,
    place,
    view::{Act, Setup},
    work::{self, Offer, Report, Source, Standing},
};

pub const UPDATES: usize = 1;

/// What the window of the programs knows, besides what the wizard does.
pub struct Central {
    /// What this program came with, or an installer that the user chose. None: versions come from their usual place.
    own: Source,
    /// It is on the screen, instead of the wizard.
    pub on: bool,
    pub tab: usize,
    /// 0 all, 1 installed, 2 not installed.
    pub shown: usize,
    pub search: Entity<InputState>,
    pub offer: Feed<Option<Offer>>,
    pub choice: Choice,
    /// A program that is about to go.
    pub leaving: Option<&'static Item>,
    /// Those that are installed beside the suite.
    pub beside: Vec<&'static Beside>,
    /// How the last work ended.
    pub last: Option<Report>,
    /// The search that is under way: an older one that ends later is not heard.
    turn: usize,
    _typing: gpui::Subscription,
}

impl Central {
    pub fn new(on: bool, own: Source, window: &mut Window, cx: &mut Context<Setup>) -> Self {
        let search = text_field(t!("Buscar aplicativo"), window, cx);
        let _typing = cx.observe(&search, |_, _, cx| cx.notify());
        Self { own, on, tab: 0, shown: 0, search, offer: Feed::Ready(None), choice: Choice::default(), leaving: None, beside: Vec::new(), last: None, turn: 0, _typing }
    }

    fn offered(&self) -> Option<&Offer> {
        self.offer.get().and_then(Option::as_ref)
    }

    /// A newer version, which the user has not taken yet.
    fn newer(&self) -> Option<&Offer> {
        self.offered().filter(|o| o.standing == Standing::Newer)
    }

    fn has(&self, id: &str) -> bool {
        self.offered().is_some_and(|o| o.has(id))
    }

    fn has_beside(&self, it: &Beside) -> bool {
        self.offered().is_some_and(|o| o.has_beside(it))
    }
}

/// Whether it has a window to open. The lock screen and the way in for agents have none.
fn opens(id: &str) -> bool {
    !["lock", "agent"].contains(&id)
}

impl Setup {
    /// Reads what there is to bring: from the source this program came with, or else from where new versions are.
    pub fn look_for_versions(&mut self, cx: &mut Context<Self>) {
        self.central.turn += 1;
        self.central.offer = Feed::Loading;
        let turn = self.central.turn;
        let own = self.central.own.clone();
        job(cx, || catalog::BESIDE.iter().filter(|b| b.installed(&place::root()).is_some()).collect(), |this, beside, _| this.central.beside = beside);
        job(cx, move || {
            let choice = Choice::load();
            if !matches!(own, Source::None) {
                return (choice, Ok(Offer::of(own)));
            }
            let Some(shelf) = choice.shelf() else { return (choice, Ok(None)) };
            match shelf.list() {
                Ok(list) => (Choice::change(|c| c.read = updates::now()), Ok(Offer::of(Source::Shelf(shelf, list)))),
                Err(e) => (choice, Err(e)),
            }
        }, move |this, (choice, offer), _| {
            if turn == this.central.turn {
                this.central.choice = choice;
                this.central.offer = Feed::from(offer);
            }
        });
    }

    fn keep_choice(&mut self, change: impl FnOnce(&mut Choice) + Send + 'static, cx: &mut Context<Self>) {
        job(cx, move || Choice::change(change), |this, choice, _| this.central.choice = choice);
    }

    /// The programs that are to be here, brought from the offer when it has them.
    fn work_on(&mut self, change: impl FnOnce(&mut work::Plan), bring: bool, cx: &mut Context<Self>) -> Outcome {
        let offer = self.central.offered().filter(|o| bring && o.standing != Standing::Older);
        let source = offer.map_or(Source::None, |o| o.source.clone());
        // As it is now: the settings of Windows may have changed meanwhile.
        let mut plan = work::present();
        change(&mut plan);
        plan.settle();
        self.plan = plan.clone();
        self.central.last = None;
        self.begin_work(cx, move |told| work::run(&source, &plan, told));
        done()
    }

    pub fn central_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let item = |id: &str| catalog::items().find(|i| i.id == id).ok_or_else(|| Refusal::Unknown(id.into()));
        match act {
            Act::Tab(tab) => self.central.tab = tab.min(UPDATES),
            Act::Show(which) => self.central.shown = which.min(2),
            Act::Launch { id } => {
                if let Some(beside) = catalog::find_beside(&id) {
                    let exe = beside.installed(&place::root()).ok_or(Refusal::Unknown(id))?;
                    launch(cx, move || std::process::Command::new(exe).spawn().map(drop));
                    return done();
                }
                let item = item(&id)?;
                if item.id == "dock" {
                    return self.act(Act::Open, window, cx);
                }
                let exe = catalog::installed(&place::root(), item.id).filter(|_| opens(item.id)).ok_or(Refusal::Unknown(id))?;
                launch(cx, move || std::process::Command::new(exe).spawn().map(drop));
            }
            Act::Add { id } => {
                let nowhere = t!("Não há de onde trazer este aplicativo. Escolha um lugar em Atualizações.");
                if let Some(beside) = catalog::find_beside(&id) {
                    let Some(source) = self.central.offered().filter(|o| o.has_beside(beside)).map(|o| o.source.clone()) else { return failed(nowhere) };
                    self.central.last = None;
                    self.begin_work(cx, move |told| work::add_beside(&source, beside, told));
                    return done();
                }
                let item = item(&id)?;
                if !self.central.has(item.id) {
                    return failed(nowhere);
                }
                return self.work_on(|p| { p.install.insert(item.id); }, true, cx);
            }
            Act::Place { id, on } => {
                let item = item(&id)?;
                return self.work_on(|p| if on && item.takes.is_some() { p.replace.insert(item.id); } else { p.replace.remove(item.id); }, false, cx);
            }
            Act::AskAway { id } => self.central.leaving = Some(match catalog::find_beside(&id) {
                Some(beside) => &beside.item,
                None => item(&id)?,
            }),
            Act::Away => {
                let Some(item) = self.central.leaving.take() else { return Err(Refusal::NeedsUser) };
                if let Some(beside) = catalog::find_beside(item.id) {
                    self.central.last = None;
                    self.begin_work(cx, move |told| work::remove_beside(beside, told));
                    return done();
                }
                return self.work_on(|p| { p.install.remove(item.id); }, false, cx);
            }
            Act::Update => {
                if self.central.offered().is_none_or(|o| !matches!(o.standing, Standing::Newer | Standing::Uneven | Standing::Beside)) {
                    return failed(t!("Não há nada para atualizar."));
                }
                let beside = self.central.offered().map(|o| o.beside.clone()).unwrap_or_default();
                return self.work_on(|p| p.beside = beside, true, cx);
            }
            Act::Check => {
                if self.central.choice.shelf().is_some() {
                    self.central.own = Source::None;
                }
                self.look_for_versions(cx);
            }
            Act::Tell(on) => {
                self.central.choice.quiet = !on;
                self.keep_choice(move |c| c.quiet = !on, cx);
            }
            Act::From { file } => {
                let prompt = if file { t!("Usar este instalador") } else { t!("Usar esta pasta") };
                let asked = cx.prompt_for_paths(PathPromptOptions { files: file, directories: !file, multiple: false, prompt: Some(prompt.into()) });
                cx.spawn(async move |this, cx| {
                    let Some(path) = chosen(&this, asked, cx).await.and_then(|mut p| p.pop()) else { return };
                    let _ = this.update(cx, |this, cx| if file { this.take_installer(path, cx) } else { this.take_folder(path, cx) });
                }).detach();
            }
            Act::Usual => job(cx, || Choice::change(|c| c.from = None), |this, _, cx| {
                this.central.own = Source::None;
                this.look_for_versions(cx);
            }),
            Act::Reopen => {
                let setup = place::root().join("setup.exe");
                launch(cx, move || std::process::Command::new(setup).spawn().map(drop));
                window.remove_window();
            }
            Act::RestartDock => {
                if let Some(last) = &mut self.central.last {
                    let root = place::root();
                    last.busy.retain(|f| !catalog::files("dock").iter().any(|(_, d)| root.join(d) == *f));
                }
                launch(cx, work::restart_dock);
            }
            Act::Heard => self.central.last = None,
            Act::Wizard { page } => {
                // It changes what is here. What is new comes by the other window.
                self.plan = work::present();
                self.was = self.plan.clone();
                self.source = Source::None;
                self.central.on = false;
                return self.act(Act::Go(page), window, cx);
            }
            _ => unreachable!("the others are the wizard's"),
        }
        done()
    }

    fn take_installer(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        job(cx, move || Pack::open(&path), |this, read, cx| match read {
            Ok(Some(pack)) if !pack.trusted => cx.emit(Note::Refused(Refusal::Failed(t!("A assinatura deste instalador não confere. Ele não veio de quem faz a suíte.").into()))),
            Ok(Some(pack)) => {
                this.central.own = Source::Pack(pack);
                this.look_for_versions(cx);
            }
            Ok(None) => cx.emit(Note::Refused(Refusal::Failed(t!("Este arquivo não é um instalador da suíte.").into()))),
            Err(e) => {
                eprintln!("{e:#}");
                cx.emit(Note::Refused(Refusal::Failed(t!("Este instalador está incompleto. Baixe de novo.").into())));
            }
        });
    }

    fn take_folder(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        // One that is not a place of versions is not kept.
        job(cx, move || Shelf::Folder(path.clone()).list().map(|_| Choice::change(|c| c.from = Some(path.display().to_string()))), |this, read, cx| match read {
            Ok(_) => {
                this.central.own = Source::None;
                this.look_for_versions(cx);
            }
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(e))),
        });
    }

    fn program(&self, item: &'static Item, cx: &mut Context<Self>) -> AnyElement {
        let id = || item.id.to_string();
        let named = |what: &str| ElementId::Name(format!("{what}-{}", item.id).into());
        let here = self.was.install.contains(item.id);
        let control = h_flex().gap(space::SM);
        let control = if here {
            let on = self.was.replace.contains(item.id);
            let changes = self.central.newer().is_some_and(|o| o.change.contains(item.id));
            let place = item.takes.map(|_| MenuItem::new(t!("Usar no lugar do Windows")).checked(on).on_click(press(cx, Act::Place { id: id(), on: !on })));
            let menu = place.into_iter().chain([MenuItem::new(t!("Remover")).icon(IconName::Trash).danger().on_click(press(cx, Act::AskAway { id: id() }))]).collect();
            control
                .when(changes, |d| d.child(Badge::new(t!("Versão nova"), Tone::Accent)))
                .when(on, |d| d.child(Badge::new(t!("No lugar do Windows"), Tone::Neutral)))
                .when(opens(item.id), |d| d.child(Button::new(named("open"), t!("Abrir")).compact().on_click(press(cx, Act::Launch { id: id() }))))
                .child(MenuButton::new(named("more"), tf!("Mais ações para {}", lang::say(item.name)), menu).icon_only(IconName::Ellipsis))
        } else {
            let size = self.central.offered().and_then(|o| o.source.size(item.id)).map(size_text).unwrap_or_default();
            control.child(muted(size, cx))
                .child(Button::new(named("add"), t!("Instalar")).compact().disabled(!self.central.has(item.id)).on_click(press(cx, Act::Add { id: id() })))
        };
        SettingRow::new(lang::say(item.name), control).about(lang::say(item.about)).icon(item.icon).into_any_element()
    }

    /// One that is not of the suite: it comes alone, and takes no place of Windows.
    fn companion(&self, it: &'static Beside, here: bool, cx: &mut Context<Self>) -> AnyElement {
        let item = &it.item;
        let id = || item.id.to_string();
        let named = |what: &str| ElementId::Name(format!("{what}-{}", item.id).into());
        let control = h_flex().gap(space::SM);
        let control = if here {
            let changes = self.central.offered().is_some_and(|o| matches!(o.standing, Standing::Newer | Standing::Beside) && o.beside.contains(item.id));
            let menu = vec![MenuItem::new(t!("Remover")).icon(IconName::Trash).danger().on_click(press(cx, Act::AskAway { id: id() }))];
            control
                .when(changes, |d| d.child(Badge::new(t!("Versão nova"), Tone::Accent)))
                .child(Button::new(named("open"), t!("Abrir")).compact().on_click(press(cx, Act::Launch { id: id() })))
                .child(MenuButton::new(named("more"), tf!("Mais ações para {}", lang::say(item.name)), menu).icon_only(IconName::Ellipsis))
        } else {
            let size = self.central.offered().and_then(|o| o.source.beside_size(it)).map(size_text).unwrap_or_default();
            control.child(muted(size, cx)).child(Button::new(named("add"), t!("Instalar")).compact().on_click(press(cx, Act::Add { id: id() })))
        };
        SettingRow::new(lang::say(item.name), control).about(lang::say(item.about)).icon(item.icon).into_any_element()
    }

    /// What the user has to know, on both pages.
    fn banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(last) = &self.central.last {
            for (i, why) in last.failed.iter().enumerate() {
                out.push(Banner::new(("failed", i), why.clone(), Tone::Warning).on_close(t!("Fechar"), dismiss(cx)).into_any_element());
            }
            let root = place::root();
            let (dock, others): (Vec<_>, Vec<_>) = last.to_reopen(&root).into_iter().partition(|i| i.id == "dock");
            if last.setup_changed(&root) {
                out.push(Banner::new("setup-changed", t!("A Central também mudou. Abra de novo para ver a versão nova."), Tone::Neutral)
                    .action(Button::new("reopen", t!("Abrir de novo")).compact().on_click(press(cx, Act::Reopen))).into_any_element());
            }
            if !dock.is_empty() {
                out.push(Banner::new("dock-changed", t!("O Dock ainda é o antigo até reiniciar."), Tone::Neutral)
                    .action(Button::new("restart-dock", t!("Reiniciar o Dock")).compact().on_click(press(cx, Act::RestartDock))).into_any_element());
            }
            if !others.is_empty() {
                let names = others.iter().map(|i| lang::say(i.name)).collect::<Vec<_>>().join(", ");
                out.push(Banner::new("others-changed", tf!("Estavam abertos e mudam quando você fechar e abrir de novo: {names}."), Tone::Neutral).on_close(t!("Fechar"), dismiss(cx)).into_any_element());
            }
        }
        out
    }

    fn programs_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = self.banners(cx);
        if let Some(offer) = self.central.newer() {
            out.push(Banner::new("newer", tf!("Saiu o {} {}", apps::SUITE, offer.version), Tone::Accent)
                .action(Button::new("see-newer", t!("Ver o que mudou")).compact().on_click(press(cx, Act::Tab(UPDATES)))).into_any_element());
        }
        let typed = apps::fold(&self.central.search.read(cx).value());
        let named = |i: &Item| typed.trim().is_empty() || apps::fold(&format!("{} {}", lang::say(i.name), lang::say(i.about))).contains(typed.trim());
        let fits = |i: &&Item| {
            let kept = match self.central.shown { 1 => self.was.install.contains(i.id), 2 => !self.was.install.contains(i.id), _ => true };
            kept && named(i)
        };
        let mut found = false;
        for group in &GROUPS {
            let mut rows: Vec<_> = group.items.iter().filter(fits).map(|i| self.program(i, cx)).collect();
            for b in catalog::BESIDE.iter().filter(|b| b.group == group.name && named(&b.item)) {
                let here = self.central.beside.iter().any(|h| h.item.id == b.item.id);
                // One that is not here is shown when it can be brought.
                if if here { self.central.shown != 2 } else { self.central.shown != 1 && self.central.has_beside(b) } {
                    rows.push(self.companion(b, here, cx));
                }
            }
            if !rows.is_empty() {
                found = true;
                out.push(setting_group(lang::say(group.name), rows, cx).into_any_element());
            }
        }
        if !found {
            let (head, about) = if typed.trim().is_empty() && self.central.shown == 2 { (t!("Tudo instalado"), t!("Você já tem todos os aplicativos da suíte.")) } else { (t!("Nada encontrado"), t!("Tente outro nome ou outro filtro.")) };
            out.push(empty_state(IconName::LayoutGrid, head, about, cx).into_any_element());
        } else if self.central.shown != 1 && self.central.offered().is_none() && catalog::items().any(|i| !self.was.install.contains(i.id)) {
            out.push(muted(t!("Para instalar os que faltam, escolha em Atualizações de onde eles vêm."), cx).into_any_element());
        }
        out
    }

    fn version_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let check = || Button::new("check", t!("Procurar agora")).compact();
        let here = self.version.clone().unwrap_or_else(|| "?".into());
        let mut rows = vec![SettingRow::new(format!("{} {here}", apps::SUITE), muted(tf!("{} de {} aplicativos", self.was.install.len(), catalog::items().count()), cx)).icon(IconName::LayoutGrid).into_any_element()];
        let row = match &self.central.offer {
            Feed::Loading => h_flex().py(space::XS).child(Spinner::new(t!("Procurando versão nova"))).into_any_element(),
            Feed::Failed(why) => SettingRow::new(t!("Não foi possível procurar"), check().on_click(press(cx, Act::Check))).about(why.clone()).icon(IconName::TriangleAlert).into_any_element(),
            Feed::Ready(None) => SettingRow::new(t!("Nenhum lugar para procurar versões"), div()).about(t!("Escolha abaixo uma pasta ou um instalador.")).icon(IconName::Info).into_any_element(),
            Feed::Ready(Some(o)) => {
                let (n, bytes) = (o.change.len() + o.beside.len(), size_text(o.bytes));
                let update = |text| Button::new("update", text).on_click(press(cx, Act::Update));
                match o.standing {
                    Standing::Newer => SettingRow::new(tf!("Saiu o {} {}", apps::SUITE, o.version), update(t!("Atualizar")).kind(ButtonKind::Primary))
                        .about(tn!(n, "Muda 1 aplicativo, {bytes}", "Mudam {n} aplicativos, {bytes}")).icon(IconName::Download).into_any_element(),
                    Standing::Beside => {
                        let names: Vec<_> = o.besides().map(|(b, version)| tf!("Saiu o {} {}", lang::say(b.item.name), version)).collect();
                        SettingRow::new(names.join(", "), update(t!("Atualizar")).kind(ButtonKind::Primary))
                            .about(tn!(n, "Muda 1 aplicativo, {bytes}", "Mudam {n} aplicativos, {bytes}")).icon(IconName::Download).into_any_element()
                    }
                    Standing::Same => SettingRow::new(t!("Tudo em dia"), check().on_click(press(cx, Act::Check))).about(tf!("A versão {} é a mais nova.", o.version)).icon(IconName::CircleCheck).into_any_element(),
                    Standing::Uneven => SettingRow::new(t!("Alguns arquivos não são os desta versão"), update(t!("Reparar")))
                        .about(tn!(n, "Troca 1 aplicativo, {bytes}", "Troca {n} aplicativos, {bytes}")).icon(IconName::Wrench).into_any_element(),
                    Standing::Older => SettingRow::new(tf!("O que há ali é o {}, mais antigo que o instalado", o.version), check().on_click(press(cx, Act::Check)))
                        .about(t!("Nada é trazido de uma versão mais antiga.")).icon(IconName::Info).into_any_element(),
                }
            }
        };
        rows.push(row);
        rows
    }

    fn updates_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = self.banners(cx);
        out.push(setting_group(t!("Versão"), self.version_rows(cx), cx).into_any_element());
        if let Some(offer) = self.central.newer() {
            let notes = offer.source.notes().trim().to_owned();
            if !notes.is_empty() {
                out.push(setting_group(t!("O que mudou"), [typography::BODY.apply(div()).child(kit::prose(notes)).into_any_element()], cx).into_any_element());
            }
        }
        let choice = &self.central.choice;
        let from = match choice.shelf() {
            Some(Shelf::Folder(dir)) => dir.display().to_string(),
            Some(Shelf::Web(address)) => address,
            None => t!("Nenhum lugar escolhido").into(),
        };
        // An installer that is in use now, instead of that place.
        let from = match self.central.offered().map(|o| &o.source) {
            Some(Source::Pack(pack)) => pack.exe.display().to_string(),
            Some(Source::Folder(dir)) => dir.display().to_string(),
            _ => from,
        };
        let mut places = vec![
            MenuItem::new(t!("Uma pasta com versões")).icon(IconName::FolderOpen).on_click(press(cx, Act::From { file: false })),
            MenuItem::new(t!("Um instalador baixado")).icon(IconName::Package).on_click(press(cx, Act::From { file: true })),
        ];
        if choice.from.is_some() || !matches!(self.central.own, Source::None) && choice.shelf().is_some() {
            places.push(MenuItem::new(t!("O lugar de sempre")).icon(IconName::RotateCcw).on_click(press(cx, Act::Usual)));
        }
        out.push(setting_group(t!("Procura"), [
            SettingRow::new(t!("Avisar quando sair uma versão nova"), Switch::new("tell", t!("Avisar quando sair uma versão nova"), !choice.quiet).bare().on_change(pick(cx, Act::Tell)))
                .about(t!("O Dock confere uma vez por dia. Nada é instalado sem você pedir.")).icon(IconName::Bell).into_any_element(),
            SettingRow::new(t!("De onde vêm as versões"), MenuButton::new("from", t!("Escolher"), places)).about(from).icon(IconName::HardDrive).into_any_element(),
        ], cx).into_any_element());
        out.push(setting_group(t!("Suíte inteira"), [
            SettingRow::new(t!("Lugar do Windows"), Button::new("places", t!("Escolher")).compact().on_click(press(cx, Act::Wizard { page: 1 })))
                .about(t!("O que abre no lugar dos aplicativos do Windows, e quais deles remover")).icon(IconName::AppWindow).into_any_element(),
            SettingRow::new(tf!("Desinstalar o {}", apps::SUITE), Button::new("leave", t!("Desinstalar tudo")).compact().on_click(press(cx, Act::Leaving(true))))
                .about(t!("Seus arquivos e ajustes ficam no computador")).icon(IconName::Trash).into_any_element(),
        ], cx).into_any_element());
        out
    }

    fn away(&self, item: &'static Item, cx: &mut Context<Self>) -> Dialog {
        let me = cx.entity();
        let alone = self.removed.iter().filter_map(|r| catalog::find_native(&r.package)).find(|n| n.ours == Some(item.id)).map(|n| lang::say(n.name));
        let text = match alone {
            Some(name) => tf!("O do Windows já foi removido ({name}), e não sobra nenhum. Dá para devolver em Lugar do Windows. Seus arquivos e ajustes ficam."),
            None if self.was.replace.contains(item.id) => t!("O do Windows volta ao lugar dele. Seus arquivos e ajustes ficam.").into(),
            None => t!("Seus arquivos e ajustes ficam.").into(),
        };
        Dialog::new("away", tf!("Remover {}?", lang::say(item.name)), t!("Remover")).text(text).cancel(t!("Cancelar")).danger()
            .on_answer(move |answer, window, cx| me.update(cx, |this, cx| {
                if answer == Answer::Confirm { this.send(Act::Away, window, cx) } else { this.central.leaving = None }
                cx.notify();
            }))
    }

    pub fn central(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = Tabs::new("pages", self.central.tab).tab_with(IconName::LayoutGrid, t!("Aplicativos")).tab_with(IconName::RefreshCw, t!("Atualizações")).on_select(pick(cx, Act::Tab));
        let head = (self.central.tab != UPDATES).then(|| h_flex().flex_shrink_0().gap(space::MD).px(space::LG).pt(space::MD)
            .child(div().flex_1().min_w_0().child(search_field(&self.central.search, t!("Limpar"), cx)))
            .child(Segmented::new("shown", [t!("Todos"), t!("Instalados"), t!("Disponíveis")], self.central.shown).on_select(pick(cx, Act::Show))));
        let body = if self.central.tab == UPDATES { self.updates_page(cx) } else { self.programs_page(cx) };
        v_flex().size_full().min_h_0()
            .child(div().flex_shrink_0().px(space::LG).pt(space::SM).child(tabs))
            .children(head)
            .child(div().flex_1().min_h_0().child(ScrollArea::new(("central", self.central.tab), v_flex().p(space::LG).gap(space::MD).children(body))))
            .children(self.central.leaving.map(|item| self.away(item, cx)))
            .into_any_element()
    }
}

fn dismiss(cx: &Context<Setup>) -> impl Fn(&mut Window, &mut gpui::App) + use<> {
    let this = cx.weak_entity();
    move |window, cx| {
        let _ = this.update(cx, |this, cx| this.send(Act::Heard, window, cx));
    }
}
