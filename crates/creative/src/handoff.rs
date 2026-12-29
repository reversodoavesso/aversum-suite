//! Cross-app handoff tickets and human-gated AI approval queue.
//!
//! Stored under `<project>/.aversum/handoff/` and `<project>/.aversum/approvals.json`
//! so satellite apps and MCP agents can coordinate without keeping every app open.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    brand::{AppId, META_DIR},
    project::{AssetKind, now_unix},
};

/// Lifecycle state of a cross-app handoff ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffStatus {
    Pending,
    Claimed,
    Completed,
    Failed,
    Cancelled,
}

/// Request from one creative app to another (e.g. `Skendor` -> `Cromel` edit material).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffTicket {
    pub id: String,
    pub from: AppId,
    pub to: AppId,
    pub asset_id: Option<String>,
    pub action: String,
    pub payload_json: String,
    pub status: HandoffStatus,
    pub created_unix: u64,
}

/// Disk-backed directory store for [`HandoffTicket`] entries.
#[derive(Clone, Debug)]
pub struct HandoffStore {
    root: PathBuf,
    dir: PathBuf,
}

impl HandoffStore {
    pub fn open(project_root: &Path) -> Self {
        Self { root: project_root.to_owned(), dir: project_root.join(META_DIR).join("handoff") }
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
            bail!("invalid handoff id");
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    /// Each dispatch is independent, even for the same proposal and destination.
    pub fn dispatch(
        &self,
        from: AppId,
        to: AppId,
        asset_id: Option<String>,
        action: impl Into<String>,
        payload_json: impl Into<String>,
    ) -> Result<HandoffTicket> {
        self.publish(None, from, to, asset_id, action.into(), payload_json.into())
    }

    /// Explicit ids are for callers that need duplicate requests to fail.
    pub fn create(
        &self,
        id: impl Into<String>,
        from: AppId,
        to: AppId,
        asset_id: Option<String>,
        action: impl Into<String>,
        payload_json: impl Into<String>,
    ) -> Result<HandoffTicket> {
        self.publish(Some(id.into()), from, to, asset_id, action.into(), payload_json.into())
    }

    fn publish(
        &self, id: Option<String>, from: AppId, to: AppId, asset_id: Option<String>,
        action: String, payload_json: String,
    ) -> Result<HandoffTicket> {
        if action.trim().is_empty() {
            bail!("empty handoff action");
        }
        serde_json::from_str::<serde::de::IgnoredAny>(&payload_json).context("invalid handoff payload")?;
        fs::create_dir_all(&self.dir)?;
        // Readers only see .json files. Publish the complete file without replacing another sender's work.
        let mut file = tempfile::Builder::new().prefix("ticket-").rand_bytes(20).tempfile_in(&self.dir)?;
        let id = match id {
            Some(id) => id,
            None => format!("{}-{}-{}", from.id(), to.id(), file.path().file_name().unwrap().to_string_lossy()),
        };
        let path = self.path(&id)?;
        let ticket = HandoffTicket {
            id, from, to, asset_id, action, payload_json,
            status: HandoffStatus::Pending,
            created_unix: now_unix(),
        };
        serde_json::to_writer_pretty(&mut file, &ticket)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path).with_context(|| format!("cannot publish handoff `{}`", ticket.id))?;
        Ok(ticket)
    }

    /// List tickets targeting `app`, optionally filtered to `Pending` only.
    pub fn list_for(&self, app: AppId, pending_only: bool) -> Result<Vec<HandoffTicket>> {
        if !self.dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let bytes = fs::read(&path)?;
            if let Ok(ticket) = serde_json::from_slice::<HandoffTicket>(&bytes)
                && self.path(&ticket.id).is_ok_and(|expected| expected == path)
                && ticket.to == app
                && (!pending_only || ticket.status == HandoffStatus::Pending)
            {
                out.push(ticket);
            }
        }
        out.sort_by(|a, b| a.created_unix.cmp(&b.created_unix).then_with(|| a.id.cmp(&b.id)));
        Ok(out)
    }

    fn lock(&self, id: &str) -> Result<fs::File> {
        let path = self.path(id)?.with_extension("lock");
        let lock = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
        lock.try_lock().context("handoff already being processed")?;
        Ok(lock)
    }

    fn read(&self, id: &str) -> Result<HandoffTicket> {
        let path = self.path(id)?;
        let bytes = fs::read(&path).with_context(|| format!("handoff {id} not found"))?;
        let ticket: HandoffTicket = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(ticket.id == id, "handoff id does not match its filename");
        Ok(ticket)
    }

    fn update(&self, mut ticket: HandoffTicket, status: HandoffStatus) -> Result<HandoffTicket> {
        use HandoffStatus::*;
        anyhow::ensure!(matches!((ticket.status, status),
            (Pending | Claimed, Claimed | Completed | Cancelled | Failed) | (Failed, Pending | Cancelled)),
            "invalid handoff transition");
        ticket.status = status;
        let mut file = tempfile::Builder::new().prefix(crate::draft::TEMP_PREFIX).tempfile_in(&self.dir)?;
        serde_json::to_writer_pretty(&mut file, &ticket)?;
        file.as_file().sync_all()?;
        file.persist(self.path(&ticket.id)?)?;
        Ok(ticket)
    }

    /// Existing clients may still complete pending tickets directly.
    pub fn set_status(&self, id: &str, status: HandoffStatus) -> Result<HandoffTicket> {
        let _lock = self.lock(id)?;
        self.update(self.read(id)?, status)
    }

    /// A dropped claim releases the OS lock. On restart its persistent Claimed
    /// status can be reclaimed, while a live owner excludes every other process.
    pub fn claim(&self, id: &str, app: AppId) -> Result<HandoffClaim> {
        let lock = self.lock(id)?;
        let ticket = self.read(id)?;
        anyhow::ensure!(ticket.to == app, "wrong handoff recipient");
        let ticket = self.update(ticket, HandoffStatus::Claimed)?;
        Ok(HandoffClaim { store: self.clone(), ticket, _lock: lock })
    }
}

