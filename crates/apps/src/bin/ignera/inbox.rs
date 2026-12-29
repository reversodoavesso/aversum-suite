use super::*;

// Require proposals on disk instead of accepting unrelated JSON objects as empty queues.
#[derive(serde::Deserialize)]
struct Inbox {
    proposals: Vec<Proposal>,
}

impl Inbox {
    fn validate(self) -> anyhow::Result<ApprovalQueue> {
        let mut ids = std::collections::HashSet::new();
        for proposal in &self.proposals {
            anyhow::ensure!(!proposal.id.trim().is_empty() && ids.insert(&proposal.id), "invalid proposal ID: {}", proposal.id);
        }
        Ok(ApprovalQueue { proposals: self.proposals })
    }
}

pub(super) fn open_queue(root: &Path) -> anyhow::Result<(DraftFile, ApprovalQueue)> {
    let (file, queue) = DraftFile::open_at::<Inbox>(root.join(META_DIR).join("approvals.json"))?;
    Ok((file, queue.map(Inbox::validate).transpose()?.unwrap_or_default()))
}

fn approved_result(root: &Path, proposal: &Proposal) -> anyhow::Result<std::fs::File> {
    anyhow::ensure!(proposal.status == ApprovalStatus::Approved, "{}", t!("Aprove a proposta antes de enviar."));
    let rel = Path::new(&proposal.target_rel_path);
    anyhow::ensure!(rel.components().all(|c| matches!(c, std::path::Component::Normal(_))), "{}", t!("Resultado ausente ou fora do projeto."));
    let root = root.canonicalize()?;
    let file = root.join(rel).canonicalize()?;
    anyhow::ensure!(file.starts_with(&root) && file.is_file(), "{}", t!("Resultado ausente ou fora do projeto."));
    Ok(std::fs::File::open(file)?)
}

