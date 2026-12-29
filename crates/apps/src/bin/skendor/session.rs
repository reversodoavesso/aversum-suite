use super::*;
use apps::creative::DocumentInfo;
use creative::{library::resolve, sha2_bytes};

fn validate(scene: &SceneDoc) -> anyhow::Result<()> {
    let mut ids = std::collections::HashSet::new();
    for node in &scene.nodes {
        anyhow::ensure!(!node.id.trim().is_empty() && ids.insert(&node.id), "invalid scene node ID: {}", node.id);
        anyhow::ensure!(node.position.iter().chain(&node.rotation_deg).chain(&node.scale).all(|v| v.is_finite()), "invalid transform: {}", node.id);
    }
    Ok(())
}

fn decode(data: &[u8]) -> anyhow::Result<SceneDoc> {
    let scene = serde_json::from_slice(data)?;
    validate(&scene)?;
    Ok(scene)
}

fn encode(scene: &SceneDoc) -> anyhow::Result<Vec<u8>> {
    validate(scene)?;
    Ok(serde_json::to_vec_pretty(scene)?)
}

fn main_scene(project: &StudioProject) -> anyhow::Result<(SceneDoc, Option<String>, Option<DocumentInfo>)> {
    let path = resolve(&project.root, MAIN_SCENE)?;
    match std::fs::read(&path) {
        Ok(bytes) => Ok((decode(&bytes)?, Some(sha2_bytes(&bytes)), DocumentInfo::read(&bytes, AppId::Skendor)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !project.manifest.assets.iter().any(|a| a.source_rel == MAIN_SCENE) =>
            Ok((SceneDoc::default(), None, None)),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn save_scene(project: &mut StudioProject, path: &Path, scene: &SceneDoc, expected: Option<String>, info: Option<DocumentInfo>) -> anyhow::Result<(String,DocumentInfo)> {
    let rel = path.strip_prefix(&project.root)?.to_string_lossy().replace('\\', "/");
    let target = resolve(&project.root, &rel)?;
    anyhow::ensure!(rel.starts_with("raw/") && rel.to_ascii_lowercase().ends_with(".scene.json"), "{}", t!("O documento não foi salvo"));
    let mut info = match info { Some(info) => info, None => DocumentInfo::new(AppId::Skendor)? };
    info.touch(Some(project.manifest.id.clone()));
    let bytes = info.attach(encode(scene)?)?;
    apps::creative::write_bytes(&target, &bytes, expected)?;
    if rel == MAIN_SCENE && !project.manifest.assets.iter().any(|a| a.source_rel == rel || a.id == "main-scene") {
        project.register_asset("main-scene", &scene.name, AssetKind::Scene, MAIN_SCENE, vec![])?;
    }
    Ok((sha2_bytes(&bytes),info))
}

fn import_model_bytes(bytes: &[u8], glb: bool) -> anyhow::Result<SceneDoc> {
    let mut temp = tempfile::Builder::new().suffix(if glb { ".glb" } else { ".gltf" }).tempfile()?;
    std::io::Write::write_all(&mut temp, bytes)?;
    std::io::Write::flush(&mut temp)?;
    let meta = creative::library::model_metadata(temp.path())?;
    let meshes = meta["meshes"].as_u64().unwrap_or(0) as usize;
    let nodes = meta["nodes"].as_u64().unwrap_or(0) as usize;
    let count = nodes.max(meshes).max(1).min(512);
    let mut doc = SceneDoc { name: "Modelo 3D".into(), timecycle: "day".into(), camera: Default::default(), nodes: Vec::with_capacity(count) };
    for i in 0..count {
        doc.nodes.push(SceneNode {
            id: format!("node-{}", i + 1),
            name: format!("Mesh_{}", i + 1),
            position: [0.0; 3],
            rotation_deg: [0.0; 3],
            scale: [1.0; 3],
            asset_id: None,
        });
    }
    Ok(doc)
}

impl DocApp for SkendorApp {
    type Doc = SceneDoc;
    const APP: AppId = AppId::Skendor;
    const FORMATS: &'static [Format<SceneDoc>] = &[
        Format::new(m!("Cena"), "scene.json", encode, decode),
        Format::new(m!("Prefab"), "prefab.json", encode, decode),
        Format::new(m!("Cena"), "json", encode, decode),
        Format::import(m!("Modelo 3D"), "gltf", |b| import_model_bytes(b, false)),
        Format::import(m!("Modelo 3D"), "glb", |b| import_model_bytes(b, true)),
        Format::export(m!("Exportar cena"), "compiled.json", |doc| {
            validate(doc)?;
            Ok(serde_json::to_vec_pretty(&compile_scene(doc, None))?)
        }),
    ];
    fn validate(doc: &SceneDoc) -> anyhow::Result<()> { validate(doc) }
    fn dependencies(doc: &SceneDoc) -> Vec<String> {
        let mut out: Vec<String> = doc.nodes.iter().filter_map(|n| n.asset_id.clone()).collect();
        out.sort();
        out.dedup();
        out
    }
    fn doc_open_history(&mut self, cx: &mut Context<Self>) { self.open_history_view(cx); }
    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.recover_latest_draft(window, cx); }
    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.checkpoint_now(window, cx); }
    fn reference(doc: &mut SceneDoc, id: &str, path: &Path) -> anyhow::Result<()> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name.ends_with(".plan.json") {
            let _: creative::FloorplanDoc = serde_json::from_slice(&std::fs::read(path)?)?;
        }
        let key = format!("instance-{id}");
        if !doc.nodes.iter().any(|n| n.id == key) {
            doc.nodes.push(SceneNode { id: key, name, position: [0.;3], rotation_deg: [0.;3],
                scale: [1.;3], asset_id: Some(id.to_owned()) });
        }
        Ok(())
    }
    fn doc_files(&mut self) -> &mut DocFiles<SceneDoc> { &mut self.files }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_view();
        self.checkpoint(window, cx);
    }
}

