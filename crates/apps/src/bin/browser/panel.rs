//! The password panel: signing in to the vault, its logins, and the offer to save a new one.

use crate::{
    address,
    vault::{Account, Cli, Failure, Login, Secret, Session, Status},
    web::TabId,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window, div,
};
use kit::{
    Button, ButtonKind, FluentBuilder as _, IconButton, IconName, InputEvent, InputState, ListRow, Palette, Segmented,
    empty_state, h_flex, search_field, section_label, text_field,
    tokens::{space, typography},
    v_flex,
};
use std::{path::PathBuf, time::Duration};

const DOWNLOAD: &str = "https://bitwarden.com/help/cli/#download-and-install";
const API_KEY: &str = "https://bitwarden.com/help/personal-api-key/";
const SERVERS: [&str; 2] = ["https://vault.bitwarden.com", "https://vault.bitwarden.eu"];
/// Without use, the vault locks itself.
const IDLE: Duration = Duration::from_secs(15 * 60);
/// A long vault is found by searching, not by scrolling.
const SHOWN: usize = 100;

pub enum Asked {
    Fill(Login),
    Open(&'static str),
    Close,
}

enum State {
    /// Not looked at yet.
    Unknown,
    Closed(Status),
    Open { session: Session, logins: Vec<Login> },
}

/// A password just used on a page that the vault does not have.
pub struct Offer {
    tab: TabId,
    site: String,
    host: String,
    user: String,
    pass: Secret,
    /// The entry with the old password.
    known: Option<String>,
}

impl Offer {
    pub fn words(&self) -> (String, &'static str) {
        let who = if self.user.is_empty() { String::new() } else { tf!(" de {}", self.user) };
        if self.known.is_some() {
            (tf!("Atualizar a senha{who} em {}?", self.host), t!("Atualizar"))
        } else {
            (tf!("Salvar a senha{who} em {}?", self.host), t!("Salvar"))
        }
    }
}

pub struct Vault {
    data: PathBuf,
    cli: Option<Cli>,
    state: State,
    busy: Option<&'static str>,
    said: Option<Result<SharedString, SharedString>>,
    /// The address of the page in front.
    page: String,
    offer: Option<Offer>,
    server: usize,
    by_key: bool,
    email: Entity<InputState>,
    password: Entity<InputState>,
    code: Entity<InputState>,
    key_id: Entity<InputState>,
    key_secret: Entity<InputState>,
    search: Entity<InputState>,
    idle: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Asked> for Vault {}

pub fn secret_field<T: 'static>(name: &'static str, window: &mut Window, cx: &mut Context<T>) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(name).masked(true);
        state.set_context_menu_enabled(false);
        state
    })
}

