//! The window: one page for each choice, one to check them all, and the work.

use std::{collections::BTreeMap, time::Duration};

use gpui::{AnyElement, ElementId, FontWeight};
use kit::{Banner, Checkbox, Icon, Palette, Progress as Bar, ScrollArea, Spinner, Steps, empty_state, setting_group, tokens::{icon, typography}};
use rf_win::control::{defaults::Status as DefaultStatus, programs::Packaged};
use suite::prelude::*;

use super::{
    catalog::{self, GROUPS, Item, NATIVES, Native, Risk},
    central::{Central, UPDATES},
    place,
    registry,
    work::{self, Plan, Removed, Report, Source, Told},
};

acts! {
    Go(usize),
    /// 0 all, 1 the essential, 2 none.
    Preset(usize),
    Install { id: String, on: bool },
    Replace { id: String, on: bool },
    ReplaceAll(bool),
    Remove { package: String, on: bool },
    Understood(bool),
    Start,
    StartAndRemove,
    BringBack { package: String },
    Leaving(bool),
    Uninstall,
    Defaults,
    AppDefaults { id: String },
    ShellMode(bool),
    Open,
    Close,
    /// Gives up what has not changed anything yet.
    Stop,
    // Of the window of the programs, in `central.rs`.
    Tab(usize),
    Show(usize),
    Launch { id: String },
    Add { id: String },
    Place { id: String, on: bool },
    AskAway { id: String },
    Away,
    Update,
    Check,
    Tell(bool),
    AutoUpdate(bool),
    OpenRelease,
    From { file: bool },
    FromUrl,
    SaveUrl,
    CancelUrl,
    Usual,
    Reopen,
    RestartDock,
    Heard,
    Wizard { page: usize },
}

const PAGES: [&str; 5] = [m!("Aplicativos"), m!("Substituições"), m!("Apps do Windows"), m!("Conferir"), m!("Pronto")];
const CHECK: usize = 3;
const DONE: usize = 4;

enum Stage {
    Choosing,
    Working(Told),
    Over(Report),
}

pub struct Setup {
    pub central: Central,
    pub source: Source,
    page: usize,
    pub plan: Plan,
    /// What is here.
    pub was: Plan,
    /// The version that is here.
    pub version: Option<String>,
    natives: Feed<Vec<Packaged>>,
    pub removed: Vec<Removed>,
    understood: bool,
    /// The way out is on the screen, instead of the pages.
    leaving: bool,
    left: bool,
    stage: Stage,
    /// A package that is on its way back.
    returning: Option<String>,
    /// The window began with the programs, and goes back to them.
    opened_central: bool,
    /// Real Windows `UserChoice` status for file/protocol-associated apps.
    pub defaults: BTreeMap<&'static str, DefaultStatus>,
    /// Native shell mode eligibility (`ShellAppRuntime.exe` present on Windows 11 22H2+) and current state.
    pub shell_supported: bool,
    pub shell_on: bool,
    pub shell_guard_present: bool,
}

impl EventEmitter<Note> for Setup {}

fn risk(level: Risk) -> Badge {
    match level {
        Risk::Low => Badge::new(t!("Risco baixo"), Tone::Neutral),
        Risk::Medium => Badge::new(t!("Risco médio"), Tone::Warning),
        Risk::High => Badge::new(t!("Risco alto"), Tone::Danger),
    }
}

fn title(text: impl Into<SharedString>, about: impl Into<SharedString>, cx: &gpui::App) -> gpui::Div {
    v_flex().flex_shrink_0().gap(space::XS).child(typography::TITLE.apply(div()).child(text.into())).child(muted(about, cx))
}

impl Setup {
    fn known(&self, id: &str) -> bool {
        self.source.size(id).is_some() || self.was.install.contains(id)
    }

