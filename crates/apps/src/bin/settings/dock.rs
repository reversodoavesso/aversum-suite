//! How the dock looks, where it stands and when it leaves, and what it does with windows and keys. A dock that runs takes each change at once.

use super::*;
use apps::dock::{CHANGED, Dock, Edge, Form, Grow, MODELS, SIZES, Search, Show, WIDEST_GAP, app_name, plan};
use kit::{Banner, Palette, PictureCards, tokens::radius};

/// What the page shows, and whether an older choice is still being written.
#[derive(Default)]
pub struct Chosen {
    dock: Dock,
    writing: bool,
    does: apps::Settings,
    /// Chosen and not written yet, in order.
    waiting: Vec<Does>,
    telling: bool,
    /// The dock is not installed.
    missing: bool,
}

/// One thing the dock does with windows and keys. Alone, so that what the dock itself keeps in the same file stays.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Does {
    Keys(bool),
    Switcher(bool),
    Snap(bool),
    Tray(bool),
    Tiling(bool),
    Gap(i32),
}

impl Does {
    fn put(self, s: &mut apps::Settings) {
        match self {
            Self::Keys(on) => s.keys = on,
            Self::Switcher(on) => s.switcher = on,
            Self::Snap(on) => s.snap = on,
            Self::Tray(on) => s.tray = on,
            Self::Tiling(on) => s.tiling = on,
            Self::Gap(gap) => s.gap = gap.clamp(0, apps::Settings::WIDEST_GAP),
        }
    }
}

const FORMS: [Form; 3] = [Form::Float, Form::Bar, Form::Islands];
const EDGES: [Edge; 4] = [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right];
const SHOWS: [Show; 3] = [Show::Dodge, Show::Always, Show::Hide];
const GROWS: [Grow; 3] = [Grow::Off, Grow::Some, Grow::Much];
const SEARCHES: [Search; 3] = [Search::Icon, Search::Field, Search::Hidden];

/// One choice out of a few, each of which gives a whole dock.
fn one_of<T: Copy + PartialEq + 'static, const N: usize>(
    id: &'static str, all: [T; N], names: [&'static str; N], now: T, to: impl Fn(T) -> Dock + 'static, cx: &Context<Settings>,
) -> Segmented {
    let at = all.iter().position(|a| *a == now).unwrap_or(usize::MAX);
    Segmented::new(id, names, at).on_select(pick(cx, move |i: usize| Act::DockStyle { dock: to(all[i.min(N - 1)]) }))
}

/// The dock on a small screen, drawn from its own plan.
fn picture(dock: &Dock, p: &Palette) -> AnyElement {
    /// Of a screen this large, 134 by 72 pixels are shown.
    const SMALL: f32 = 0.16;
    let (width, height) = (134. / SMALL, 72. / SMALL);
    let (m, upright) = (dock.measures(), dock.edge.upright());
    let search = match dock.search() {
        Search::Hidden => 0.,
        Search::Icon => m.slot,
        Search::Field => 130.,
    };
    let running = [true, true, false, false];
    let count = if upright { 3 } else { 4 };
    let plan = plan(dock, if upright { height } else { width }, &running[..count], search, if upright { 60. } else { 110. });
    let s = |v: f32| px(v * SMALL);
    let put = |start: f32, long: f32, inset: f32| {
        let (off, thick) = (s(m.margin + inset), s(m.thick - 2. * inset));
        let d = div().absolute();
        match dock.edge {
            Edge::Bottom => d.left(s(start)).w(s(long)).bottom(off).h(thick),
            Edge::Top => d.left(s(start)).w(s(long)).top(off).h(thick),
            Edge::Left => d.top(s(start)).h(s(long)).left(off).w(thick),
            Edge::Right => d.top(s(start)).h(s(long)).right(off).w(thick),
        }
    };
    let glass = plan.pieces.iter().map(|(at, long, _)| put(*at, *long, 0.).bg(p.text_faint).opacity(0.45).when(dock.form != Form::Bar, |d| d.rounded(px(3.))));
    let mut at = plan.starts[apps::dock::APPS];
    let mut marks = Vec::new();
    for running in &running[..plan.shown] {
        let long = if *running { plan.named } else { m.slot };
        marks.push(put(at + 6., long - 12., 14.).rounded(px(1.5)).bg(if *running { p.text } else { p.text_muted }));
        at += long;
    }
    for part in [apps::dock::SEARCH, apps::dock::END] {
        if plan.lengths[part] > 0. {
            marks.push(put(plan.starts[part] + 6., plan.lengths[part] - 12., 20.).rounded(px(1.)).bg(p.text_muted));
        }
    }
    div().relative().size_full().overflow_hidden().rounded(radius::MEDIUM).bg(p.pane).children(glass).children(marks).into_any_element()
}

