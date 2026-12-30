//! System hardware/BIOS info (`msinfo32.exe`), boot/pagefile (`msconfig.exe`), and environment variables / `PATH` (`sysdm.cpl`).

use super::*;
use gpui::ClipboardItem;
use kit::{ScrollArea, text_input};
use rf_win::admin::system::{self as sys, EnvScope, EnvVar, PathEntry, SystemInfo};
use suite::common::size_text;

pub struct SystemState {
    pub view: usize,
    pub info: Feed<SystemInfo>,
    pub vars: Feed<Vec<EnvVar>>,
    pub paths: Feed<Vec<PathEntry>>,
    pub path_input: Entity<InputState>,
    pub env_name: Entity<InputState>,
    pub env_value: Entity<InputState>,
    pub has_undo: bool,
}

fn open_tasks(page: &'static str) {
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(std::path::Path::to_path_buf)) else {
        return;
    };
    let exe = ["tasks.exe", "Aversum Tasks.exe", "Tasks.exe"]
        .into_iter()
        .map(|n| dir.join(n))
        .find(|p| p.exists());
    if let Some(exe) = exe {
        let _ = std::process::Command::new(exe).arg(page).spawn();
    }
}

fn env_journal() -> PathBuf {
    apps::data_dir().join("env-undo.txt")
}

impl SystemState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Admin>) -> Self {
        Self {
            view: 0,
            info: Feed::Loading,
            vars: Feed::Loading,
            paths: Feed::Loading,
            path_input: text_field(t!("Novo caminho para o PATH"), window, cx),
            env_name: text_field(t!("Nome da variável"), window, cx),
            env_value: text_field(t!("Valor"), window, cx),
            has_undo: sys::has_undo(&env_journal()),
        }
    }
}