    fn offered(&self) -> impl Iterator<Item = &'static Item> {
        catalog::items().filter(|i| self.known(i.id))
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        job(cx, || work::natives().map(|n| (work::forget_what_came_back(&n), n)), |this, read, _| {
            this.natives = match read {
                Ok((removed, natives)) => {
                    this.removed = removed;
                    Feed::Ready(natives)
                }
                Err(e) => {
                    this.removed = work::removed();
                    Feed::Failed(e)
                }
            };
        });
    }

    pub fn look_defaults(&mut self, cx: &mut Context<Self>) {
        job(cx, registry::all_default_statuses, |this, statuses, _| {
            this.defaults = statuses;
        });
    }

    pub fn look_shell(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || {
                let root = place::root();
                let supported = registry::shell_supported();
                let guard = registry::shell_guard(&root).is_some() && catalog::installed(&root, "dock").is_some();
                let on = supported && registry::shell_is_on(&root);
                (supported, guard, on)
            },
            |this, (supported, guard, on), _| {
                this.shell_supported = supported;
                this.shell_guard_present = guard;
                this.shell_on = on;
            },
        );
    }

    pub fn shell_mode_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shell_supported {
            return None;
        }
        let label = t!("Abrir direto no Dock ao iniciar o Windows (sem barra do Explorer)");
        let switch = Switch::new("native-shell", label, self.shell_on)
            .bare()
            .disabled(!self.shell_guard_present)
            .on_change(pick(cx, Act::ShellMode));
        Some(
            SettingRow::new(label, switch)
                .about(t!("Entra em vigor no próximo logon. Segure Shift ao entrar ou use Ctrl+Alt+Shift+E para devolver o Explorer."))
                .icon(IconName::PanelBottom)
                .into_any_element(),
        )
    }

    pub fn default_badge(&self, id: &str, cx: &mut Context<Self>) -> (Badge, Option<Button>) {
        match self.defaults.get(id).copied() {
            Some(DefaultStatus::Pending | DefaultStatus::Partial) => (
                Badge::new(t!("Confirmar no Windows"), Tone::Warning),
                Some(
                    Button::new(ElementId::Name(format!("confirm-{id}").into()), t!("Definir padrão"))
                        .compact()
                        .on_click(press(cx, Act::AppDefaults { id: id.to_string() })),
                ),
            ),
            _ => (Badge::new(t!("Padrão ativo"), Tone::Success), None),
        }
    }

    fn present(&self) -> Vec<&'static Native> {
        let here = self.natives.get().map_or(&[][..], |v| v.as_slice());
        NATIVES.iter().filter(|n| here.iter().any(|p| p.name == n.package)).collect()
    }

    fn working(&self) -> bool {
        matches!(self.stage, Stage::Working(_))
    }

    pub fn begin_work(&mut self, cx: &mut Context<Self>, work: impl FnOnce(&Told) -> Report + Send + 'static) {
        let told = Told::default();
        self.stage = Stage::Working(told.clone());
        self.page = DONE;
        // The bar moves while the work goes on.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if !this.update(cx, |this, cx| { cx.notify(); this.working() }).unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        job(cx, move || work(&told), |this, report, cx| {
            for why in &report.failed {
                eprintln!("{why}");
            }
            this.was = work::present();
            this.version = apps::updates::installed(&place::root());
            if report.stopped {
                // Back to where it was asked for.
                this.stage = Stage::Choosing;
                this.page = CHECK;
                cx.emit(Note::Done(t!("Parado. Nada mudou.").into()));
            } else if this.central.on && !this.left {
                this.stage = Stage::Choosing;
                this.central.last = Some(report);
                this.look_for_versions(cx);
            } else {
                this.stage = Stage::Over(report);
            }
            this.look(cx);
            this.look_defaults(cx);
            this.look_shell(cx);
        });
    }

    fn start(&mut self, cx: &mut Context<Self>) -> Outcome {
        self.plan.settle();
        let (source, plan) = (self.source.clone(), self.plan.clone());
        self.begin_work(cx, move |told| work::run(&source, &plan, told));
        done()
    }

    fn app_row(&self, item: &'static Item, cx: &mut Context<Self>) -> AnyElement {
        let on = self.plan.install.contains(item.id);
        let size = self.source.size(item.id).map(size_text).unwrap_or_default();
        let id = item.id.to_string();
        let here = self.was.install.contains(item.id).then(|| Badge::new(t!("Instalado"), Tone::Neutral));
        let control = h_flex().gap(space::MD).children(here).child(muted(size, cx))
            .child(Switch::new(ElementId::Name(format!("app-{}", item.id).into()), lang::say(item.name), on).bare()
                .on_change(pick(cx, move |on| Act::Install { id: id.clone(), on })));
        SettingRow::new(lang::say(item.name), control).about(lang::say(item.about)).icon(item.icon).into_any_element()
    }

    fn apps_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = self.plan.install.len();
        let essential = |i: &&Item| i.essential;
        let all = self.offered().count() == count;
        let small = self.offered().filter(essential).count() == count && self.offered().filter(essential).all(|i| self.plan.install.contains(i.id));
        let at = if all { 0 } else if small { 1 } else if count == 0 { 2 } else { usize::MAX };
        let head = h_flex().gap(space::MD).items_end()
            .child(div().flex_1().child(title(t!("O que instalar"), t!("Escolha os aplicativos. Dá para mudar depois, na Central de aplicativos."), cx)))
            .child(Segmented::new("preset", [t!("Todos"), t!("Essenciais"), t!("Nenhum")], at).on_select(pick(cx, Act::Preset)));
        let mut out = vec![head.into_any_element()];
        for group in &GROUPS {
            let rows: Vec<_> = group.items.iter().filter(|i| self.known(i.id)).map(|i| self.app_row(i, cx)).collect();
            if !rows.is_empty() {
                out.push(setting_group(lang::say(group.name), rows, cx).into_any_element());
            }
        }
        if matches!(self.source, Source::None) {
            out.push(muted(t!("Aqui aparecem os que já estão instalados. Para acrescentar outros, volte à Central."), cx).into_any_element());
        }
        out
    }

    fn places_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let able: Vec<_> = catalog::items().filter(|i| self.plan.install.contains(i.id) && i.takes.is_some()).collect();
        let head = h_flex().gap(space::MD).items_end()
            .child(div().flex_1().child(title(t!("O que fica no lugar do Windows"), t!("Tudo aqui volta atrás: desligar devolve o que estava antes."), cx)))
            .child(Button::new("replace-all", t!("Ligar tudo")).compact().on_click(press(cx, Act::ReplaceAll(true))))
            .child(Button::new("replace-none", t!("Desligar tudo")).compact().on_click(press(cx, Act::ReplaceAll(false))));
        let mut out = vec![head.into_any_element()];
        if able.is_empty() {
            out.push(empty_state(IconName::AppWindow, t!("Nada para substituir"), t!("Os aplicativos escolhidos só abrem quando você os chama."), cx).into_any_element());
            return out;
        }
        for group in &GROUPS {
            let rows: Vec<_> = group.items.iter().filter(|i| able.iter().any(|a| a.id == i.id)).map(|i| {
                let id = i.id.to_string();
                let active_now = self.was.replace.contains(i.id) && self.plan.replace.contains(i.id);
                let (badge, confirm) = if active_now {
                    let (b, c) = self.default_badge(i.id, cx);
                    (Some(b), c)
                } else {
                    (None, None)
                };
                let control = h_flex().gap(space::SM).children(badge).children(confirm)
                    .child(Switch::new(ElementId::Name(format!("place-{}", i.id).into()), lang::say(i.name), self.plan.replace.contains(i.id)).bare()
                        .on_change(pick(cx, move |on| Act::Replace { id: id.clone(), on })));
                SettingRow::new(lang::say(i.name), control).about(lang::say(i.takes.unwrap_or_default())).icon(i.icon).into_any_element()
            }).collect();
            if !rows.is_empty() {
                out.push(setting_group(lang::say(group.name), rows, cx).into_any_element());
            }
        }
        if self.plan.install.contains("dock")
            && let Some(row) = self.shell_mode_row(cx)
        {
            out.push(setting_group(t!("Shell nativo"), [row], cx).into_any_element());
        }
        out.push(muted(t!("O Windows só deixa você mesmo escolher o programa padrão de cada tipo de arquivo. No fim, um botão abre essa página."), cx).into_any_element());
        out
    }

    fn native_row(&self, n: &'static Native, cx: &mut Context<Self>) -> AnyElement {
        let may = self.plan.may_remove(n);
        let ours = n.ours.and_then(|id| catalog::items().find(|i| i.id == id));
        let about = match ours {
            Some(i) if !may => tf!("Para remover, escolha antes o nosso: {}.", lang::say(i.name)),
            Some(i) => tf!("Substituto: {}. {}", lang::say(i.name), lang::say(n.lost)),
            None => lang::say(n.lost).into(),
        };
        let package = n.package.to_string();
        let control = h_flex().gap(space::MD).child(risk(n.risk))
            .child(Checkbox::new(ElementId::Name(format!("native-{}", n.package).into()), tf!("Remover {}", lang::say(n.name)), self.plan.remove.contains(n.package)).bare().disabled(!may)
                .on_change(pick(cx, move |on| Act::Remove { package: package.clone(), on })));
        SettingRow::new(lang::say(n.name), control).about(about).into_any_element()
    }

    fn removed_group(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows: Vec<_> = self.removed.iter().map(|r| {
            let name = catalog::find_native(&r.package).map_or(r.package.clone(), |n| lang::say(n.name).into());
            let button = Button::new(ElementId::Name(format!("return-{}", r.package).into()), t!("Devolver")).compact().disabled(self.returning.is_some())
                .on_click(press(cx, Act::BringBack { package: r.package.clone() }));
            SettingRow::new(name, button).into_any_element()
        }).collect();
        (!rows.is_empty()).then(|| setting_group(t!("Já removidos"), rows, cx).into_any_element())
    }

    fn natives_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            title(t!("Remover aplicativos do Windows"), t!("Opcional. Nada vem marcado: os nossos funcionam com os do Windows instalados."), cx).into_any_element(),
            Banner::new("risk", t!("Remover apaga os ajustes e o que está guardado só dentro de cada aplicativo. Devolver o aplicativo não traz isso de volta. Vale para a sua conta, e uma atualização grande do Windows pode trazê-los de novo."), Tone::Warning).into_any_element(),
        ];
        match &self.natives {
            Feed::Loading => out.push(h_flex().justify_center().p(space::LG).child(Spinner::new(t!("Lendo os aplicativos"))).into_any_element()),
            Feed::Failed(why) => out.push(Banner::new("natives-failed", tf!("Não foi possível ler os aplicativos do Windows: {why}"), Tone::Danger).into_any_element()),
            Feed::Ready(_) => {
                let (ours, others): (Vec<_>, Vec<_>) = self.present().into_iter().partition(|n| n.ours.is_some());
                for (name, all) in [(t!("Têm um nosso no lugar"), ours), (t!("Outros que vêm com o Windows"), others)] {
                    let rows: Vec<_> = all.into_iter().map(|n| self.native_row(n, cx)).collect();
                    if !rows.is_empty() {
                        out.push(setting_group(name, rows, cx).into_any_element());
                    }
                }
            }
        }
        out.extend(self.removed_group(cx));
        out.push(muted(t!("O Explorador, o Edge, a Loja, as Configurações e a Segurança do Windows não aparecem aqui: o próprio Windows, o Rumo e outros programas dependem deles."), cx).into_any_element());
        out
    }

    fn line(name: &'static str, icon_name: IconName, note: String, cx: &gpui::App) -> AnyElement {
        h_flex().w_full().gap(space::MD).child(Icon::new(icon_name).size(icon::LG).text_color(Palette::get(cx).text_muted))
            .child(v_flex().flex_1().min_w_0().child(name).when(!note.is_empty(), |d| d.child(typography::CAPTION.apply(div()).text_color(Palette::get(cx).text_muted).child(note))))
            .into_any_element()
    }

    fn check_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let names = |ids: &std::collections::BTreeSet<&'static str>| catalog::items().filter(|i| ids.contains(i.id)).map(|i| lang::say(i.name)).collect::<Vec<_>>();
        let bytes = self.offered().filter(|i| self.plan.install.contains(i.id)).filter_map(|i| self.source.size(i.id)).sum::<u64>();
        let leave: std::collections::BTreeSet<_> = self.was.install.difference(&self.plan.install).copied().collect();
        // Windows' own is gone already: without ours there is none.
        let alone: Vec<_> = self.removed.iter().filter_map(|r| catalog::find_native(&r.package)).filter(|n| n.ours.is_some_and(|id| leave.contains(id))).map(|n| lang::say(n.name)).collect();
        let (fresh, stay): (std::collections::BTreeSet<_>, _) = self.plan.install.iter().copied().partition(|id| self.source.size(id).is_some());
        let (install, stay, replace, leave) = (names(&fresh), names(&stay), names(&self.plan.replace), names(&leave));
        let mut rows = Vec::new();
        if !install.is_empty() {
            rows.push(Self::line(t!("Instalar"), IconName::Download, install.join(", "), cx));
        }
        if !stay.is_empty() {
            rows.push(Self::line(t!("Continuam instalados"), IconName::Check, stay.join(", "), cx));
        }
        if bytes > 0 {
            rows.push(Self::line(t!("Espaço"), IconName::HardDrive, tf!("{} em {}", size_text(bytes), place::root().display()), cx));
        }
        if !leave.is_empty() {
            rows.push(Self::line(t!("Retirar"), IconName::Trash, leave.join(", "), cx));
        }
        rows.push(Self::line(t!("No lugar do Windows"), IconName::AppWindow, if replace.is_empty() { t!("Nada").into() } else { replace.join(", ") }, cx));
        let mut out = vec![
            title(t!("Confira antes de começar"), t!("Nada foi mudado até aqui. Não precisa de senha de administrador."), cx).into_any_element(),
            setting_group(t!("O que vai ser feito"), rows, cx).into_any_element(),
        ];
        if !alone.is_empty() {
            out.push(Banner::new("alone", tf!("O do Windows já foi removido: {}. Se o nosso sair, não sobra nenhum. Volte uma página para devolver.", alone.join(", ")), Tone::Warning).into_any_element());
        }
        let going: Vec<_> = self.plan.remove.iter().filter_map(|p| catalog::find_native(p)).collect();
        if !going.is_empty() {
            let rows: Vec<_> = going.iter().map(|n| SettingRow::new(lang::say(n.name), risk(n.risk)).about(lang::say(n.lost)).into_any_element()).collect();
            out.push(setting_group(t!("Vai ser removido do Windows"), rows, cx).into_any_element());
            out.push(Checkbox::new("understood", t!("Entendi: o que está guardado só dentro desses aplicativos se perde e não volta."), self.understood)
                .on_change(pick(cx, Act::Understood)).into_any_element());
        }
        out
    }

    fn end_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let report = match &self.stage {
            Stage::Working(told) => {
                let now = told.lock().map(|t| t.clone()).unwrap_or_default();
                let head = if self.leaving { t!("Desinstalando") } else if self.central.on { t!("Mudando a suíte") } else { t!("Instalando") };
                let last = if now.waits {
                    h_flex().gap(space::MD).child(div().flex_1().child(muted(t!("Nada mudou ainda: os programas trocam todos juntos no fim."), cx)))
                        .child(Button::new("stop", t!("Parar")).disabled(now.stop).on_click(press(cx, Act::Stop)))
                } else {
                    h_flex().child(muted(t!("Não desligue o computador agora."), cx))
                };
                return vec![v_flex().w_full().pt(px(96.)).gap(space::MD)
                    .child(typography::TITLE.apply(div()).child(head))
                    .child(muted(now.doing.clone(), cx))
                    .child(Bar::new("work", now.doing, now.done))
                    .child(last).into_any_element()];
            }
            Stage::Over(report) => report.clone(),
            Stage::Choosing => Report::default(),
        };
        let well = report.failed.is_empty();
        let (head, about) = match (self.left, well) {
            (true, true) => (t!("Desinstalado"), t!("O Windows voltou ao que era. Seus arquivos e ajustes ficaram guardados.")),
            (true, false) => (t!("Desinstalado em parte"), t!("Algumas coisas ficaram. Veja abaixo.")),
            (false, true) => (t!("Tudo pronto"), t!("Os aplicativos estão no menu Iniciar. Os que estavam abertos mudam quando você os abrir de novo.")),
            (false, false) => (t!("Terminou com avisos"), t!("Uma parte não funcionou. Veja abaixo.")),
        };
        let mut out = vec![h_flex().gap(space::MD)
            .child(Icon::new(if well { IconName::CircleCheck } else { IconName::TriangleAlert }).size(px(32.)).text_color(if well { Palette::get(cx).success } else { Palette::get(cx).warning }))
            .child(title(head, about, cx)).into_any_element()];
        out.extend(report.failed.into_iter().enumerate().map(|(i, why)| Banner::new(("failed", i), why, Tone::Warning).into_any_element()));
        if !report.removed.is_empty() {
            out.push(Banner::new("gone", tf!("Removidos do Windows: {}. Para devolver, abra a Central de aplicativos.", report.removed.join(", ")), Tone::Neutral).into_any_element());
        }
        if self.left {
            out.extend(self.removed_group(cx));
        } else {
            let assoc_items: Vec<_> = catalog::items()
                .filter(|i| self.was.replace.contains(i.id) && registry::needs_windows_confirmation(i.id))
                .collect();
            if !assoc_items.is_empty() {
                let mut rows: Vec<AnyElement> = assoc_items
                    .into_iter()
                    .map(|item| {
                        let (badge, confirm) = self.default_badge(item.id, cx);
                        let control = h_flex().gap(space::SM).child(badge).children(confirm);
                        SettingRow::new(lang::say(item.name), control)
                            .about(lang::say(item.takes.unwrap_or(item.about)))
                            .icon(item.icon)
                            .into_any_element()
                    })
                    .collect();
                let button = Button::new("defaults", t!("Abrir no Windows")).compact().on_click(press(cx, Act::Defaults));
                rows.push(
                    SettingRow::new(t!("Programas padrão"), button)
                        .about(tf!("Na página do Windows, escolha {} para imagens, textos, vídeos e o que mais quiser.", apps::SUITE))
                        .icon(IconName::AppWindow)
                        .into_any_element(),
                );
                out.push(setting_group(t!("Falta uma escolha sua"), rows, cx).into_any_element());
            }
        }
        out
    }

    fn leave_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![
            title(tf!("Desinstalar o {}", apps::SUITE), t!("O Windows volta a usar os aplicativos dele. Seus arquivos, notas e ajustes ficam no computador."), cx).into_any_element(),
        ];
        if !self.removed.is_empty() {
            out.push(Banner::new("still-gone", t!("Estes aplicativos do Windows foram removidos por aqui. Devolva antes de desinstalar, para não ficar sem nenhum."), Tone::Warning).into_any_element());
            out.extend(self.removed_group(cx));
        }
        out
    }

    fn foot(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = h_flex().flex_shrink_0().gap(space::SM).px(space::LG).py(space::MD);
        let gap = || div().flex_1();
        let bar = match &self.stage {
            Stage::Working(_) => return None,
            Stage::Over(_) => {
                let open = (!self.left && !self.was.install.is_empty()).then(|| {
                    let what = if self.was.install.contains("dock") { t!("Abrir o Dock") } else { t!("Abrir a pasta dos aplicativos") };
                    Button::new("open", what).on_click(press(cx, Act::Open))
                });
                bar.child(gap()).children(open).child(Button::new("finish", t!("Concluir")).kind(ButtonKind::Primary).on_click(press(cx, Act::Close)))
            }
            Stage::Choosing if self.leaving => bar
                .child(Button::new("stay", t!("Voltar")).on_click(press(cx, Act::Leaving(false)))).child(gap())
                .child(Button::new("uninstall", t!("Desinstalar")).kind(ButtonKind::Danger).on_click(press(cx, Act::Uninstall))),
            Stage::Choosing => {
                let left = if self.page > 0 {
                    Some(Button::new("back", t!("Voltar")).on_click(press(cx, Act::Go(self.page - 1))))
                } else if self.opened_central {
                    Some(Button::new("central", t!("Voltar à Central")).on_click(press(cx, Act::Leaving(false))))
                } else {
                    (!self.was.install.is_empty()).then(|| Button::new("leave", t!("Desinstalar tudo")).on_click(press(cx, Act::Leaving(true))))
                };
                let right = if self.page == CHECK {
                    let going = !self.plan.remove.is_empty();
                    let (text, act) = if going { (t!("Instalar e remover"), Act::StartAndRemove) } else { (if self.was.install.is_empty() { t!("Instalar") } else { t!("Aplicar") }, Act::Start) };
                    let idle = self.plan == self.was && matches!(self.source, Source::None);
                    Button::new("start", text).kind(if going { ButtonKind::Danger } else { ButtonKind::Primary }).disabled(idle || going && !self.understood).on_click(press(cx, act))
                } else {
                    Button::new("next", t!("Avançar")).kind(ButtonKind::Primary).disabled(self.plan.install.is_empty() && self.was.install.is_empty()).on_click(press(cx, Act::Go(self.page + 1)))
                };
                bar.children(left).child(gap()).child(right)
            }
        };
        Some(bar.into_any_element())
    }
}