impl Settings {
    pub(super) fn enter_dock(&mut self, cx: &mut Context<Self>) {
        job(cx, || (Dock::load(), apps::Settings::load(), apps::roster::file_of("dock").is_none()), |this, (dock, does, missing), _| {
            if !this.dock.writing {
                this.dock.dock = dock;
            }
            if !this.dock.telling {
                this.dock.does = does;
            }
            this.dock.missing = missing;
        });
    }

    pub(super) fn tell_dock(&mut self, does: Does, cx: &mut Context<Self>) {
        does.put(&mut self.dock.does);
        self.dock.waiting.push(does);
        self.write_does(cx);
        cx.notify();
    }

    fn write_does(&mut self, cx: &mut Context<Self>) {
        if self.dock.telling || self.dock.waiting.is_empty() {
            return;
        }
        self.dock.telling = true;
        let all = std::mem::take(&mut self.dock.waiting);
        job(cx, move || {
            let now = apps::Settings::change(|s| all.iter().for_each(|d| d.put(s)));
            rf_win::single_instance::send_to(app_name(), apps::dock::SETTINGS);
            now
        }, |this, now, cx| {
            this.dock.telling = false;
            if this.dock.waiting.is_empty() {
                this.dock.does = now;
            }
            this.write_does(cx);
        });
    }

    pub(super) fn wear_dock(&mut self, dock: Dock, cx: &mut Context<Self>) {
        self.dock.dock = dock;
        self.write_dock(cx);
        cx.notify();
    }

