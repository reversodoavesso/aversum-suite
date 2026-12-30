//! Windows Credential Manager (`CredEnumerateW` / `CredWriteW` / `CredDeleteW`).
//! Stored secrets are never displayed.

use super::*;
use gpui::AppContext as _;
use kit::{password_field, text_input};
use rf_win::admin::credentials::{self as creds, CredKind, Credential, Persist};

pub struct CredentialsState {
    pub items: Feed<Vec<Credential>>,
    pub target: Entity<InputState>,
    pub user: Entity<InputState>,
    pub secret: Entity<InputState>,
    pub comment: Entity<InputState>,
}

impl CredentialsState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Admin>) -> Self {
        let secret = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(t!("Senha ou token")).masked(true);
            s.set_context_menu_enabled(false);
            s
        });
        Self {
            items: Feed::Loading,
            target: text_field(t!("Alvo"), window, cx),
            user: text_field(t!("Usuário"), window, cx),
            secret,
            comment: text_field(t!("Observação"), window, cx),
        }
    }
}

fn kind_label(kind: CredKind) -> &'static str {
    match kind {
        CredKind::Generic => t!("Genérica"),
        CredKind::DomainPassword => t!("Domínio"),
        CredKind::DomainCertificate => t!("Certificado de domínio"),
        CredKind::GenericCertificate => t!("Certificado"),
        CredKind::Other(_) => t!("Outro"),
    }
}

fn persist_label(persist: Persist) -> &'static str {
    match persist {
        Persist::Session => t!("Sessão"),
        Persist::LocalMachine => t!("Computador"),
        Persist::Enterprise => t!("Corporativa"),
        Persist::Other(_) => t!("Outro"),
    }
}

impl Admin {
    pub(super) fn read_credentials(&mut self, cx: &mut Context<Self>) {
        job(cx, creds::list, |this, list, _| {
            this.credentials.items = Feed::Ready(list);
        });
    }

    pub(super) fn shown_credentials(&self, cx: &gpui::App) -> Vec<&Credential> {
        let Some(all) = self.credentials.items.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|c| {
                wanted.is_empty()
                    || {
                        let hay = apps::fold(&format!("{} {} {}", c.target, c.user, c.comment));
                        wanted.split_whitespace().all(|w| hay.contains(w))
                    }
            })
            .collect()
    }

    pub(super) fn credentials_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::SaveCredential => {
                let target = self.credentials.target.read(cx).value().trim().to_owned();
                let user = self.credentials.user.read(cx).value().trim().to_owned();
                let secret = self.credentials.secret.read(cx).value().to_string();
                let comment = self.credentials.comment.read(cx).value().trim().to_owned();
                if target.is_empty() {
                    cx.emit(Note::Refused(Refusal::Failed(t!("Informe o nome do alvo.").into())));
                    return done();
                }
                // Clear secret field immediately before background call.
                self.credentials.secret.update(cx, |s, cx| s.set_value("", window, cx));
                self.job_in(
                    window,
                    cx,
                    move || creds::save_generic(&target, &user, &secret, &comment),
                    |this, res, window, cx| {
                        match res {
                            Ok(()) => {
                                this.credentials.target.update(cx, |s, cx| s.set_value("", window, cx));
                                this.credentials.user.update(cx, |s, cx| s.set_value("", window, cx));
                                this.credentials.comment.update(cx, |s, cx| s.set_value("", window, cx));
                                cx.emit(Note::Done(t!("Credencial salva").into()));
                            }
                            Err(e) => {
                                eprintln!("save credential failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível salvar a credencial.").into())));
                            }
                        }
                        this.read_credentials(cx);
                    },
                );
            }
            Act::DeleteCredential { target, kind } => {
                let ck = CredKind::from_raw(kind);
                self.job_in(
                    window,
                    cx,
                    move || creds::delete(&target, ck),
                    |this, res, _, cx| {
                        match res {
                            Ok(()) => {
                                this.selected = None;
                                cx.emit(Note::Done(t!("Credencial removida").into()));
                            }
                            Err(e) => {
                                eprintln!("delete credential failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível remover a credencial.").into())));
                            }
                        }
                        this.read_credentials(cx);
                    },
                );
            }
            _ => {}
        }
        done()
    }

    pub(super) fn credentials_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.shown_credentials(cx);
        let chosen = self
            .selected
            .as_ref()
            .and_then(|sel| shown.iter().find(|c| c.target == *sel).copied());

        let list = self.credentials.items.show(IconName::Lock, cx, |_| {
            let rows = shown
                .iter()
                .map(|c| {
                    vec![
                        c.target.clone().into(),
                        c.user.clone().into(),
                        kind_label(c.kind).into(),
                        persist_label(c.persist).into(),
                    ]
                })
                .collect();
            table(
                "credentials",
                t!("Credenciais"),
                &[(t!("Alvo"), 0.), (t!("Usuário"), 180.), (t!("Tipo"), 140.), (t!("Persistência"), 120.)],
                rows,
                self.row(shown.iter().map(|c| &c.target)),
                pick(cx, Act::Select),
            )
        });

        let detail_card = chosen.map(|c| {
            let target = c.target.clone();
            let kind = c.kind.to_raw();
            h_flex()
                .flex_shrink_0()
                .gap(space::SM)
                .items_end()
                .child(
                    div().flex_1().min_w_0().child(details(
                        c.target.clone(),
                        [
                            (t!("Usuário"), c.user.clone()),
                            (t!("Tipo"), kind_label(c.kind).to_owned()),
                            (t!("Persistência"), persist_label(c.persist).to_owned()),
                            (t!("Observação"), c.comment.clone()),
                        ],
                        cx,
                    )),
                )
                .child(
                    Button::new("del-cred", t!("Remover"))
                        .kind(ButtonKind::Danger)
                        .icon(IconName::Trash)
                        .on_click(press(cx, Act::DeleteCredential { target, kind })),
                )
                .into_any_element()
        });

        let add_card = card(cx)
            .flex_shrink_0()
            .gap(space::SM)
            .child(typography::LABEL.apply(div()).child(t!("Adicionar credencial genérica")))
            .child(
                h_flex()
                    .gap(space::SM)
                    .child(div().flex_1().min_w_0().child(text_input(&self.credentials.target, cx)))
                    .child(div().w(px(180.)).child(text_input(&self.credentials.user, cx))),
            )
            .child(
                h_flex()
                    .gap(space::SM)
                    .child(div().flex_1().min_w_0().child(password_field(&self.credentials.secret, cx)))
                    .child(div().flex_1().min_w_0().child(text_input(&self.credentials.comment, cx)))
                    .child(
                        Button::new("save-cred", t!("Salvar credencial"))
                            .kind(ButtonKind::Primary)
                            .on_click(press(cx, Act::SaveCredential)),
                    ),
            )
            .child(muted(t!("As senhas salvas não são exibidas por segurança."), cx));

        let mut elements = vec![v_flex().flex_1().min_h_0().child(list).into_any_element()];
        elements.extend(detail_card);
        elements.push(add_card.into_any_element());
        elements
    }
}
