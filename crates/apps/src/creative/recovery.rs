//! One ordered background writer per window. Changes arriving during a write
//! are coalesced into the next snapshot, including undo and redo.
use super::*;
use creative::draft::DraftFile;

const RETENTION_KEY: &str = "creative-history-retention";
const RETENTION_PRESETS: [usize; 4] = [10, 25, 50, 100];

pub fn configured_retention() -> usize {
    if let Ok(value) = std::env::var("AVERSUM_HISTORY_LIMIT")
        && let Ok(parsed) = value.parse::<usize>()
    {
        return parsed.clamp(1, 1000);
    }
    let kept: usize = suite::kept(RETENTION_KEY);
    if kept == 0 { 10 } else { kept.clamp(1, 1000) }
}

#[derive(Default)]
pub struct Draft {
    file: Option<DraftFile>,
    args: Option<Vec<OsString>>,
    focus: Option<gpui::FocusHandle>,
    loading: bool,
    writing: bool,
    closing: bool,
    debounce_gen: u64,
    debouncing: bool,
    warned: Option<u64>,
    problem: Option<String>,
    saved: u64,
    versions: Option<Vec<String>>,
}

impl Draft {
    pub fn attach(&mut self, file: DraftFile, saved: u64, args: Option<Vec<OsString>>) {
        *self = Self { file: Some(file), saved, args, ..Default::default() };
    }

    pub fn pending(&self) -> bool { self.writing || self.loading }

    pub fn ready(&self) -> bool { !self.loading && self.file.is_some() }

    pub fn opening<P: DraftApp>(&self, cx: &mut Context<P>) -> Option<AnyElement> {
        if self.ready() { return None; }
        if !self.loading && let Some(problem) = &self.problem {
            return Some(kit::empty_state(IconName::TriangleAlert, t!("Erro"), problem.clone(), cx)
                .child(Button::new("retry-draft", t!("Abrir de novo")).on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.restore(None, cx);
                }))).into_any_element());
        }
        Some(Spinner::new(t!("Abrindo")).into_any_element())
    }
}

