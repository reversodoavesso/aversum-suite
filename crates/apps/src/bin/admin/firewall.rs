//! Windows Defender Firewall profiles/rules (`Firewall.cpl`, `WF.msc`) and safe `hosts` editor.

use super::*;
use kit::{ScrollArea, text_input};
use rf_win::admin::firewall::{self as fw, Action, Direction, HostEntry, Profile, ProfileKind, Rule};

pub struct FirewallState {
    pub view: usize,
    pub dir_filter: usize,
    pub profiles: Vec<Profile>,
    pub rules: Feed<Vec<Rule>>,
    pub hosts_text: Feed<String>,
    pub host_ip: Entity<InputState>,
    pub host_name: Entity<InputState>,
    pub has_backup: bool,
}

fn hosts_backup_path() -> PathBuf {
    apps::data_dir().join("hosts-backup.txt")
}

fn hosts_stage_dir() -> PathBuf {
    apps::data_dir().join("hosts-stage")
}

impl FirewallState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Admin>) -> Self {
        Self {
            view: 0,
            dir_filter: 0,
            profiles: Vec::new(),
            rules: Feed::Loading,
            hosts_text: Feed::Loading,
            host_ip: text_field("127.0.0.1", window, cx),
            host_name: text_field("exemplo.local", window, cx),
            has_backup: hosts_backup_path().exists(),
        }
    }
}

fn profile_label(kind: ProfileKind) -> &'static str {
    match kind {
        ProfileKind::Domain => t!("Domínio"),
        ProfileKind::Private => t!("Rede privada"),
        ProfileKind::Public => t!("Rede pública"),
    }
}

fn profile_kind_of(i: usize) -> ProfileKind {
    match i {
        0 => ProfileKind::Domain,
        1 => ProfileKind::Private,
        _ => ProfileKind::Public,
    }
}

