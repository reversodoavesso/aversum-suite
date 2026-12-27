//! The Bluetooth switch, the paired devices, and pairing a new one: in the dock's panel and in the settings.

use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, AppContext, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled, Subscription, Window, div};
use kit::{
    Banner, Button, ButtonKind, FluentBuilder as _, IconName, InputEvent, InputState, ListRow, Palette, Spinner, Switch, Tone, adapt, empty_state, h_flex,
    section_label, text_field, text_input,
    tokens::{space, typography},
    v_flex,
};
use rf_win::sysstatus::{
    bluetooth::{self, BluetoothSnapshot, Device},
    btaudio,
    pairing::{self, Ask, Failure, Found},
    radio::{self, Power},
};
use std::time::Duration;

/// A search keeps the radio busy, which can be heard in a headset. It ends by itself.
const SEARCH: Duration = Duration::from_secs(60);

/// A question of the device, and where its answer goes.
struct Asked {
    ask: Ask,
    answer: Option<std::sync::mpsc::Sender<Option<String>>>,
}

/// It follows the radio and the devices for as long as it is there.
pub struct BluetoothList {
    now: Option<BluetoothSnapshot>,
    /// The device whose row is unfolded.
    chosen: Option<String>,
    /// Its name is about to be forgotten: the second press does it.
    forgetting: bool,
    /// What is being done, by the name of the device.
    busy: Option<(String, &'static str)>,
    failed: Option<SharedString>,
    search: Option<pairing::Search>,
    /// Which search, so that the end of an old one does not stop a new one.
    turn: usize,
    nearby: Vec<Found>,
    asked: Option<Asked>,
    code: Entity<InputState>,
    _follow: rf_win::sysstatus::Subscription,
    _typed: Subscription,
}

fn state(d: &Device) -> SharedString {
    match (d.connected, d.battery) {
        (true, Some(n)) => tf!("Conectado, {n}% de bateria").into(),
        (true, None) => t!("Conectado").into(),
        _ => t!("Desconectado").into(),
    }
}

fn why(f: &Failure) -> &'static str {
    match f {
        Failure::NotReady => t!("O aparelho não respondeu. Deixe-o no modo de parear e tente de novo."),
        Failure::WrongCode => t!("O código não confere."),
        Failure::TimedOut => t!("O aparelho demorou demais para responder."),
        Failure::Refused => t!("O pareamento foi recusado."),
        Failure::Other(_) => t!("O Windows não conseguiu parear este aparelho."),
    }
}

