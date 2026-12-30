//! The Resources tab (`resmon.exe` parity): live TCP/UDP sockets, disk/IO activity, and locked-file finder.

use super::*;
use gpui::PathPromptOptions;
use kit::card;
use rf_win::{
    lockers::{self, Locker},
    tasks::network::{self as net, Connection, Proto, SocketState},
};
use std::path::PathBuf;
use suite::common::size_text;

fn socket_state_label(state: SocketState) -> &'static str {
    match state {
        SocketState::Listen => t!("Escutando"),
        SocketState::Established => t!("Estabelecida"),
        SocketState::TimeWait => "TIME_WAIT",
        SocketState::CloseWait => "CLOSE_WAIT",
        SocketState::SynSent => "SYN_SENT",
        SocketState::SynReceived => "SYN_RECEIVED",
        SocketState::FinWait => "FIN_WAIT",
        SocketState::Closing => "CLOSING",
        SocketState::LastAck => "LAST_ACK",
        SocketState::Udp => "UDP",
        SocketState::Other => t!("Outro"),
    }
}

fn format_endpoint(addr: &str, port: u16) -> String {
    if addr.contains(':') {
        format!("[{addr}]:{port}")
    } else {
        format!("{addr}:{port}")
    }
}

impl Tasks {
    pub(super) fn enter_resources(&mut self, cx: &mut Context<Self>) {
        self.refresh_connections(cx);
    }

    pub(super) fn refresh_connections(&mut self, cx: &mut Context<Self>) {
        job(cx, net::connections, |this, all, _| {
            this.connections = Feed::Ready(all);
        });
    }

    fn process_name_of(&self, pid: u32) -> String {
        if pid == 0 {
            return "System Idle".into();
        }
        if pid == 4 {
            return "System".into();
        }
        if let Some(now) = &self.now {
            if let Some((_, prog)) = now.programs.iter().find(|(k, _)| k.0 == pid) {
                return prog.name.clone();
            }
            if let Some(proc_row) = now.processes.iter().find(|p| p.pid == pid) {
                return proc_row.name.clone();
            }
        }
        String::new()
    }

    fn target_of_pid(&self, pid: u32) -> Option<Target> {
        self.now
            .as_ref()?
            .processes
            .iter()
            .find(|p| p.pid == pid)
            .map(|p| Target { pid: p.pid, started: p.started })
    }

