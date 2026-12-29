//! One browser entity per editor window. The worker owns all filesystem access.
use super::*;
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}},
    time::Duration,
};
use creative::library::{Index, resolve};
use gpui::{ClipboardItem, ObjectFit, RenderOnce, StyledImage, img};

const PAGE: usize = 8;
const CACHE_LIMIT: usize = 64;

const ALL_KINDS: [Option<AssetKind>; 11] = [
    None,
    Some(AssetKind::Scene),
    Some(AssetKind::Texture),
    Some(AssetKind::Material),
    Some(AssetKind::Vector),
    Some(AssetKind::Audio),
    Some(AssetKind::Motion),
    Some(AssetKind::Floorplan),
    Some(AssetKind::Codex),
    Some(AssetKind::Concept),
    Some(AssetKind::Generic),
];

const ALL_STATUSES: [Option<AssetStatus>; 6] = [
    None,
    Some(AssetStatus::Clean),
    Some(AssetStatus::Dirty),
    Some(AssetStatus::Uncompiled),
    Some(AssetStatus::MissingSource),
    Some(AssetStatus::PendingApproval),
];

const ALL_APPS: [Option<AppId>; 9] = [
    None,
    Some(AppId::Skendor),
    Some(AppId::Cromel),
    Some(AppId::Glifora),
    Some(AppId::Ondel),
    Some(AppId::Kadrel),
    Some(AppId::Plandra),
    Some(AppId::Tablen),
    Some(AppId::Ignera),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortField { Name, Modified, Size, Kind }

impl SortField {
    fn next(self) -> Self {
        match self {
            Self::Name => Self::Modified,
            Self::Modified => Self::Size,
            Self::Size => Self::Kind,
            Self::Kind => Self::Name,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => t!("Nome"),
            Self::Modified => "Data",
            Self::Size => t!("Tamanho"),
            Self::Kind => t!("Tipo"),
        }
    }
}

fn kind_icon(kind: AssetKind) -> IconName {
    match kind {
        AssetKind::Scene => IconName::Layers,
        AssetKind::Texture | AssetKind::Material => IconName::Palette,
        AssetKind::Vector => IconName::PenTool,
        AssetKind::Audio => IconName::Music,
        AssetKind::Motion => IconName::Film,
        AssetKind::Floorplan => IconName::Ruler,
        AssetKind::Codex => IconName::BookOpen,
        AssetKind::Concept => IconName::Sparkles,
        AssetKind::Generic => IconName::File,
    }
}

fn kind_label(kind: Option<AssetKind>) -> &'static str {
    match kind {
        None => t!("Todos"),
        Some(AssetKind::Scene) => "Scene",
        Some(AssetKind::Texture) => "Texture",
        Some(AssetKind::Material) => t!("Material"),
        Some(AssetKind::Vector) => "Vector",
        Some(AssetKind::Audio) => "Audio",
        Some(AssetKind::Motion) => "Motion",
        Some(AssetKind::Floorplan) => "Plan",
        Some(AssetKind::Codex) => "Codex",
        Some(AssetKind::Concept) => "Concept",
        Some(AssetKind::Generic) => "Generic",
    }
}

fn status_label(status: Option<AssetStatus>) -> &'static str {
    match status {
        None => t!("Todos"),
        Some(AssetStatus::Clean) => t!("Sincronizado"),
        Some(AssetStatus::Dirty) => t!("Alterado"),
        Some(AssetStatus::Uncompiled) => t!("Não compilado"),
        Some(AssetStatus::MissingSource) => t!("Ausente"),
        Some(AssetStatus::PendingApproval) => t!("Aguardando"),
    }
}

struct PreviewCache {
    map: HashMap<(String, String), (Option<PathBuf>, String)>,
    order: VecDeque<(String, String)>,
}

impl Default for PreviewCache {
    fn default() -> Self {
        Self { map: HashMap::new(), order: VecDeque::new() }
    }
}

impl PreviewCache {
    fn get(&self, id: &str, key: &str) -> Option<&(Option<PathBuf>, String)> {
        self.map.get(&(id.to_owned(), key.to_owned()))
    }

    fn insert(&mut self, id: String, key: String, value: (Option<PathBuf>, String)) {
        let entry = (id, key);
        if self.map.contains_key(&entry) {
            self.order.retain(|k| k != &entry);
        } else if self.order.len() >= CACHE_LIMIT
            && let Some(oldest) = self.order.pop_front()
        {
            self.map.remove(&oldest);
        }
        self.order.push_back(entry.clone());
        self.map.insert(entry, value);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

#[derive(IntoElement)]
pub struct BrowserHost(pub AppId);

impl RenderOnce for BrowserHost {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        window.use_keyed_state("creative-library", cx, |window, cx| {
            let search = text_field(t!("Pesquisar recursos"), window, cx);
            cx.observe(&search, |this: &mut Browser, _, cx| {
                this.page = 0;
                cx.notify();
            }).detach();
            let value = text_field(t!("Nome, caminho ou etiqueta"), window, cx);
            Browser {
                folder: String::new(),
                tree: false,
                scope: 0,
                kind_idx: 0,
                app_idx: 0,
                status_idx: 0,
                sort_by: SortField::Name,
                tag_filter: None,
                collection_filter: None,
                context: None,
                from: self.0,
                search,
                value,
                confirm: None,
                watch: 0,
                last_stamp: None,
                grid: false,
                reverse: false,
                multi: BTreeSet::new(),
                open: false,
                busy: false,
                page: 0,
                data: None,
                error: None,
                selected: None,
                visible: Vec::new(),
                visible_ids: Vec::new(),
                cache: PreviewCache::default(),
                stop: Default::default(),
                scan: None,
                focus: cx.focus_handle(),
            }
        })
    }
}

#[derive(Clone)]
struct DragAsset(String, String);

impl Render for DragAsset {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().p_1().child(self.1.clone())
    }
}