impl Vault {
    pub fn new(data: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let email = text_field(t!("E-mail"), window, cx);
        let password = secret_field(t!("Senha mestra"), window, cx);
        let code = text_field(t!("Código de duas etapas, se houver"), window, cx);
        let key_id = text_field("client_id", window, cx);
        let key_secret = secret_field("client_secret", window, cx);
        let search = text_field(t!("Buscar no cofre"), window, cx);
        let mut _subs = vec![cx.observe(&search, |_, _, cx| cx.notify())];
        for field in [&password, &code, &key_secret] {
            _subs.push(cx.subscribe_in(field, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.enter(window, cx);
                }
            }));
        }
        // The key in memory is gone with the process. This makes it useless on disk too. Closing the last window
        // releases this before the app quits, and quitting does not always close the window first.
        cx.on_release(|this, _| this.leave()).detach();
        cx.on_app_quit(|this, _| {
            this.leave();
            async {}
        })
        .detach();
        Self {
            data, cli: None, state: State::Unknown, busy: None, said: None, page: String::new(), offer: None, server: 0, by_key: false,
            email, password, code, key_id, key_secret, search, idle: None, _subs,
        }
    }

    fn leave(&mut self) {
        if let State::Open { session, .. } = std::mem::replace(&mut self.state, State::Unknown) {
            session.lock_and_leave();
        }
    }

    /// Run `work` away from the interface and give its result to `then`. One thing at a time.
    fn work<T: Send + 'static>(
        &mut self, doing: &'static str, cx: &mut Context<Self>, work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.busy = Some(doing);
        self.said = None;
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { work() }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match done {
                    Ok(value) => then(this, value, cx),
                    Err(e) => this.said = Some(Err(e.into())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.stay_open(cx);
        if matches!(self.state, State::Unknown | State::Closed(Status::Missing)) && self.busy.is_none() {
            self.look(cx);
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let data = self.data.clone();
        self.work(t!("Procurando o Bitwarden"), cx, move || {
            let Some(cli) = Cli::find(&data) else { return Ok((None, Status::Missing)) };
            let status = cli.status()?;
            Ok((Some(cli), status))
        }, |this, (cli, status), _| {
            this.cli = cli;
            this.state = State::Closed(status);
        });
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(cli), State::Closed(status)) = (self.cli.clone(), &self.state) else { return };
        if self.busy.is_some() {
            return;
        }
        let read = |field: &Entity<InputState>, cx: &Context<Self>| field.read(cx).value().to_string();
        let password = Secret::new(read(&self.password, cx));
        let locked = matches!(status, Status::Locked { .. });
        let account = if self.by_key {
            Account::Key { id: read(&self.key_id, cx), secret: Secret::new(read(&self.key_secret, cx)) }
        } else {
            Account::Email { email: read(&self.email, cx), code: read(&self.code, cx) }
        };
        let ready = !password.is_empty() && (locked || match &account {
            Account::Email { email, .. } => !email.trim().is_empty(),
            Account::Key { id, secret } => !id.trim().is_empty() && !secret.trim().is_empty(),
        });
        if !ready {
            self.said = Some(Err(t!("Preencha todos os campos").into()));
            return cx.notify();
        }
        for field in [&self.password, &self.code, &self.key_secret] {
            field.update(cx, |f, cx| f.set_value("", window, cx));
        }
        let server = SERVERS[self.server];
        self.work(t!("Abrindo o cofre"), cx, move || {
            let session = if locked { cli.unlock(&password)? } else { cli.sign_in(server, &account, &password)? };
            let logins = session.logins()?;
            Ok((session, logins))
        }, |this, (session, logins), cx| {
            this.state = State::Open { session, logins };
            this.stay_open(cx);
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let State::Open { session, .. } = &self.state else { return };
        let session = session.clone();
        self.stay_open(cx);
        self.work(t!("Sincronizando"), cx, move || session.logins(), |this, fresh, _| {
            if let State::Open { logins, .. } = &mut this.state {
                *logins = fresh;
                this.said = Some(Ok(t!("Cofre atualizado").into()));
            }
        });
    }

    fn lock(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Open { .. }) {
            return;
        }
        let State::Open { session, .. } = std::mem::replace(&mut self.state, State::Unknown) else { return };
        self.idle = None;
        self.offer = None;
        cx.background_spawn(async move { session.lock() }).detach();
        self.state = State::Closed(Status::Locked { email: String::new() });
        self.said = None;
        cx.notify();
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        let Some(cli) = self.cli.clone() else { return };
        self.offer = None;
        self.work(t!("Saindo"), cx, move || cli.sign_out(), |this, (), _| this.state = State::Closed(Status::SignedOut));
    }

    /// Start counting idle time again.
    fn stay_open(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Open { .. }) {
            return;
        }
        self.idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(IDLE).await;
            let _ = this.update(cx, |this, cx| this.lock(cx));
        }));
    }

    pub fn at(&mut self, page: String, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            self.said = None;
            cx.notify();
        }
    }

    pub fn filled(&mut self, done: bool, cx: &mut Context<Self>) {
        self.stay_open(cx);
        self.said = Some(if done { Ok(t!("Login preenchido").into()) } else { Err(t!("Não há campo de login visível nesta página").into()) });
        cx.notify();
    }

    /// With the vault locked nothing is offered, and the password is dropped at once.
    pub fn submitted(&mut self, tab: TabId, url: &str, user: String, pass: Secret, cx: &mut Context<Self>) {
        let State::Open { logins, .. } = &self.state else { return };
        let (Some(site), Some(host)) = (address::origin(url), address::host(url)) else { return };
        if !address::is_safe(url) {
            return;
        }
        let known = match compare(logins, url, &user, &pass) {
            Known::Same => None,
            Known::New => Some(None),
            Known::Changed(id) => Some(Some(id)),
        };
        self.offer = known.map(|known| Offer { tab, site, host, user, pass, known });
        self.stay_open(cx);
        cx.notify();
    }

    pub fn offer(&self, tab: TabId) -> Option<&Offer> {
        self.offer.as_ref().filter(|o| o.tab == tab)
    }

    pub fn forget_offer(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.offer.take_if(|o| o.tab == tab).is_some() {
            cx.notify();
        }
    }

    pub fn accept_offer(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let State::Open { session, .. } = &self.state else { return };
        // Kept while the vault is busy, so that the button can be pressed again.
        if self.busy.is_some() {
            return;
        }
        let session = session.clone();
        let Some(offer) = self.offer.take_if(|o| o.tab == tab) else { return };
        self.stay_open(cx);
        self.work(t!("Salvando a senha"), cx, move || match &offer.known {
            Some(id) => session.change(id, &offer.pass),
            None => session.add(&offer.host, &offer.site, &offer.user, &offer.pass),
        }, |this, saved, _| {
            if let State::Open { logins, .. } = &mut this.state {
                logins.retain(|l| l.id != saved.id);
                logins.push(saved);
                logins.sort_by_key(|l| apps::fold(&l.name));
                this.said = Some(Ok(t!("Senha salva no Bitwarden").into()));
            }
        });
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = matches!(self.state, State::Open { .. });
        h_flex().w_full().flex_shrink_0().gap(space::XXS)
            .child(typography::LABEL.apply(div()).flex_1().pl(space::XS).child(t!("Senhas")))
            .when(open, |d| d
                .child(IconButton::new("sync", IconName::RefreshCw, t!("Sincronizar")).disabled(self.busy.is_some()).on_click(cx.listener(|this, _, _, cx| this.refresh(cx))))
                .child(IconButton::new("lock", IconName::Lock, t!("Travar o cofre")).disabled(self.busy.is_some()).on_click(cx.listener(|this, _, _, cx| this.lock(cx)))))
            .child(IconButton::new("close-vault", IconName::X, t!("Fechar")).on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Close))))
    }

    fn missing(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex().gap(space::MD).p(space::XS)
            .child(typography::BODY.apply(div()).child(kit::prose(t!("As senhas ficam no Bitwarden, que as sincroniza com seus outros aparelhos."))))
            .child(typography::BODY.apply(div()).text_color(Palette::get(cx).text_muted)
                .child(tf!("Baixe o Bitwarden CLI para Windows e coloque o bw.exe em {}", self.data.join("bitwarden").display())))
            .child(Button::new("get", t!("Abrir a página do Bitwarden")).kind(ButtonKind::Primary).icon(IconName::ExternalLink)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Open(DOWNLOAD)))))
            .child(Button::new("again", t!("Procurar de novo")).on_click(cx.listener(|this, _, _, cx| this.look(cx))))
            .into_any_element()
    }

    fn form(&self, locked: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let busy = self.busy.is_some();
        let field = |state: &Entity<InputState>, icon: IconName, cx: &Context<Self>| {
            search_field(state, t!("Limpar"), cx).prefix(kit::Icon::new(icon).size(kit::tokens::icon::MD).text_color(p.text_muted))
        };
        let form = v_flex().gap(space::SM).p(space::XS);
        let form = match locked {
            Some(email) => form.child(typography::BODY.apply(div()).text_color(p.text_muted)
                .child(if email.is_empty() { t!("O cofre está travado").to_string() } else { tf!("O cofre de {email} está travado") })),
            None => form
                .child(Segmented::new("server", ["bitwarden.com", "bitwarden.eu"], self.server).on_select(kit::adapt(cx.listener(|this, i: &usize, _, cx| {
                    this.server = *i;
                    cx.notify();
                }))))
                .child(Segmented::new("how", [t!("E-mail"), t!("Chave de API")], usize::from(self.by_key)).on_select(kit::adapt(cx.listener(|this, i: &usize, _, cx| {
                    this.by_key = *i == 1;
                    cx.notify();
                }))))
                .when(!self.by_key, |d| d.child(field(&self.email, IconName::AtSign, cx)))
                .when(self.by_key, |d| d.child(field(&self.key_id, IconName::User, cx)).child(field(&self.key_secret, IconName::Lock, cx))),
        };
        form.child(field(&self.password, IconName::Lock, cx))
            .when(locked.is_none() && !self.by_key, |d| d.child(field(&self.code, IconName::Hash, cx)))
            .child(Button::new("enter", if locked.is_some() { t!("Destravar") } else { t!("Entrar") }).kind(ButtonKind::Primary).disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.enter(window, cx))))
            .when(locked.is_some(), |d| d.child(Button::new("out", t!("Sair desta conta")).kind(ButtonKind::Ghost).disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx)))))
            .when(locked.is_none() && self.by_key, |d| d.child(Button::new("key-help", t!("Onde encontro a chave?")).kind(ButtonKind::Ghost)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Asked::Open(API_KEY))))))
            .into_any_element()
    }

    fn logins(&self, logins: &[Login], cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let query = apps::fold(self.search.read(cx).value().trim());
        let safe = address::is_safe(&self.page);
        let row = |i: usize, login: &Login, here: bool, cx: &mut Context<Self>| {
            let row = ListRow::new((if here { "here" } else { "all" }, i), login.name.clone()).icon(IconName::Globe);
            let row = row.subtitle(if here && login.guarded { t!("Pede a senha mestra: use no app do Bitwarden").to_string() } else { login.user.clone() });
            if !here || login.guarded {
                return row;
            }
            let login = login.clone();
            row.on_click(cx.listener(move |_, _, _, cx| cx.emit(Asked::Fill(login.clone()))))
        };
        let here: Vec<_> = logins.iter().filter(|l| safe && l.belongs(&self.page)).enumerate().map(|(i, l)| row(i, l, true, cx)).collect();
        let found: Vec<&Login> = logins.iter().filter(|l| query.is_empty() || apps::fold(&format!("{} {}", l.name, l.user)).contains(&query)).collect();
        let more = found.len().saturating_sub(SHOWN);
        let all: Vec<_> = found.into_iter().take(SHOWN).enumerate().map(|(i, l)| row(i, l, false, cx)).collect();
        let note = |text: String| typography::CAPTION.apply(div()).px(space::MD).py(space::XS).text_color(p.text_muted).child(text);
        let none_here = here.is_empty().then(|| if safe { t!("Nenhum login salvo para este site") } else { t!("Abra um site com conexão segura para preencher") });
        v_flex().flex_1().min_h_0().gap(space::SM)
            .child(v_flex().flex_shrink_0().gap(space::XXS).child(section_label(t!("Neste site"), cx)).children(here).children(none_here.map(|t| note(t.into()))))
            .child(search_field(&self.search, t!("Limpar"), cx))
            .child(v_flex().id("logins").flex_1().min_h_0().gap(space::XXS).overflow_y_scroll()
                .when(all.is_empty(), |d| d.child(note(t!("Nada encontrado no cofre").into())))
                .children(all)
                .when(more > 0, |d| d.child(note(tf!("Mais {more}. Busque para encontrar.")))))
            .into_any_element()
    }
}

