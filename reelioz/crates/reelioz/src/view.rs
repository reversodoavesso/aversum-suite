//! A janela. Uma só view desenha todas as telas a partir de `model::Content` e `form::Form`.

use std::time::Duration;

use axum::http::Method;
use gpui::{
    AnyElement, App as Gpui, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement, PathPromptOptions, Pixels, Render, ScrollHandle, SharedString, Styled, StyledImage,
    Subscription, UniformListScrollHandle, Window, div, img, px, uniform_list,
};
use kit::{
    Badge, Banner, Button, ButtonKind, Chips, ContextMenu, Disclosure, FluentBuilder as _, Icon, IconButton, IconName, InputEvent,
    InputState, ListRow, LookPanel, MenuButton, MenuItem, Palette, Progress, ScrollArea, Scrollbar, Segmented, Select, SettingRow,
    Spinner, Switch, Tabs, Toasts, Tone, adapt, card, divider, empty_state, frame, h_flex, labels, password_field, plate,
    search_field, section_label, style, text_area, text_field, text_input,
    tokens::{BORDER, icon, radius, space, typography},
    v_flex,
};
use reelix_api_types::SetupStatus;
use reelix_api_types::providers::ProviderKind;
use serde_json::Value;

use crate::api::{Api, ApiError, ApiResult};
use crate::form::{Answer, Field, Form, Kind, field};
use crate::images::{self, Covers};
use crate::model::{Action, Ask, Call, Card, Content, Head, Lookup, Media, Page, Row, Settings, Tool, Wanted, filter};
use crate::{forms, pages};

const SIDEBAR: Pixels = px(216.);
const ROW: Pixels = px(56.);
const TILE: f32 = 148.;
const TILE_ROW: Pixels = px(282.);
/// De quanto em quanto tempo as telas com trabalho em andamento se atualizam.
const LIVE: Duration = Duration::from_secs(5);

const MAX_BACK: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    Gate,
    Page,
    Dialog,
}

struct FormState {
    /// Distingue este formulário de outro aberto depois, quando uma resposta chega tarde.
    id: usize,
    form: Form,
    answers: Vec<Answer>,
    inputs: Vec<Option<Entity<InputState>>>,
    advanced: bool,
    busy: bool,
    message: Option<(String, Tone)>,
    _enter: Vec<Subscription>,
}

impl FormState {
    fn collect(&self, cx: &Gpui) -> Vec<Answer> {
        self.answers
            .iter()
            .zip(&self.inputs)
            .map(|(answer, input)| match input {
                Some(input) => Answer::Text(input.read(cx).value().to_string()),
                None => answer.clone(),
            })
            .collect()
    }
}

enum Gate {
    Starting,
    Broken(String),
    /// Criar a conta ou entrar.
    Form(FormState),
    Inside,
}

enum Dialog {
    Loading,
    Form(FormState),
    Confirm(Call),
}


pub struct App {
    api: Api,
    gate: Gate,
    page: Page,
    back: Vec<Page>,
    content: Option<ApiResult<Content>>,
    /// Índices das linhas que passam no filtro.
    shown: Vec<usize>,
    page_form: Option<FormState>,
    /// Cada carga tem um número; só a mais recente pode mudar a tela.
    turn: usize,
    loading: bool,
    asked: String,
    grid: bool,
    dialog: Option<Dialog>,
    toasts: Entity<Toasts>,
    /// Feito quando se abre a aba Aparência.
    look: Option<Entity<LookPanel>>,
    next_id: usize,
    covers: Covers,
    search: Entity<InputState>,
    focus: FocusHandle,
    list: UniformListScrollHandle,
    body: ScrollHandle,
    _search: Subscription,
}

fn menu() -> Vec<(&'static str, Vec<(IconName, Page)>)> {
    vec![
        (
            "",
            vec![
                (IconName::House, Page::Dashboard),
                (IconName::Calendar, Page::Calendar),
                (IconName::Plus, Page::Add(Media::Movie)),
                (IconName::Search, Page::Search),
            ],
        ),
        (
            "Biblioteca",
            vec![
                (IconName::Video, Page::Movies),
                (IconName::Monitor, Page::Series),
                (IconName::Library, Page::Authors),
                (IconName::Music, Page::Artists),
                (IconName::Mic, Page::Radio),
                (IconName::Layers, Page::Collections),
                (IconName::SearchX, Page::Wanted(Wanted::Movies, false)),
            ],
        ),
        (
            "Atividade",
            vec![
                (IconName::Inbox, Page::Queue),
                (IconName::Download, Page::Direct),
                (IconName::ListChecks, Page::Requests),
            ],
        ),
        (
            "Sistema",
            vec![
                (IconName::Server, Page::Providers(ProviderKind::Indexer)),
                (IconName::Folder, Page::Folders),
                (IconName::SlidersHorizontal, Page::Profiles),
                (IconName::Settings, Page::Settings(Settings::Metadata)),
                (IconName::Wrench, Page::Tasks),
            ],
        ),
    ]
}

/// O item do menu que contém a tela atual.
fn within(item: &Page, page: &Page) -> bool {
    item.title() == page.title() || item.tabs().iter().any(|(_, p)| p == page)
}

fn login() -> Form {
    Form::new("Entrar", Method::POST, "/auth/login")
        .fields([
            field("username", "Usuário", Kind::Text).required(),
            field("password", "Senha", Kind::Secret).required(),
            field("remember_me", "Manter conectado", Kind::Bool).value(true),
        ])
        .submit("Entrar", "")
}

