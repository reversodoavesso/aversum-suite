//! Ignera Muse: local/MCP AI generation, moodboards and human approval inbox.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::creative::{
    Header, active_project_dir, property_row, set_active_project_dir,
    workspace_shell_full,
};
use creative::{
    AppId, ApprovalQueue, ApprovalStatus, HandoffStore, Proposal, ProposalKind, StudioProject,
};
use kit::tokens::typography;
use creative::{brand::META_DIR, draft::DraftFile};
use std::path::{Path, PathBuf};
#[path = "skendor/project_io.rs"]
mod project_io;
#[path = "ignera/inbox.rs"]
mod inbox;
#[path = "ignera/provider.rs"]
mod provider;
use inbox::*;
use suite::prelude::*;
use gpui::{AnyElement, AppContext as _, InteractiveElement, StyledImage};

acts! {
    OpenProject { path: String },
    ListProposals,
    RenderPreview {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        max_size: Option<u32>,
    },
    GeneratePreview {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    Submit { id: String, agent_name: String, prompt: String, target_rel_path: String },
    SelectProposal { index: usize },
    Approve { id: String, note: String },
    Reject { id: String, note: String },
    HandoffApproved { id: String, to: String },
}

struct IgneraApp {
    project: Option<StudioProject>,
    queue: ApprovalQueue,
    file: Option<DraftFile>,
    busy: bool,
    closing: bool,
    versions: Option<Vec<String>>,
    problem: Option<String>,
    selected: Option<usize>,
    /// What a new proposal asks for, as it is typed.
    prompt: Entity<InputState>,
    /// Kind of the next proposal created from the left rail.
    new_kind: ProposalKind,
    /// Inline preview loaded off the UI thread for the selected proposal.
    preview: Option<(String, provider::ReviewPreview)>,
    preview_key: Option<String>,
    preview_loading: bool,
    target_app: Option<AppId>,
    focus: gpui::FocusHandle,
}

impl EventEmitter<Note> for IgneraApp {}

fn approval_badge(status: ApprovalStatus) -> Badge {
    match status {
        ApprovalStatus::Pending => Badge::new(t!("Aguardando"), Tone::Warning),
        ApprovalStatus::Approved => Badge::new(t!("Aprovada"), Tone::Success),
        ApprovalStatus::Rejected => Badge::new(t!("Rejeitada"), Tone::Danger),
    }
}

impl Part for IgneraApp {
    type Act = Act;
    const INFO: Info = Info::app("ignera", "Ignera Muse", IconName::Sparkles, Group::Apps, 1080., 720.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("list-proposals", "Lists all proposals in the approval queue with status, prompt and paths").private(),
            Command::read("render-preview", "Returns the staged preview image of a proposal as an in-memory PNG image").with(r#"{"index":0,"max_size":768}"#).private(),
            Command::change("generate-preview", "Generates a staged preview artifact for a proposal").with(r#"{"index":0}"#),
            Command::change("submit", "Queues a new AI proposal awaiting human approval").with(r#"{"id":"p-1","agent_name":"local","prompt":"harbor fog","target_rel_path":"raw/surfaces/fog.png"}"#),
            Command::read("select-proposal", "Selects a proposal by index").with(r#"{"index":0}"#),
            Command::change("approve", "Approves a pending proposal").with(r#"{"id":"p-1","note":"ok"}"#),
            Command::destructive("reject", "Rejects a pending proposal", m!("A proposta será marcada como rejeitada.")).with(r#"{"id":"p-1","note":"off-style"}"#),
            Command::change("handoff-approved", "Sends an approved proposal to its target app").with(r#"{"id":"p-1","to":"cromel"}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { project: None, file: None, busy: false, closing: false, problem: None,
            versions: None, queue: ApprovalQueue::default(), selected: None,
            prompt: text_field(t!("O que a proposta deve gerar"), window, cx),
            new_kind: ProposalKind::Concept,
            preview: None,
            preview_key: None,
            preview_loading: false,
            target_app: None, focus }
    }

    fn begin(&mut self, _: Vec<std::ffi::OsString>, window: &mut Window, cx: &mut Context<Self>) {
        self.open(None, window, cx);
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open(self.project.as_ref().map(|p| p.root.clone()), window, cx);
    }

    fn leave(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.closing = self.busy;
        !self.busy
    }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let Act::RenderPreview { index, id, max_size } = act else { return None };
        if self.busy { return None; }
        let proposal = if let Some(pid) = id.as_deref().filter(|s| !s.trim().is_empty()) {
            self.queue.proposals.iter().find(|p| p.id == pid)
        } else {
            index.or(self.selected).and_then(|i| self.queue.proposals.get(i))
        }.cloned();
        let root = self.preview_root();
        let limit = max_size.unwrap_or(768).clamp(64, 1920);
        Some(Box::new(move || {
            let prop = proposal.ok_or_else(|| Refusal::Failed("proposal not found".into()))?;
            provider::agent_preview(&root, &prop, limit).map_err(|e| Refusal::Failed(format!("{e:#}")))
        }))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if self.busy { return failed(t!("Salvando")); }
        if let Act::OpenProject { path } = act {
            self.open(Some(path.into()), window, cx);
            return done();
        }
        if let Act::ListProposals = act {
            let items: Vec<serde_json::Value> = self
                .queue
                .proposals
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    serde_json::json!({
                        "index": i,
                        "id": p.id,
                        "agent_name": p.agent_name,
                        "kind": p.kind,
                        "prompt": p.prompt,
                        "target_rel_path": p.target_rel_path,
                        "preview_path": p.preview_path,
                        "status": p.status,
                        "reviewer_note": p.reviewer_note,
                        "selected": self.selected == Some(i),
                    })
                })
                .collect();
            return Ok(serde_json::json!({
                "pending": self.queue.pending_count(),
                "selected": self.selected,
                "proposals": items,
            }));
        }
        if matches!(act, Act::RenderPreview { .. }) {
            // This command is only available through the host's background read path.
            return Err(Refusal::Failed("preview requires a background request".into()));
        }
        if let Act::GeneratePreview { index, id } = act {
            let idx = if let Some(pid) = id.as_deref().filter(|s| !s.trim().is_empty()) {
                self.queue.proposals.iter().position(|p| p.id == pid)
            } else {
                index.or(self.selected)
            };
            let Some(i) = idx.filter(|&i| i < self.queue.proposals.len()) else {
                return Err(Refusal::Failed("proposal not found".into()));
            };
            self.selected = Some(i);
            self.generate_preview(i, window, cx);
            return done();
        }
        let Some(file) = self.file.clone() else { return failed(t!("Abrir de novo")); };
        let mut next = self.queue.clone();
        let mut select = self.selected;
        match act {
            Act::OpenProject { .. } | Act::ListProposals | Act::RenderPreview { .. } | Act::GeneratePreview { .. } => unreachable!(),
            Act::Submit { id, agent_name, prompt, target_rel_path } => {
                if id.trim().is_empty() { return failed(t!("Erro")); }
                let kind = provider::kind_from_path(&target_rel_path, self.new_kind);
                next
                    .submit(Proposal {
                        id,
                        source_app: AppId::Ignera,
                        agent_name,
                        kind,
                        target_rel_path,
                        preview_path: None,
                        prompt,
                        status: ApprovalStatus::Pending,
                        reviewer_note: String::new(),
                        created_unix: 0,
                    })
                    .map_err(|e| Refusal::Failed(e.to_string()))?;
                select = Some(next.proposals.len() - 1);
            }
            Act::SelectProposal { index } => {
                if index < next.proposals.len() {
                    self.selected = Some(index);
                    self.refresh_preview(false, window, cx);
                }
                return done();
            }
            Act::Approve { id, note } => { next.decide(&id, true, note).map_err(|e| Refusal::Failed(e.to_string()))?; }
            Act::Reject { id, note } => { next.decide(&id, false, note).map_err(|e| Refusal::Failed(e.to_string()))?; }
            Act::HandoffApproved { id, to } => {
                let Some(project) = &self.project else {
                    return Err(Refusal::Failed(t!("Nenhum projeto aberto.").into()));
                };
                let Some(prop) = self.queue.proposals.iter().find(|p| p.id == id) else {
                    return Err(Refusal::Failed("proposal not found".into()));
                };
                if prop.status != ApprovalStatus::Approved {
                    return Err(Refusal::Failed(t!("Aprove a proposta antes de enviar.").into()));
                }
                let target = AppId::by_id(&to).ok_or_else(|| Refusal::Wrong("unknown target app".into()))?;
                let root = project.root.clone();
                let proposal = prop.clone();
                self.run(move || {
                    let (_, current) = open_queue(&root)?;
                    anyhow::ensure!(current.proposals.contains(&proposal), "{}", t!("A fila foi alterada."));
                    let payload = serde_json::to_string(&proposal)?;
                    HandoffStore::open(&root).dispatch(AppId::Ignera, target, None, "import_approved", payload)?;
                    Ok(())
                }, |_, _| {}, window, cx);
                return done();
            }
        }
        self.commit(file, next, select, None, window, cx);
        done()
    }
}

impl Render for IgneraApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.queue.pending_count();
        let header = Header::new(AppId::Ignera)
            .document(t!("Propostas"))
            .project(self.project.as_ref().map(|p| p.manifest.name.clone()))
            .pending(pending)
            .render(cx);

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(Button::new("ig-open", t!("Abrir projeto")).disabled(self.busy)
                .on_click(cx.listener(|_, _, window, cx| project_io::pick(window, cx, |path| Act::OpenProject { path }))))
            .child(Button::new("ig-reload", t!("Atualizar")).disabled(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))))
            .child(section_label(t!("Propostas"), cx))
            .child(kit::text_input(&self.prompt, cx))
            .child(Button::new("ig-kind", format!("{}: {}", t!("Tipo"), provider::kind_label(self.new_kind))).compact()
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.new_kind = provider::next_kind(this.new_kind);
                    cx.notify();
                })))
            .child(Button::new("ig-new", t!("Nova proposta")).disabled(self.busy || self.file.is_none()).icon(IconName::Plus).on_click(cx.listener(|this, _, window, cx| {
                let prompt = this.prompt.read(cx).value().trim().to_owned();
                if prompt.is_empty() {
                    return cx.emit(Note::Refused(Refusal::Failed(t!("Escreva o que a proposta deve gerar.").into())));
                }
                let id = (1..).map(|n| format!("p-{n}")).find(|id| this.queue.proposals.iter().all(|p| p.id != *id)).unwrap_or_default();
                let ext = provider::extension_for(this.new_kind);
                let target_rel_path = format!("{}/staging/{id}.{ext}", creative::brand::META_DIR);
                this.send(Act::Submit { id, agent_name: "local".into(), prompt, target_rel_path }, window, cx);

            })))
            .children(self.queue.proposals.iter().enumerate().map(|(i, pr)| {
                h_flex()
                    .gap(space::XS)
                    .justify_between()
                    .child(div().flex_1().min_w_0().child(
                        ListRow::new(("pr", i), pr.id.clone())
                            .subtitle(pr.prompt.clone())
                            .selected(self.selected == Some(i))
                            .on_click(press(cx, Act::SelectProposal { index: i })),
                    ))
                    .child(approval_badge(pr.status))
            }))
            .into_any_element();

        let selected = self.selected.and_then(|i| self.queue.proposals.get(i)).cloned();
        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::MD)
            .when_none(&selected, |d| {
                d.child(kit::empty_state(IconName::Sparkles, "Ignera Muse", t!("IA generativa, moodboards e aprovações"), cx))
            })
            .when_some(selected.clone(), |d, pr| {
                let (id_ok, id_no) = (pr.id.clone(), pr.id.clone());
                let sel_index = self.selected.unwrap_or(0);
                d.child(
                    v_flex()
                        .p(space::MD)
                        .gap(space::SM)
                        .rounded(px(8.))
                        .border_1()
                        .border_color(kit::Palette::get(cx).border)
                        .child(h_flex().justify_between().child(typography::BODY.apply(div()).child(pr.id.clone())).child(approval_badge(pr.status)))
                        .child(property_row("ig-ag", t!("Agente"), pr.agent_name.clone(), cx))
                        .child(property_row("ig-tg", t!("Destino"), pr.target_rel_path.clone(), cx))
                        .child(typography::BODY.apply(div()).child(pr.prompt.clone()))
                        .child(self.render_preview(&pr, cx))
                        .child(
                            h_flex()
                                .gap(space::SM)
                                .child(Button::new("ig-generate", t!("Gerar prévia")).disabled(self.busy || self.file.is_none()).icon(IconName::Sparkles).on_click(cx.listener(move |this, _, window, cx| {
                                    this.generate_preview(sel_index, window, cx);
                                })))
                                .child(Button::new("ig-approve", t!("Aprovar")).by_hand().kind(ButtonKind::Primary).icon(IconName::Check).on_click(press(cx, Act::Approve { id: id_ok, note: t!("Aprovada").to_owned() })))
                                .child(Button::new("ig-reject", t!("Rejeitar")).by_hand().kind(ButtonKind::Danger).icon(IconName::X).on_click(press(cx, Act::Reject { id: id_no, note: t!("Rejeitada").to_owned() }))),
                        ),
                )
            })
            .into_any_element();

        let count = pending;
        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Fila"), cx))
            .child(self.queue_controls(cx))
            .child(property_row("ig-pend", t!("Pendentes"), tf!("{count} pendentes"), cx))
            .when_some(selected, |d, pr| {
                let is_approved = pr.status == ApprovalStatus::Approved;
                let default_target = match pr.kind.asset_kind().default_owner() {
                    AppId::Ignera => AppId::Cromel,
                    other => other,
                };
                let target = self.target_app.filter(|a| *a != AppId::Ignera).unwrap_or(default_target);
                let target_id = target.id().to_owned();
                let send_label = format!("→ {}", target.short_name());
                let targets = [AppId::Skendor, AppId::Cromel, AppId::Glifora, AppId::Ondel, AppId::Kadrel, AppId::Plandra, AppId::Tablen];
                d.child(self.export_controls(pr.clone(), cx))
                    .child(property_row("ig-note", t!("Nota"), pr.reviewer_note.clone(), cx))
                    .child(Button::new("ig-target", format!("{}: {}", t!("Destino"), target.short_name())).compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let idx = targets.iter().position(|a| *a == target).unwrap_or(0);
                            this.target_app = Some(targets[(idx + 1) % targets.len()]);
                            cx.notify();
                        })))
                    .child(Button::new("ig-send", send_label).disabled(!is_approved).on_click(press(cx, Act::HandoffApproved { id: pr.id, to: target_id })))
            })
            .into_any_element();

        let status = format!("{} {} · {}", self.queue.proposals.len(), t!("Propostas"), tf!("{count} pendentes"));
        let status = if self.busy { t!("Salvando").to_owned() } else { self.problem.clone().unwrap_or(status) };
        let shell = workspace_shell_full(AppId::Ignera, header, left, canvas, right, status, cx);
        div().id("ignera-root").size_full().track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let m = event.keystroke.modifiers;
                if !m.control || m.alt || m.shift || m.platform { return; }
                match event.keystroke.key.as_str() {
                    "o" => project_io::pick(window, cx, |path| Act::OpenProject { path }),
                    "s" if this.file.is_some() => {
                        let queue = this.queue.clone();
                        project_io::export(window, cx, this.project.as_ref().map(|p| p.root.clone()), "approvals.json", move |f| Ok(serde_json::to_writer_pretty(f, &queue)?));
                    }
                    "e" if this.project.is_some() => {
                        if let Some(project) = &this.project {
                            let root = project.root.clone();
                            let project_id = project.manifest.id.clone();
                            let queue = this.queue.clone();
                            project_io::export(window, cx, Some(root.clone()), "results-manifest.json", move |f| {
                                let manifest = build_results_manifest(&root, &project_id, &queue)?;
                                Ok(serde_json::to_writer_pretty(f, &manifest)?)
                            });
                        }
                    }
                    "w" => if this.leave(window, cx) { suite::close::<Self>(window); },
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(shell)
    }
}

fn main() {
    suite::run::<IgneraApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<IgneraApp>().check)().unwrap();
    }
}