enum Known {
    Same,
    New,
    Changed(String),
}

/// What the vault already has for a login used at `url`.
fn compare(logins: &[Login], url: &str, user: &str, pass: &str) -> Known {
    let mut here = logins.iter().filter(|l| l.belongs(url) && (user.is_empty() || l.user.eq_ignore_ascii_case(user))).peekable();
    if here.peek().is_none() {
        return Known::New;
    }
    let first = here.clone().next().map(|l| l.id.clone()).unwrap_or_default();
    let several = here.clone().count() > 1;
    if here.any(|l| l.pass.as_str() == pass) {
        Known::Same
    } else if several {
        // It is not known which one changed, and a wrong guess would lose a password.
        Known::New
    } else {
        Known::Changed(first)
    }
}

impl Render for Vault {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let body = match &self.state {
            State::Unknown => v_flex().flex_1().into_any_element(),
            State::Closed(Status::Missing) => self.missing(cx),
            State::Closed(Status::SignedOut) => self.form(None, cx),
            State::Closed(Status::Locked { email }) => self.form(Some(email), cx),
            State::Open { logins, .. } if logins.is_empty() => {
                v_flex().flex_1().child(empty_state(IconName::ShieldCheck, t!("Cofre vazio"), t!("Entre em um site para salvar o primeiro login"), cx)).into_any_element()
            }
            State::Open { logins, .. } => self.logins(logins, cx),
        };
        let word = |text: SharedString, ink| typography::CAPTION.apply(div()).flex_shrink_0().px(space::XS).text_color(ink).child(text);
        v_flex().size_full().p(space::SM).gap(space::SM)
            .child(self.head(cx))
            .children(self.busy.map(|b| word(b.into(), p.text_muted)))
            .children(self.said.clone().map(|s| match s {
                Ok(text) => word(text, p.success),
                Err(text) => word(text, p.danger),
            }))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(id: &str, user: &str, pass: &str) -> Login {
        Login::sample(id, user, pass, "https://exemplo.com")
    }

    #[test]
    fn only_a_password_the_vault_lacks_is_offered() {
        let url = "https://exemplo.com/entrar";
        let one = [login("1", "ana", "a")];
        assert!(matches!(compare(&one, url, "Ana", "a"), Known::Same));
        assert!(matches!(compare(&one, url, "ana", "b"), Known::Changed(id) if id == "1"));
        assert!(matches!(compare(&one, url, "bia", "b"), Known::New));
        assert!(matches!(compare(&one, "https://outro.com", "ana", "a"), Known::New));
        // Without a name on the page, two accounts cannot be told apart.
        let two = [login("1", "ana", "a"), login("2", "bia", "b")];
        assert!(matches!(compare(&two, url, "", "b"), Known::Same));
        assert!(matches!(compare(&two, url, "", "c"), Known::New));
    }
}
