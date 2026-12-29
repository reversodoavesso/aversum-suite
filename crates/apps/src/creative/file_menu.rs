use super::*;

#[derive(Clone, Copy)]
pub(super) enum Page { Inbox, File, Recent, Import, Export, Properties }

#[derive(Clone, Copy)]
enum Item {
    Receive(usize), Cancel(usize), Page(Page), Action(Shortcut), SaveAll, History, Recover, Reload, Reveal, Quit, Recent(usize), Import(usize), Export(usize),
}

fn key(app: AppId) -> String { format!("creative-recent-{}", app.id()) }

pub(super) fn recents(app: AppId) -> Vec<PathBuf> { suite::kept(&key(app)) }

fn promote(paths: &mut Vec<PathBuf>, path: PathBuf) {
    paths.retain(|p| p != &path);
    paths.insert(0, path);
    paths.truncate(12);
}

fn session_key(app: AppId) -> String {
    let project = active_project_dir().unwrap_or_default();
    format!("creative-session-{}-{}", app.id(), creative::sha2_bytes(project.as_os_str().as_encoded_bytes()))
}

/// A recovery snapshot is never a reason to overwrite a newer or unrelated file.
pub(super) fn resume<T: PartialEq>(app: AppId, formats: &[Format<T>], recovered: &T) -> Option<(PathBuf, String, Option<DocumentInfo>)> {
    let link: Option<(PathBuf, String)> = suite::kept(&session_key(app));
    let (path, revision) = link?;
    let (doc, _, actual, info) = read_revision(formats, &path, Some(0), Some(app)).ok()?;
    (actual == revision && &doc == recovered).then_some((path, actual, info))
}

pub(super) fn remember<P: DocApp>(files: &mut DocFiles<P::Doc>, path: Option<&Path>, cx: &mut Context<P>) {
    let path = path.map(Path::to_owned);
    let revision = files.revision.clone();
    if let Some(path) = &path { promote(&mut files.recent, path.clone()); }
    cx.background_spawn(async move {
        if let Some(path) = &path {
            suite::change_kept(&key(P::APP), |paths| promote(paths, path.clone()));
        }
        suite::keep(&session_key(P::APP), &path.zip(revision));
    }).detach();
}

pub(super) fn menu_button<P: DocApp>(this: &mut P, cx: &mut Context<P>) -> AnyElement {
    kit::Button::new("doc-menu", t!("Arquivo")).disabled(this.doc_files().blocked())
        .on_click(cx.listener(|this, _, _, cx| {
            this.doc_files().asking = Some(Question::Menu(Page::File));
            cx.notify();
        })).into_any_element()
}

pub(super) fn run_shortcut<P: DocApp>(this: &mut P, key: &Keystroke, window: &mut Window, cx: &mut Context<P>) -> bool {
    let Some(action @ (Shortcut::New | Shortcut::Open | Shortcut::Save | Shortcut::SaveAs | Shortcut::SaveCopy |
        Shortcut::Import | Shortcut::Export | Shortcut::Close | Shortcut::Reopen)) = shortcut(key) else { return false };
    if !this.doc_files().blocked() { invoke(this, Item::Action(action), window, cx); }
    cx.stop_propagation();
    true
}