struct Browser {
    folder: String,
    tree: bool,
    scope: usize,
    kind_idx: usize,
    app_idx: usize,
    status_idx: usize,
    sort_by: SortField,
    tag_filter: Option<String>,
    collection_filter: Option<String>,
    context: Option<String>,
    from: AppId,
    search: Entity<InputState>,
    value: Entity<InputState>,
    confirm: Option<String>,
    watch: u64,
    last_stamp: Option<u64>,
    multi: BTreeSet<String>,
    grid: bool,
    reverse: bool,
    open: bool,
    busy: bool,
    page: usize,
    data: Option<(StudioProject, Index)>,
    error: Option<String>,
    selected: Option<String>,
    visible: Vec<(String, String, String)>,
    visible_ids: Vec<String>,
    cache: PreviewCache,
    stop: Arc<AtomicBool>,
    scan: Option<(Arc<AtomicBool>, Arc<AtomicUsize>)>,
    focus: gpui::FocusHandle,
}

enum Action {
    Refresh,
    Reconcile,
    Import(Vec<PathBuf>),
    Export(Vec<String>, PathBuf),
    Folder(String),
    Restore,
    Rebuild,
    Reimport(String),
    Remove(String, bool),
    Replace(String, PathBuf),
    Move(String, String, bool),
    Reconnect(String, String, bool),
    Reveal(String),
    Select(String),
    Favorite(String),
    Edit(String),
    Reference(String, AppId),
    Tag(String, String),
    Collect(String, String),
    License(String, String),
    Notes(String, String),
    AddDep(String, String),
}

type Snapshot = (StudioProject, Index, Option<String>, Option<u64>);

fn run(
    from: AppId,
    action: Action,
    expected: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
) -> anyhow::Result<Snapshot> {
    let dir = active_project_dir().context(t!("Abra um projeto no Skendor."))?;
    if !matches!(action, Action::Refresh | Action::Reconcile) {
        anyhow::ensure!(Some(&dir) == expected.as_ref(), "studio.json");
    }
    let mut p = StudioProject::open(dir)?;
    let mut selected = None;

    match action {
        Action::Refresh | Action::Reconcile => {
            let (_, changed) = p.scan_tracked(matches!(action, Action::Refresh), &cancel, &count)?;
            if changed { p.save()?; }
        }
        Action::Import(paths) => {
            for path in paths { p.import_file(&path)?; }
        }
        Action::Export(ids, folder) => {
            for a in p.manifest.assets.iter().filter(|a| ids.contains(&a.id)) {
                let path = resolve(&p.root, &a.source_rel)?;
                creative::library::copy_new(&path, &folder.join(path.file_name().context("path")?))?;
            }
        }
        Action::Rebuild => {
            let report = creative::build_project(&mut p);
            anyhow::ensure!(report.errors.is_empty(), "{}", report.errors.join("\n"));
        }
        Action::Reimport(id) => {
            p.reimport_asset(&id)?;
            selected = Some(id);
        }
        Action::Folder(rel) => p.create_folder(&rel)?,
        Action::Replace(id, path) => { p.replace_origin(&id, &path)?; selected = Some(id); }
        Action::Remove(id, trash) => p.remove_asset(&id, trash)?,
        Action::Restore => selected = Some(p.restore_last_removed()?),
        Action::Move(id, value, copy) => {
            let a = p.manifest.assets.iter().find(|a| a.id == id).context("studio.json")?;
            let dest = if value.contains(['/', '\\']) { value } else {
                Path::new(&a.source_rel).with_file_name(value).to_string_lossy().into_owned()
            };
            selected = Some(p.relocate_asset(&id, &dest, copy)?);
        }
        Action::Reconnect(id, rel, allow_modified) => {
            p.reconnect_with_policy(&id, &rel, allow_modified)?;
            p.save()?;
            selected = Some(id);
        }
        Action::Reveal(id) => {
            let a = p.manifest.assets.iter().find(|a| a.id == id).context("studio.json")?;
            crate::reveal(&resolve(&p.root, &a.source_rel)?);
            selected = Some(id);
        }
        Action::AddDep(id, dep_id) => {
            p.set_dependency(&id, &dep_id, true)?;
            selected = Some(id);
        }
        Action::Reference(ref id, _)
        | Action::Select(ref id)
        | Action::Favorite(ref id)
        | Action::Edit(ref id)
        | Action::Tag(ref id, _)
        | Action::Collect(ref id, _)
        | Action::License(ref id, _)
        | Action::Notes(ref id, _) => {
            let a = p.manifest.assets.iter_mut().find(|a| a.id == *id).context("studio.json")?;
            selected = Some(id.clone());
            match &action {
                Action::Edit(_) | Action::Reference(_, _) => {
                    let (app, mode) = match &action {
                        Action::Reference(_, app) => (*app, "reference"),
                        _ => (a.owner, "edit"),
                    };
                    let exe = crate::beside(&format!("{}.exe", app.id()), &format!("{}.exe", app.short_name())).context("exe")?;
                    let path = resolve(&p.root, &a.source_rel)?;
                    anyhow::ensure!(path.is_file(), "{}", path.display());
                    let mut command = std::process::Command::new(exe);
                    if app == AppId::Ignera {
                        command.arg(path);
                    } else {
                        let ticket = creative::HandoffStore::open(&p.root).dispatch(from, app, Some(id.clone()), mode, "{}")?;
                        command.arg("--handoff").arg(ticket.id).arg(&p.root);
                    }
                    crate::start(&mut command)?;
                }
                Action::Select(_) => {}
                _ => {
                    match &action {
                        Action::Favorite(_) => a.details.favorite = !a.details.favorite,
                        Action::Tag(_, value) => toggle(&mut a.tags, value),
                        Action::Collect(_, value) => toggle(&mut a.details.collections, value),
                        Action::License(_, value) => {
                            a.details.license = (!value.is_empty()).then(|| value.clone());
                        }
                        Action::Notes(_, value) => a.notes = value.clone(),
                        _ => unreachable!(),
                    }
                    p.save()?;
                }
            }
        }
    }
    let stamp = creative::library::watch_stamp(&p.root, &p.manifest.paths.raw).ok();
    let mut index = Index::new(&p.manifest.assets);
    index.load_folders(&p)?;
    Ok((p, index, selected, stamp))
}