impl IgneraApp {
    pub(super) fn run<T: Send + 'static>(&mut self, work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        apply: impl FnOnce(&mut Self, T) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        self.busy = true;
        self.versions = None;
        let task = cx.background_spawn(async move { work() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(value) => {
                        apply(this, value);
                        this.problem = None;
                        if this.closing { suite::close::<Self>(window); }
                    }
                    Err(error) => {
                        this.closing = false;
                        this.problem = Some(format!("{error:#}"));
                        cx.emit(Note::Refused(Refusal::Failed(format!("{error:#}"))));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open(&mut self, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.run(move || {
            let explicit = path.is_some();
            let project = path.or_else(active_project_dir).map(StudioProject::open).transpose()?;
            let root = project.as_ref().map(|p| p.root.clone()).unwrap_or_else(kit::files::data_dir);
            let (file, queue) = open_queue(&root)?;
            if explicit { set_active_project_dir(&root); }
            Ok((project, file, queue))
        }, |this, (project, file, queue)| {
            this.project = project;
            this.file = Some(file);
            this.queue = queue;
            this.selected = None;
            this.preview = None;
            this.preview_key = None;
            this.preview_loading = false;
        }, window, cx);
    }

    pub(super) fn preview_root(&self) -> PathBuf {
        self.project.as_ref().map(|p| p.root.clone()).unwrap_or_else(kit::files::data_dir)
    }

    pub(super) fn preview_key_for(proposal: &Proposal) -> String {
        format!(
            "{}|{}|{}",
            proposal.id,
            proposal.preview_path.as_deref().unwrap_or(""),
            proposal.target_rel_path
        )
    }

    /// Loads the inline review preview for the currently selected proposal off the UI thread.
    pub(super) fn refresh_preview(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(proposal) = self.selected.and_then(|i| self.queue.proposals.get(i)).cloned() else {
            self.preview = None;
            self.preview_key = None;
            self.preview_loading = false;
            return;
        };
        let key = Self::preview_key_for(&proposal);
        if !force && (self.preview_key.as_deref() == Some(key.as_str()) || self.preview_loading) {
            return;
        }
        self.preview_key = Some(key.clone());
        self.preview_loading = true;
        let root = self.preview_root();
        let task = cx.background_spawn(async move { provider::load_preview(&root, &proposal) });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = task.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.preview_loading = false;
                if this.preview_key.as_deref() == Some(key.as_str()) {
                    this.preview = Some((key, loaded));
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Generates a staged artifact off the UI thread, records `preview_path` atomically, and refreshes preview.
    pub(super) fn generate_preview(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut file) = self.file.clone() else { return };
        let Some(proposal) = self.queue.proposals.get(index).cloned() else { return };
        let root = self.preview_root();
        let mut next = self.queue.clone();
        self.run(
            move || {
                provider::generate_staged_artifact(&root, &proposal)?;
                if let Some(target) = next.proposals.iter_mut().find(|p| p.id == proposal.id) {
                    target.preview_path = Some(target.target_rel_path.clone());
                }
                file.write_from(&next, AppId::Ignera.id())?;
                let loaded = next
                    .proposals
                    .get(index)
                    .map(|p| (Self::preview_key_for(p), provider::load_preview(&root, p)));
                Ok((file, next, loaded))
            },
            move |this, (file, queue, loaded)| {
                this.file = Some(file);
                this.queue = queue;
                this.selected = Some(index);
                if let Some((key, prev)) = loaded {
                    this.preview_key = Some(key.clone());
                    this.preview = Some((key, prev));
                    this.preview_loading = false;
                }
            },
            window,
            cx,
        );
    }

    pub(super) fn render_preview(&self, pr: &Proposal, cx: &mut Context<Self>) -> AnyElement {
        let key = Self::preview_key_for(pr);
        let p = kit::Palette::get(cx);
        let body = if self.preview_loading && self.preview_key.as_deref() == Some(key.as_str()) {
            typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Salvando")).into_any_element()
        } else if let Some((_, preview)) = self.preview.as_ref().filter(|(k, _)| k == &key) {
            match preview {
                provider::ReviewPreview::Image(img) => gpui::img(img.clone())
                    .w_full()
                    .h(px(220.))
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element(),
                provider::ReviewPreview::Wave { peaks, sample_rate, duration_secs } => v_flex()
                    .w_full()
                    .gap(space::XS)
                    .child(
                        div()
                            .w_full()
                            .h(px(72.))
                            .child(kit::Waveform::new(
                                gpui::SharedString::from(format!("ig-wave-{}", pr.id)),
                                pr.id.clone(),
                                std::rc::Rc::<[f32]>::from(peaks.as_ref()),
                            )),
                    )
                    .child(
                        typography::CAPTION
                            .apply(div())
                            .text_color(p.text_muted)
                            .child(format!("{sample_rate} Hz · {duration_secs:.2} s")),
                    )
                    .into_any_element(),
                provider::ReviewPreview::Text(snippet) => div()
                    .w_full()
                    .max_h(px(220.))
                    .overflow_hidden()
                    .p(space::SM)
                    .rounded(px(6.))
                    .bg(p.card)
                    .child(typography::CAPTION.apply(div()).child(snippet.clone()))
                    .into_any_element(),
                provider::ReviewPreview::Missing => typography::CAPTION
                    .apply(div())
                    .text_color(p.text_muted)
                    .child(t!("Sem prévia"))
                    .into_any_element(),
                provider::ReviewPreview::Error(err) => typography::CAPTION
                    .apply(div())
                    .text_color(p.text_muted)
                    .child(err.clone())
                    .into_any_element(),
            }
        } else {
            typography::CAPTION
                .apply(div())
                .text_color(p.text_muted)
                .child(t!("Sem prévia"))
                .into_any_element()
        };

        v_flex()
            .w_full()
            .gap(space::XS)
            .p(space::SM)
            .rounded(px(6.))
            .border_1()
            .border_color(p.border)
            .child(section_label(t!("Prévia"), cx))
            .child(body)
            .into_any_element()
    }

    // Visible state changes only after durable publication succeeds.
    pub(super) fn commit(&mut self, mut file: DraftFile, next: ApprovalQueue, select: Option<usize>, restore: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.run(move || {
            let next = match restore {
                Some(i) => file.previous::<Inbox>(i)?.validate()?,
                None => next,
            };
            file.write_from(&next,AppId::Ignera.id())?;
            Ok((file, next))
        }, move |this, (file, queue)| {
            this.file = Some(file);
            this.queue = queue;
            this.selected = select;
            this.preview_key = None;
        }, window, cx);
    }

    pub(super) fn queue_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex().gap(space::XS)
            .child(Button::new("ig-history", t!("Histórico")).disabled(self.busy || self.file.is_none()).on_click(cx.listener(|this, _, window, cx| {
                if this.versions.take().is_some() { cx.notify(); return; }
                let Some(file) = this.file.clone() else { return };
                this.run(move || apps::creative::recovery::revision_labels(&file), |this, n| this.versions = Some(n), window, cx);
            })))
            .when_some(self.versions.as_ref(), |d, labels| d.child(t!("Restaurar versão anterior"))
                .child(h_flex().flex_wrap().gap(space::XS).child(labels.len().to_string())
                .children(labels.iter().enumerate().map(|(i,label)| Button::new(("ig-revision", i), label.clone()).compact().by_hand()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(file) = this.file.clone() {
                            this.commit(file, ApprovalQueue::default(), None, Some(i), window, cx);
                        }
                    }))))))
            .child(Button::new("ig-import", t!("Importar")).disabled(self.busy || self.file.is_none()).on_click(cx.listener(|this, _, window, cx| {
                let Some(file) = this.file.clone() else { return };
                let mut next = this.queue.clone();
                let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true, directories: false, multiple: false, prompt: Some(t!("Importar").into()),
                });
                cx.spawn_in(window, async move |this, cx| {
                    let Some(path) = chosen(&this, asked, cx).await.and_then(|v| v.into_iter().next()) else { return };
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.run(move || {
                            let bytes = std::fs::read(&path)?;
                            let proposal: Proposal = serde_json::from_slice(&bytes)?;
                            anyhow::ensure!(!proposal.id.trim().is_empty(), "{}", t!("Formato inválido."));
                            let mut f = file;
                            next.submit(proposal)?;
                            f.write_from(&next, AppId::Ignera.id())?;
                            Ok((f, next))
                        }, |this, (f, queue)| {
                            this.selected = Some(queue.proposals.len().saturating_sub(1));
                            this.file = Some(f);
                            this.queue = queue;
                        }, window, cx);
                    });
                }).detach();
            })))
            .child(Button::new("ig-manifest", t!("Exportar")).disabled(self.busy || self.project.is_none()).on_click(cx.listener(|this, _, window, cx| {
                let Some(project) = &this.project else { return };
                let root = project.root.clone();
                let project_id = project.manifest.id.clone();
                let queue = this.queue.clone();
                project_io::export(window, cx, Some(root.clone()), "results-manifest.json", move |f| {
                    let manifest = build_results_manifest(&root, &project_id, &queue)?;
                    Ok(serde_json::to_writer_pretty(f, &manifest)?)
                });
            })))
            .child(Button::new("ig-reveal", t!("Mostrar na pasta")).disabled(self.file.is_none()).on_click(cx.listener(|this, _, _, cx| {
                let Some(file) = this.file.clone() else { return };
                let path = file.path().to_owned();
                cx.background_spawn(async move { apps::reveal(&path) }).detach();
            })))
            .child(Button::new("ig-queue-export", t!("Salvar como")).disabled(self.file.is_none()).on_click(cx.listener(|this, _, window, cx| {
                let queue = this.queue.clone();
                project_io::export(window, cx, this.project.as_ref().map(|p| p.root.clone()), "approvals.json", move |f| Ok(serde_json::to_writer_pretty(f, &queue)?));
            }))).into_any_element()
    }

    pub(super) fn export_controls(&self, approved: Proposal, cx: &mut Context<Self>) -> AnyElement {
        let proposal = approved.clone();
        v_flex().gap(space::XS)
            .child(Button::new("ig-export", t!("Exportar proposta")).on_click(cx.listener(move |this, _, window, cx| {
                let proposal = proposal.clone();
                project_io::export(window, cx, this.project.as_ref().map(|p| p.root.clone()), "proposal.json", move |f| Ok(serde_json::to_writer_pretty(f, &proposal)?));
            })))
            .child(Button::new("ig-result", t!("Exportar resultado")).disabled(approved.status != ApprovalStatus::Approved || self.project.is_none()).on_click(cx.listener(move |this, _, window, cx| {
                let Some(project) = &this.project else { return };
                let root = project.root.clone();
                let proposal = approved.clone();
                let name = Path::new(&approved.target_rel_path).file_name().and_then(|s| s.to_str()).unwrap_or("result");
                project_io::export(window, cx, Some(root.clone()), name, move |f| {
                    anyhow::ensure!(open_queue(&root)?.1.proposals.contains(&proposal), "{}", t!("A fila foi alterada."));
                    std::io::copy(&mut approved_result(&root, &proposal)?, f)?;
                    Ok(())
                });
            }))).into_any_element()
    }
}