impl BluetoothList {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = mpsc::unbounded();
        let _follow = bluetooth::subscribe(move |s| drop(tx.unbounded_send(s.clone())));
        cx.spawn(async move |this, cx| {
            while let Some(now) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    if now.power != Power::On {
                        this.stop_search();
                    }
                    this.now = Some(now);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        }).detach();
        let code = text_field(t!("Código do aparelho"), window, cx);
        let _typed = cx.subscribe_in(&code, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.send_code(window, cx);
            }
        });
        Self {
            now: None, chosen: None, forgetting: false, busy: None, failed: None, search: None, turn: 0, nearby: Vec::new(), asked: None, code, _follow, _typed,
        }
    }

    /// One thing at a time, away from the interface. Windows' own news tell what came of it.
    fn run(&mut self, name: String, doing: &'static str, wrong: &'static str, cx: &mut Context<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        (self.busy, self.failed, self.forgetting) = (Some((name, doing)), None, false);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { work() }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if let Err(e) = done {
                    eprintln!("bluetooth: {e}");
                    this.failed = Some(wrong.into());
                }
                cx.notify();
            });
        }).detach();
    }

    fn stop_search(&mut self) {
        self.turn += 1;
        self.nearby.clear();
        // Stopping talks to Windows.
        if let Some(search) = self.search.take() {
            std::thread::spawn(move || drop(search));
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        self.stop_search();
        (self.failed, self.chosen) = (None, None);
        let turn = self.turn;
        let (tx, mut rx) = mpsc::unbounded();
        cx.spawn(async move |this, cx| {
            let started = cx.background_spawn(async move { pairing::search(move |all| drop(tx.unbounded_send(all))) }).await;
            let kept = this.update(cx, |this, cx| {
                match started {
                    Ok(search) if this.turn == turn => this.search = Some(search),
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("no search: {e}");
                        this.failed = Some(t!("O Windows não procurou aparelhos.").into());
                    }
                }
                cx.notify();
                this.search.is_some()
            });
            if !kept.unwrap_or(false) {
                return;
            }
            while let Some(all) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    if this.turn == turn {
                        this.nearby = all;
                        cx.notify();
                    }
                    this.turn == turn
                });
                if !kept.unwrap_or(false) {
                    return;
                }
            }
        }).detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH).await;
            let _ = this.update(cx, |this, cx| {
                if this.turn == turn && this.busy.is_none() {
                    this.stop_search();
                    cx.notify();
                }
            });
        }).detach();
    }

    fn pair(&mut self, found: Found, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        (self.busy, self.failed) = (Some((found.name, t!("Pareando"))), None);
        cx.notify();
        let (tx, mut rx) = mpsc::unbounded::<Asked>();
        cx.spawn(async move |this, cx| {
            while let Some(asked) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    this.asked = Some(asked);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        }).detach();
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move {
                pairing::pair(&found.id, move |ask| {
                    if matches!(ask, Ask::Show(_)) {
                        let _ = tx.unbounded_send(Asked { ask, answer: None });
                        return None;
                    }
                    let (answer, wait) = std::sync::mpsc::channel();
                    let _ = tx.unbounded_send(Asked { ask, answer: Some(answer) });
                    // With the list gone the other end goes too, and that is a no.
                    wait.recv().ok().flatten()
                })
            }).await;
            let _ = this.update(cx, |this, cx| {
                (this.busy, this.asked) = (None, None);
                match done {
                    Ok(()) => this.stop_search(),
                    Err(e) => {
                        eprintln!("not paired: {e:?}");
                        this.failed = Some(why(&e).into());
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn answer(&mut self, answer: Option<String>, cx: &mut Context<Self>) {
        if let Some(to) = self.asked.take().and_then(|a| a.answer) {
            let _ = to.send(answer);
        }
        cx.notify();
    }

    fn send_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_string();
        if !code.is_empty() && self.asked.as_ref().is_some_and(|a| a.ask == Ask::Code) {
            self.code.update(cx, |s, cx| s.set_value("", window, cx));
            self.answer(Some(code), cx);
        }
    }

    fn question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = Palette::get(cx);
        let asked = self.asked.as_ref()?;
        let number = |n: &str| typography::TITLE.apply(div()).child(n.to_string());
        let body = match &asked.ask {
            Ask::Show(n) => v_flex().child(t!("Digite este código no aparelho e aperte Enter nele")).child(number(n)),
            Ask::Same(n) => v_flex().gap(space::SM).child(t!("O aparelho mostra este mesmo número?")).child(number(n)).child(h_flex().gap(space::SM)
                .child(Button::new("same", t!("Sim, parear")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, _, cx| this.answer(Some(String::new()), cx))))
                .child(Button::new("different", t!("Não")).on_click(cx.listener(|this, _, _, cx| this.answer(None, cx))))),
            Ask::Code => v_flex().gap(space::SM).child(t!("Digite o código que o aparelho mostra")).child(h_flex().gap(space::SM)
                .child(div().flex_1().min_w_0().child(text_input(&self.code, cx)))
                .child(Button::new("send-code", t!("Parear")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.send_code(window, cx))))
                .child(Button::new("no-code", t!("Cancelar")).on_click(cx.listener(|this, _, _, cx| this.answer(None, cx))))),
        };
        Some(typography::BODY.apply(body).p(space::MD).rounded(kit::tokens::radius::MEDIUM).bg(p.pane).into_any_element())
    }

    fn device(&self, i: usize, d: &Device, cx: &mut Context<Self>) -> AnyElement {
        let open = self.chosen.as_ref() == Some(&d.name);
        let about = match &self.busy {
            Some((name, doing)) if *name == d.name => format!("{doing}\u{2026}").into(),
            _ => state(d),
        };
        let name = d.name.clone();
        let row = ListRow::new(("bluetooth-device", i), d.name.clone()).subtitle(about).selected(open)
            .icon(if d.audio { IconName::Headphones } else if d.connected { IconName::BluetoothConnected } else { IconName::Bluetooth })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.chosen = (this.chosen.as_ref() != Some(&name)).then(|| name.clone());
                this.forgetting = false;
                cx.notify();
            }));
        let more = d.address.clone().filter(|_| open).map(|address| {
            let (idle, forgetting) = (self.busy.is_none(), self.forgetting);
            let sound = d.audio.then(|| {
                let (name, address, on) = (d.name.clone(), address.clone(), !d.connected);
                Button::new("device-sound", if on { t!("Conectar") } else { t!("Desconectar") }).disabled(!idle).on_click(cx.listener(move |this, _, _, cx| {
                    let address = address.clone();
                    let (doing, wrong) = if on { (t!("Conectando"), t!("O aparelho não respondeu. Veja se ele está ligado e por perto.")) } else { (t!("Desconectando"), t!("O aparelho não foi desconectado.")) };
                    this.run(name.clone(), doing, wrong, cx, move || btaudio::set_connected(&address, on).map(|_| ()));
                }))
            });
            let name = d.name.clone();
            h_flex().px(space::SM).py(space::SM).gap(space::SM).justify_end().children(sound)
                .child(Button::new("forget", if forgetting { t!("Remover mesmo") } else { t!("Remover") }).kind(if forgetting { ButtonKind::Danger } else { ButtonKind::Secondary }).disabled(!idle)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.forgetting {
                            this.forgetting = true;
                            return cx.notify();
                        }
                        let address = address.clone();
                        this.run(name.clone(), t!("Removendo"), t!("O aparelho não foi removido."), cx, move || pairing::unpair(&address));
                    })))
        });
        v_flex().flex_shrink_0().child(row).children(more).into_any_element()
    }
}