fn toggle(list: &mut Vec<String>, value: &str) {
    if list.iter().any(|v| v == value) { list.retain(|v| v != value); }
    else if !value.is_empty() { list.push(value.to_owned()); }
}

impl Browser {
    fn request_previews(&mut self, keys: Vec<(String, String, String)>, root: PathBuf, cx: &mut Context<Self>) {
        if self.visible == keys { return; }
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::new(AtomicBool::new(false));
        self.visible = keys.clone();
        let stop = self.stop.clone();
        let pending: Vec<_> = keys.into_iter().filter(|(id, _, content_key)| self.cache.get(id, content_key).is_none()).collect();
        if pending.is_empty() { return; }
        cx.spawn(async move |this, cx| {
            for (id, rel, content_key) in pending {
                if stop.load(Ordering::Relaxed) { break; }
                let token = stop.clone();
                let dir = root.clone();
                let result = cx.background_spawn(async move {
                    let image = previews::thumbnail(&dir, &rel, &token);
                    let text = resolve(&dir, &rel).and_then(|path| previews::snippet(&path)).unwrap_or_default();
                    match image {
                        Ok(preview) => (preview, text),
                        Err(e) => (None, format!("{e:#}")),
                    }
                }).await;
                if stop.load(Ordering::Relaxed) { break; }
                if this.update(cx, |this, cx| {
                    this.cache.insert(id, content_key, result);
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
    }

    fn monitor(&mut self, cx: &mut Context<Self>) {
        self.watch += 1;
        let generation = self.watch;
        cx.spawn(async move |this, cx| {
            // Wait until the initial project data is available.
            let mut target = None;
            for _ in 0..40 {
                if let Ok(Some(info)) = this.update(cx, |this, _| {
                    if !this.open || this.watch != generation { return None; }
                    this.data.as_ref().map(|(p, _)| (p.root.clone(), p.manifest.paths.raw.clone()))
                }) {
                    target = Some(info);
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
            let Some((root, raw)) = target else { return };

            // Event-driven OS watcher via `notify`, with debounce and self-write suppression.
            let (tx, rx) = std::sync::mpsc::channel();
            let raw_dir = root.join(&raw);
            let watcher_result = (|| -> notify::Result<notify::RecommendedWatcher> {
                use notify::Watcher;
                let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                    if let Ok(event) = res {
                        let touches_noise = event.paths.iter().all(|p| {
                            let s = p.to_string_lossy();
                            s.contains(".aversum-tmp-") || s.contains(".studio.lock") || s.contains(".aversum")
                        });
                        if !touches_noise {
                            let _ = tx.send(());
                        }
                    }
                })?;
                if raw_dir.is_dir() {
                    watcher.watch(&raw_dir, notify::RecursiveMode::Recursive)?;
                }
                watcher.watch(&root, notify::RecursiveMode::NonRecursive)?;
                Ok(watcher)
            })();

            let Ok(_watcher) = watcher_result else {
                // Fallback periodic metadata check only if OS watcher fails to initialize.
                loop {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    let Ok(Some((r, rw, last))) = this.update(cx, |this, _| {
                        if !this.open || this.watch != generation { return None; }
                        this.data.as_ref().map(|(p, _)| (p.root.clone(), p.manifest.paths.raw.clone(), this.last_stamp))
                    }) else { break };
                    let stamp = cx.background_spawn(async move { creative::library::watch_stamp(&r, &rw) }).await;
                    if let Ok(stamp) = stamp && last != Some(stamp) {
                        let _ = this.update(cx, |this, cx| {
                            if !this.busy && this.watch == generation && this.open && this.confirm.is_none() {
                                this.start(Action::Reconcile, cx);
                            }
                        });
                    }
                }
                return;
            };

            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let mut dirty = false;
                while rx.try_recv().is_ok() { dirty = true; }
                let Ok(Some((r, rw, last))) = this.update(cx, |this, _| {
                    if !this.open || this.watch != generation { return None; }
                    this.data.as_ref().map(|(p, _)| (p.root.clone(), p.manifest.paths.raw.clone(), this.last_stamp))
                }) else { break };
                if !dirty { continue; }
                let stamp = cx.background_spawn(async move { creative::library::watch_stamp(&r, &rw) }).await;
                if let Ok(stamp) = stamp && last != Some(stamp) {
                    let _ = this.update(cx, |this, cx| {
                        if !this.busy && this.watch == generation && this.open && this.confirm.is_none() {
                            this.start(Action::Reconcile, cx);
                        }
                    });
                }
            }
        }).detach();
    }

    fn start(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy { return; }
        let refresh = matches!(action, Action::Refresh | Action::Reconcile);
        self.confirm = None;
        self.error = None;
        self.busy = true;
        cx.notify();
        let expected = self.data.as_ref().map(|(p, _)| p.root.clone());
        let from = self.from;
        let cancel = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        if refresh {
            self.scan = Some((cancel.clone(), count.clone()));
            let token = cancel.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    let Ok(true) = this.update(cx, |this, cx| {
                        if this.scan.as_ref().is_some_and(|(t, _)| Arc::ptr_eq(t, &token)) { cx.notify(); true }
                        else { false }
                    }) else { break };
                }
            }).detach();
        }
        let work = cx.background_spawn(async move { run(from, action, expected, cancel, count) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.scan = None;
                match result {
                    Ok((p, index, selected, stamp)) => {
                        this.last_stamp = stamp;
                        if !refresh || this.data.as_ref().is_none_or(|(old, _)| old.root != p.root) {
                            this.selected = selected;
                            this.visible.clear();
                            if this.data.as_ref().is_none_or(|(old, _)| old.root != p.root) {
                                this.cache.clear();
                            }
                        } else if let Some(id) = &this.selected {
                            let before = this.data.as_ref().and_then(|(old, _)| old.manifest.assets.iter().find(|a| &a.id == id));
                            let after = p.manifest.assets.iter().find(|a| &a.id == id);
                            if before != after { this.visible.clear(); }
                            if after.is_none() { this.selected = None; }
                        }
                        this.multi.retain(|id| p.manifest.assets.iter().any(|a| &a.id == id));
                        this.data = Some((p, index));
                    }
                    Err(e) => this.error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        }).detach();
    }

    fn has_extra_filters(&self) -> bool {
        self.kind_idx != 0
            || self.app_idx != 0
            || self.status_idx != 0
            || self.tag_filter.is_some()
            || self.collection_filter.is_some()
            || !self.folder.is_empty()
            || self.scope != 0
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.open { return; }
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.context.take().is_some() || self.confirm.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "down" | "up" if !self.visible_ids.is_empty() => {
                let down = event.keystroke.key.as_str() == "down";
                let cur = self.selected.as_ref().and_then(|id| self.visible_ids.iter().position(|x| x == id));
                let next = match (cur, down) {
                    (None, true) => 0,
                    (None, false) => self.visible_ids.len() - 1,
                    (Some(i), true) => (i + 1).min(self.visible_ids.len() - 1),
                    (Some(i), false) => i.saturating_sub(1),
                };
                self.selected = Some(self.visible_ids[next].clone());
                cx.stop_propagation();
                cx.notify();
            }
            "enter" if self.confirm.is_none() => {
                if let Some(id) = self.selected.clone() {
                    cx.stop_propagation();
                    self.start(Action::Edit(id), cx);
                }
            }
            _ => {}
        }
    }
}

fn content_key(a: &creative::AssetRecord) -> String {
    a.details.observed_hash.as_deref()
        .or(a.source_sha256.as_deref())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("v{}", a.details.version))
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p_theme = Palette::get(cx);
        let mut body = v_flex()
            .id("asset-browser-root")
            .flex_shrink_0()
            .w_full()
            .gap(space::XS)
            .p(space::XS)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(Button::new("asset-browser", t!("Biblioteca")).on_click(cx.listener(|this, _, _, cx| {
                this.open = !this.open;
                if this.open { this.start(Action::Refresh, cx); this.monitor(cx); }
                else { this.stop.store(true, Ordering::Relaxed); this.visible.clear(); }
                cx.notify();
            })));
        if !self.open { return body; }
        body = body.child(
            div().id("asset-drop").w_full().px(space::XS).py(space::XXS)
                .rounded(px(4.))
                .border_1()
                .border_color(p_theme.border)
                .child(t!("Solte arquivos aqui"))
                .on_drop(cx.listener(|this, files: &gpui::ExternalPaths, _, cx| {
                    this.start(Action::Import(files.paths().to_vec()), cx);
                })),
        );
        body = body.child(kit::text_input(&self.search, cx))
            .child(h_flex().w_full().flex_wrap().gap(space::XXS)
                .child(Button::new("asset-refresh", t!("Reindexar")).compact().disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.start(Action::Refresh, cx))))
                .child(Button::new("asset-import", t!("Importar")).compact().disabled(self.busy || self.data.is_none())
                    .on_click(cx.listener(|_, _, _, cx| {
                        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
                        cx.spawn(async move |this, cx| {
                            let result = prompt.await;
                            let _ = this.update(cx, |this, cx| match result {
                                Ok(Ok(Some(paths))) => this.start(Action::Import(paths), cx),
                                Ok(Err(e)) => { this.error = Some(e.to_string()); cx.notify(); }
                                _ => {}
                            });
                        }).detach();
                    }))));
        if let Some((stop, count)) = &self.scan {
            let token = stop.clone();
            body = body.child(h_flex().w_full().gap(space::XXS).items_center()
                .child(Spinner::new(t!("Abrindo")))
                .child(Button::new("asset-stop", format!("{} · {}", t!("Cancelar"), count.load(Ordering::Relaxed))).compact()
                    .on_click(move |_, _, _| token.store(true, Ordering::Relaxed))));
        } else if self.busy {
            body = body.child(Spinner::new("…"));
        }
        if let Some(e) = &self.error {
            body = body.child(div().w_full().text_color(p_theme.danger).child(e.clone()));
        }
        let Some((p, index)) = &self.data else { return body };
        let query = self.search.read(cx).value().trim().to_owned();
        let kind_filter = ALL_KINDS[self.kind_idx];
        let app_filter = ALL_APPS[self.app_idx];
        let status_filter = ALL_STATUSES[self.status_idx];
        let mut hits = index.search_filtered(
            &p.manifest.assets,
            &query,
            kind_filter,
            app_filter,
            status_filter,
            self.tag_filter.as_deref(),
            self.collection_filter.as_deref(),
        ).filter(|&i| {
            let a = &p.manifest.assets[i];
            if !self.folder.is_empty() && !Path::new(&a.source_rel).starts_with(&self.folder) { return false; }
            match self.scope {
                1 => a.details.favorite,
                2 => a.status == AssetStatus::MissingSource,
                3 => index.duplicates(a) > 1,
                4 => index.dependents(&a.id).is_empty(),
                _ => true,
            }
        }).collect::<Vec<_>>();
        match self.sort_by {
            SortField::Name => hits.sort_by(|&a, &b| p.manifest.assets[a].name.to_lowercase().cmp(&p.manifest.assets[b].name.to_lowercase())),
            SortField::Modified => hits.sort_by_key(|&i| std::cmp::Reverse(p.manifest.assets[i].details.modified_ns)),
            SortField::Size => hits.sort_by_key(|&i| std::cmp::Reverse(p.manifest.assets[i].details.size)),
            SortField::Kind => hits.sort_by_key(|&i| format!("{:?}-{}", p.manifest.assets[i].kind, p.manifest.assets[i].name.to_lowercase())),
        }
        if self.scope == 5 && self.sort_by == SortField::Name {
            hits.sort_by_key(|&i| std::cmp::Reverse(p.manifest.assets[i].details.modified_ns));
        }
        if self.reverse { hits.reverse(); }

        let modes = [t!("Todos"), t!("Favoritos"), t!("Ausentes"), t!("Duplicados"), t!("Sem referências"), t!("Recentes")];
        body = body.child(h_flex().w_full().gap(space::XXS).flex_wrap()
            .child(Button::new("asset-tree", t!("Pastas")).compact().on_click(cx.listener(|this, _, _, cx| { this.tree = !this.tree; cx.notify(); })))
            .child(Button::new("asset-mode", modes[self.scope]).compact().on_click(cx.listener(|this, _, _, cx| {
                this.page = 0;
                this.scope = (this.scope + 1) % 6;
                cx.notify();
            })))
            .child(Button::new("asset-filter-kind", kind_label(kind_filter)).compact().on_click(cx.listener(|this, _, _, cx| {
                this.page = 0;
                this.kind_idx = (this.kind_idx + 1) % ALL_KINDS.len();
                cx.notify();
            })))
            .child(Button::new("asset-filter-app", app_filter.map_or(t!("Todos"), AppId::short_name)).compact().on_click(cx.listener(|this, _, _, cx| {
                this.page = 0;
                this.app_idx = (this.app_idx + 1) % ALL_APPS.len();
                cx.notify();
            })))
            .child(Button::new("asset-filter-status", status_label(status_filter)).compact().on_click(cx.listener(|this, _, _, cx| {
                this.page = 0;
                this.status_idx = (this.status_idx + 1) % ALL_STATUSES.len();
                cx.notify();
            }))));
        if self.has_extra_filters() {
            body = body.child(h_flex().w_full().gap(space::XXS).flex_wrap()
                .when(!self.folder.is_empty(), |d| d.child(Button::new("asset-root", format!("× {}", self.folder)).compact()
                    .on_click(cx.listener(|this, _, _, cx| { this.folder.clear(); this.page = 0; cx.notify(); }))))
                .when_some(self.tag_filter.clone(), |d, tag| d.child(Button::new("asset-clear-tag", format!("× #{tag}")).compact()
                    .on_click(cx.listener(|this, _, _, cx| { this.tag_filter = None; this.page = 0; cx.notify(); }))))
                .when_some(self.collection_filter.clone(), |d, col| d.child(Button::new("asset-clear-col", format!("× [{col}]")).compact()
                    .on_click(cx.listener(|this, _, _, cx| { this.collection_filter = None; this.page = 0; cx.notify(); }))))
                .child(Button::new("asset-clear-filters", "×").compact().on_click(cx.listener(|this, _, _, cx| {
                    this.folder.clear();
                    this.scope = 0;
                    this.kind_idx = 0;
                    this.app_idx = 0;
                    this.status_idx = 0;
                    this.tag_filter = None;
                    this.collection_filter = None;
                    this.page = 0;
                    cx.notify();
                }))));
        }
        if self.tree {
            let mut tree = v_flex().w_full();
            for (i, folder) in index.folders.iter().enumerate() {
                let target = folder.clone();
                let select = folder.clone();
                let name = folder.rsplit('/').next().unwrap_or(folder);
                let depth = folder.matches('/').count().min(8) as f32;
                tree = tree.child(div().pl(px(depth * 10.)).id(("asset-folder-target", i))
                    .on_drop(cx.listener(move |this, file: &DragAsset, _, cx| {
                        this.start(Action::Move(file.0.clone(), format!("{target}/{}", file.1), false), cx);
                    }))
                    .child(Button::new(("asset-folder-row", i), format!("▸ {name}")).compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.folder = select.clone(); this.page = 0; cx.notify();
                        }))));
            }
            body = body.child(div().h(px(138.)).child(ScrollArea::new("asset-folders", tree).both()));
        }
        body = body.child(h_flex().w_full().flex_wrap().gap(space::XXS)
            .child(Button::new("asset-grid", if self.grid { t!("Lista") } else { t!("Grade") }).compact()
                .on_click(cx.listener(|this, _, _, cx| { this.grid = !this.grid; cx.notify(); })))
            .child(Button::new("asset-sort-by", self.sort_by.label()).compact()
                .on_click(cx.listener(|this, _, _, cx| { this.sort_by = this.sort_by.next(); cx.notify(); })))
            .child(Button::new("asset-order", if self.reverse { "Z–A" } else { "A–Z" }).compact()
                .on_click(cx.listener(|this, _, _, cx| { this.reverse = !this.reverse; cx.notify(); })))
            .child(Button::new("asset-export", format!("↑ {}", self.multi.len())).compact().disabled(self.multi.is_empty())
                .on_click(cx.listener(|this, _, _, cx| {
                    let ids = this.multi.iter().cloned().collect();
                    let prompt = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("Exportar").into()) });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = prompt.await && let Some(dir) = paths.into_iter().next() {
                            let _ = this.update(cx, |this, cx| this.start(Action::Export(ids, dir), cx));
                        }
                    }).detach();
                }))));
        let page = self.page.min(hits.len().saturating_sub(1) / PAGE);
        body = body.child(h_flex().w_full().gap(space::XXS).items_center()
            .child(Button::new("asset-prev", "‹").compact().disabled(page == 0)
                .on_click(cx.listener(move |this, _, _, cx| { this.page = page.saturating_sub(1); cx.notify(); })))
            .child(format!("{} / {} ({})", page + 1, hits.len().div_ceil(PAGE).max(1), hits.len()))
            .child(Button::new("asset-next", "›").compact().disabled((page + 1) * PAGE >= hits.len())
                .on_click(cx.listener(move |this, _, _, cx| { this.page = page + 1; cx.notify(); }))));

        let mut keys = Vec::new();
        if let Some(a) = p.manifest.assets.iter().find(|a| Some(&a.id) == self.selected.as_ref()) {
            keys.push((a.id.clone(), a.source_rel.clone(), content_key(a)));
        }
        let root = p.root.clone();
        let mut tiles = h_flex().w_full().flex_wrap();
        self.visible_ids.clear();
        for &i in hits.iter().skip(page * PAGE).take(PAGE) {
            let a = &p.manifest.assets[i];
            let id = a.id.clone();
            let ckey = content_key(a);
            self.visible_ids.push(id.clone());
            let prefix = if a.status == AssetStatus::MissingSource { "! " } else if a.details.favorite { "★ " } else { "" };
            let mark = id.clone();
            let tile = h_flex().min_w_0().gap(space::XXS).w_full().items_center()
                .child(Button::new(("asset-check", i), if self.multi.contains(&mark) { "✓" } else { "+" }).compact()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.multi.remove(&mark) { this.multi.insert(mark.clone()); }
                        cx.notify();
                    })))
                .child(div().min_w_0().flex_1().overflow_hidden().child(Button::new(("asset-row", i), format!("{prefix}{}", a.name)).compact()
                    .on_click(cx.listener(move |this, _, _, cx| this.start(Action::Select(id.clone()), cx)))));
            let mut cell = v_flex().min_w_0().p(space::XXS)
                .when(self.grid, |d| d.w(gpui::relative(0.5)))
                .when(!self.grid, |d| d.w_full());
            if self.grid {
                if !keys.iter().any(|k| k.0 == a.id) {
                    keys.push((a.id.clone(), a.source_rel.clone(), ckey.clone()));
                }
                let image = self.cache.get(&a.id, &ckey).and_then(|(img, _)| img.clone());
                let thumb = match image {
                    Some(path) => img(path).size_full().object_fit(ObjectFit::Contain).into_any_element(),
                    None => h_flex().size_full().items_center().justify_center()
                        .child(Icon::new(kind_icon(a.kind)).size(px(20.)).text_color(p_theme.text_muted))
                        .into_any_element(),
                };
                cell = cell.child(div().w_full().h(px(58.)).rounded(px(4.)).bg(p_theme.pane).overflow_hidden().child(thumb));
            }
            let pick = a.id.clone();
            let file = Path::new(&a.source_rel).file_name().unwrap_or_default().to_string_lossy().into_owned();
            let ctx_id = a.id.clone();
            let activate = a.id.clone();
            let selected = self.selected.as_ref() == Some(&a.id);
            let cell = cell.id(("asset-tile", i))
                .when(selected, |d| d.border_1().border_color(p_theme.accent).rounded(px(4.)))
                .on_drag(DragAsset(pick, file), |asset, _, _, cx| cx.new(|_| asset.clone()))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, _, cx| {
                    this.context = Some(ctx_id.clone());
                    this.start(Action::Select(ctx_id.clone()), cx);
                }))
                .child(tile)
                .when(self.context.as_ref() == Some(&a.id), |cell| {
                    let reveal = activate.clone();
                    cell.child(h_flex().flex_wrap().gap(space::XXS)
                        .child(Button::new(("asset-open-here", i), t!("Abrir")).compact().on_click(cx.listener(move |this, _, _, cx| {
                            this.context = None; this.start(Action::Edit(activate.clone()), cx);
                        })))
                        .child(Button::new(("asset-show-here", i), t!("Mostrar na pasta")).compact().on_click(cx.listener(move |this, _, _, cx| {
                            this.context = None; this.start(Action::Reveal(reveal.clone()), cx);
                        })))
                        .child(Button::new(("asset-dismiss", i), t!("Fechar")).compact().on_click(cx.listener(|this, _, _, cx| {
                            this.context = None; cx.notify();
                        }))))
                });
            tiles = tiles.child(cell);
        }
        body = body.child(tiles).child(kit::text_input(&self.value, cx))
            .child(h_flex().w_full().flex_wrap().gap(space::XXS)
                .child(Button::new("asset-folder", t!("Nova pasta")).compact().on_click(cx.listener(|this, _, _, cx| {
                    let rel = this.value.read(cx).value().trim().to_owned();
                    this.start(Action::Folder(rel), cx);
                })))
                .child(Button::new("asset-build", t!("Compilar projeto")).compact().on_click(cx.listener(|this, _, _, cx| this.start(Action::Rebuild, cx))))
                .when(!p.manifest.removed.is_empty(), |d| d.child(Button::new("asset-restore", t!("Restaurar")).compact()
                    .on_click(cx.listener(|this, _, _, cx| this.start(Action::Restore, cx))))));
        if let Some(a) = p.manifest.assets.iter().find(|a| Some(&a.id) == self.selected.as_ref()) {
            let id = a.id.clone();
            let path = a.source_rel.clone();
            let ckey = content_key(a);
            let reverse = index.dependents(&id).iter().map(|&i| p.manifest.assets[i].name.clone()).collect::<Vec<_>>();
            let deps_list: Vec<_> = a.details.dependencies.iter().chain(&a.details.detected).cloned().collect();
            body = body.child(v_flex().w_full().p(space::XS).gap(space::XXS).rounded(px(4.)).border_1().border_color(p_theme.border)
                .child(h_flex().w_full().justify_between().items_center().gap(space::XXS)
                    .child(div().min_w_0().flex_1().truncate().child(a.name.clone()))
                    .child(status_badge(a.status)))
                .child(div().w_full().truncate().child(path.clone()))
                .child(format!("{} · {} · {} B", a.owner.id(), a.details.subtype, a.details.size))
                .when(!deps_list.is_empty(), |d| d.child(format!("→ {}", deps_list.join(", "))))
                .when(!reverse.is_empty(), |d| d.child(format!("← {}", reverse.join(", "))))
                .when_some(a.details.license.clone(), |d, lic| d.child(format!("© {lic}")))
                .when(!a.notes.is_empty(), |d| d.child(a.notes.clone()))
                .when(!a.tags.is_empty(), |d| d.child(h_flex().flex_wrap().gap(space::XXS).children(a.tags.iter().enumerate().map(|(ti, tag)| {
                    let t_val = tag.clone();
                    Button::new(("asset-tag-chip", ti), format!("#{tag}")).compact()
                        .on_click(cx.listener(move |this, _, _, cx| { this.tag_filter = Some(t_val.clone()); this.page = 0; cx.notify(); }))
                }))))
                .when(!a.details.collections.is_empty(), |d| d.child(h_flex().flex_wrap().gap(space::XXS).children(a.details.collections.iter().enumerate().map(|(ci, col)| {
                    let c_val = col.clone();
                    Button::new(("asset-col-chip", ci), format!("[{col}]")).compact()
                        .on_click(cx.listener(move |this, _, _, cx| { this.collection_filter = Some(c_val.clone()); this.page = 0; cx.notify(); }))
                }))))
                .when(!a.details.technical.is_null(), |d| d.child(a.details.technical.to_string().chars().take(160).collect::<String>())));
            if let Some((preview, snippet)) = self.cache.get(&a.id, &ckey) {
                if let Some(img_path) = preview {
                    body = body.child(div().w_full().h(px(100.)).rounded(px(4.)).bg(p_theme.pane).overflow_hidden()
                        .child(img(img_path.clone()).size_full().object_fit(ObjectFit::Contain)));
                }
                if !snippet.is_empty() { body = body.child(snippet.clone()); }
            }
            let mut actions = h_flex().w_full().flex_wrap().gap(space::XXS);
            for (key, label, op) in [
                ("asset-star", "★", 0), ("asset-open", t!("Abrir"), 1), ("asset-id", t!("Copiar ID"), 2),
                ("asset-path", t!("Copiar caminho"), 3), ("asset-tag", t!("Alternar etiqueta"), 4), ("asset-group", t!("Alternar coleção"), 5),
                ("asset-move", t!("Mover ou renomear"), 6), ("asset-copy", t!("Duplicar"), 7),
                ("asset-link", t!("Reconectar"), 8), ("asset-show", t!("Mostrar na pasta"), 9),
                ("asset-reimport", t!("Atualizar"), 12), ("asset-license", "Licença", 13),
                ("asset-notes", t!("Notas"), 14), ("asset-dep-add", "+ Dep", 15),
                ("asset-detach", t!("Remover do catálogo"), 10), ("asset-trash", t!("Mover para a lixeira"), 11),
            ] {
                let id = id.clone();
                let path = path.clone();
                actions = actions.child(Button::new(key, label).compact().on_click(cx.listener(move |this, _, _, cx| {
                    let value = this.value.read(cx).value().trim().to_owned();
                    match op {
                        0 => this.start(Action::Favorite(id.clone()), cx),
                        1 => this.start(Action::Edit(id.clone()), cx),
                        2 => cx.write_to_clipboard(ClipboardItem::new_string(id.clone())),
                        3 => cx.write_to_clipboard(ClipboardItem::new_string(path.clone())),
                        4 => this.start(Action::Tag(id.clone(), value), cx),
                        5 => this.start(Action::Collect(id.clone(), value), cx),
                        6 | 7 => this.start(Action::Move(id.clone(), value, op == 7), cx),
                        8 => this.start(Action::Reconnect(id.clone(), value, false), cx),
                        9 => this.start(Action::Reveal(id.clone()), cx),
                        10 => this.start(Action::Remove(id.clone(), false), cx),
                        12 => this.start(Action::Reimport(id.clone()), cx),
                        13 => this.start(Action::License(id.clone(), value), cx),
                        14 => this.start(Action::Notes(id.clone(), value), cx),
                        15 => this.start(Action::AddDep(id.clone(), value), cx),
                        _ => { this.confirm = Some(id.clone()); cx.notify(); }
                    }
                })));
            }
            if a.status == AssetStatus::MissingSource {
                let link_id = id.clone();
                let proj_root = root.clone();
                actions = actions.child(Button::new("asset-link-pick", t!("Selecionar")).compact()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let id = link_id.clone();
                        let proj_root = proj_root.clone();
                        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Reconectar").into()) });
                        cx.spawn(async move |this, cx| {
                            if let Ok(Ok(Some(paths))) = prompt.await && let Some(chosen) = paths.into_iter().next() {
                                let rel = chosen.strip_prefix(&proj_root).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
                                let _ = this.update(cx, |this, cx| {
                                    match rel {
                                        Some(rel) => this.start(Action::Reconnect(id, rel, true), cx),
                                        None => { this.error = Some(t!("Resultado ausente ou fora do projeto.").into()); cx.notify(); }
                                    }
                                });
                            }
                        }).detach();
                    })));
            }
            body = body.child(actions);

            let lower_path = path.to_ascii_lowercase();
            let mut targets = Vec::new();
            match a.kind {
                AssetKind::Floorplan | AssetKind::Material => targets.push(AppId::Skendor),
                AssetKind::Scene if lower_path.ends_with(".gltf") || lower_path.ends_with(".glb") => targets.push(AppId::Skendor),
                AssetKind::Texture => targets.push(AppId::Cromel),
                AssetKind::Audio => {
                    if ["audio.json", "snd.json", ".wav", ".flac", ".mp3", ".ogg"].iter().any(|ext| lower_path.ends_with(ext)) {
                        targets.push(AppId::Kadrel);
                    }
                    if [".wav", ".flac", ".mp3", ".ogg"].iter().any(|ext| lower_path.ends_with(ext)) {
                        targets.push(AppId::Ondel);
                    }
                }
                AssetKind::Codex if lower_path.ends_with(".codex.json") => targets.push(AppId::Kadrel),
                AssetKind::Motion if [".srt", ".vtt", ".mp4", ".mkv", ".webm", ".mov"].iter().any(|ext| lower_path.ends_with(ext)) => {
                    targets.push(AppId::Kadrel);
                }
                _ => {}
            }
            targets.retain(|&t| t != self.from);
            if !targets.is_empty() {
                body = body.child(h_flex().flex_wrap().gap(space::XXS).children(targets.into_iter().enumerate().map(|(ti, app)| {
                    let asset = id.clone();
                    Button::new(("asset-reference", ti), format!("→ {}", app.short_name())).compact()
                        .on_click(cx.listener(move |this, _, _, cx| this.start(Action::Reference(asset.clone(), app), cx)))
                })));
            }
            let replace_id = id.clone();
            body = body.child(Button::new("asset-replace", t!("Substituir origem")).by_hand().compact()
                .on_click(cx.listener(move |this, _, _, cx| { this.confirm = Some(format!("replace:{replace_id}")); cx.notify(); })));
            if self.confirm.as_deref() == Some(&format!("replace:{id}")) {
                let asset = id.clone();
                body = body.child(path.clone()).child(format!("← {}", reverse.join(", ")))
                    .child(h_flex().gap(space::XXS)
                        .child(Button::new("asset-pick-replacement", t!("Selecionar")).by_hand().compact().on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = None;
                            let id = asset.clone();
                            let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
                            cx.spawn(async move |this, cx| {
                                if let Ok(Ok(Some(files))) = prompt.await && let Some(file) = files.into_iter().next() {
                                    let _ = this.update(cx, |this, cx| this.start(Action::Replace(id, file), cx));
                                }
                            }).detach();
                        })))
                        .child(Button::new("asset-cancel-replacement", t!("Cancelar")).compact().on_click(cx.listener(|this, _, _, cx| { this.confirm = None; cx.notify(); }))));
            }
            if self.confirm.as_ref() == Some(&id) {
                body = body.child(path).child(format!("← {}", reverse.join(", ")))
                    .child(h_flex().gap(space::XXS)
                        .child(Button::new("asset-confirm", t!("Confirmar exclusão")).by_hand().compact().kind(ButtonKind::Danger)
                            .on_click(cx.listener(move |this, _, _, cx| this.start(Action::Remove(id.clone(), true), cx))))
                        .child(Button::new("asset-cancel", t!("Cancelar")).compact().on_click(cx.listener(|this, _, _, cx| { this.confirm = None; cx.notify(); }))));
            }
        }
        self.request_previews(keys, root, cx);
        body
    }
}