    fn filtered_connections(&self, cx: &gpui::App) -> Vec<&Connection> {
        let Some(all) = self.connections.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|c| {
                if self.listening_only && !matches!(c.state, SocketState::Listen | SocketState::Udp) {
                    return false;
                }
                if wanted.is_empty() {
                    return true;
                }
                let pname = self.process_name_of(c.pid);
                let proto = match c.proto {
                    Proto::Tcp => "tcp",
                    Proto::Udp => "udp",
                };
                let remote = match (&c.remote_addr, c.remote_port) {
                    (Some(a), Some(p)) => format_endpoint(a, p),
                    _ => String::new(),
                };
                let hay = apps::fold(&format!(
                    "{pname} {} {proto} {} {remote} {}",
                    c.pid,
                    format_endpoint(&c.local_addr, c.local_port),
                    socket_state_label(c.state)
                ));
                wanted.split_whitespace().all(|w| hay.contains(w))
            })
            .collect()
    }

    fn check_locks(&mut self, cx: &mut Context<Self>) {
        let raw = self.lock_path.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            return;
        }
        let path = PathBuf::from(raw);
        self.lock_result = Some(Feed::Loading);
        job(
            cx,
            move || lockers::holdings_within(&[path], Duration::from_secs(5)),
            |this, found, _| {
                this.lock_result = Some(Feed::Ready(found));
            },
        );
    }

    fn pick_lock_target(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = if folder {
            t!("Escolher pasta para verificar bloqueios")
        } else {
            t!("Escolher arquivo para verificar bloqueios")
        };
        let asked = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = asked.await else { return };
            let Some(chosen) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let text = chosen.to_string_lossy().into_owned();
                this.lock_path.update(cx, |s, cx| s.set_value(text, window, cx));
                this.check_locks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn resources_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::ResourcesView(v) => {
                self.resources_view = v.min(2);
                self.selected = None;
                if self.resources_view == 0 {
                    self.refresh_connections(cx);
                }
            }
            Act::ListeningOnly(on) => {
                self.listening_only = on;
                self.selected = None;
            }
            Act::RefreshConnections => self.refresh_connections(cx),
            Act::PickLockFile => self.pick_lock_target(false, window, cx),
            Act::PickLockFolder => self.pick_lock_target(true, window, cx),
            Act::CheckLocks => self.check_locks(cx),
            Act::CloseLocker { pid, force } => {
                job(
                    cx,
                    move || {
                        if force {
                            lockers::end(pid).map(|_| true).map_err(|e| e.to_string())
                        } else {
                            Ok(lockers::ask_to_close(pid) > 0)
                        }
                    },
                    move |this, res, cx| {
                        match res {
                            Ok(true) => cx.emit(Note::Done(
                                if force {
                                    t!("Processo encerrado")
                                } else {
                                    t!("Pedido para fechar enviado")
                                }
                                .into(),
                            )),
                            Ok(false) => cx.emit(Note::Refused(Refusal::Failed(
                                t!("Esse processo não tem janela para fechar.").into(),
                            ))),
                            Err(e) => {
                                eprintln!("close locker failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(
                                    t!("O Windows não deixou encerrar: o programa é de outro usuário ou do administrador.").into(),
                                )));
                            }
                        }
                        this.check_locks(cx);
                    },
                );
            }
            _ => {}
        }
        done()
    }

    fn network_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.filtered_connections(cx);
        let selected_conn = self.selected.and_then(|i| shown.get(i).copied());
        let selected_pid = selected_conn.map(|c| c.pid).filter(|&pid| pid > 4);
        let selected_target = selected_pid.and_then(|pid| self.target_of_pid(pid));

        let table_el = self.connections.show(IconName::Network, cx, |_| {
            let rows = shown
                .iter()
                .map(|c| {
                    let proto = match c.proto {
                        Proto::Tcp => "TCP",
                        Proto::Udp => "UDP",
                    };
                    let remote = match (&c.remote_addr, c.remote_port) {
                        (Some(a), Some(p)) => format_endpoint(a, p),
                        _ => String::new(),
                    };
                    vec![
                        self.process_name_of(c.pid).into(),
                        c.pid.to_string().into(),
                        proto.into(),
                        format_endpoint(&c.local_addr, c.local_port).into(),
                        remote.into(),
                        socket_state_label(c.state).into(),
                    ]
                })
                .collect();
            table(
                "connections",
                t!("Rede e portas"),
                &[
                    (t!("Processo"), 170.),
                    ("PID", 72.),
                    (t!("Protocolo"), 84.),
                    (t!("Local"), 190.),
                    (t!("Remoto"), 0.),
                    (t!("Estado"), 120.),
                ],
                rows,
                self.selected,
                pick(cx, Act::Select),
            )
        });

        let count = shown.len();
        let footer = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .child(
                muted(
                    tn!(count, "1 conexão", "{count} conexões"),
                    cx,
                )
                .flex_1(),
            )
            .child(
                Button::new("refresh-connections", t!("Atualizar"))
                    .kind(ButtonKind::Ghost)
                    .icon(IconName::RefreshCw)
                    .on_click(press(cx, Act::RefreshConnections)),
            )
            .child(
                Button::new("conn-show-file", t!("Mostrar arquivo"))
                    .kind(ButtonKind::Ghost)
                    .disabled(selected_pid.is_none())
                    .on_click(press(
                        cx,
                        Act::ShowFile {
                            pid: selected_pid.unwrap_or(0),
                        },
                    )),
            )
            .child(
                Button::new("conn-end", t!("Encerrar"))
                    .disabled(selected_target.is_none())
                    .on_click(press(
                        cx,
                        Act::End {
                            processes: selected_target.into_iter().collect(),
                        },
                    )),
            );

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .child(
                h_flex().flex_shrink_0().justify_end().child(
                    Switch::new("listening-only", t!("Só portas abertas"), self.listening_only)
                        .on_change(pick(cx, Act::ListeningOnly)),
                ),
            )
            .child(v_flex().flex_1().min_h_0().child(table_el))
            .child(footer)
            .into_any_element()
    }

    fn disk_io_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(now) = &self.now else {
            return kit::empty_state(
                IconName::HardDrive,
                t!("Lendo atividade de disco"),
                t!("Aguarde um instante."),
                cx,
            )
            .into_any_element();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        let mut items: Vec<(&Process, String, f64)> = now
            .processes
            .iter()
            .map(|p| {
                let name = now
                    .programs
                    .get(&(p.pid, p.started))
                    .map(|pr| pr.name.clone())
                    .unwrap_or_else(|| p.name.clone());
                let rate = now.paces.get(&p.pid).map_or(0., |pa| pa.moved);
                (p, name, rate)
            })
            .filter(|(p, name, _)| {
                if wanted.is_empty() {
                    return true;
                }
                let hay = apps::fold(&format!("{name} {} {}", p.name, p.pid));
                wanted.split_whitespace().all(|w| hay.contains(w))
            })
            .collect();
        items.sort_by(|a, b| {
            b.2.total_cmp(&a.2)
                .then_with(|| b.0.moved.cmp(&a.0.moved))
                .then_with(|| apps::fold(&a.1).cmp(&apps::fold(&b.1)))
        });

        let selected_target = self
            .selected
            .and_then(|i| items.get(i))
            .map(|(p, _, _)| Target {
                pid: p.pid,
                started: p.started,
            });
        let count = items.len();
        let rows = items
            .iter()
            .map(|(p, name, rate)| {
                let rate_text = if *rate >= 1024. {
                    format!("{}/s", size_text(*rate as u64))
                } else {
                    String::new()
                };
                vec![
                    name.clone().into(),
                    p.pid.to_string().into(),
                    rate_text.into(),
                    size_text(p.moved).into(),
                    p.threads.to_string().into(),
                    p.handles.to_string().into(),
                ]
            })
            .collect();
        let list = table(
            "disk-io",
            t!("Disco e E/S"),
            &[
                (t!("Processo"), 0.),
                ("PID", 76.),
                (t!("Taxa E/S"), 120.),
                (t!("Total E/S"), 120.),
                ("Threads", 80.),
                (t!("Identificadores"), 116.),
            ],
            rows,
            self.selected,
            pick(cx, Act::Select),
        );
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .child(v_flex().flex_1().min_h_0().child(list))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::SM)
                    .child(muted(tn!(count, "1 processo", "{count} processos"), cx).flex_1())
                    .child(
                        Button::new("io-show-file", t!("Mostrar arquivo"))
                            .kind(ButtonKind::Ghost)
                            .disabled(selected_target.is_none())
                            .on_click(press(
                                cx,
                                Act::ShowFile {
                                    pid: selected_target.as_ref().map_or(0, |t| t.pid),
                                },
                            )),
                    ),
            )
            .into_any_element()
    }

    fn locker_row(&self, id_prefix: &'static str, i: usize, locker: &Locker, subtitle: String, cx: &mut Context<Self>) -> AnyElement {
        let can_end = lockers::can_close(locker);
        let pid = locker.pid;
        SettingRow::new(
            format!("{} ({pid})", locker.name),
            h_flex()
                .gap(space::SM)
                .child(
                    Button::new((id_prefix, i * 2), t!("Pedir para fechar"))
                        .kind(ButtonKind::Ghost)
                        .disabled(!can_end)
                        .on_click(press(cx, Act::CloseLocker { pid, force: false })),
                )
                .child(
                    Button::new((id_prefix, i * 2 + 1), t!("Encerrar"))
                        .kind(ButtonKind::Danger)
                        .disabled(!can_end)
                        .on_click(press(cx, Act::CloseLocker { pid, force: true })),
                ),
        )
        .about(subtitle)
        .into_any_element()
    }

    fn locks_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let controls = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .child(div().flex_1().min_w_0().child(kit::text_input(&self.lock_path, cx)))
            .child(
                Button::new("pick-lock-file", t!("Arquivo"))
                    .kind(ButtonKind::Ghost)
                    .icon(IconName::File)
                    .on_click(press(cx, Act::PickLockFile)),
            )
            .child(
                Button::new("pick-lock-folder", t!("Pasta"))
                    .kind(ButtonKind::Ghost)
                    .icon(IconName::Folder)
                    .on_click(press(cx, Act::PickLockFolder)),
            )
            .child(
                Button::new("check-locks", t!("Verificar"))
                    .kind(ButtonKind::Primary)
                    .icon(IconName::Search)
                    .on_click(press(cx, Act::CheckLocks)),
            );

        let body = match &self.lock_result {
            None => kit::empty_state(
                IconName::Lock,
                t!("Descubra o que bloqueia um arquivo ou pasta"),
                t!("Escolha um arquivo ou pasta acima para listar os processos que o mantêm aberto."),
                cx,
            )
            .into_any_element(),
            Some(Feed::Loading) => kit::Spinner::new(t!("Lendo")).into_any_element(),
            Some(Feed::Failed(why)) => {
                kit::empty_state(IconName::Lock, t!("Indisponível"), why.clone(), cx).into_any_element()
            }
            Some(Feed::Ready(found)) => {
                if found.files.is_empty() && found.folder_lockers.is_empty() {
                    let note = if found.partial {
                        t!("Nenhum bloqueio encontrado na amostra analisada (a pasta é grande).")
                    } else {
                        t!("Nenhum processo está bloqueando este arquivo ou pasta.")
                    };
                    kit::empty_state(IconName::Check, t!("Livre"), note, cx).into_any_element()
                } else {
                    let mut rows: Vec<AnyElement> = Vec::new();
                    if found.partial {
                        rows.push(
                            muted(
                                t!("Aviso: a pasta atingiu o limite de varredura; pode haver mais processos."),
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                    let mut idx = 0usize;
                    for file in &found.files {
                        let path_text = file.path.to_string_lossy().into_owned();
                        for locker in &file.lockers {
                            rows.push(self.locker_row("lock-file", idx, locker, path_text.clone(), cx));
                            idx += 1;
                        }
                    }
                    for locker in &found.folder_lockers {
                        rows.push(self.locker_row(
                            "lock-dir",
                            idx,
                            locker,
                            t!("Pasta em uso").to_owned(),
                            cx,
                        ));
                        idx += 1;
                    }
                    kit::ScrollArea::new("lock-results", card(cx).gap(space::XS).children(rows))
                        .into_any_element()
                }
            }
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .child(controls)
            .child(v_flex().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    pub(super) fn resources_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let switcher = Segmented::new(
            "resources-view",
            [t!("Rede e portas"), t!("Disco e E/S"), t!("Arquivos bloqueados")],
            self.resources_view,
        )
        .on_select(pick(cx, Act::ResourcesView));
        let content = match self.resources_view {
            0 => self.network_view(cx),
            1 => self.disk_io_view(cx),
            _ => self.locks_view(cx),
        };
        column()
            .p(px(0.))
            .child(h_flex().flex_shrink_0().child(switcher))
            .child(content)
            .into_any_element()
    }
}
