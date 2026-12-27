//! The sync panel: connecting to the user's Google Drive, the phrase that seals the bookmarks, and when to sync.
//!
//! The bookmarks stay with the window. This asks for them with `Asked::Run` and hands the joined ones back.

use crate::{
    bookmarks::Bookmark,
    drive::{self, Client, Drive, SignIn, Trouble},
    panel::secret_field,
    seal::Key,
    vault::Secret,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, IntoElement, ParentElement, Render, SharedString, Styled,
    Subscription, Task, Window, div,
};
use kit::{
    Button, ButtonKind, FluentBuilder as _, Icon, IconButton, IconName, InputEvent, InputState, Palette, h_flex, search_field,
    section_label, text_field,
    tokens::{icon, space, typography},
    v_flex,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const CONSOLE: &str = "https://console.cloud.google.com/auth/clients";
const API: &str = "https://console.cloud.google.com/apis/library/drive.googleapis.com";
/// Several changes in a row go up together.
const SETTLE: Duration = Duration::from_secs(5);
/// How often changes from the other PCs are looked for.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// The sealed file can be tried against guesses by whoever gets it, without us in between.
const SHORTEST: usize = 12;

pub enum Asked {
    /// Call `run` with the bookmarks of this PC.
    Run,
    Merged(Vec<Bookmark>),
    Open(String),
    Close,
}

enum State {
    /// Still reading what is kept on this PC.
    Starting,
    Off,
    /// The user is signing in, in another browser.
    Waiting(Arc<AtomicBool>),
    /// Signed in. `known`: another PC left bookmarks there, so its phrase is needed.
    Phrase { drive: Arc<Drive>, known: bool },
    On { drive: Arc<Drive>, key: Key },
    /// Google no longer takes the sign-in. The key is still good.
    Lapsed { drive: Arc<Drive>, key: Key },
}

pub struct Cloud {
    data: PathBuf,
    state: State,
    busy: Option<&'static str>,
    syncing: bool,
    /// Something changed while syncing.
    again: bool,
    said: Option<Result<SharedString, SharedString>>,
    /// The second press on "forgot the phrase" acts.
    sure: bool,
    id: Entity<InputState>,
    secret: Entity<InputState>,
    phrase: Entity<InputState>,
    repeat: Entity<InputState>,
    settle: Option<Task<()>>,
    _clock: Task<()>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Asked> for Cloud {}

fn clock() -> String {
    // SAFETY: it only returns a value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    lang::dates::time(t.wHour as u8, t.wMinute as u8)
}

/// What is wrong with a new phrase.
fn weak(phrase: &str, repeat: &str) -> Option<&'static str> {
    if phrase.trim().chars().count() < SHORTEST {
        Some(t!("Use pelo menos 12 caracteres. Quatro ou cinco palavras soltas funcionam bem."))
    } else if phrase.trim() != repeat.trim() {
        Some(t!("As duas frases não são iguais"))
    } else {
        None
    }
}

impl Cloud {
    pub fn new(data: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = text_field(t!("ID do cliente"), window, cx);
        let secret = secret_field(t!("Chave secreta do cliente"), window, cx);
        let phrase = secret_field(t!("Frase de segurança"), window, cx);
        let repeat = secret_field(t!("Repita a frase"), window, cx);
        let mut _subs = Vec::new();
        for field in [&id, &secret, &phrase, &repeat] {
            _subs.push(cx.subscribe_in(field, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    match this.state {
                        State::Off => this.connect(window, cx),
                        State::Phrase { .. } => this.accept_phrase(window, cx),
                        _ => {}
                    }
                }
            }));
        }
        let dir = data.clone();
        cx.spawn(async move |this, cx| {
            let kept = cx.background_spawn(async move { drive::load(&dir) }).await;
            let _ = this.update(cx, |this, cx| {
                this.state = match kept {
                    Some((drive, key)) => State::On { drive: Arc::new(drive), key },
                    None => State::Off,
                };
                this.ask(cx);
                cx.notify();
            });
        })
        .detach();
        let _clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                if this.update(cx, |this, cx| this.ask(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            data, state: State::Starting, busy: None, syncing: false, again: false, said: None, sure: false, id, secret, phrase, repeat,
            settle: None, _clock, _subs,
        }
    }

    fn ask(&self, cx: &mut Context<Self>) {
        if matches!(self.state, State::On { .. }) {
            cx.emit(Asked::Run);
        }
    }

    /// The bookmarks of this PC changed.
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |this, cx| this.ask(cx));
        }));
    }

    /// The bookmarks file is damaged, so there is nothing safe to sync.
    pub fn cannot(&mut self, cx: &mut Context<Self>) {
        self.said = Some(Err(t!("O arquivo de favoritos deste computador está danificado. Nada foi sincronizado.").into()));
        cx.notify();
    }

    pub fn run(&mut self, mine: Vec<Bookmark>, cx: &mut Context<Self>) {
        let State::On { drive, key } = &self.state else { return };
        if self.syncing {
            self.again = true;
            return;
        }
        let (drive, key, asked) = (drive.clone(), key.clone(), drive.clone());
        self.syncing = true;
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { drive.sync(&key, &mine) }).await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                let again = std::mem::take(&mut this.again);
                // Disconnected meanwhile, or connected to something else.
                if !matches!(&this.state, State::On { drive, .. } if Arc::ptr_eq(drive, &asked)) {
                    return this.ask(cx);
                }
                match done {
                    Ok(merged) => {
                        this.said = Some(Ok(tf!("Sincronizado às {}", clock()).into()));
                        cx.emit(Asked::Merged(merged));
                        if again {
                            cx.emit(Asked::Run);
                        }
                    }
                    Err(e) => {
                        this.said = Some(Err(e.words().into()));
                        match e {
                            Trouble::Lapsed => {
                                if let State::On { drive, key } = std::mem::replace(&mut this.state, State::Off) {
                                    this.state = State::Lapsed { drive, key };
                                }
                            }
                            Trouble::OtherPhrase => this.state = State::Phrase { drive: asked, known: true },
                            _ => {}
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Run `work` away from the interface and give its result to `then`. One thing at a time.
    fn work<T: Send + 'static>(
        &mut self, doing: &'static str, cx: &mut Context<Self>, work: impl FnOnce() -> Result<T, Trouble> + Send + 'static,
        then: impl FnOnce(&mut Self, Result<T, Trouble>, &mut Context<Self>) + 'static,
    ) {
        self.busy = Some(doing);
        self.said = None;
        self.sure = false;
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { work() }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if let Err(e) = &done {
                    this.said = Some(Err(e.words().into()));
                }
                then(this, done, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id.read(cx).value().trim().to_string();
        let secret = Secret::new(self.secret.read(cx).value().trim().to_string());
        if id.is_empty() || secret.is_empty() {
            self.said = Some(Err(t!("Preencha o ID e a chave do cliente").into()));
            return cx.notify();
        }
        self.secret.update(cx, |f, cx| f.set_value("", window, cx));
        self.sign_in(Client { id, secret }, None, cx);
    }

    /// With `key`, the phrase was given before and is not asked for again.
    fn sign_in(&mut self, client: Client, key: Option<Key>, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let sign_in = match SignIn::new(client) {
            Ok(sign_in) => sign_in,
            Err(e) => {
                self.said = Some(Err(e.words().into()));
                return cx.notify();
            }
        };
        if sign_in.real {
            cx.open_url(&sign_in.url);
        } else {
            cx.emit(Asked::Open(sign_in.url.clone()));
        }
        let (cancel, data) = (Arc::new(AtomicBool::new(false)), self.data.clone());
        let before = std::mem::replace(&mut self.state, State::Waiting(cancel.clone()));
        self.work(t!("Continue no navegador que se abriu"), cx, move || {
            let drive = sign_in.finish(&cancel)?;
            if let Some(key) = &key {
                drive::save(&data, &drive, key)?;
            }
            let known = drive.has_copy()?;
            Ok((Arc::new(drive), key, known))
        }, |this, done, cx| match done {
            Ok((drive, Some(key), _)) => {
                this.state = State::On { drive, key };
                this.ask(cx);
            }
            Ok((drive, None, known)) => this.state = State::Phrase { drive, known },
            Err(_) => this.state = before,
        });
    }

    fn accept_phrase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Phrase { drive, known } = &self.state else { return };
        if self.busy.is_some() {
            return;
        }
        let (drive, known, data) = (drive.clone(), *known, self.data.clone());
        let phrase = Secret::new(self.phrase.read(cx).value().to_string());
        let repeat = Secret::new(self.repeat.read(cx).value().to_string());
        let wrong = if known { phrase.trim().is_empty().then_some(t!("Digite a frase")) } else { weak(&phrase, &repeat) };
        if let Some(wrong) = wrong {
            self.said = Some(Err(wrong.into()));
            return cx.notify();
        }
        for field in [&self.phrase, &self.repeat] {
            field.update(cx, |f, cx| f.set_value("", window, cx));
        }
        self.work(t!("Preparando a criptografia"), cx, move || {
            let key = drive.key(&phrase)?;
            drive::save(&data, &drive, &key)?;
            Ok((drive, key))
        }, |this, done, cx| {
            if let Ok((drive, key)) = done {
                this.state = State::On { drive, key };
                this.ask(cx);
            }
        });
    }

    /// The copy in the cloud cannot be read without its phrase, so it goes. Every PC still has its bookmarks.
    fn start_over(&mut self, cx: &mut Context<Self>) {
        let State::Phrase { drive, .. } = &self.state else { return };
        if !std::mem::replace(&mut self.sure, true) {
            return cx.notify();
        }
        let drive = drive.clone();
        self.work(t!("Apagando a cópia do Drive"), cx, move || drive.erase().map(|()| drive), |this, done, _| {
            if let Ok(drive) = done {
                this.state = State::Phrase { drive, known: false };
            }
        });
    }

    fn reconnect(&mut self, cx: &mut Context<Self>) {
        if let State::Lapsed { drive, key } = &self.state {
            let (client, key) = (drive.client().clone(), key.clone());
            self.sign_in(client, Some(key), cx);
        }
    }

    fn cancel(&mut self) {
        if let State::Waiting(cancel) = &self.state {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        let (State::Phrase { drive, .. } | State::On { drive, .. } | State::Lapsed { drive, .. }) = &self.state else { return };
        let (drive, data) = (drive.clone(), self.data.clone());
        self.work(t!("Desconectando"), cx, move || {
            drive::forget(&data)?;
            if let Err(e) = drive.revoke() {
                eprintln!("google was not told to forget us: {e:?}");
            }
            Ok(())
        }, |this, done, _| {
            if done.is_ok() {
                this.state = State::Off;
                this.said = Some(Ok(t!("Desconectado. Os favoritos continuam neste computador.").into()));
            }
        });
    }

    fn setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let steps = [
            t!("1. Crie um projeto no Google Cloud e escolha o tipo de usuário \"Pessoal\" (Personal), se aparecer."),
            t!("2. Ative a API do Google Drive nesse projeto."),
            t!("3. Crie um cliente OAuth do tipo \"App para computador\"."),
            t!("4. Copie o ID e a chave secreta para os campos abaixo. O Google só mostra a chave uma vez."),
        ];
        v_flex().gap(space::MD).p(space::XS)
            .child(typography::BODY.apply(div()).child(kit::prose(t!("Seus favoritos ficam iguais em todos os seus computadores, criptografados em uma área oculta do seu Google Drive."))))
            .child(v_flex().gap(space::XS).children(steps.map(|s| typography::CAPTION.apply(div()).text_color(p.text_muted).child(kit::prose(s)))))
            .child(h_flex().gap(space::SM)
                .child(Button::new("api", t!("Ativar a API")).icon(IconName::ExternalLink).on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Open(API.into())))))
                .child(Button::new("console", t!("Criar o cliente")).icon(IconName::ExternalLink).on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Open(CONSOLE.into()))))))
            .child(self.field(&self.id, IconName::User, cx))
            .child(self.field(&self.secret, IconName::Lock, cx))
            .child(Button::new("connect", t!("Conectar ao Google")).kind(ButtonKind::Primary).disabled(self.busy.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))
            .into_any_element()
    }

    fn field(&self, state: &Entity<InputState>, name: IconName, cx: &Context<Self>) -> impl IntoElement + use<> {
        search_field(state, t!("Limpar"), cx).prefix(Icon::new(name).size(icon::MD).text_color(Palette::get(cx).text_muted))
    }

    fn ask_phrase(&self, known: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let busy = self.busy.is_some();
        let (title, why) = if known {
            (t!("Digite a sua frase"), t!("É a mesma que você criou no primeiro computador."))
        } else {
            (t!("Crie uma frase de segurança"), t!("Ela criptografa os favoritos antes de saírem daqui. Você vai digitá-la uma vez em cada computador. Nem nós nem o Google podemos recuperá-la."))
        };
        v_flex().gap(space::SM).p(space::XS)
            .child(typography::BODY.apply(div()).child(title))
            .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(why))
            .child(self.field(&self.phrase, IconName::Lock, cx))
            .when(!known, |d| d.child(self.field(&self.repeat, IconName::Lock, cx)))
            .child(Button::new("phrase", t!("Começar a sincronizar")).kind(ButtonKind::Primary).disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.accept_phrase(window, cx))))
            .when(known, |d| d
                .when(self.sure, |d| d.child(typography::CAPTION.apply(div()).text_color(p.warning)
                    .child(t!("A cópia do Drive será apagada e refeita com os favoritos deste computador. Os outros vão pedir a frase nova."))))
                .child(Button::new("forgot", if self.sure { t!("Apagar e recomeçar") } else { t!("Esqueci a frase") })
                    .kind(if self.sure { ButtonKind::Danger } else { ButtonKind::Ghost }).disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.start_over(cx)))))
            .child(self.leave_button(cx))
            .into_any_element()
    }

    fn leave_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Button::new("leave", t!("Desconectar")).kind(ButtonKind::Ghost).disabled(self.busy.is_some()).on_click(cx.listener(|this, _, _, cx| this.disconnect(cx)))
    }
}