/// Reusable modal asset picker shared by editors such as Cromel (PBR channels) and Skendor (node asset bindings).
pub struct AssetPicker {
    pub query: Entity<InputState>,
    pub kind: Option<AssetKind>,
    pub assets: Vec<(String, String, String, AssetKind)>,
}

impl AssetPicker {
    pub fn open(project: &StudioProject, kind: Option<AssetKind>, window: &mut Window, cx: &mut App) -> Self {
        let query = text_field(t!("Pesquisar recursos"), window, cx);
        let assets = project.manifest.assets.iter()
            .filter(|a| kind.is_none_or(|k| a.kind == k))
            .map(|a| (a.id.clone(), a.name.clone(), a.source_rel.clone(), a.kind))
            .collect();
        Self { query, kind, assets }
    }
}

pub fn picker_dialog<V: gpui::Render>(
    picker: &AssetPicker,
    on_pick: impl Fn(&mut V, String, String, &mut Window, &mut Context<V>) + 'static,
    on_close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let needle = picker.query.read(cx).value().trim().to_lowercase();
    let terms: Vec<_> = needle.split_whitespace().collect();
    let on_pick = std::rc::Rc::new(on_pick);
    let on_close_rc = std::rc::Rc::new(on_close);
    let on_close_ans = on_close_rc.clone();
    let rows: Vec<AnyElement> = picker.assets.iter().enumerate()
        .filter(|(_, (id, name, rel, _))| {
            let hay = format!("{id} {name} {rel}").to_lowercase();
            terms.iter().all(|t| hay.contains(t))
        })
        .take(40)
        .map(|(i, (id, name, rel, kind))| {
            let pick_id = id.clone();
            let pick_rel = rel.clone();
            let cb = on_pick.clone();
            ListRow::new(("picker-row", i), name.clone())
                .subtitle(rel.clone())
                .leading(Icon::new(kind_icon(*kind)).size(icon::SM))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cb(this, pick_id.clone(), pick_rel.clone(), window, cx);
                }))
                .into_any_element()
        })
        .collect();
    let content = v_flex().w_full().gap(space::XS)
        .child(kit::text_input(&picker.query, cx))
        .child(div().h(px(240.)).child(ScrollArea::new("picker-list", v_flex().w_full().gap(space::XXS).children(rows))));
    let me = cx.weak_entity();
    Dialog::new("asset-picker", t!("Biblioteca"), t!("Fechar"))
        .content(content)
        .on_answer(move |_, window, cx| {
            let _ = me.update(cx, |this, cx| on_close_ans(this, window, cx));
        })
        .into_any_element()
}