fn setup() -> Form {
    Form::new("Criar a sua conta", Method::POST, "/setup")
        .intro("Ela protege a biblioteca neste computador e não sai daqui.")
        .fields([
            field("username", "Usuário", Kind::Text).help("Letras, números, ponto, hífen e sublinhado.").required(),
            field("password", "Senha", Kind::Secret).help("Pelo menos 8 caracteres.").required(),
            field("again", "Repita a senha", Kind::Secret).required(),
        ])
        .submit("Criar conta", "")
}

/// O texto de uma resposta de teste, e se deu certo.
fn verdict(reply: &Value) -> (String, Tone) {
    let ok = reply.get("ok").and_then(Value::as_bool).unwrap_or(true);
    let message = reply.get("message").and_then(Value::as_str).filter(|m| !m.is_empty());
    let failed = || {
        let checks = reply.get("checks")?.as_array()?;
        let bad = checks.iter().find(|c| c.get("ok").and_then(Value::as_bool) == Some(false))?;
        bad.get("message").and_then(Value::as_str)
    };
    if ok {
        ("O teste passou.".into(), Tone::Success)
    } else {
        (format!("O teste falhou: {}", message.or_else(failed).unwrap_or("sem detalhes")), Tone::Danger)
    }
}

fn one_line(text: &str) -> String {
    text.chars().take(240).map(|c| if c.is_control() { ' ' } else { c }).collect()
}


impl App {
    pub fn new(api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = text_field("Filtrar", window, cx);
        let _search = cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change if this.page.lookup() == Lookup::Filter => {
                this.refilter(cx);
                this.list.scroll_to_item(0, gpui::ScrollStrategy::Top);
                cx.notify();
            }
            InputEvent::PressEnter { .. } if matches!(this.page.lookup(), Lookup::Ask(_)) => {
                this.asked = this.search.read(cx).value().to_string();
                this.load(false, window, cx);
            }
            _ => {}
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(LIVE).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    let idle = matches!(this.gate, Gate::Inside) && !this.loading && this.dialog.is_none();
                    if idle && this.page.live() && window.is_window_active() {
                        this.load(true, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            api,
            gate: Gate::Starting,
            page: Page::Dashboard,
            back: Vec::new(),
            content: None,
            shown: Vec::new(),
            page_form: None,
            turn: 0,
            loading: false,
            asked: String::new(),
            grid: true,
            dialog: None,
            toasts: cx.new(|_| Toasts::new("Dispensar")),
            look: None,
            next_id: 0,
            covers: Covers::default(),
            search,
            focus: cx.focus_handle(),
            list: UniformListScrollHandle::new(),
            body: ScrollHandle::new(),

            _search,
        };
        this.focus.focus(window, cx);
        this.start(window, cx);
        this
    }

    fn id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }

    /// Roda `work` no servidor e entrega o resultado à janela.
    fn ask<T: Send + 'static>(
        &self,
        work: impl Future<Output = ApiResult<T>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, ApiResult<T>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let work = self.api.run(work);
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await.unwrap_or_else(|_| Err(ApiError::local("A operação foi interrompida.")));
            // Falha só quando a janela já fechou.
            this.update_in(cx, |this, window, cx| done(this, result, window, cx)).ok();
        })
        .detach();
    }

    // ---------- Entrada ----------

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gate = Gate::Starting;
        let api = self.api.clone();
        let work = async move {
            api.ready().await?;
            let status: SetupStatus = api.get("/setup").await?;
            if status.needs_setup {
                return Ok(Some(setup()));
            }
            match api.get::<Value>("/auth/me").await {
                Ok(_) => Ok(None),
                Err(e) if e.status == 401 => Ok(Some(login())),
                Err(e) => Err(e),
            }
        };
        self.ask(work, window, cx, |this, result, window, cx| {
            match result {
                Ok(Some(form)) => this.gate = Gate::Form(this.form_state(form, Host::Gate, window, cx)),
                Ok(None) => this.enter(window, cx),
                Err(e) => this.gate = Gate::Broken(e.message),
            }
            cx.notify();
        });
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gate = Gate::Inside;
        self.back.clear();
        self.show(Page::Dashboard, window, cx);
    }

    /// A sessão acabou ou o usuário saiu.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.api.forget();
        self.turn += 1;
        self.dialog = None;
        self.content = None;
        self.page_form = None;
        self.gate = Gate::Form(self.form_state(login(), Host::Gate, window, cx));
        cx.notify();
    }

    // ---------- Navegação ----------

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page != self.page {
            self.back.push(self.page.clone());
            if self.back.len() > MAX_BACK {
                self.back.remove(0);
            }
        }
        self.show(page, window, cx);
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.back.pop() {
            self.show(page, window, cx);
        }
    }

    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        // Entre as abas de Adicionar, o termo digitado continua valendo.
        let same_question = matches!((&self.page, &page), (Page::Add(_), Page::Add(_)));
        self.page = page;
        if !same_question {
            self.asked.clear();
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let hint = match self.page.lookup() {
            Lookup::Ask(hint) => hint,
            _ => "Filtrar",
        };
        self.search.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        if matches!(self.page.lookup(), Lookup::Ask(_)) {
            self.search.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        self.list.scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.body.set_offset(gpui::point(px(0.), px(0.)));
        self.load(false, window, cx);
    }

    /// `quiet` atualiza sem apagar o que está na tela.
    fn load(&mut self, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.turn += 1;
        self.loading = true;
        if !quiet {
            self.content = None;
            self.page_form = None;
            self.shown.clear();
        }
        let (turn, api, page, asked) = (self.turn, self.api.clone(), self.page.clone(), self.asked.clone());
        let work = async move { pages::load(&api, &page, &asked).await };
        self.ask(work, window, cx, move |this, result, window, cx| {
            if this.turn != turn {
                return;
            }
            this.loading = false;
            match result {
                Err(e) if e.status == 401 => return this.leave(window, cx),
                // Uma falha passageira não apaga a tela que já estava boa.
                Err(_) if quiet && matches!(this.content, Some(Ok(_))) => {}
                result => {
                    let form = result.as_ref().ok().and_then(|c| c.form.clone());
                    this.page_form = form.map(|f| this.form_state(f, Host::Page, window, cx));
                    this.content = Some(result);
                    this.refilter(cx);
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn refilter(&mut self, cx: &Context<Self>) {
        let query = if self.page.lookup() == Lookup::Filter { self.search.read(cx).value() } else { "".into() };
        self.shown = match &self.content {
            Some(Ok(content)) => filter(&content.rows, &query),
            _ => Vec::new(),
        };
    }

    // ---------- Ações ----------

    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Go(page) => self.go(page, window, cx),
            Action::Call(call) if call.confirm.is_some() => {
                self.dialog = Some(Dialog::Confirm(call));
                self.focus.focus(window, cx);
            }
            Action::Call(call) => self.run(call, window, cx),
            Action::Ask(ask) => self.open_form(ask, window, cx),
            Action::PickFolder => self.pick_folder(window, cx),
            Action::Logout => {
                let api = self.api.clone();
                let work = async move { api.call(Method::POST, "/auth/logout", None).await };
                self.ask(work, window, cx, |this, _, window, cx| this.leave(window, cx));
            }
        }
        cx.notify();
    }

    fn run(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let Call { method, path, body, done, then, .. } = call;
        let work = async move { api.call(method, &path, body.as_ref()).await };
        self.ask(work, window, cx, move |this, result, window, cx| match result {
            Ok(reply) => {
                let (text, tone) = if done.is_empty() { verdict(&reply) } else { (done, Tone::Success) };
                this.toast(text, tone, cx);
                this.after(then, window, cx);
            }
            Err(e) => this.failed(e, window, cx),
        });
    }

    /// Mostra o resultado de uma mudança: outra tela, ou a mesma com os dados novos.
    fn after(&mut self, then: Option<Page>, window: &mut Window, cx: &mut Context<Self>) {
        match then {
            Some(page) => {
                // Voltar não deve levar ao item excluído nem ao formulário já salvo.
                self.back.retain(|p| *p != page);
                self.show(page, window, cx);
            }
            None => self.load(true, window, cx),
        }
    }

    fn failed(&mut self, e: ApiError, window: &mut Window, cx: &mut Context<Self>) {
        if e.status == 401 {
            self.leave(window, cx);
        } else {
            self.toast(e.message, Tone::Danger, cx);
        }
    }

    fn toast(&mut self, text: impl Into<String>, tone: Tone, cx: &mut Context<Self>) {
        let text = text.into();
        self.toasts.update(cx, |toasts, cx| toasts.show(text, tone, cx));
    }

    // ---------- Formulários ----------

    fn form_state(&mut self, form: Form, host: Host, window: &mut Window, cx: &mut Context<Self>) -> FormState {
        let answers: Vec<Answer> = form.fields.iter().map(Field::answer).collect();
        let mut enter = Vec::new();
        let inputs: Vec<_> = form
            .fields
            .iter()
            .zip(&answers)
            .map(|(f, answer)| {
                let Answer::Text(text) = answer else { return None };
                let input = cx.new(|cx| {
                    let mut state = InputState::new(window, cx).masked(f.kind == Kind::Secret);
                    if f.kind == Kind::Json {
                        state = state.rows(12);
                    }
                    state = state.default_value(text.clone());
                    state.set_context_menu_enabled(false);
                    state
                });
                enter.push(cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit(host, window, cx);
                    }
                }));
                Some(input)
            })
            .collect();
        if host != Host::Page
            && let Some(first) = inputs.iter().flatten().next()
        {
            first.update(cx, |s, cx| s.focus(window, cx));
        }
        FormState {
            id: self.id(),
            form,
            answers,
            inputs,
            advanced: false,
            busy: false,
            message: None,
            _enter: enter,
        }
    }

    fn form_mut(&mut self, host: Host) -> Option<&mut FormState> {
        match host {
            Host::Gate => match &mut self.gate {
                Gate::Form(state) => Some(state),
                _ => None,
            },
            Host::Page => self.page_form.as_mut(),
            Host::Dialog => match &mut self.dialog {
                Some(Dialog::Form(state)) => Some(state),
                _ => None,
            },
        }
    }

    fn open_form(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::Loading);
        self.focus.focus(window, cx);
        let api = self.api.clone();
        let work = async move { forms::build(&api, ask).await };
        self.ask(work, window, cx, |this, result, window, cx| {
            // Fechado antes de carregar.
            if !matches!(this.dialog, Some(Dialog::Loading)) {
                return;
            }
            this.dialog = None;
            match result {
                Ok(form) => {

                    this.dialog = Some(Dialog::Form(this.form_state(form, Host::Dialog, window, cx)));
                }
                Err(e) => this.failed(e, window, cx),
            }
            cx.notify();
        });
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submit(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let Some(state) = self.form_mut(host) else { return };
        if state.busy {
            return;
        }
        let answers = state.collect(cx);
        let mut request = state.form.request(&answers);
        // A repetição da senha só é conferida aqui; o servidor não a conhece.
        if let Ok((_, Some(Value::Object(body)))) = &mut request
            && let Some(again) = body.remove("again")
            && body.get("password") != Some(&again)
        {
            request = Err("As senhas não são iguais.".into());
        }
        let (path, body) = match request {
            Ok(request) => request,
            Err(e) => {
                state.message = Some((e, Tone::Danger));
                return cx.notify();
            }
        };
        state.busy = true;
        state.message = None;
        let keep = body.as_ref().and_then(|b| b.get("remember_me")).and_then(Value::as_bool).unwrap_or(false);
        let (id, method, done, then) =
            (state.id, state.form.method.clone(), state.form.done.clone(), state.form.then.clone());
        let work = async move { api.call(method, &path, body.as_ref()).await };
        self.ask(work, window, cx, move |this, result, window, cx| {
            let current = this.form_mut(host).filter(|s| s.id == id);
            match (result, current) {
                (Ok(_), _) if host == Host::Gate => {
                    this.api.remember(keep);
                    this.enter(window, cx);
                }
                (Ok(_), current) => {
                    let open = current.is_some();
                    this.toast(done, Tone::Success, cx);
                    if open {
                        if host == Host::Dialog {
                            this.close_dialog(window, cx);
                        }
                        this.after(then, window, cx);
                    }
                }
                (Err(e), _) if e.status == 401 && host != Host::Gate => this.leave(window, cx),
                (Err(e), Some(state)) => {
                    state.busy = false;
                    state.message = Some((e.message, Tone::Danger));
                }
                (Err(e), None) => this.toast(e.message, Tone::Danger, cx),
            }
            cx.notify();
        });
        cx.notify();
    }

    fn test(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let Some(state) = self.form_mut(host).filter(|s| !s.busy) else { return };
        let Some(path) = state.form.test.clone() else { return };
        let body = match state.form.body(&state.collect(cx)) {
            Ok(body) => body,
            Err(e) => {
                state.message = Some((e, Tone::Danger));
                return cx.notify();
            }
        };
        state.busy = true;
        state.message = Some(("Testando...".into(), Tone::Neutral));
        let id = state.id;
        let work = async move { api.call(Method::POST, &path, Some(&body)).await };
        self.ask(work, window, cx, move |this, result, _, cx| {
            if let Some(state) = this.form_mut(host).filter(|s| s.id == id) {
                state.busy = false;
                state.message = Some(result.map_or_else(|e| (e.message, Tone::Danger), |reply| verdict(&reply)));
                cx.notify();
            }
        });
        cx.notify();
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Escolher pasta".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            // Cancelar não é um erro.
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let query = format!("folder={}", crate::api::encode(&path.display().to_string()));
            this.update_in(cx, |this, window, cx| this.go(Page::Manual(query), window, cx)).ok();
        })
        .detach();
    }

    fn pick_path(&mut self, host: Host, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.form_mut(host) else { return };
        let Some(input) = state.inputs.get(at).cloned().flatten() else { return };
        let file = state.form.fields[at].kind == Kind::File;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: file,
            directories: !file,
            multiple: false,
            prompt: Some(if file { "Escolher arquivo" } else { "Escolher pasta" }.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            // Cancelar não é um erro.
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |_, window, cx| {
                input.update(cx, |s, cx| s.set_value(path.display().to_string(), window, cx));
            })
            .ok();
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let inside = matches!(self.gate, Gate::Inside);
        match k.key.as_str() {
            "escape" if self.dialog.is_some() => self.close_dialog(window, cx),
            "f5" if inside && self.dialog.is_none() => self.load(false, window, cx),
            "left" if k.modifiers.alt && inside && self.dialog.is_none() => self.go_back(window, cx),
            "f" if k.modifiers.control && inside && self.dialog.is_none() && self.page.lookup() != Lookup::None => {
                self.search.update(cx, |s, cx| s.focus(window, cx));
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---------- Desenho ----------

    fn cover(&mut self, url: Option<&String>, fallback: IconName, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let image = url.and_then(|url| {
            let url = images::sized(url, w > 100.);
            if self.covers.claim(&url) {
                let (api, asked) = (self.api.clone(), url.clone());
                let work = self.api.run(images::fetch(api, asked.clone()));
                cx.spawn(async move |this, cx| {
                    let image = work.await.ok().flatten();
                    this.update(cx, |this, cx| {
                        for old in this.covers.finish(&asked, image) {
                            old.remove_asset(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            self.covers.get(&url)
        });
        h_flex()
            .flex_shrink_0()
            .w(px(w))
            .h(px(h))
            .rounded(radius::SMALL)
            .overflow_hidden()
            .bg(p.hover)
            .justify_center()
            .map(|d| match image {
                Some(image) => d.child(img(image).size_full().rounded(radius::SMALL).object_fit(ObjectFit::Cover)),
                None => d.child(Icon::new(fallback).size(if w > 100. { px(32.) } else { icon::LG }).text_color(p.text_faint)),
            })
            .into_any_element()
    }

    fn tools(&self, id: &'static str, at: usize, tools: &[Tool], cx: &mut Context<Self>) -> Vec<IconButton> {
        tools
            .iter()
            .enumerate()
            .map(|(i, t)| {
                IconButton::new(SharedString::from(format!("{id}-{at}-{i}")), t.icon, t.label.clone())
                    .on_click(self.press(&t.action, cx))
            })
            .collect()
    }

    /// Faz `action` quando se aperta um controle.
    fn press(&self, action: &Action, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut Gpui) + 'static {
        let action = action.clone();
        cx.listener(move |this, _: &ClickEvent, window, cx| {
            // O clique é do botão, não da linha embaixo dele.
            cx.stop_propagation();
            this.act(action.clone(), window, cx);
        })
    }

    /// As mesmas ações dos botões de uma linha, no botão direito.
    fn menu(&self, row: &Row, cx: &Context<Self>) -> Vec<MenuItem> {
        let open = row.open.iter().map(|a| MenuItem::new("Abrir").icon(IconName::ArrowRight).on_click(self.press(a, cx)));
        let rest = row.tools.iter().map(|t| {
            let item = MenuItem::new(t.label.clone()).icon(t.icon).on_click(self.press(&t.action, cx));
            if matches!(t.icon, IconName::Trash) { item.danger() } else { item }
        });
        open.chain(rest).collect()
    }

    fn line(&self, at: usize) -> Option<Row> {
        match &self.content {
            Some(Ok(content)) => content.rows.get(*self.shown.get(at)?).cloned(),
            _ => None,
        }
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.line(at) else { return div().h(ROW).into_any_element() };
        if row.heading {
            return h_flex().h(ROW).items_end().pb(space::SM).child(section_label(row.title, cx)).into_any_element();
        }
        let p = Palette::get(cx);
        let glyph = row.icon.unwrap_or(IconName::File);
        let picture = if row.cover.is_some() {
            self.cover(row.cover.as_ref(), glyph, 32., 44., cx)
        } else {
            h_flex().flex_shrink_0().w(px(32.)).justify_center().child(Icon::new(glyph).size(icon::LG).text_color(p.text_muted)).into_any_element()
        };
        let menu = self.menu(&row, cx);
        let buttons = self.tools("tool", at, &row.tools, cx);
        let progress = row.progress.map(|v| div().flex_shrink_0().w(px(88.)).child(Progress::new(("bar", at), row.title.clone(), v)));
        let trailing = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .children(progress)
            .children(row.badges.iter().map(|(label, tone)| Badge::new(label.clone(), *tone)))
            .child(h_flex().children(buttons));
        let mut line = ListRow::new(("row", at), one_line(&row.title)).leading(picture).trailing(trailing);
        if !row.detail.is_empty() {
            line = line.subtitle(one_line(&row.detail));
        }
        if let Some(action) = &row.open {
            line = line.on_click(self.press(action, cx));
        }
        let line = div().w_full().child(line);
        h_flex()
            .h(ROW)
            .w_full()
            .map(|d| if menu.is_empty() { d.child(line) } else {
                // O menu não ocupa a linha sozinho: a coluna o estica.
                d.child(v_flex().flex_1().min_w_0().child(ContextMenu::new(("more", at), row.title, line, menu)))
            })
            .into_any_element()
    }

    fn tile(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.line(at) else { return div().w(px(TILE)).into_any_element() };
        let picture = self.cover(row.cover.as_ref(), row.icon.unwrap_or(IconName::Image), TILE - 12., 204., cx);
        let menu = self.menu(&row, cx);
        let (action, this) = (row.open.clone(), cx.weak_entity());
        let tile = plate(("tile", at), row.title.clone(), cx, move |window, cx| {
            if let Some(action) = action.clone() {
                // Falha só quando a janela já fechou.
                this.update(cx, |this, cx| this.act(action, window, cx)).ok();
            }
        })
        .flex()
        .flex_col()
        .items_start()
        .w(px(TILE))
        .h(TILE_ROW - px(10.))
        .flex_shrink_0()
        .p(px(5.))
        .gap(space::XS)
        .child(picture)
        .children(row.progress.map(|v| Progress::new(("tile-bar", at), row.title.clone(), v)))
        .child(typography::BODY.apply(div()).w_full().truncate().child(row.title.clone()))
        .child(h_flex().children(row.badges.first().map(|(label, tone)| Badge::new(label.clone(), *tone))));
        if menu.is_empty() { tile.into_any_element() } else { ContextMenu::new(("tile-more", at), row.title, tile, menu).into_any_element() }
    }

    fn rows(&mut self, covers: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let list = if covers && self.grid {
            let room = f32::from(window.viewport_size().width - SIDEBAR) - 48.;
            let across = ((room / (TILE + 8.)) as usize).max(1);
            uniform_list(
                "tiles",
                self.shown.len().div_ceil(across),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let end = this.shown.len();
                    range
                        .map(|line| {
                            let tiles = line * across..((line + 1) * across).min(end);
                            h_flex().h(TILE_ROW).items_start().gap(space::SM).children(tiles.map(|i| this.tile(i, cx)).collect::<Vec<_>>())
                        })
                        .collect::<Vec<_>>()
                }),
            )
        } else {
            uniform_list(
                "rows",
                self.shown.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.map(|i| this.row(i, cx)).collect::<Vec<_>>()),
            )
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list.track_scroll(&self.list).size_full())
            .child(Scrollbar::list("list-bar", &self.list, style::scrollbars()))
            .into_any_element()
    }

    fn cards(cards: &[Card], cx: &Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        h_flex().flex_shrink_0().items_stretch().gap(space::MD).children(cards.iter().map(|c| {
            card(cx)
                .flex_1()
                .min_w_0()
                .gap(space::SM)
                .child(
                    h_flex()
                        .justify_between()
                        .child(typography::LABEL.apply(div()).child(c.title.clone()))
                        .children(c.badge.clone().map(|(label, tone)| Badge::new(label, tone))),
                )
                .children(c.lines.iter().map(|(name, value)| {
                    typography::BODY
                        .apply(h_flex())
                        .justify_between()
                        .gap(space::MD)
                        .child(div().flex_shrink_0().text_color(p.text_muted).child(name.clone()))
                        .child(div().min_w_0().truncate().child(value.clone()))
                }))
        }))
    }

    fn head(&mut self, head: &Head, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let picture = head.cover.is_some().then(|| self.cover(head.cover.as_ref(), IconName::Image, 104., 156., cx));
        h_flex()
            .flex_shrink_0()
            .items_start()
            .gap(space::LG)
            .children(picture)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::SM)
                    .child(typography::TITLE.apply(div()).truncate().child(head.title.clone()))
                    .when(!head.detail.is_empty(), |d| {
                        d.child(typography::BODY.apply(div()).truncate().text_color(p.text_muted).child(head.detail.clone()))
                    })
                    .when(!head.badges.is_empty(), |d| {
                        d.child(h_flex().gap(space::SM).children(head.badges.iter().map(|(l, t)| Badge::new(l.clone(), *t))))
                    })
                    .when(!head.overview.is_empty(), |d| {
                        d.child(typography::BODY.apply(div()).max_w(px(820.)).line_clamp(4).child(head.overview.clone()))
                    }),
            )
            .into_any_element()
    }

    fn tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tabs = self.page.tabs();
        if tabs.is_empty() {
            return None;
        }
        let at = tabs.iter().position(|(_, p)| *p == self.page).unwrap_or(0);
        let pages: Vec<Page> = tabs.iter().map(|(_, p)| p.clone()).collect();
        let select = adapt(cx.listener(move |this, i: &usize, window, cx| this.show(pages[*i].clone(), window, cx)));
        Some(if tabs.len() <= 5 {
            h_flex().child(Segmented::new("tabs", tabs.iter().map(|(name, _)| *name), at).on_select(select)).into_any_element()
        } else {
            tabs.iter().fold(Tabs::new("tabs", at), |all, (name, _)| all.tab(*name)).on_select(select).into_any_element()
        })
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut at = 0usize;
        let mut column = v_flex().p(space::SM).gap(space::XXS);
        for (group, items) in menu() {
            if !group.is_empty() {
                column = column.child(section_label(group, cx).pt(space::MD));
            }
            for (glyph, page) in items {
                at += 1;
                column = column.child(
                    ListRow::new(("menu", at), page.title()).icon(glyph).selected(within(&page, &self.page)).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| this.go(page.clone(), window, cx)),
                    ),
                );
            }
        }
        div().w(SIDEBAR).h_full().flex_shrink_0().child(ScrollArea::new("side", column))
    }

    fn main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let ready = match &self.content {
            // As linhas são lidas uma a uma pela lista; aqui basta o resto.
            Some(Ok(c)) => Some(clone_without_rows(c)),
            _ => None,
        };
        let error = match &self.content {
            Some(Err(e)) => Some(e.message.clone()),
            _ => None,
        };
        let (note, tools, covers) = ready.as_ref().map_or_else(
            || (String::new(), Vec::new(), false),
            |c| (c.note.clone(), c.tools.clone(), c.covers),
        );
        let grid = self.grid;
        // Os primeiros ficam à vista; o resto, num menu.
        let (first, more) = tools.split_at(tools.len().min(if tools.len() <= 5 { 5 } else { 4 }));
        let mut actions: Vec<AnyElement> = first
            .iter()
            .enumerate()
            .map(|(i, t)| {
                Button::new(("action", i), t.label.clone()).icon(t.icon).on_click(self.press(&t.action, cx)).into_any_element()
            })
            .collect();
        if !more.is_empty() {
            let items = more
                .iter()
                .map(|t| {
                    let item = MenuItem::new(t.label.clone()).icon(t.icon).on_click(self.press(&t.action, cx));
                    if matches!(t.icon, IconName::Trash) { item.danger() } else { item }
                })
                .collect();
            actions.push(MenuButton::new("action-more", "Mais ações", items).icon_only(IconName::Ellipsis).into_any_element());
        }
        let search = (self.page.lookup() != Lookup::None)
            .then(|| div().w(px(280.)).flex_shrink_0().child(search_field(&self.search, "Limpar", cx)));
        let top = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .children((!self.back.is_empty()).then(|| {
                IconButton::new("back", IconName::ArrowLeft, "Voltar (Alt+Esquerda)")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.go_back(window, cx)))
            }))
            .child(typography::TITLE.apply(div()).flex_shrink_0().child(self.page.title()))
            .child(typography::CAPTION.apply(div()).flex_1().min_w_0().truncate().text_color(p.text_muted).child(note))
            .children(search)
            .children(covers.then(|| {
                let (glyph, label) =
                    if grid { (IconName::LayoutList, "Ver em lista") } else { (IconName::LayoutGrid, "Ver capas") };
                IconButton::new("grid", glyph, label).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.grid = !this.grid;
                    cx.notify();
                }))
            }))
            .child(
                IconButton::new("reload", IconName::RefreshCw, "Atualizar (F5)")
                    .disabled(self.loading)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.load(false, window, cx))),
            );
        let bar = (!actions.is_empty()).then(|| h_flex().flex_shrink_0().flex_wrap().gap(space::SM).children(actions));

        let mut column = v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .p(space::LG)
            .gap(space::MD)
            .child(top)
            .children(self.tabs(cx));
        if self.page == Page::Settings(Settings::Look) {
            let look = self.look.get_or_insert_with(|| cx.new(|cx| LookPanel::new(window, cx))).clone();
            return column.child(self.scrolled(look)).into_any_element();
        }
        if let Some(message) = error {
            return column
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .items_center()
                        .justify_center()
                        .gap(space::MD)
                        .child(div().h(px(140.)).child(empty_state(
                            IconName::TriangleAlert,
                            "Não foi possível abrir esta tela",
                            message,
                            cx,
                        )))
                        .child(
                            Button::new("retry", "Tentar de novo")
                                .icon(IconName::RefreshCw)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.load(false, window, cx))),
                        ),
                )
                .into_any_element();
        }
        let Some(content) = ready else {
            let wait = if self.asked.is_empty() { "Carregando" } else { "Procurando" };
            return column.child(waiting(wait)).into_any_element();
        };
        if let Some(head) = &content.head {
            column = column.child(self.head(head, cx));
        }
        column = column.children(bar);
        if !content.cards.is_empty() {
            column = column.child(Self::cards(&content.cards, cx));
        }
        if self.page_form.is_some() {
            let form = self.form(Host::Page, cx);
            return column.child(self.scrolled(form)).into_any_element();
        }
        if !self.shown.is_empty() {
            return column.child(self.rows(content.covers, window, cx)).into_any_element();
        }
        let filtered = matches!(&self.content, Some(Ok(c)) if !c.rows.is_empty());
        let nothing = if filtered {
            Some((IconName::SearchX, "Nada combina com o filtro".to_owned(), "Tente um termo mais curto.".to_owned()))
        } else {
            content.empty
        };
        column
            .children(nothing.map(|(glyph, title, next)| {
                div().flex_1().min_h_0().child(empty_state(glyph, title, next, cx))
            }))
            .into_any_element()
    }

    /// Uma página mais alta que a janela, numa coluna fácil de ler.
    fn scrolled(&self, content: impl IntoElement) -> impl IntoElement {
        let content = v_flex().max_w(px(720.)).pr(space::LG).pb(space::LG).child(content);
        div().flex_1().min_h_0().child(ScrollArea::new("body", content).track(&self.body))
    }

    // ---------- Desenho de formulários ----------

    /// Os campos de um formulário e o que ele tem a dizer. O diálogo tem os seus próprios botões.
    fn form(&mut self, host: Host, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = self.form_mut(host) else { return div().into_any_element() };
        let (busy, message, advanced) = (state.busy, state.message.clone(), state.advanced);
        let (intro, submit, danger) = (state.form.intro.clone(), state.form.submit.clone(), state.form.danger);
        let testable = state.form.test.is_some();
        let fields: Vec<_> = state
            .form
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f.clone(), state.answers[i].clone(), state.inputs[i].clone()))
            .collect();
        let p = Palette::get(cx);
        let mut column = v_flex().gap(space::MD);
        if !intro.is_empty() {
            column = column.child(typography::BODY.apply(div()).text_color(p.text_muted).child(intro));
        }
        let (rare, usual): (Vec<_>, Vec<_>) = fields.into_iter().partition(|(_, f, ..)| f.advanced);
        for (i, f, answer, input) in usual {
            column = column.child(self.field(host, i, f, answer, input, cx));
        }
        if !rare.is_empty() {
            let mut more = v_flex().gap(space::MD).pt(space::SM);
            for (i, f, answer, input) in rare {
                more = more.child(self.field(host, i, f, answer, input, cx));
            }
            column = column.child(Disclosure::new("advanced", "Opções avançadas", advanced).content(more).on_toggle(adapt(
                cx.listener(move |this, open: &bool, _, cx| {
                    if let Some(state) = this.form_mut(host) {
                        state.advanced = *open;
                        cx.notify();
                    }
                }),
            )));
        }
        let test = testable.then(|| {
            Button::new("test", "Testar")
                .icon(IconName::Activity)
                .disabled(busy)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.test(host, window, cx)))
        });
        column = column.children(message.map(|(text, tone)| Banner::new("message", text, tone)));
        if host == Host::Dialog {
            return column.children(test.map(|t| h_flex().child(t))).into_any_element();
        }
        column
            .child(
                h_flex().justify_end().gap(space::SM).pt(space::SM).children(test).child(
                    Button::new("submit", submit)
                        .kind(if danger { ButtonKind::Danger } else { ButtonKind::Primary })
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.submit(host, window, cx))),
                ),
            )
            .into_any_element()
    }

    fn answer(&mut self, host: Host, at: usize, change: impl FnOnce(&mut Answer), cx: &mut Context<Self>) {
        if let Some(state) = self.form_mut(host) {
            change(&mut state.answers[at]);
            cx.notify();
        }
    }

    fn field(
        &self,
        host: Host,
        at: usize,
        f: Field,
        answer: Answer,
        input: Option<Entity<InputState>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Answer::On(on) = answer {
            let switch = Switch::new(("switch", at), f.label.clone(), on)
                .bare()
                .on_change(adapt(cx.listener(move |this, on: &bool, _, cx| this.answer(host, at, |a| *a = Answer::On(*on), cx))));
            return SettingRow::new(f.label, switch).map(|r| if f.help.is_empty() { r } else { r.about(f.help) }).into_any_element();
        }
        let label = if f.required { format!("{} *", f.label) } else { f.label.clone() };
        let control = match (f.kind, answer, input) {
            (Kind::Select(options), Answer::One(chosen), _) => {
                let kept = if f.value.is_null() { "Escolher".to_owned() } else { f.value.to_string() };
                Select::new(("select", at), f.label, options.into_iter().map(|o| o.label), chosen)
                    .placeholder(kept)
                    .on_select(adapt(cx.listener(move |this, i: &usize, _, cx| {
                        this.answer(host, at, |a| *a = Answer::One(Some(*i)), cx);
                    })))
                    .into_any_element()
            }
            (Kind::Multi(options) | Kind::Flags(options), Answer::Many(on), _) => {
                let options = options.into_iter().enumerate().map(|(i, o)| (o.label, on.get(i).copied().unwrap_or(false)));
                Chips::new(format!("many-{at}"), f.label, options)
                    .on_toggle(adapt(cx.listener(move |this, i: &usize, _, cx| {
                        let flip = |a: &mut Answer| {
                            if let Answer::Many(on) = a
                                && let Some(v) = on.get_mut(*i)
                            {
                                *v = !*v;
                            }
                        };
                        this.answer(host, at, flip, cx);
                    })))
                    .into_any_element()
            }
            (Kind::Json, _, Some(input)) => text_area(&input).into_any_element(),
            (kind, _, Some(input)) => {
                let text = if kind == Kind::Secret {
                    password_field(&input, cx).mask_toggle("Mostrar", "Esconder")
                } else {
                    text_input(&input, cx)
                };
                h_flex()
                    .gap(space::SM)
                    .child(div().flex_1().min_w_0().child(text))
                    .children(matches!(kind, Kind::Folder | Kind::File).then(|| {
                        let label = if kind == Kind::Folder { "Escolher pasta" } else { "Escolher arquivo" };
                        IconButton::new(("pick", at), IconName::FolderOpen, label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.pick_path(host, at, window, cx)))
                    }))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        };
        kit::Field::new(label, control).map(|r| if f.help.is_empty() { r } else { r.hint(f.help) }).into_any_element()
    }

    fn overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = match self.dialog.as_ref()? {
            // Some sozinho quando o formulário chega.
            Dialog::Loading => kit::Dialog::new("loading", "Carregando", "Cancelar")
                .content(h_flex().justify_center().p(space::LG).child(Spinner::new("Carregando")))
                .on_answer(adapt(cx.listener(|this, _: &kit::Answer, window, cx| this.close_dialog(window, cx)))),
            Dialog::Confirm(call) => {
                let (text, call) = (call.confirm.clone().unwrap_or_default(), call.clone());
                let danger = call.method == Method::DELETE;
                kit::Dialog::new("confirm", "Confirmar", if danger { "Excluir" } else { "Continuar" })
                    .text(text)
                    .cancel("Cancelar")
                    .map(|d| if danger { d.danger() } else { d })
                    .on_answer(adapt(cx.listener(move |this, answer: &kit::Answer, window, cx| {
                            this.close_dialog(window, cx);
                            if *answer == kit::Answer::Confirm {
                                this.run(call.clone(), window, cx);
                            }
                        })))
            }
            Dialog::Form(state) => {
                let (title, submit, danger) = (state.form.title.clone(), state.form.submit.clone(), state.form.danger);
                let busy = state.busy;
                // Cada formulário é um diálogo novo, que põe o teclado no seu começo.
                kit::Dialog::new(("form", state.id), title, submit)
                    .cancel("Cancelar")
                    .confirm_disabled(busy)
                    .map(|d| if danger { d.danger() } else { d })
                    .content(self.form(Host::Dialog, cx))
                    .on_answer(adapt(cx.listener(|this, answer: &kit::Answer, window, cx| match answer {
                            kit::Answer::Confirm => this.submit(Host::Dialog, window, cx),
                            kit::Answer::Cancel => this.close_dialog(window, cx),
                        })))
            }
        };
        Some(dialog.into_any_element())
    }

    fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match &self.gate {
            Gate::Broken(message) => {
                let message = message.clone();
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(space::MD)
                    .child(div().h(px(140.)).child(empty_state(IconName::TriangleAlert, "O Acervel não abriu", message, cx)))
                    .child(
                        Button::new("again", "Tentar de novo")
                            .icon(IconName::RefreshCw)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.start(window, cx))),
                    )
                    .into_any_element()
            }
            Gate::Form(state) => {
                let title = state.form.title.clone();
                let form = self.form(Host::Gate, cx);
                h_flex()
                    .flex_1()
                    .justify_center()
                    .child(
                        card(cx)
                            .w(px(400.))
                            .child(typography::TITLE.apply(div()).child(title))
                            .child(form),
                    )
                    .into_any_element()
            }
            _ => waiting("Abrindo a biblioteca").into_any_element(),
        }
    }
}