impl Part for Setup {
    type Act = Act;
    const INFO: Info = Info::app("setup", m!("Agorel Central"), IconName::LayoutGrid, Group::System, 860., 700.)
        .step("4.21", "registry, zstd, signed versions and Windows' PackageManager")
        .commands(&[
            Command::change("preset", "Chooses all the programs (0), the essential ones (1) or none (2)").with("1"),
            Command::change("install", "Has a program in the plan or not").with(r#"{"id":"dock","on":true}"#),
            Command::change("replace", "Lets a program take the place of Windows' own").with(r#"{"id":"dock","on":true}"#),
            Command::change("replace-all", "Every chosen program takes its place, or none does").with("true"),
            Command::change("start", "Installs and replaces what was chosen. Removes nothing of Windows"),
            Command::destructive("start-and-remove", "Installs, replaces, and removes the chosen apps of Windows",
                m!("Os aplicativos marcados saem do Windows. O que está guardado só dentro deles se perde e não volta, nem devolvendo o aplicativo depois.")),
            Command::change("bring-back", "Gives an app of Windows back").with(r#"{"package":"Microsoft.Paint"}"#),
            Command::destructive("uninstall", "Takes the suite away", m!("Os aplicativos saem deste computador e o Windows volta a usar os dele. Seus arquivos e ajustes ficam.")),
            Command::read("defaults", "Opens Windows' page for the default programs"),
            Command::read("open", "Opens what was installed"),
        ])
        .moves(&["go", "remove", "understood", "leaving", "close", "stop", "tab", "show", "launch", "add", "place", "ask-away", "away", "update", "check", "tell",
            "auto-update", "open-release", "from", "from-url", "save-url", "cancel-url", "usual", "reopen", "restart-dock", "heard", "wizard", "app-defaults", "shell-mode"])
        .closed()
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = Source::find().unwrap_or_else(|e| {
            eprintln!("{e:#}");
            cx.emit(Note::Refused(Refusal::Failed(t!("Este instalador está incompleto. Baixe de novo.").into())));
            Source::None
        });
        work::recover();
        let was = work::present();
        // Also where every program was taken away: from here they come again.
        let opened_central = !was.install.is_empty() || matches!(source, Source::None);
        let mut this = Self {
            central: Central::new(opened_central, source.clone(), window, cx), opened_central, version: apps::updates::installed(&place::root()),
            source, page: 0, plan: was.clone(), was, natives: Feed::Loading, removed: Vec::new(), understood: false, leaving: false, left: false,
            stage: Stage::Choosing, returning: None, defaults: BTreeMap::new(),
            shell_supported: false, shell_on: false, shell_guard_present: false,
        };
        // On a computer without it, everything is chosen and nothing of Windows is.
        if this.was.install.is_empty() {
            this.plan.install = this.offered().map(|i| i.id).collect();
            this.plan.replace = this.offered().filter(|i| i.takes.is_some()).map(|i| i.id).collect();
        }
        this.look(cx);
        this.look_defaults(cx);
        this.look_shell(cx);
        if opened_central {
            this.look_for_versions(cx);
        }
        // Re-check UserChoice when the user returns from Windows Settings.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.look_defaults(cx);
            }
        })
        .detach();
        this
    }

    fn begin(&mut self, args: Vec<std::ffi::OsString>, _: &mut Window, _: &mut Context<Self>) {
        self.leaving = args.iter().any(|a| a == "uninstall");
        if args.iter().any(|a| a == "updates") {
            self.central.tab = UPDATES;
        }
        if args.iter().any(|a| a == "--apply") {
            self.central.tab = UPDATES;
            self.central.auto_apply = true;
        }
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        if self.opened_central { t!("Agorel Central").into() } else { t!("Assistente de instalação").into() }
    }

    /// A copy that stops in the middle leaves a mess: the window waits for it.
    fn leave(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.working() {
            cx.emit(Note::Refused(Refusal::Failed(t!("Espere terminar para fechar.").into())));
        }
        !self.working()
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if let (Act::Stop, Stage::Working(told)) = (&act, &self.stage) {
            if let Ok(mut t) = told.lock() {
                t.stop = t.waits;
            }
            return done();
        }
        if self.working() {
            return Err(Refusal::Failed(t!("Espere terminar.").into()));
        }
        let item = |id: &str| catalog::items().find(|i| i.id == id).ok_or_else(|| Refusal::Unknown(id.into()));
        match act {
            Act::Go(page) => {
                self.page = page.min(CHECK);
                self.understood = false;
                self.plan.settle();
            }
            Act::Preset(which) => {
                self.plan.install = self.offered().filter(|i| which == 0 || which == 1 && i.essential).map(|i| i.id).collect();
                self.plan.replace = self.offered().filter(|i| i.takes.is_some() && self.plan.install.contains(i.id)).map(|i| i.id).collect();
                self.plan.settle();
            }
            Act::Install { id, on } => {
                let item = item(&id)?;
                if !on {
                    self.plan.install.remove(item.id);
                } else if self.known(item.id) {
                    self.plan.install.insert(item.id);
                    self.plan.replace.extend(item.takes.map(|_| item.id));
                } else {
                    return Err(Refusal::Failed(t!("Este aplicativo não está neste instalador.").into()));
                }
                self.plan.settle();
            }
            Act::Replace { id, on } => {
                let item = item(&id)?;
                if on && item.takes.is_some() { self.plan.replace.insert(item.id); } else { self.plan.replace.remove(item.id); }
                self.plan.settle();
            }
            Act::ReplaceAll(on) => {
                self.plan.replace = catalog::items().filter(|i| on && i.takes.is_some() && self.plan.install.contains(i.id)).map(|i| i.id).collect();
            }
            Act::Remove { package, on } => {
                let native = self.present().into_iter().find(|n| n.package == package).ok_or(Refusal::Unknown(package))?;
                if on { self.plan.remove.insert(native.package); } else { self.plan.remove.remove(native.package); }
                self.plan.settle();
            }
            Act::Understood(yes) => self.understood = yes,
            // Only with the list on the screen and its box marked.
            Act::StartAndRemove if self.page != CHECK || !self.understood => return Err(Refusal::NeedsUser),
            Act::StartAndRemove => return self.start(cx),
            Act::Start => {
                self.plan.remove.clear();
                return self.start(cx);
            }
            Act::BringBack { package } => {
                let it = self.removed.iter().find(|r| r.package == package).cloned().ok_or(Refusal::Unknown(package))?;
                self.returning = Some(it.package.clone());
                job(cx, move || work::bring_back(&it), |this, back, cx| {
                    this.returning = None;
                    match back {
                        Ok(true) => cx.emit(Note::Done(t!("Voltou ao Windows.").into())),
                        Ok(false) => cx.emit(Note::Done(t!("Abri a página dele na Loja: instale por lá.").into())),
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("Não voltou: {e}")))),
                    }
                    this.look(cx);
                });
            }
            Act::Leaving(yes) => {
                self.leaving = yes;
                if self.opened_central && !yes {
                    // What was marked in the wizard and not done is forgotten.
                    self.plan = self.was.clone();
                    self.central.on = true;
                }
            }
            // Of a wizard that was opened from the programs: back to them.
            Act::Close if self.opened_central && !self.left => {
                self.stage = Stage::Choosing;
                self.central.on = true;
                self.look_for_versions(cx);
            }
            Act::Uninstall => {
                (self.leaving, self.left) = (true, true);
                self.plan = Plan::default();
                self.begin_work(cx, work::uninstall);
            }
            Act::Defaults => launch(cx, || rf_win::shell::open(std::path::Path::new("ms-settings:defaultapps"))),
            Act::AppDefaults { id } => {
                let url = registry::default_app_url(&id);
                launch(cx, move || rf_win::shell::open(std::path::Path::new(&url)));
            }
            Act::ShellMode(on) => {
                if !self.shell_supported {
                    return Err(Refusal::Failed(t!("Este modo exige Windows 11 22H2 ou mais recente.").into()));
                }
                let root = place::root();
                job(
                    cx,
                    move || registry::set_shell(&root, on).map(|()| on).map_err(|e| format!("{e:#}")),
                    |this, res, cx| match res {
                        Ok(now) => {
                            this.shell_on = now;
                            let msg = if now {
                                t!("Modo Shell ativado para o próximo logon. Segure Shift ao entrar para voltar ao Explorer.")
                            } else {
                                t!("Explorer restaurado para o próximo logon.")
                            };
                            cx.emit(Note::Done(msg.into()));
                        }
                        Err(e) => {
                            this.look_shell(cx);
                            cx.emit(Note::Refused(Refusal::Failed(e)));
                        }
                    },
                );
            }
            Act::Open => {
                let root = place::root();
                if let Some(dock) = catalog::installed(&root, "dock").filter(|_| self.was.install.contains("dock")) {
                    let instead = self.was.replace.contains("dock");
                    launch(cx, move || std::process::Command::new(dock).args(instead.then_some("--taskbar")).spawn().map(drop));
                } else {
                    launch(cx, move || rf_win::shell::open(&root));
                }
            }
            Act::Close => window.remove_window(),
            Act::Stop => {}
            other => return self.central_act(other, window, cx),
        }
        done()
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let over = !matches!(self.stage, Stage::Choosing);
        if self.central.on && !self.leaving && !over {
            return self.central(cx);
        }
        let body = match self.page {
            _ if self.leaving && !over => self.leave_page(cx),
            0 => self.apps_page(cx),
            1 => self.places_page(cx),
            2 => self.natives_page(cx),
            CHECK => self.check_page(cx),
            _ => self.end_page(cx),
        };
        // (past the last one: all done)
        let at = if matches!(self.stage, Stage::Over(_)) { PAGES.len() } else { self.page };
        let steps = (!self.leaving && !self.central.on).then(|| div().flex_shrink_0().px(space::LG).pt(space::MD).pb(space::SM).child(Steps::new("steps", t!("Instalação"), PAGES.map(lang::say), at)));
        v_flex().size_full().min_h_0().font_weight(FontWeight::NORMAL)
            .children(steps)
            // Another page starts at its top.
            .child(div().flex_1().min_h_0().child(ScrollArea::new(("page", self.page), v_flex().p(space::LG).gap(space::MD).children(body))))
            .child(kit::divider(cx))
            .children(self.foot(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Setup>().check)().unwrap();
    }

    #[test]
    fn nothing_of_windows_goes_when_a_program_asks() {
        for name in ["start-and-remove", "uninstall"] {
            assert!(!Setup::INFO.command(name).unwrap().allows(suite::Caller::Program), "{name}");
        }
        assert!(Setup::INFO.command("remove").is_none(), "a program cannot mark one either");
    }
}