impl Admin {
    pub(super) fn read_system(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || (sys::read_info(), sys::read_vars(), sys::read_paths(), sys::has_undo(&env_journal())),
            |this, (info, vars, paths, has_undo), _| {
                this.system.info = Feed::Ready(info);
                this.system.vars = Feed::Ready(vars);
                this.system.paths = Feed::Ready(paths);
                this.system.has_undo = has_undo;
            },
        );
    }

    fn user_path_raws(&self) -> Vec<String> {
        self.system
            .paths
            .get()
            .into_iter()
            .flatten()
            .filter(|p| p.scope == EnvScope::User)
            .map(|p| p.raw.clone())
            .collect()
    }

    fn save_user_path(&mut self, entries: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.job_in(
            window,
            cx,
            move || sys::write_user_path(&entries, &env_journal()),
            |this, res, _, cx| {
                match res {
                    Ok(()) => cx.emit(Note::Done(t!("PATH atualizado").into())),
                    Err(e) => {
                        eprintln!("write user path failed: {e}");
                        cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível salvar o PATH.").into())));
                    }
                }
                this.read_system(cx);
            },
        );
    }

    pub(super) fn system_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::SystemView(v) => {
                self.system.view = v.min(1);
                self.selected = None;
            }
            Act::AddPathEntry => {
                let added = self.system.path_input.read(cx).value().trim().to_owned();
                if added.is_empty() {
                    return done();
                }
                let mut entries = self.user_path_raws();
                entries.push(added);
                self.system.path_input.update(cx, |s, cx| s.set_value("", window, cx));
                self.save_user_path(entries, window, cx);
            }
            Act::MovePathEntry { index, up } => {
                let mut entries = self.user_path_raws();
                if index < entries.len() {
                    if up && index > 0 {
                        entries.swap(index, index - 1);
                        self.save_user_path(entries, window, cx);
                    } else if !up && index + 1 < entries.len() {
                        entries.swap(index, index + 1);
                        self.save_user_path(entries, window, cx);
                    }
                }
            }
            Act::RemovePathEntry(index) => {
                let mut entries = self.user_path_raws();
                if index < entries.len() {
                    entries.remove(index);
                    self.save_user_path(entries, window, cx);
                }
            }
            Act::SaveEnvVar => {
                let name = self.system.env_name.read(cx).value().trim().to_owned();
                let value = self.system.env_value.read(cx).value().to_owned();
                if name.is_empty() {
                    return done();
                }
                self.job_in(
                    window,
                    cx,
                    move || sys::write_user_var(&name, &value, value.contains('%'), &env_journal()),
                    |this, res, _, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Variável salva").into())),
                            Err(e) => {
                                eprintln!("save env failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível salvar a variável.").into())));
                            }
                        }
                        this.read_system(cx);
                    },
                );
            }
            Act::DeleteEnvVar { name } => {
                self.job_in(
                    window,
                    cx,
                    move || sys::delete_user_var(&name, &env_journal()),
                    |this, res, _, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Variável removida").into())),
                            Err(e) => {
                                eprintln!("delete env failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível remover a variável.").into())));
                            }
                        }
                        this.read_system(cx);
                    },
                );
            }
            Act::UndoEnv => {
                self.job_in(
                    window,
                    cx,
                    || sys::undo_env(&env_journal()),
                    |this, res, _, cx| {
                        match res {
                            Ok(Some(_)) => cx.emit(Note::Done(t!("Alteração desfeita").into())),
                            Ok(None) => {}
                            Err(e) => {
                                eprintln!("undo env failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível desfazer.").into())));
                            }
                        }
                        this.read_system(cx);
                    },
                );
            }
            Act::CopySystemReport => {
                if let Some(info) = self.system.info.get() {
                    cx.write_to_clipboard(ClipboardItem::new_string(sys::report_text(info)));
                    cx.emit(Note::Done(t!("Relatório copiado").into()));
                }
            }
            _ => {}
        }
        done()
    }

    pub(super) fn system_select(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.system.view != 0 {
            return;
        }
        let chosen = self
            .shown_env_vars(cx)
            .get(row)
            .map(|v| (v.name.clone(), v.value.clone(), v.scope));
        if let Some((name, value, scope)) = chosen {
            self.selected = Some(name.clone());
            if scope == EnvScope::User {
                self.system.env_name.update(cx, |s, cx| s.set_value(name, window, cx));
                self.system.env_value.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
    }

    fn shown_env_vars(&self, cx: &gpui::App) -> Vec<&EnvVar> {
        let Some(all) = self.system.vars.get() else {
            return Vec::new();
        };
        let wanted = apps::fold(self.search.read(cx).value().trim());
        all.iter()
            .filter(|v| {
                wanted.is_empty()
                    || {
                        let hay = apps::fold(&format!("{} {}", v.name, v.value));
                        wanted.split_whitespace().all(|w| hay.contains(w))
                    }
            })
            .collect()
    }

    fn env_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let user_paths: Vec<&PathEntry> = self
            .system
            .paths
            .get()
            .into_iter()
            .flatten()
            .filter(|p| p.scope == EnvScope::User)
            .collect();
        let sys_paths: Vec<&PathEntry> = self
            .system
            .paths
            .get()
            .into_iter()
            .flatten()
            .filter(|p| p.scope == EnvScope::System)
            .collect();

        let total_user = user_paths.len();
        let mut path_rows: Vec<AnyElement> = user_paths
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let mut badges = h_flex().gap(space::XS);
                if !p.exists {
                    badges = badges.child(Badge::new(t!("Pasta ausente"), Tone::Danger));
                }
                if p.duplicate {
                    badges = badges.child(Badge::new(t!("Duplicada"), Tone::Warning));
                }
                h_flex()
                    .gap(space::SM)
                    .child(typography::CAPTION.apply(div()).flex_1().min_w_0().truncate().child(p.raw.clone()))
                    .child(badges)
                    .child(
                        kit::IconButton::new(("path-up", i), IconName::ArrowUp, t!("Subir"))
                            .disabled(i == 0)
                            .on_click(press(cx, Act::MovePathEntry { index: i, up: true })),
                    )
                    .child(
                        kit::IconButton::new(("path-down", i), IconName::ArrowDown, t!("Descer"))
                            .disabled(i + 1 >= total_user)
                            .on_click(press(cx, Act::MovePathEntry { index: i, up: false })),
                    )
                    .child(
                        kit::IconButton::new(("path-del", i), IconName::Trash, t!("Remover"))
                            .on_click(press(cx, Act::RemovePathEntry(i))),
                    )
                    .into_any_element()
            })
            .collect();
        if path_rows.is_empty() {
            path_rows.push(muted(t!("Nenhuma entrada no PATH do usuário."), cx).into_any_element());
        }

        let add_path = h_flex()
            .gap(space::SM)
            .child(div().flex_1().min_w_0().child(text_input(&self.system.path_input, cx)))
            .child(Button::new("add-path", t!("Adicionar ao PATH")).icon(IconName::Plus).on_click(press(cx, Act::AddPathEntry)));

        let sys_path_rows: Vec<AnyElement> = sys_paths
            .into_iter()
            .map(|p| {
                let mut row = h_flex()
                    .gap(space::SM)
                    .child(muted(p.raw.clone(), cx).flex_1().min_w_0().truncate());
                if !p.exists {
                    row = row.child(Badge::new(t!("Pasta ausente"), Tone::Danger));
                }
                if p.duplicate {
                    row = row.child(Badge::new(t!("Duplicada"), Tone::Warning));
                }
                row.into_any_element()
            })
            .collect();

        let vars_shown = self.shown_env_vars(cx);
        let selected_user_name = self
            .selected
            .as_ref()
            .and_then(|sel| {
                vars_shown
                    .iter()
                    .find(|v| v.scope == EnvScope::User && v.name == *sel)
                    .map(|v| v.name.clone())
            });
        let var_rows = vars_shown
            .iter()
            .map(|v| {
                let scope = if v.scope == EnvScope::User { t!("Usuário") } else { t!("Sistema") };
                vec![v.name.clone().into(), v.value.clone().into(), scope.into()]
            })
            .collect();
        let vars_table = table(
            "env-vars",
            t!("Variáveis de ambiente"),
            &[(t!("Nome"), 180.), (t!("Valor"), 0.), (t!("Escopo"), 100.)],
            var_rows,
            self.row(vars_shown.iter().map(|v| &v.name)),
            pick(cx, Act::Select),
        );

        let editor = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .child(div().w(px(180.)).child(text_input(&self.system.env_name, cx)))
            .child(div().flex_1().min_w_0().child(text_input(&self.system.env_value, cx)))
            .child(Button::new("save-env", t!("Salvar variável")).kind(ButtonKind::Primary).on_click(press(cx, Act::SaveEnvVar)))
            .child(
                Button::new("del-env", t!("Remover"))
                    .kind(ButtonKind::Danger)
                    .disabled(selected_user_name.is_none())
                    .on_click(press(
                        cx,
                        Act::DeleteEnvVar {
                            name: selected_user_name.unwrap_or_default(),
                        },
                    )),
            )
            .child(
                Button::new("undo-env", t!("Desfazer"))
                    .kind(ButtonKind::Ghost)
                    .disabled(!self.system.has_undo)
                    .on_click(press(cx, Act::UndoEnv)),
            );

        let path_card = card(cx)
            .flex_shrink_0()
            .gap(space::XS)
            .child(typography::LABEL.apply(div()).child(t!("PATH do usuário")))
            .children(path_rows)
            .child(add_path)
            .when(!sys_path_rows.is_empty(), |c| {
                c.child(typography::CAPTION.apply(div()).pt(space::XS).child(t!("PATH do sistema (somente leitura)")))
                    .child(ScrollArea::new("sys-path", v_flex().max_h(px(110.)).gap(space::XXS).children(sys_path_rows)))
            });

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .child(path_card)
            .child(v_flex().flex_1().min_h_0().child(vars_table))
            .child(editor)
            .into_any_element()
    }

    fn sysinfo_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = self.system.info.show(IconName::Monitor, cx, |info| {
            let model = format!("{} {}", info.pc.maker, info.pc.model).trim().to_owned();
            let board = format!("{} {}", info.board_maker, info.board_model).trim().to_owned();
            let bios = format!("{} {} ({})", info.bios_vendor, info.bios_version, info.bios_date)
                .trim()
                .to_owned();
            let (days, hours, minutes) = (info.pc.up / 86400, info.pc.up / 3600 % 24, info.pc.up / 60 % 60);
            let up = if days > 0 {
                tf!("{days} d {hours} h")
            } else {
                tf!("{hours} h {minutes:02} min")
            };
            let hw_card = details(
                t!("Hardware e BIOS"),
                [
                    (t!("Computador"), info.pc.name.clone()),
                    (t!("Modelo"), model),
                    (t!("Placa-mãe"), board),
                    ("BIOS", bios),
                    ("Windows", tf!("{} {}, compilação {}", info.pc.edition, info.pc.version, info.pc.build)),
                    (t!("Processador"), tf!("{}, {} threads", info.pc.processor, info.pc.threads)),
                    (t!("Memória"), size_text(info.pc.memory)),
                    (t!("Placa de vídeo"), info.pc.graphics.join(", ")),
                    (t!("Ligado há"), up),
                ],
                cx,
            );
            let sb = match info.secure_boot {
                Some(true) => t!("Ativado").to_owned(),
                Some(false) => t!("Desativado").to_owned(),
                None => String::new(),
            };
            let boot_card = details(
                t!("Inicialização e memória virtual"),
                [
                    ("Secure Boot", sb),
                    (t!("Opções de boot"), info.boot_options.clone()),
                    (t!("Memória virtual"), info.pagefiles.join(", ")),
                ],
                cx,
            );
            let actions = h_flex()
                .gap(space::SM)
                .child(
                    Button::new("copy-sys-report", t!("Copiar relatório"))
                        .kind(ButtonKind::Primary)
                        .icon(IconName::Copy)
                        .on_click(press(cx, Act::CopySystemReport)),
                )
                .child(
                    Button::new("open-services", t!("Abrir Serviços"))
                        .kind(ButtonKind::Ghost)
                        .icon(IconName::Cog)
                        .on_click(|_, _, cx| {
                            cx.background_executor().spawn(async { open_tasks("services") }).detach();
                        }),
                )
                .child(
                    Button::new("open-startup", t!("Abrir Inicialização"))
                        .kind(ButtonKind::Ghost)
                        .icon(IconName::Power)
                        .on_click(|_, _, cx| {
                            cx.background_executor().spawn(async { open_tasks("startup") }).detach();
                        }),
                );
            ScrollArea::new(
                "sysinfo-scroll",
                v_flex().gap(space::MD).child(hw_card).child(boot_card).child(actions),
            )
        });
        v_flex().flex_1().min_h_0().child(body).into_any_element()
    }

    pub(super) fn system_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let switcher = Segmented::new(
            "system-view",
            [t!("Variáveis e PATH"), t!("Informações do sistema")],
            self.system.view,
        )
        .on_select(pick(cx, Act::SystemView));
        let content = if self.system.view == 0 {
            self.env_page(cx)
        } else {
            self.sysinfo_page(cx)
        };
        vec![h_flex().flex_shrink_0().child(switcher).into_any_element(), content]
    }
}