impl Admin {
    pub(super) fn read_firewall(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || {
                (
                    fw::read_profiles(),
                    fw::read_rules(),
                    fw::read_hosts_text(),
                    hosts_backup_path().exists(),
                )
            },
            |this, (profiles, rules, hosts, has_backup), _| {
                this.firewall.profiles = profiles;
                this.firewall.rules = Feed::Ready(rules);
                this.firewall.hosts_text = Feed::from(hosts);
                this.firewall.has_backup = has_backup;
            },
        );
    }

    pub(super) fn shown_rules(&self, cx: &gpui::App) -> Vec<&Rule> {
        let Some(all) = self.firewall.rules.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|r| {
                match self.firewall.dir_filter {
                    1 if r.direction != Direction::In => return false,
                    2 if r.direction != Direction::Out => return false,
                    _ => {}
                }
                if wanted.is_empty() {
                    return true;
                }
                let hay = apps::fold(&format!("{} {} {} {}", r.name, r.protocol, r.local_port, r.app));
                wanted.split_whitespace().all(|w| hay.contains(w))
            })
            .collect()
    }

    fn apply_hosts(&mut self, next_text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            cx.emit(Note::Refused(Refusal::Failed(t!("Espere a mudança anterior terminar.").into())));
            return;
        }
        self.busy = true;
        self.job_in(
            window,
            cx,
            move || fw::write_hosts_text(&next_text, &hosts_backup_path(), &hosts_stage_dir()),
            |this, res, _, cx| {
                this.busy = false;
                match res {
                    Ok(Answer::Done) => cx.emit(Note::Done(t!("Arquivo hosts atualizado").into())),
                    Ok(Answer::Declined) => {}
                    Ok(Answer::Failed) | Err(_) => {
                        cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível atualizar o arquivo hosts.").into())));
                    }
                }
                this.read_firewall(cx);
            },
        );
    }

    pub(super) fn firewall_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::FirewallView(v) => {
                self.firewall.view = v.min(1);
                self.selected = None;
            }
            Act::FirewallDir(d) => {
                self.firewall.dir_filter = d.min(2);
                self.selected = None;
            }
            Act::SetFirewallProfile { profile, on } => {
                let kind = profile_kind_of(profile);
                return self.change(window, cx, move || fw::set_profile(kind, on));
            }
            Act::AddHostEntry => {
                let ip = self.firewall.host_ip.read(cx).value().trim().to_owned();
                let host = self.firewall.host_name.read(cx).value().trim().to_owned();
                let Some(current) = self.firewall.hosts_text.get().cloned() else {
                    return done();
                };
                match fw::add_host_entry(&current, &ip, &host, "") {
                    Ok(next) => {
                        self.firewall.host_name.update(cx, |s, cx| s.set_value("", window, cx));
                        self.apply_hosts(next, window, cx);
                    }
                    Err(_) => {
                        cx.emit(Note::Refused(Refusal::Failed(t!("Informe um IP e nome de host válidos.").into())));
                    }
                }
            }
            Act::ToggleHostEntry(line) => {
                if let Some(current) = self.firewall.hosts_text.get().cloned() {
                    let next = fw::toggle_host_entry(&current, line);
                    self.apply_hosts(next, window, cx);
                }
            }
            Act::RemoveHostEntry(line) => {
                if let Some(current) = self.firewall.hosts_text.get().cloned() {
                    let next = fw::remove_host_entry(&current, line);
                    self.apply_hosts(next, window, cx);
                }
            }
            Act::UndoHosts => {
                if self.busy {
                    return Err(Refusal::Failed(t!("Espere a mudança anterior terminar.").into()));
                }
                self.busy = true;
                self.job_in(
                    window,
                    cx,
                    || fw::undo_hosts(&hosts_backup_path(), &hosts_stage_dir()),
                    |this, res, _, cx| {
                        this.busy = false;
                        match res {
                            Ok(Answer::Done) => cx.emit(Note::Done(t!("Arquivo hosts restaurado").into())),
                            Ok(Answer::Declined) => {}
                            Ok(Answer::Failed) | Err(_) => {
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível restaurar o arquivo hosts.").into())));
                            }
                        }
                        this.read_firewall(cx);
                    },
                );
            }
            _ => {}
        }
        done()
    }

    fn rules_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let profile_rows: Vec<AnyElement> = self
            .firewall
            .profiles
            .iter()
            .enumerate()
            .map(|(i, pr)| {
                let in_pol = if pr.block_inbound { t!("Entrada bloqueada") } else { t!("Entrada permitida") };
                let out_pol = if pr.block_outbound { t!("Saída bloqueada") } else { t!("Saída permitida") };
                SettingRow::new(
                    profile_label(pr.kind),
                    Switch::new(("fw-prof", i), profile_label(pr.kind), pr.enabled)
                        .bare()
                        .disabled(self.busy)
                        .on_change(pick(cx, move |on| Act::SetFirewallProfile { profile: i, on })),
                )
                .about(format!("{in_pol} · {out_pol}"))
                .icon(IconName::Lock)
                .into_any_element()
            })
            .collect();

        let dir_filter = Segmented::new(
            "fw-dir",
            [t!("Todas"), t!("Entrada"), t!("Saída")],
            self.firewall.dir_filter,
        )
        .on_select(pick(cx, Act::FirewallDir));

        let shown = self.shown_rules(cx);
        let chosen = self
            .selected
            .as_ref()
            .and_then(|id| shown.iter().find(|r| r.id == *id).copied());

        let rules_table = self.firewall.rules.show(IconName::Lock, cx, |_| {
            let rows = shown
                .iter()
                .map(|r| {
                    let dir = if r.direction == Direction::In { t!("Entrada") } else { t!("Saída") };
                    let action = if r.action == Action::Allow { t!("Permitir") } else { t!("Bloquear") };
                    let state = if r.enabled { t!("Ativa") } else { t!("Inativa") };
                    let port = if !r.local_port.is_empty() {
                        r.local_port.clone()
                    } else {
                        r.remote_port.clone()
                    };
                    vec![
                        r.name.clone().into(),
                        dir.into(),
                        action.into(),
                        r.protocol.clone().into(),
                        port.into(),
                        state.into(),
                    ]
                })
                .collect();
            table(
                "fw-rules",
                t!("Regras de firewall"),
                &[
                    (t!("Nome"), 0.),
                    (t!("Direção"), 84.),
                    (t!("Ação"), 84.),
                    (t!("Protocolo"), 80.),
                    (t!("Portas"), 84.),
                    (t!("Estado"), 76.),
                ],
                rows,
                self.row(shown.iter().map(|r| &r.id)),
                pick(cx, Act::Select),
            )
        });

        let detail_card = chosen.map(|r| {
            details(
                r.name.clone(),
                [
                    (t!("Identificador"), r.id.clone()),
                    (t!("Perfis"), r.profiles.clone()),
                    (t!("Programa"), r.app.clone()),
                    (t!("Porta local"), r.local_port.clone()),
                    (t!("Porta remota"), r.remote_port.clone()),
                ],
                cx,
            )
        });

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .when(!profile_rows.is_empty(), |v| {
                v.child(kit::setting_group(t!("Perfis de firewall"), profile_rows, cx))
            })
            .child(h_flex().flex_shrink_0().justify_between().child(section_label(tn!(shown.len(), "1 regra", "{} regras", shown.len()), cx)).child(dir_filter))
            .child(v_flex().flex_1().min_h_0().child(rules_table))
            .children(detail_card)
            .into_any_element()
    }

    fn hosts_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let add_bar = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .child(div().w(px(170.)).child(text_input(&self.firewall.host_ip, cx)))
            .child(div().flex_1().min_w_0().child(text_input(&self.firewall.host_name, cx)))
            .child(
                Button::new("add-host", t!("Adicionar"))
                    .kind(ButtonKind::Primary)
                    .icon(IconName::Plus)
                    .disabled(self.busy)
                    .on_click(press(cx, Act::AddHostEntry)),
            );

        let body = self.firewall.hosts_text.show(IconName::Globe, cx, |text| {
            let entries: Vec<HostEntry> = fw::parse_hosts(text);
            if entries.is_empty() {
                return kit::empty_state(
                    IconName::Globe,
                    t!("Nenhuma entrada no hosts"),
                    t!("Adicione um endereço IP e um nome acima."),
                    cx,
                )
                .into_any_element();
            }
            let rows: Vec<AnyElement> = entries
                .into_iter()
                .map(|e| {
                    let line = e.line;
                    SettingRow::new(
                        format!("{} → {}", e.host, e.ip),
                        h_flex()
                            .gap(space::SM)
                            .child(
                                Switch::new(("host-en", line), e.host.clone(), e.enabled)
                                    .bare()
                                    .disabled(self.busy)
                                    .on_change(pick(cx, move |_| Act::ToggleHostEntry(line))),
                            )
                            .child(
                                kit::IconButton::new(("host-del", line), IconName::Trash, t!("Remover"))
                                    .disabled(self.busy)
                                    .on_click(press(cx, Act::RemoveHostEntry(line))),
                            ),
                    )
                    .about(e.comment)
                    .into_any_element()
                })
                .collect();
            ScrollArea::new("hosts-list", card(cx).gap(space::XS).children(rows)).into_any_element()
        });

        let footer = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .child(muted(t!("O Windows pede aprovação de administrador para salvar alterações no hosts."), cx).flex_1())
            .child(
                Button::new("undo-hosts", t!("Desfazer"))
                    .kind(ButtonKind::Ghost)
                    .disabled(self.busy || !self.firewall.has_backup)
                    .on_click(press(cx, Act::UndoHosts)),
            );

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .child(add_bar)
            .child(v_flex().flex_1().min_h_0().child(body))
            .child(footer)
            .into_any_element()
    }

    pub(super) fn firewall_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let switcher = Segmented::new(
            "firewall-view",
            [t!("Firewall"), t!("Arquivo hosts")],
            self.firewall.view,
        )
        .on_select(pick(cx, Act::FirewallView));
        let content = if self.firewall.view == 0 {
            self.rules_view(cx)
        } else {
            self.hosts_view(cx)
        };
        vec![h_flex().flex_shrink_0().child(switcher).into_any_element(), content]
    }
}