    /// One at a time, so that the last choice is the one that stays.
    fn write_dock(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.dock.writing, true) {
            return;
        }
        let dock = self.dock.dock;
        job(cx, move || {
            dock.save();
            rf_win::single_instance::send_to(app_name(), CHANGED);
        }, move |this, (), cx| {
            this.dock.writing = false;
            if this.dock.dock != dock {
                this.write_dock(cx);
            }
        });
    }

    pub(super) fn dock_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::get(cx);
        let d = self.dock.dock;
        let models = PictureCards::new("dock-models", t!("Modelos do dock"), MODELS.iter().position(|m| m.dock == d));
        let models = MODELS.iter().enumerate().fold(models, |cards, (i, m)| cards.card(format!("dock-model-{i}"), lang::say(m.name), lang::say(m.about), picture(&m.dock, &p)))
            .on_select(pick(cx, |i: usize| Act::DockStyle { dock: MODELS[i.min(MODELS.len() - 1)].dock }));

        let turn = |id: &'static str, label: &'static str, on: bool, may: bool, to: fn(&mut Dock, bool)| {
            let switch = Switch::new(id, label, on && may).bare().disabled(!may).on_change(pick(cx, move |on| {
                let mut dock = d;
                to(&mut dock, on);
                Act::DockStyle { dock }
            }));
            SettingRow::new(label, switch)
        };
        let flat = !d.edge.upright();
        let lying = t!("Só com o dock embaixo ou em cima");

        let show = SettingRow::new(t!("Quando aparece"), one_of("dock-show", SHOWS, [t!("Sai da frente"), t!("Sempre"), t!("Ao tocar a borda")], d.show, move |show| Dock { show, ..d }, cx));
        let show = if d.show == Show::Always && !d.may_stay() { show.about(t!("Em cima e à esquerda, ele ainda sai da frente das janelas")) } else { show };
        let gap = Slider::new("dock-gap", t!("Distância da borda"), f32::from(d.gap) / f32::from(WIDEST_GAP)).disabled(d.form == Form::Bar)
            .on_change(pick(cx, move |v: f32| Act::DockStyle { dock: Dock { gap: (v * f32::from(WIDEST_GAP)).round() as u8, ..d } }));
        let does = &self.dock.does;
        let switch = |id: &'static str, label: &'static str, on: bool, to: fn(bool) -> Does| {
            SettingRow::new(label, Switch::new(id, label, on).bare().on_change(pick(cx, move |on| Act::DockDoes(to(on)))))
        };
        let widest = apps::Settings::WIDEST_GAP as f32;
        let between = Slider::new("dock-between", t!("Espaço entre as janelas"), does.gap as f32 / widest).on_change(pick(cx, move |v: f32| Act::DockDoes(Does::Gap((v * widest).round() as i32))));
        let snap = Switch::new("dock-snap", t!("Encaixar janelas"), does.snap && !does.tiling).bare().disabled(does.tiling).on_change(pick(cx, |on| Act::DockDoes(Does::Snap(on))));
        let windows = [
            switch("dock-keys", t!("Tecla Windows no dock"), does.keys, Does::Keys).into_any_element(),
            switch("dock-switcher", t!("Alt+Tab do dock"), does.switcher, Does::Switcher).into_any_element(),
            switch("dock-tray", t!("Ícones em segundo plano"), does.tray, Does::Tray).into_any_element(),
            SettingRow::new(t!("Janelas"), Segmented::new("dock-tiling", [t!("Livres"), t!("Mosaico")], usize::from(does.tiling)).on_select(pick(cx, |i: usize| Act::DockDoes(Does::Tiling(i == 1))))).into_any_element(),
            SettingRow::new(t!("Encaixar janelas"), snap).about(if does.tiling { t!("Só com as janelas livres") } else { t!("Nas bordas da tela, ou com Win e as setas") }).into_any_element(),
            SettingRow::new(t!("Espaço entre as janelas"), level(between, format!("{} px", does.gap))).about(t!("No mosaico e nas janelas encaixadas")).into_any_element(),
        ];
        let missing = self.dock.missing.then(|| Banner::new("dock-missing", t!("O dock não está instalado. O que você escolher aqui vale depois que ele for."), Tone::Neutral).into_any_element());
        missing.into_iter().chain([
            setting_group(t!("Modelos"), [models.into_any_element()], cx).into_any_element(),
            setting_group(t!("Forma e lugar"), [
                SettingRow::new(t!("Forma"), one_of("dock-form", FORMS, [t!("Solta"), t!("Barra inteira"), t!("Ilhas")], d.form, move |form| Dock { form, ..d }, cx)).into_any_element(),
                SettingRow::new(t!("Lado da tela"), one_of("dock-edge", EDGES, [t!("Embaixo"), t!("Em cima"), t!("Esquerda"), t!("Direita")], d.edge, move |edge| Dock { edge, ..d }, cx)).into_any_element(),
                show.into_any_element(),
                SettingRow::new(t!("Aplicativos"), one_of("dock-start", [false, true], [t!("No centro"), t!("No início")], d.start, move |start| Dock { start, ..d }, cx)).into_any_element(),
            ], cx).into_any_element(),
            setting_group(t!("Tamanho"), [
                SettingRow::new(t!("Tamanho"), one_of("dock-size", SIZES, [t!("Pequeno"), t!("Normal"), t!("Grande"), t!("Maior")], d.size, move |size| Dock { size, ..d }, cx)).into_any_element(),
                SettingRow::new(t!("Distância da borda"), level(gap, if d.form == Form::Bar { "0 px".into() } else { format!("{} px", d.gap) })).into_any_element(),
                SettingRow::new(t!("Ícone sob o ponteiro"), one_of("dock-grow", GROWS, [t!("Não cresce"), t!("Cresce"), t!("Cresce mais")], d.grow, move |grow| Dock { grow, ..d }, cx)).into_any_element(),
            ], cx).into_any_element(),
            setting_group(t!("O que mostra"), [
                SettingRow::new(t!("Busca"), one_of("dock-search", SEARCHES, [t!("Ícone"), t!("Campo"), t!("Escondida")], d.search, move |search| Dock { search, ..d }, cx)).into_any_element(),
                turn("dock-names", t!("Nome dos aplicativos abertos"), d.names, flat, |d, on| d.names = on).when(!flat, |r| r.about(lying)).into_any_element(),
                turn("dock-date", t!("Data"), d.date, true, |d, on| d.date = on).into_any_element(),
                turn("dock-seconds", t!("Segundos no relógio"), d.seconds, flat, |d, on| d.seconds = on).when(!flat, |r| r.about(lying)).into_any_element(),
                turn("dock-percent", t!("Porcentagem da bateria"), d.percent, flat, |d, on| d.percent = on).when(!flat, |r| r.about(lying)).into_any_element(),
            ], cx).into_any_element(),
            setting_group(t!("Janelas e teclas"), windows, cx).into_any_element(),
        ]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_changes_only_its_own_setting() {
        let mut s = apps::Settings { tray_shown: vec!["a".into()], ..Default::default() };
        for d in [Does::Keys(false), Does::Tiling(true), Does::Gap(900)] {
            d.put(&mut s);
        }
        assert_eq!(s, apps::Settings { keys: false, tiling: true, gap: apps::Settings::WIDEST_GAP, tray_shown: vec!["a".into()], ..Default::default() });
    }
}
