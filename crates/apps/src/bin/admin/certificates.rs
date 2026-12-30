//! Windows Certificate Stores (`certmgr.msc` / `certlm.msc`).

use super::*;
use gpui::PathPromptOptions;
use rf_win::admin::certificates::{self as certs, CertScope, CertStore, Certificate};

pub struct CertificatesState {
    pub scope: usize,
    pub store: usize,
    pub items: Feed<Vec<Certificate>>,
}

impl Default for CertificatesState {
    fn default() -> Self {
        Self { scope: 0, store: 0, items: Feed::Loading }
    }
}

fn scope_of(i: usize) -> CertScope {
    if i == 1 { CertScope::Machine } else { CertScope::User }
}

fn store_of(i: usize) -> CertStore {
    match i {
        0 => CertStore::Personal,
        1 => CertStore::Root,
        _ => CertStore::Intermediate,
    }
}

fn fmt_ms(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let dt = jiff::Timestamp::from_millisecond(ms)
        .unwrap_or_default()
        .to_zoned_datetime(jiff::tz::TimeZone::system());
    lang::dates::date(dt.year().into(), dt.month() as u8, dt.day() as u8)
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn expiry_label(not_after_ms: i64, now: i64) -> &'static str {
    const THIRTY_DAYS_MS: i64 = 30 * 24 * 3600 * 1000;
    if not_after_ms < now {
        t!("Vencido")
    } else if not_after_ms < now + THIRTY_DAYS_MS {
        t!("Vence em breve")
    } else {
        t!("Válido")
    }
}

impl Admin {
    pub(super) fn read_certificates(&mut self, cx: &mut Context<Self>) {
        let scope = scope_of(self.certificates.scope);
        let store = store_of(self.certificates.store);
        self.certificates.items = Feed::Loading;
        job(cx, move || (scope, store, certs::list(scope, store)), |this, (s, st, list), _| {
            if scope_of(this.certificates.scope) == s && store_of(this.certificates.store) == st {
                this.certificates.items = Feed::Ready(list);
            }
        });
    }

    pub(super) fn shown_certificates(&self, cx: &gpui::App) -> Vec<&Certificate> {
        let Some(all) = self.certificates.items.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|c| {
                wanted.is_empty()
                    || {
                        let hay = apps::fold(&format!("{} {} {}", c.subject, c.issuer, c.thumbprint));
                        wanted.split_whitespace().all(|w| hay.contains(w))
                    }
            })
            .collect()
    }

    pub(super) fn certificates_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::CertScope(i) => {
                self.certificates.scope = i.min(1);
                self.selected = None;
                self.read_certificates(cx);
            }
            Act::CertStore(i) => {
                self.certificates.store = i.min(2);
                self.selected = None;
                self.read_certificates(cx);
            }
            Act::ImportCert => {
                let store = store_of(self.certificates.store);
                let asked = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(t!("Importar certificado").into()),
                });
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(paths))) = asked.await else { return };
                    let Some(file) = paths.into_iter().next() else { return };
                    let res = cx.background_executor().spawn(async move { certs::import_user(store, &file) }).await;
                    let _ = this.update(cx, |this, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Certificado importado").into())),
                            Err(e) => {
                                eprintln!("import cert failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível importar o certificado.").into())));
                            }
                        }
                        this.read_certificates(cx);
                    });
                })
                .detach();
            }
            Act::DeleteCert { thumbprint } => {
                let store = store_of(self.certificates.store);
                self.job_in(
                    window,
                    cx,
                    move || certs::delete_user(store, &thumbprint),
                    |this, res, _, cx| {
                        match res {
                            Ok(()) => {
                                this.selected = None;
                                cx.emit(Note::Done(t!("Certificado removido").into()));
                            }
                            Err(e) => {
                                eprintln!("delete cert failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível remover o certificado.").into())));
                            }
                        }
                        this.read_certificates(cx);
                    },
                );
            }
            _ => {}
        }
        done()
    }

    pub(super) fn certificates_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let is_user = self.certificates.scope == 0;
        let top = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .gap(space::SM)
            .child(
                Segmented::new(
                    "cert-scope",
                    [t!("Usuário atual"), t!("Computador local")],
                    self.certificates.scope,
                )
                .on_select(pick(cx, Act::CertScope)),
            )
            .child(
                Segmented::new(
                    "cert-store",
                    [t!("Pessoal"), t!("Raiz confiável"), t!("Intermediários")],
                    self.certificates.store,
                )
                .on_select(pick(cx, Act::CertStore)),
            )
            .when(is_user, |r| {
                r.child(div().flex_1()).child(
                    Button::new("import-cert", t!("Importar certificado"))
                        .icon(IconName::Plus)
                        .on_click(press(cx, Act::ImportCert)),
                )
            });

        let shown = self.shown_certificates(cx);
        let chosen = self
            .selected
            .as_ref()
            .and_then(|tp| shown.iter().find(|c| c.thumbprint == *tp).copied());
        let now = now_ms();

        let list = self.certificates.items.show(IconName::BadgeCheck, cx, |_| {
            let rows = shown
                .iter()
                .map(|c| {
                    vec![
                        c.subject.clone().into(),
                        c.issuer.clone().into(),
                        fmt_ms(c.not_after_ms).into(),
                        expiry_label(c.not_after_ms, now).into(),
                    ]
                })
                .collect();
            table(
                "certificates",
                t!("Certificados"),
                &[(t!("Assunto"), 0.), (t!("Emissor"), 200.), (t!("Validade"), 120.), (t!("Estado"), 130.)],
                rows,
                self.row(shown.iter().map(|c| &c.thumbprint)),
                pick(cx, Act::Select),
            )
        });

        let detail_card = chosen.map(|c| {
            let tp = c.thumbprint.clone();
            let card_el = details(
                if c.subject.is_empty() { c.issuer.clone() } else { c.subject.clone() },
                [
                    (t!("Assunto"), c.subject.clone()),
                    (t!("Emissor"), c.issuer.clone()),
                    (t!("Impressão SHA-1"), c.thumbprint.clone()),
                    (t!("Válido de"), fmt_ms(c.not_before_ms)),
                    (t!("Válido até"), fmt_ms(c.not_after_ms)),
                ],
                cx,
            );
            if is_user {
                h_flex()
                    .flex_shrink_0()
                    .gap(space::SM)
                    .items_end()
                    .child(div().flex_1().min_w_0().child(card_el))
                    .child(
                        Button::new("del-cert", t!("Remover"))
                            .kind(ButtonKind::Danger)
                            .icon(IconName::Trash)
                            .on_click(press(cx, Act::DeleteCert { thumbprint: tp })),
                    )
                    .into_any_element()
            } else {
                card_el
            }
        });

        let mut elements = vec![top.into_any_element(), v_flex().flex_1().min_h_0().child(list).into_any_element()];
        elements.extend(detail_card);
        elements
    }
}