impl DraftApp for SkendorApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<SceneDoc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<SceneDoc>) {
        self.project = project;
        self.files.replace(doc.unwrap_or_default(), None);
        self.files.set_revision(None);
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        self.selected_node = None;
        self.last_build = None;
    }
}

impl SkendorApp {
    pub(super) fn run<T: Send + 'static>(&mut self, work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        self.busy = true;
        let task = cx.background_spawn(async move { work() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(value) => {
                        this.problem = None;
                        apply(this, value, window, cx);
                    }
                    Err(error) => {
                        this.problem = Some(format!("{error:#}"));
                        cx.emit(Note::Refused(Refusal::Failed(format!("{error:#}"))));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_project(&mut self, path: Option<PathBuf>, create: Option<String>, args: Option<Vec<OsString>>, window: &mut Window, cx: &mut Context<Self>) {
        let attach = create.is_some() && self.project.is_none() && self.files.dirty();
        self.run(move || {
            let explicit = path.is_some();
            let project = match (path.or_else(active_project_dir), create) {
                (Some(root), Some(name)) => {
                    anyhow::ensure!(!resolve(&root, MAIN_SCENE)?.try_exists()?, "{}", t!("Já existe um arquivo com esse nome."));
                    Some(StudioProject::init(root, name)?)
                }
                (Some(root), None) => Some(StudioProject::open(root)?),
                _ => None,
            };
            let (scene, hash, info) = project.as_ref().map(main_scene).transpose()?.unwrap_or_default();
            let (file, draft) = DraftFile::open::<SceneDoc>(&kit::files::data_dir(), project.as_ref().map(|p| p.root.as_path()), AppId::Skendor)?;
            if let Some(doc) = &draft { validate(doc)?; }
            if explicit && let Some(p) = &project { set_active_project_dir(&p.root); }
            Ok((project, scene, hash, info, file, draft))
        }, move |this, (project, scene, hash, info, file, draft), window, cx| {
            let path = project.as_ref().map(|p| p.root.join(MAIN_SCENE));
            let previous = attach.then(|| this.files.committed().clone());
            this.restored(project, Some(scene));
            if let Some(path) = path { this.files.set_path(path); }
            this.files.set_revision(hash);
            this.files.set_info(info);
            let stamp = this.files.stamp();
            if let Some(doc) = previous.or(draft) && &doc != this.files.committed() {
                // Never bind an unverified draft to a scene that changed outside this session.
                if !attach && this.files.revision().is_some() {
                    this.files.replace_unsaved(doc, None);
                    this.files.set_revision(None);
                    this.files.set_info(None);
                } else {
                    this.files.history_mut().push("recover-scene", Actor::Human, doc);
                }
            }
            this.recovery.attach(file, if attach { stamp } else { this.files.stamp() }, args);
            if attach { this.checkpoint(window, cx); }
        }, window, cx);
    }

    pub(super) fn project_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex().gap(space::XS)
            .child(Button::new("sk-open", t!("Abrir projeto")).on_click(cx.listener(|_, _, window, cx| {
                project_io::pick(window, cx, |path| Act::OpenProject { path });
            })))
            .child(Button::new("sk-new", t!("Novo projeto")).on_click(cx.listener(|_, _, window, cx| {
                project_io::pick(window, cx, |path| {
                    let name = Path::new(&path).file_name().unwrap_or_default().to_string_lossy().into_owned();
                    Act::InitProject { path, name }
                });
            })))
            .child(Button::new("sk-export", t!("Exportar cena")).disabled(!self.recovery.ready())
                .on_click(cx.listener(|this, _, window, cx| {
                    let scene = this.files.committed().clone();
                    let project = this.project.clone();
                    project_io::export(window, cx, project.as_ref().map(|p| p.root.clone()), "scene.compiled.json", move |file| {
                        validate(&scene)?;
                        Ok(serde_json::to_writer_pretty(file, &compile_scene(&scene, project.as_ref()))?)
                    });
                }))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_scene_round_trip_ignores_missing_unregistered_only() {
        let root = tempfile::tempdir().unwrap();
        let mut project = StudioProject::init(root.path(), "studio").unwrap();
        let (mut doc, hash, info) = main_scene(&project).unwrap();
        assert!(hash.is_none());
        doc.timecycle = "fog".into();
        let path = root.path().join(MAIN_SCENE);
        let (saved,info) = save_scene(&mut project, &path, &doc, hash, info).unwrap();
        project.save().unwrap();
        let project = StudioProject::open(root.path()).unwrap();
        let (reopened,hash,stored) = main_scene(&project).unwrap();
        assert_eq!((reopened,hash), (doc.clone(), Some(saved)));
        assert_eq!(stored.unwrap().id,info.id);
        assert_eq!(compile_scene(&doc, Some(&project))["config"]["timecycle"], "fog");
        std::fs::write(&path, b"{").unwrap();
        assert!(main_scene(&project).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        std::fs::remove_file(path).unwrap();
        assert!(main_scene(&project).is_err());
    }
}