impl Render for Cloud {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let on = matches!(self.state, State::On { .. });
        let body = match &self.state {
            State::Starting => div().into_any_element(),
            State::Off => self.setup(cx),
            State::Waiting(_) => v_flex().p(space::XS)
                .child(Button::new("cancel", t!("Cancelar")).on_click(cx.listener(|this, _, _, _| this.cancel()))).into_any_element(),
            State::Phrase { known, .. } => self.ask_phrase(*known, cx),
            State::On { .. } => v_flex().gap(space::MD).p(space::XS)
                .child(section_label(t!("Favoritos"), cx))
                .child(typography::BODY.apply(div()).child(kit::prose(t!("Sincronizados pelo seu Google Drive e criptografados com a sua frase."))))
                .child(self.leave_button(cx)).into_any_element(),
            State::Lapsed { .. } => v_flex().gap(space::SM).p(space::XS)
                .child(Button::new("reconnect", t!("Conectar de novo")).kind(ButtonKind::Primary).disabled(self.busy.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))))
                .child(self.leave_button(cx)).into_any_element(),
        };
        let word = |text: SharedString, ink| typography::CAPTION.apply(div()).flex_shrink_0().px(space::XS).text_color(ink).child(text);
        let doing = self.busy.or(self.syncing.then_some(t!("Sincronizando")));
        v_flex().size_full().p(space::SM).gap(space::SM)
            .child(h_flex().w_full().flex_shrink_0().gap(space::XXS)
                .child(typography::LABEL.apply(div()).flex_1().pl(space::XS).child(t!("Sincronização")))
                .when(on, |d| d.child(IconButton::new("sync-now", IconName::RefreshCw, t!("Sincronizar agora")).disabled(self.syncing)
                    .on_click(cx.listener(|this, _, _, cx| this.ask(cx)))))
                .child(IconButton::new("close-cloud", IconName::X, t!("Fechar")).on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Close)))))
            .child(match (doing, self.said.clone()) {
                (Some(doing), _) => word(doing.into(), p.text_muted),
                (None, Some(Ok(text))) => word(text, p.success),
                (None, Some(Err(text))) => word(text, p.danger),
                (None, None) => div(),
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_phrase_is_long_and_typed_twice() {
        assert!(weak("curta", "curta").is_some());
        assert!(weak("            ", "            ").is_some());
        assert!(weak("uma frase comprida", "uma frase comprido").is_some());
        assert!(weak("uma frase comprida ", "uma frase comprida").is_none());
    }
}