pub struct HandoffClaim {
    store: HandoffStore,
    ticket: HandoffTicket,
    _lock: fs::File,
}

impl HandoffClaim {
    pub fn ticket(&self) -> &HandoffTicket { &self.ticket }

    /// Resolve at receipt time, so a move after dispatch keeps its meaning.
    pub fn source(&self) -> Result<PathBuf> {
        let root = &self.store.root;
        let ticket = &self.ticket;
        let rel = match ticket.action.as_str() {
            "import_approved" => {
                let proposal: Proposal = serde_json::from_str(&ticket.payload_json)?;
                anyhow::ensure!(ticket.from == AppId::Ignera && proposal.status == ApprovalStatus::Approved &&
                    ApprovalQueue::load(root)?.proposals.contains(&proposal), "missing or revoked approval");
                proposal.target_rel_path
            }
            "edit" | "open" | "import" | "reference" => {
                let payload: serde_json::Value = serde_json::from_str(&ticket.payload_json)?;
                let id = ticket.asset_id.as_deref().or_else(|| payload["asset_id"].as_str()).context("missing asset id")?;
                let project = crate::StudioProject::open(root)?;
                project.manifest.assets.into_iter().find(|asset| asset.id == id).context("asset not registered")?.source_rel
            }
            _ => bail!("unsupported handoff action: {}", ticket.action),
        };
        let path = crate::library::resolve(root, &rel)?;
        anyhow::ensure!(path.is_file(), "missing handoff source: {rel}");
        Ok(path)
    }

    pub fn finish(self, status: HandoffStatus) -> Result<HandoffTicket> {
        anyhow::ensure!(matches!(status, HandoffStatus::Completed | HandoffStatus::Cancelled | HandoffStatus::Failed),
            "expected final handoff status");
        self.store.update(self.ticket, status)
    }
}

/// Review state for AI/agent proposals in `Ignera Muse`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

/// Kind of artifact proposed by an AI workflow or MCP agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    Concept,
    Texture,
    Vector,
    AudioCue,
    Dialogue,
    ScenePatch,
}

impl ProposalKind {
    pub const fn asset_kind(self) -> AssetKind {
        match self {
            Self::Concept => AssetKind::Concept,
            Self::Texture => AssetKind::Texture,
            Self::Vector => AssetKind::Vector,
            Self::AudioCue => AssetKind::Audio,
            Self::Dialogue => AssetKind::Codex,
            Self::ScenePatch => AssetKind::Scene,
        }
    }
}

/// A concrete AI/agent output awaiting explicit human approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub source_app: AppId,
    pub agent_name: String,
    pub kind: ProposalKind,
    pub target_rel_path: String,
    pub preview_path: Option<String>,
    pub prompt: String,
    pub status: ApprovalStatus,
    #[serde(default)]
    pub reviewer_note: String,
    pub created_unix: u64,
}

/// File-backed approval queue (`<project>/.aversum/approvals.json`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ApprovalQueue {
    #[serde(default)]
    pub proposals: Vec<Proposal>,
}

impl ApprovalQueue {
    fn file(project_root: &Path) -> PathBuf {
        project_root.join(META_DIR).join("approvals.json")
    }

    /// Load the queue, or return an empty queue if none exists yet.
    pub fn load(project_root: &Path) -> Result<Self> {
        let path = Self::file(project_root);
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let bytes = fs::read(&path)?;
        serde_json::from_slice(&bytes).with_context(|| format!("invalid `{}`", path.display()))
    }

    /// Persist atomically.
    pub fn save(&self, project_root: &Path) -> Result<()> {
        let (mut file, previous) = crate::draft::DraftFile::open_at::<Self>(Self::file(project_root))?;
        if let Some(previous) = previous {
            for existing in &previous.proposals {
                let proposed = self.proposals.iter().find(|p| p.id == existing.id).context("stale approval queue")?;
                if proposed != existing {
                    let mut reviewed = existing.clone();
                    reviewed.status = proposed.status;
                    reviewed.reviewer_note.clone_from(&proposed.reviewer_note);
                    anyhow::ensure!(existing.status == ApprovalStatus::Pending && &reviewed == proposed, "stale approval decision");
                }
            }
        }
        file.write_from(self,AppId::Ignera.id()).context("failed to write approvals.json")
    }

    /// Enqueue a new proposal in `Pending` state.
    pub fn submit(&mut self, mut proposal: Proposal) -> Result<&Proposal> {
        if self.proposals.iter().any(|p| p.id == proposal.id) {
            bail!("proposal `{}` already exists", proposal.id);
        }
        proposal.status = ApprovalStatus::Pending;
        if proposal.created_unix == 0 {
            proposal.created_unix = now_unix();
        }
        self.proposals.push(proposal);
        Ok(self.proposals.last().expect("just pushed"))
    }

    /// Explicitly approve or reject a pending proposal.
    pub fn decide(&mut self, id: &str, approve: bool, note: impl Into<String>) -> Result<&Proposal> {
        let p = self
            .proposals
            .iter_mut()
            .find(|p| p.id == id)
            .with_context(|| format!("proposal `{id}` not found"))?;
        p.status = if approve { ApprovalStatus::Approved } else { ApprovalStatus::Rejected };
        p.reviewer_note = note.into();
        Ok(p)
    }

    pub fn pending_count(&self) -> usize {
        self.proposals.iter().filter(|p| p.status == ApprovalStatus::Pending).count()
    }
}