pub trait DraftApp: DocApp<Doc: Serialize + DeserializeOwned> {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>);
    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>);

    fn refresh_view(&mut self) {}

    fn start_draft(&mut self, args: Vec<OsString>, cx: &mut Context<Self>) {
        self.draft().0.args = Some(args);
        let _ = self.restore(None, cx);
    }

    fn document_window(
        &mut self, content: AnyElement, undo: Self::Act, redo: Self::Act,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> AnyElement {
        // Do not race startup files against the asynchronous recovery of the previous draft.
        if let Some(args) = self.draft().0.args.take() {
            self.doc_begin(args, window, cx);
        }
        let focus = self.draft().0.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        if window.focused(cx).is_none() { window.focus(&focus, cx); }
        let dialog = self.doc_dialog(cx);
        let modal = dialog.is_some();
        div().relative().size_full().track_focus(&focus)
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if !modal && focus.contains_focused(window, cx) {
                    match shortcut(key) {
                        Some(Shortcut::Undo) => this.send(undo.clone(), window, cx),
                        Some(Shortcut::Redo) => this.send(redo.clone(), window, cx),
                        _ => {
                            if !this.doc_shortcut(key, window, cx) { return; }
                        }
                    }
                } else if !this.doc_shortcut(key, window, cx) { return; }
                cx.stop_propagation();
            }))
            .child(content).children(dialog).into_any_element()
    }

    fn version_header(&mut self, header: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let (state, _) = self.draft();
        let Some(file) = state.file.clone() else { return header };
        let mut row = h_flex().w_full().px(space::SM).gap(space::XS);
        if let Some(versions) = &state.versions {
            row = row.child(Button::new("history-back", t!("Voltar")).on_click(cx.listener(|this, _, _, cx| {
                this.draft().0.versions = None;
                cx.notify();
            }))).child(t!("Restaurar"));
            for (index, label) in versions.iter().enumerate() {
                let source = file.clone();
                row = row.child(Button::new(("revision", index), label.clone()).compact()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let state = this.draft().0;
                        if state.loading || state.writing { return; }
                        state.loading = true;
                        state.versions = None;
                        let file = source.clone();
                        let task = cx.background_spawn(async move { file.previous::<Self::Doc>(index) });
                        cx.spawn_in(window, async move |this, cx| {
                            let doc = task.await;
                            let _ = this.update_in(cx, |this, window, cx| {
                                this.draft().0.loading = false;
                                match doc {
                                    Ok(doc) => {
                                        this.draft().1.push("restore-draft", Actor::Human, doc);
                                        this.refresh_view();
                                        this.checkpoint(window, cx);
                                    }
                                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                                }
                                cx.notify();
                            });
                        }).detach();
                    })));
            }
            if versions.is_empty() { row = row.child("0"); }
            let current_limit = file.retention();
            for limit in RETENTION_PRESETS {
                row = row.child(Button::new(("retention", limit), format!("{limit}")).compact()
                    .disabled(limit == current_limit)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        suite::keep(RETENTION_KEY, &limit);
                        if let Some(f) = &mut this.draft().0.file {
                            f.set_retention(limit);
                        }
                        cx.notify();
                    })));
            }
            return row.min_h(px(44.)).flex_wrap().into_any_element();
        }
        let retry = state.problem.is_some();
        let writing = state.writing;
        let menu = self.doc_menu(cx);
        row.child(menu)
            .when(writing, |row| row.child(Spinner::new(t!("Salvando"))))
            .when(retry, |row| row.child(Button::new("retry-write", t!("Salvar")).compact()
                .on_click(cx.listener(|this, _, window, cx| this.checkpoint(window, cx)))))
            .child(div().flex_1().min_w_0().child(header))
            .child(Button::new("draft-history", t!("Histórico")).compact().disabled(writing)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let file = file.clone();
                    let stamp = this.draft().1.stamp();
                    suite::job(cx, move || revision_labels(&file), move |this, count, cx| {
                        let (state, history) = this.draft();
                        if history.stamp() != stamp || state.loading || state.writing { return; }
                        match count {
                            Ok(n) => state.versions = Some(n),
                            Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                        }
                    });
                }))).into_any_element()
    }

    fn restore(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) -> Outcome {
        let (state, history) = self.draft();
        if state.loading { return failed(t!("Abrindo")); }
        if state.writing || history.stamp() != state.saved { return failed(t!("O documento não foi salvo")); }
        state.loading = true;
        suite::job(cx, move || -> anyhow::Result<_> {
            let explicit = path.is_some();
            let project = path.or_else(active_project_dir).map(StudioProject::open).transpose()?;
            let (mut file, doc) = DraftFile::open::<Self::Doc>(&kit::files::data_dir(), project.as_ref().map(|p| p.root.as_path()), Self::APP)?;
            file.set_retention(configured_retention());
            if explicit && let Some(p) = &project { set_active_project_dir(&p.root); }
            Ok((file, project, doc))
        }, |this, result, cx| {
            this.draft().0.loading = false;
            match result {
                Ok((file, project, doc)) => {
                    this.doc_files().set_info(None);
                    this.doc_files().set_revision(None);
                    this.restored(project, doc);
                    let (state, history) = this.draft();
                    let args = state.args.take();
                    state.attach(file, history.stamp(), args);
                }
                Err(e) => {
                    let message = format!("{e:#}");
                    let state = this.draft().0;
                    if state.file.is_none() { state.problem = Some(message); }
                    else { cx.emit(Note::Refused(Refusal::Failed(message))); }
                }
            }
        });
        done()
    }

    fn open_history_view(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.draft().0.file.clone() else { return };
        let stamp = self.draft().1.stamp();
        suite::job(cx, move || revision_labels(&file), move |this, count, cx| {
            let (state, history) = this.draft();
            if history.stamp() != stamp || state.loading || state.writing { return; }
            match count {
                Ok(n) => state.versions = Some(n),
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
            }
        });
    }

    fn recover_latest_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.draft().0.file.clone() else { return };
        let path = file.path().to_owned();
        if self.draft().0.loading || self.draft().0.writing { return; }
        self.draft().0.loading = true;
        let task = cx.background_spawn(async move {
            let (_, doc) = DraftFile::open_at::<Self::Doc>(path)?;
            Ok::<_, anyhow::Error>(doc)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.draft().0.loading = false;
                match result {
                    Ok(Some(doc)) => {
                        this.draft().1.push("recover-draft", Actor::Human, doc);
                        this.refresh_view();
                        this.checkpoint_now(window, cx);
                    }
                    Ok(None) => cx.emit(Note::Refused(Refusal::Failed(t!("Vazio").into()))),
                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(format!("{e:#}")))),
                }
                cx.notify();
            });
        }).detach();
    }

    fn checkpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (state, history) = self.draft();
        let stamp = history.stamp();
        if state.loading || state.writing || stamp == state.saved || state.file.is_none() { return; }
        state.debounce_gen = state.debounce_gen.wrapping_add(1);
        let generation = state.debounce_gen;
        state.debouncing = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.draft().0.debounce_gen == generation && this.draft().0.debouncing {
                    this.checkpoint_now(window, cx);
                }
            });
        }).detach();
    }

    fn checkpoint_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (state, history) = self.draft();
        state.debouncing = false;
        let stamp = history.stamp();
        if state.loading || state.writing || stamp == state.saved { return; }
        let Some(mut file) = state.file.clone() else { return };
        file.set_retention(configured_retention());
        let doc = history.current().clone();
        state.versions = None;
        state.problem = None;
        state.writing = true;
        let entry = history.current_entry();
        let origin = match &entry.actor {
            Actor::Human => format!("{} · {}", Self::APP.id(), entry.label),
            Actor::Agent { name } => format!("{} · {} ({name})", Self::APP.id(), entry.label),
        };
        let work = cx.background_spawn(async move { file.write_from(&doc, &origin).map(|_| file) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (state, history) = this.draft();
                state.writing = false;
                match result {
                    Ok(file) => {
                        state.file = Some(file);
                        state.saved = stamp;
                        state.warned = None;
                        if history.stamp() != stamp {
                            this.checkpoint_now(window, cx);
                        } else if state.closing {
                            state.closing = false;
                            if this.leave_draft(window, cx) { suite::close::<Self>(window); }
                        }
                    }
                    Err(e) => {
                        state.closing = false;
                        state.problem = Some(format!("{e:#}"));
                        cx.emit(Note::Refused(Refusal::Failed(format!("{e:#}"))));
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn leave_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (state, history) = self.draft();
        if state.debouncing && history.stamp() != state.saved {
            self.checkpoint_now(window, cx);
            self.draft().0.closing = true;
            return false;
        }
        let (state, history) = self.draft();
        if state.writing {
            state.closing = true;
            return false;
        }
        if history.stamp() == state.saved || state.warned == Some(history.stamp()) {
            return self.doc_leave(window, cx);
        }
        state.warned = Some(history.stamp());
        cx.emit(Note::Refused(Refusal::Failed(t!("O rascunho não foi guardado. Feche de novo para sair sem salvar.").into())));
        false
    }
}


pub fn revision_labels(file: &DraftFile) -> anyhow::Result<Vec<String>> {
    Ok(file.events()?.into_iter().enumerate().map(|(index, (time, origin))| {
        let seconds = time.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let Ok(ts) = jiff::Timestamp::from_second(seconds as i64) else { return format!("−{}", index+1) };
        let dt = ts.to_zoned_datetime(jiff::tz::TimeZone::system());
        format!("−{} · {} {} {}", index+1, lang::dates::date(i32::from(dt.year()),dt.month() as u8,dt.day() as u8),
            lang::dates::time(dt.hour() as u8,dt.minute() as u8),origin.unwrap_or_default())
    }).collect())
}