impl Render for BluetoothList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(now) = &self.now else { return v_flex().child(Spinner::new(t!("Lendo os aparelhos"))) };
        if !now.available {
            return v_flex().h_full().child(empty_state(IconName::BluetoothOff, t!("Sem Bluetooth"), t!("Este computador não tem um adaptador ativo"), cx));
        }
        let on = now.power == Power::On;
        let list = now.devices.clone();
        let busy = self.busy.is_some();
        let head = Switch::new("bluetooth", "Bluetooth", on).disabled(now.power == Power::Disabled || busy).on_change(adapt(cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            this.stop_search();
            this.run(String::new(), t!("Mudando"), t!("O Bluetooth não mudou."), cx, move || radio::set_blocking(radio::Kind::Bluetooth, on));
        })));
        let failed = self.failed.clone().map(|t| Banner::new("bluetooth-failed", t, Tone::Danger).on_close(t!("Fechar"), {
            let this = cx.entity();
            move |_, cx| this.update(cx, |this, cx| {
                this.failed = None;
                cx.notify();
            })
        }));
        let out = v_flex().w_full().gap(space::MD).child(head).children(failed);
        if !on {
            return out;
        }
        let rows: Vec<_> = list.iter().enumerate().map(|(i, d)| self.device(i, d, cx)).collect();
        let none = rows.is_empty().then(|| typography::BODY.apply(div()).text_color(Palette::get(cx).text_muted).child(t!("Nenhum aparelho pareado.")));
        let out = out.child(v_flex().gap(space::XXS).children(rows).children(none));
        if self.search.is_none() {
            return out.child(h_flex().child(Button::new("add-device", t!("Adicionar aparelho")).icon(IconName::Plus).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.look(cx)))));
        }
        let nearby: Vec<_> = self.nearby.iter().enumerate().map(|(i, f)| {
            let found = f.clone();
            let doing = self.busy.as_ref().is_some_and(|b| b.0 == f.name);
            ListRow::new(("nearby", i), f.name.clone()).icon(IconName::Bluetooth).subtitle(if doing { t!("Pareando\u{2026}") } else { t!("Clique para parear") }).disabled(busy && !doing)
                .on_click(cx.listener(move |this, _, _, cx| this.pair(found.clone(), cx)))
        }).collect();
        out.child(section_label(t!("Por perto"), cx)).children(self.question(cx)).child(v_flex().gap(space::XXS).children(nearby))
            .when(!busy, |d| d.child(h_flex().justify_between().child(h_flex().gap(space::SM).child(Spinner::new(t!("Procurando aparelhos"))).child(typography::CAPTION.apply(div()).text_color(Palette::get(cx).text_muted).child(t!("Deixe o aparelho no modo de parear")))).child(Button::new("stop-search", t!("Parar")).on_click(cx.listener(|this, _, _, cx| {
                this.stop_search();
                cx.notify();
            })))))
    }
}

impl Drop for BluetoothList {
    fn drop(&mut self) {
        self.stop_search();
    }
}