pub(super) fn build_results_manifest(root: &Path, project_id: &str, queue: &ApprovalQueue) -> anyhow::Result<serde_json::Value> {
    let mut results = Vec::new();
    for p in queue.proposals.iter().filter(|p| p.status == ApprovalStatus::Approved) {
        if let Ok(mut file) = approved_result(root, p) {
            let meta = file.metadata()?;
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut file, &mut bytes)?;
            results.push(serde_json::json!({
                "id": p.id,
                "kind": p.kind,
                "target_rel_path": p.target_rel_path,
                "agent_name": p.agent_name,
                "prompt": p.prompt,
                "reviewer_note": p.reviewer_note,
                "created_unix": p.created_unix,
                "size": meta.len(),
                "sha256": creative::sha2_bytes(&bytes),
            }));
        }
    }
    anyhow::ensure!(!results.is_empty(), "{}", t!("Resultado ausente ou fora do projeto."));
    Ok(serde_json::json!({
        "schema": "aversum.results.v1",
        "project_id": project_id,
        "results": results,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decisions_survive_restart_and_competing_windows_cannot_revert_them() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (mut file, mut queue) = open_queue(root).unwrap();
        queue.submit(Proposal { id: "p".into(), source_app: AppId::Ignera, agent_name: "local".into(), kind: ProposalKind::Concept,
            target_rel_path: "asset".into(), preview_path: None, prompt: "prompt".into(), status: ApprovalStatus::Pending,
            reviewer_note: String::new(), created_unix: 0 }).unwrap();
        file.write(&queue).unwrap();
        let (mut stale, previous) = open_queue(root).unwrap();
        std::fs::write(root.join("asset"), b"content").unwrap();
        assert!(approved_result(root, &queue.proposals[0]).is_err());
        queue.decide("p", true, "reviewed").unwrap();
        file.write(&queue).unwrap();
        assert!(stale.write(&previous).is_err());
        let (mut file, mut reopened) = open_queue(root).unwrap();
        assert_eq!(reopened.proposals, queue.proposals);
        assert_eq!(approved_result(root, &reopened.proposals[0]).unwrap().metadata().unwrap().len(), 7);
        reopened.proposals[0].target_rel_path = "../asset".into();
        assert!(approved_result(root, &reopened.proposals[0]).is_err());
        let restored = file.previous::<Inbox>(0).unwrap().validate().unwrap();
        file.write(&restored).unwrap();
        assert_eq!(open_queue(root).unwrap().1.pending_count(), 1);
        assert_eq!(file.previous::<Inbox>(0).unwrap().proposals, queue.proposals);
        let path = root.join(META_DIR).join("approvals.json");
        std::fs::write(&path, b"{}").unwrap();
        assert!(open_queue(root).is_err());
        assert!(file.write(&queue).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{}");
    }

    #[test]
    fn results_manifest_includes_approved_existing_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut queue = ApprovalQueue::default();
        assert!(build_results_manifest(root, "demo", &queue).is_err());
        queue.submit(Proposal {
            id: "p-1".into(), source_app: AppId::Ignera, agent_name: "local".into(),
            kind: ProposalKind::Texture, target_rel_path: "out.png".into(), preview_path: None,
            prompt: "brick".into(), status: ApprovalStatus::Pending, reviewer_note: String::new(),
            created_unix: 10,
        }).unwrap();
        queue.decide("p-1", true, "ok").unwrap();
        assert!(build_results_manifest(root, "demo", &queue).is_err());
        std::fs::write(root.join("out.png"), b"png-bytes").unwrap();
        let manifest = build_results_manifest(root, "demo", &queue).unwrap();
        assert_eq!(manifest["schema"], "aversum.results.v1");
        assert_eq!(manifest["project_id"], "demo");
        let item = &manifest["results"][0];
        assert_eq!(item["size"], 9);
        assert_eq!(item["sha256"], creative::sha2_bytes(b"png-bytes"));
    }
}