fn invoke<P: DocApp>(this: &mut P, item: Item, window: &mut Window, cx: &mut Context<P>) {
    this.doc_files().asking = None;
    match item {
        Item::Page(Page::Inbox) => {
            this.doc_files().loading = true;
            suite::job(cx, || -> anyhow::Result<_> {
                let root = active_project_dir().context(t!("Abra um projeto no Skendor."))?;
                let mut requests = creative::HandoffStore::open(&root).list_for(P::APP, false)?;
                requests.retain(|t| !matches!(t.status, creative::HandoffStatus::Completed | creative::HandoffStatus::Cancelled));
                Ok(requests)
            }, |this, result, cx| {
                let files = this.doc_files();
                files.loading = false;
                match result {
                    Ok(list) => { files.inbox = list; files.asking = Some(Question::Menu(Page::Inbox)); }
                    Err(e) => refuse(cx, format!("{e:#}")),
                }
                cx.notify();
            });
        }
        Item::Receive(i) | Item::Cancel(i) => {
            let Some(ticket) = this.doc_files().inbox.get(i).cloned() else { return };
            let cancel = matches!(item, Item::Cancel(_));
            this.doc_files().loading = true;
            let work = cx.background_spawn(async move {
                use creative::HandoffStatus::*;
                let root = active_project_dir().context(t!("Abra um projeto no Skendor."))?;
                let store = creative::HandoffStore::open(&root);
                if cancel { store.set_status(&ticket.id, Cancelled)?; }
                else if ticket.status == Failed { store.set_status(&ticket.id, Pending)?; }
                anyhow::Ok((ticket.id, root))
            });
            cx.spawn_in(window, async move |this,cx| {
                let result = work.await;
                let _ = this.update_in(cx, |this,window,cx| {
                    this.doc_files().loading = false;
                    match result {
                        Ok((id,root)) if !cancel => receive(this, id, Some(root), window, cx),
                        Ok(_) => {}
                        Err(e) => refuse(cx,format!("{e:#}")),
                    }
                    cx.notify();
                });
            }).detach();
        }
        Item::Page(page) => this.doc_files().asking = Some(Question::Menu(page)),
        Item::Action(Shortcut::Open) => this.doc_open(window, cx),
        Item::Action(Shortcut::New | Shortcut::Close) => {
            let blank = this.blank();
            this.doc_new(blank, window, cx);
        }
        Item::Action(Shortcut::Save) => this.doc_save(window, cx),
        Item::SaveAll => {
            this.doc_save(window, cx);
            this.doc_flush_draft(window, cx);
        }
        Item::History => this.doc_open_history(cx),
        Item::Recover => this.doc_recover_draft(window, cx),
        Item::Action(Shortcut::SaveAs) => this.doc_save_as(window, cx),
        Item::Action(Shortcut::SaveCopy) => this.doc_export(0, window, cx),
        Item::Action(Shortcut::Import) => this.doc_files().asking = Some(Question::Menu(Page::Import)),
        Item::Action(Shortcut::Export) => this.doc_files().asking = Some(Question::Menu(Page::Export)),
        Item::Action(Shortcut::Reopen) => {
            let files = this.doc_files();
            if let Some(path) = files.closed.clone().or_else(|| files.recent.iter().find(|p| Some(p.as_path()) != files.path()).cloned()) {
                this.doc_open_path(path, window, cx);
            }
        }
        Item::Action(_) => return,
        Item::Import(i) => this.doc_import(i, window, cx),
        Item::Export(i) => this.doc_export(i, window, cx),
        Item::Recent(i) => if let Some(path) = this.doc_files().recent.get(i).cloned() {
            this.doc_open_path(path, window, cx);
        },
        Item::Reload => if let Some(path) = this.doc_files().path().map(Path::to_owned) {
            this.doc_open_path(path, window, cx);
        },
        Item::Reveal => if let Some(path) = this.doc_files().path().map(Path::to_owned) {
            cx.background_spawn(async move { crate::reveal(&path) }).detach();
        },
        Item::Quit => if this.leave(window, cx) { suite::close::<P>(window); },
    }
    cx.notify();
}