fn waiting(label: &'static str) -> impl IntoElement {
    h_flex().flex_1().min_h_0().justify_center().child(Spinner::new(label))
}

/// O conteúdo sem as linhas, que podem ser milhares.
fn clone_without_rows(c: &Content) -> Content {
    Content {
        head: c.head.clone(),
        note: c.note.clone(),
        cards: c.cards.clone(),
        tools: c.tools.clone(),
        covers: c.covers,
        empty: c.empty.clone(),
        ..Content::default()
    }
}

impl Focusable for App {
    fn focus_handle(&self, _: &Gpui) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let body = if matches!(self.gate, Gate::Inside) {
            let main = self.main(window, cx);
            h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(self.sidebar(cx))
                .child(div().w(BORDER).h_full().flex_shrink_0().bg(p.border))
                .child(main)
                .into_any_element()
        } else {
            self.welcome(cx)
        };
        let overlay = self.overlay(cx);
        let bar = typography::BODY.apply(div()).text_color(p.text_muted).child("Acervel Mídia");
        div()
            .id("app")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(frame(labels::PT_BR, bar, v_flex().flex_1().min_h_0().child(divider(cx)).child(body), cx))
            .children(overlay)
            .child(self.toasts.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_screen_has_one_place_in_the_menu() {
        let screens = [
            Page::Dashboard,
            Page::Show(1),
            Page::Season(1, 2),
            Page::Album(3),
            Page::Wanted(Wanted::Books, true),
            Page::History,
            Page::Catalog(ProviderKind::Notification),
            Page::Import(1),
            Page::Rules,
            Page::Settings(Settings::Direct),
            Page::About,
            Page::Add(Media::Radio),
            Page::Manual(String::new()),
            Page::Issue(1),
            Page::Users,
            Page::Condition(1),
        ];
        for screen in screens {
            let found = menu().into_iter().flat_map(|(_, items)| items).filter(|(_, item)| within(item, &screen)).count();
            assert_eq!(found, 1, "{screen:?}");
        }
    }

    #[test]
    fn a_failed_test_says_why() {
        assert_eq!(verdict(&json!({"ok": true, "message": null, "checks": []})).1, Tone::Success);
        let (text, tone) = verdict(&json!({"ok": false, "message": null, "checks": [{"ok": false, "message": "sem acesso"}]}));
        assert_eq!(tone, Tone::Danger);
        assert!(text.ends_with("sem acesso"));
    }
}