pub(super) fn file_dialog<P: DocApp>(this: &mut P, page: Page, cx: &mut Context<P>) -> AnyElement {
    let files = this.doc_files();
    let mut buttons = Vec::new();
    let mut add = |id: String, label: String, item: Item, enabled: bool| {
        buttons.push(kit::Button::new(SharedString::from(id), label).disabled(!enabled)
            .on_click(cx.listener(move |this, _, w, cx| invoke(this, item, w, cx))));
    };
    let mut content = v_flex().gap(space::SM).w_full();
    let title = match page {
        Page::File => {
            let saved = files.path().is_some();
            for (id, label, item, enabled) in [
                ("new", t!("Novo"), Item::Action(Shortcut::New), true),
                ("open", t!("Abrir"), Item::Action(Shortcut::Open), true),
                ("recent", t!("Recentes"), Item::Page(Page::Recent), !files.recent.is_empty()),
                ("save", t!("Salvar"), Item::Action(Shortcut::Save), true),
                ("save-all", t!("Salvar todos"), Item::SaveAll, true),
                ("save-as", t!("Salvar como"), Item::Action(Shortcut::SaveAs), true),
                ("copy", t!("Salvar uma cópia"), Item::Action(Shortcut::SaveCopy), true),
                ("import", t!("Importar"), Item::Page(Page::Import), P::FORMATS.iter().skip(1).any(|f| f.decode.is_some())),
                ("export", t!("Exportar"), Item::Page(Page::Export), P::FORMATS.iter().skip(1).any(|f| f.encode.is_some())),
                ("reload", t!("Recarregar"), Item::Reload, saved),
                ("history", t!("Histórico"), Item::History, true),
                ("recover", t!("Recuperar rascunho"), Item::Recover, true),
                ("reveal", t!("Mostrar na pasta"), Item::Reveal, saved),
                ("inbox", t!("Transferências"), Item::Page(Page::Inbox), true),
                ("properties", t!("Propriedades"), Item::Page(Page::Properties), true),
                ("close", t!("Fechar documento"), Item::Action(Shortcut::Close), true),
                ("quit", t!("Fechar aplicativo"), Item::Quit, true),
            ] { add(format!("doc-{id}"), label.to_owned(), item, enabled); }
            t!("Arquivo")
        }
        Page::Inbox => {
            if files.inbox.is_empty() { content = content.child(t!("Vazio")); }
            for (i, ticket) in files.inbox.iter().enumerate() {
                let action = if ticket.status == creative::HandoffStatus::Failed { t!("Abrir de novo") } else { t!("Abrir") };
                add(format!("doc-receive-{i}"), format!("{} · {} · {}", ticket.from.id(),
                    ticket.asset_id.as_deref().unwrap_or(&ticket.action), action), Item::Receive(i), true);
                add(format!("doc-cancel-{i}"), t!("Cancelar").to_owned(), Item::Cancel(i), true);
            }
            t!("Transferências")
        }
        Page::Recent => {
            for (i, path) in files.recent.iter().enumerate() {
                add(format!("doc-recent-{i}"), path.display().to_string(), Item::Recent(i), true);
            }
            t!("Recentes")
        }
        Page::Properties => {
            let format = &P::FORMATS[0];
            let state = if files.saving() {
                t!("Salvando")
            } else if files.dirty() {
                t!("Não salvo")
            } else {
                t!("Salvo")
            };
            content = content
                .child(files.path().map_or_else(|| files.name(), |p| p.display().to_string()))
                .child(format!("{} (.{}), {}", format.label(), format.extension, P::APP.id()))
                .child(format!("{}: {}", t!("Estado"), state))
                .child(files.project().unwrap_or_else(|| t!("Sem projeto").into()));
            if let Some(info) = &files.info {
                content = content.child(format!("ID {} · v{}", info.id, info.version));
                if let Some(project_id) = &info.project_id {
                    content = content.child(format!("Projeto: {project_id}"));
                }
                if info.created_unix > 0 {
                    content = content.child(format!("+ {}", format_unix(info.created_unix)));
                }
                if info.updated_unix > 0 {
                    content = content.child(format!("↻ {}", format_unix(info.updated_unix)));
                }
            }
            if let Some(hash) = &files.revision { content = content.child(format!("SHA-256  {hash}")); }
            let deps = P::dependencies(files.committed());
            if !deps.is_empty() {
                content = content.child(format!("→ {}", deps.join(", ")));
            }
            t!("Propriedades")
        }
        Page::Import | Page::Export => {
            let import = matches!(page, Page::Import);
            for (i, f) in P::FORMATS.iter().enumerate().skip(1) {
                if (import && f.decode.is_some()) || (!import && f.encode.is_some()) {
                    add(format!("doc-format-{i}"), format!("{} (.{})", f.label(), f.extension),
                        if import { Item::Import(i) } else { Item::Export(i) }, true);
                }
            }
            if import { t!("Importar") } else { t!("Exportar") }
        }
    };
    let me = cx.weak_entity();
    Dialog::new("doc-actions", title, t!("Fechar"))
        .content(div().h(px(285.)).child(ScrollArea::new("doc-choices", content.child(
            h_flex().w_full().flex_wrap().gap(space::XS).children(buttons))).both()))
        .on_answer(move |_, _, cx| {
            let _ = me.update(cx, |this, cx| { this.doc_files().asking = None; cx.notify(); });
        }).into_any_element()
}

fn format_unix(seconds: u64) -> String {
    let Ok(ts) = jiff::Timestamp::from_second(seconds as i64) else { return seconds.to_string() };
    let dt = ts.to_zoned_datetime(jiff::tz::TimeZone::system());
    format!("{} {}", lang::dates::date(i32::from(dt.year()), dt.month() as u8, dt.day() as u8),
        lang::dates::time(dt.hour() as u8, dt.minute() as u8))
}

#[test]
fn recent_paths_are_unique_and_bounded() {
    let mut paths = Vec::new();
    for i in 0..20 { promote(&mut paths, i.to_string().into()); }
    promote(&mut paths, "10".into());
    assert_eq!(paths.len(), 12);
    assert_eq!(paths[0], PathBuf::from("10"));
    assert_eq!(paths[1], PathBuf::from("19"));
}
