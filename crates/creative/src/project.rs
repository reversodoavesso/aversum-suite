//! `studio.json` project manifest, SHA-256 lineage tracking and dirty detection.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::brand::{AppId, ENGINE_NAME, META_DIR};

/// Current manifest schema version.
pub const SCHEMA_VERSION: u32 = 1;
/// Manifest filename at a project root.
pub const MANIFEST_FILE: &str = "studio.json";

/// Standard workspace subdirectories under a studio project root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPaths {
    pub raw: String,
    pub build: String,
    pub scenes: String,
    pub surfaces: String,
    pub vectors: String,
    pub audio: String,
    pub motion: String,
    pub plans: String,
    pub codex: String,
    pub ai_staging: String,
}

impl Default for ProjectPaths {
    fn default() -> Self {
        Self {
            raw: "raw".into(),
            build: "build".into(),
            scenes: "raw/scenes".into(),
            surfaces: "raw/surfaces".into(),
            vectors: "raw/vectors".into(),
            audio: "raw/audio".into(),
            motion: "raw/motion".into(),
            plans: "raw/plans".into(),
            codex: "raw/codex".into(),
            ai_staging: format!("{META_DIR}/staging"),
        }
    }
}

impl ProjectPaths {
    /// All subdirectories to create when initializing a new project.
    pub fn all_dirs(&self) -> [&str; 10] {
        [
            &self.raw,
            &self.build,
            &self.scenes,
            &self.surfaces,
            &self.vectors,
            &self.audio,
            &self.motion,
            &self.plans,
            &self.codex,
            &self.ai_staging,
        ]
    }
}

/// Content domain of a tracked asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Scene,
    Texture,
    Material,
    Vector,
    Audio,
    Motion,
    Floorplan,
    Codex,
    Concept,
    Generic,
}

impl AssetKind {
    /// Default owning creative app for this asset kind.
    pub const fn default_owner(self) -> AppId {
        match self {
            Self::Scene | Self::Generic => AppId::Skendor,
            Self::Texture | Self::Material => AppId::Cromel,
            Self::Vector => AppId::Glifora,
            Self::Audio => AppId::Ondel,
            Self::Motion => AppId::Kadrel,
            Self::Floorplan => AppId::Plandra,
            Self::Codex => AppId::Tablen,
            Self::Concept => AppId::Ignera,
        }
    }
}

/// Sync state computed by comparing on-disk SHA-256 hashes against recorded lineage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetStatus {
    Clean,
    Dirty,
    MissingSource,
    Uncompiled,
    PendingApproval,
}

/// One source-to-compiled lineage entry in `studio.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetRecord {
    pub id: String,
    pub name: String,
    pub kind: AssetKind,
    pub owner: AppId,
    pub source_rel: String,
    pub source_sha256: Option<String>,
    pub compiled_rel: Option<String>,
    pub compiled_sha256: Option<String>,
    pub status: AssetStatus,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, flatten)]
    pub details: crate::library::Details,
}

/// Serialized `studio.json` manifest shared by all Aversum Creative apps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub engine: String,
    pub created_unix: u64,
    pub updated_unix: u64,
    pub paths: ProjectPaths,
    #[serde(default)]
    pub assets: Vec<AssetRecord>,
    /// Records explicitly removed by the user, retained for undo and to exclude from discovery.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<crate::library::Removed>,
    #[serde(flatten)]
    pub extensions: std::collections::BTreeMap<String, serde_json::Value>,
}

/// In-memory handle to an open studio project rooted at a directory on disk.
#[derive(Debug)]
pub struct StudioProject {
    pub root: PathBuf,
    pub manifest: StudioManifest,
    revision: std::sync::Mutex<String>,
}

impl Clone for StudioProject {
    fn clone(&self) -> Self {
        Self { root: self.root.clone(), manifest: self.manifest.clone(),
            revision: std::sync::Mutex::new(self.revision.lock().unwrap().clone()) }
    }
}

impl StudioProject {
    /// Initialize a new project directory, write `studio.json`, and create standard folders.
    pub fn init(root: impl Into<PathBuf>, name: impl Into<String>) -> Result<Self> {
        let root = root.into();
        let name = name.into();
        let trimmed = name.trim();
        if trimmed.is_empty() {
            bail!("project name cannot be empty");
        }
        let paths = ProjectPaths::default();
        for dir in paths.all_dirs() {
            fs::create_dir_all(root.join(dir))
                .with_context(|| format!("failed to create project directory `{dir}`"))?;
        }
        for extra in [
            "raw/meshes", "raw/textures", "raw/fonts", "raw/scripts", "raw/references",
            "build/scenes", "build/meshes", "build/materials", "build/textures",
            "build/audio", "build/motion", "build/data",
        ] {
            fs::create_dir_all(root.join(extra))
                .with_context(|| format!("failed to create project directory `{extra}`"))?;
        }
        for meta in ["handoff", "drafts", "history", "thumbnails", "cache", "index", "logs"] {
            fs::create_dir_all(root.join(META_DIR).join(meta))
                .with_context(|| format!("failed to create metadata directory `{meta}`"))?;
        }
        let now = now_unix();
        let id = slugify(trimmed);
        let manifest = StudioManifest {
            schema_version: SCHEMA_VERSION,
            id,
            name: trimmed.to_owned(),
            engine: ENGINE_NAME.to_owned(),
            created_unix: now,
            updated_unix: now,
            paths,
            assets: Vec::new(), removed: Vec::new(), extensions: Default::default(),
        };
        let project = Self { root, revision: sha2_bytes(&serde_json::to_vec_pretty(&manifest)?).into(), manifest };
        let mut file = tempfile::NamedTempFile::new_in(&project.root)?;
        serde_json::to_writer_pretty(&mut file, &project.manifest)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(project.root.join(MANIFEST_FILE))
            .context("cannot initialize studio.json without replacing an existing project")?;
        Ok(project)
    }

    /// Open an existing `studio.json` project.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        let path = root.join(MANIFEST_FILE);
        let bytes = fs::read(&path)
            .with_context(|| format!("failed to read `{}`", path.display()))?;
        let manifest: StudioManifest = serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid JSON in `{}`", path.display()))?;
        if manifest.schema_version != SCHEMA_VERSION {
            bail!(
                "unsupported studio.json schema_version {} (expected {})",
                manifest.schema_version,
                SCHEMA_VERSION
            );
        }
        crate::library::validate(&manifest)?;
        Ok(Self { root, manifest, revision: sha2_bytes(&bytes).into() })
    }

    /// Atomically write `studio.json` (temp file + rename).
    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.manifest)
            .context("failed to serialize studio.json")?;
        crate::library::validate(&self.manifest)?;
        let path = self.root.join(MANIFEST_FILE);
        let mut revision = self.revision.lock().unwrap();
        let lock = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true)
            .open(self.root.join(".studio.lock"))?;
        lock.lock()?;
        anyhow::ensure!(sha2_file(&path)? == *revision, "studio.json changed on disk");
        write_atomic(&path, &text).context("failed to write studio.json")?;
        *revision = sha2_bytes(text.as_bytes());
        Ok(())
    }

    /// Register or update an asset record from its source path relative to `root`.
    pub fn register_asset(
        &mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        kind: AssetKind,
        source_rel: impl Into<String>,
        tags: Vec<String>,
    ) -> Result<&AssetRecord> {
        let id = id.into();
        let source_rel = normalize_rel(&source_rel.into());
        crate::library::check_relative(&source_rel)?;
        let source_path = crate::library::resolve(&self.root, &source_rel)?;
        let source_sha256 = sha2_file(&source_path).ok();
        let status = if source_sha256.is_none() {
            AssetStatus::MissingSource
        } else {
            AssetStatus::Uncompiled
        };
        let owner = kind.default_owner();
        let mut record = AssetRecord {
            id: id.clone(),
            name: name.into(),
            kind,
            owner,
            source_rel,
            source_sha256,
            compiled_rel: None,
            compiled_sha256: None,
            status,
            tags,
            notes: String::new(),
            details: Default::default(),
        };
        if let Some(pos) = self.manifest.assets.iter().position(|a| a.id == id) {
            let old = &self.manifest.assets[pos];
            record.details = old.details.clone();
            record.notes.clone_from(&old.notes);
            if record.tags.is_empty() { record.tags.clone_from(&old.tags); }
            record.compiled_rel.clone_from(&old.compiled_rel);
            record.compiled_sha256.clone_from(&old.compiled_sha256);
            if old.source_sha256 == record.source_sha256 && old.kind == kind {
                record.status = old.status;
            } else {
                record.details.build_key = None;
                record.details.modified_ns = 0;
                if record.compiled_rel.is_some() && record.source_sha256.is_some() {
                    record.status = AssetStatus::Dirty;
                }
            }
            if old.status == AssetStatus::PendingApproval { record.status = old.status; }
            self.manifest.assets[pos] = record;
            self.manifest.updated_unix = now_unix();
            Ok(&self.manifest.assets[pos])
        } else {
            self.manifest.assets.push(record);
            self.manifest.updated_unix = now_unix();
            Ok(self.manifest.assets.last().expect("just pushed"))
        }
    }

    /// Record a compiled output for an existing asset and mark it `Clean`.
    pub fn mark_compiled(&mut self, asset_id: &str, compiled_rel: impl Into<String>) -> Result<()> {
        let compiled_rel = normalize_rel(&compiled_rel.into());
        crate::library::check_relative(&compiled_rel)?;
        let src_rel = self
            .manifest
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .map(|a| a.source_rel.clone())
            .with_context(|| format!("asset `{asset_id}` not found"))?;
        let src_hash = sha2_file(&self.root.join(&src_rel))
            .with_context(|| format!("source file `{src_rel}` missing"))?;
        let out_hash = sha2_file(&self.root.join(&compiled_rel))
            .with_context(|| format!("compiled file `{compiled_rel}` missing"))?;
        let asset = self
            .manifest
            .assets
            .iter_mut()
            .find(|a| a.id == asset_id)
            .expect("checked above");
        asset.source_sha256 = Some(src_hash);
        asset.compiled_rel = Some(compiled_rel);
        asset.compiled_sha256 = Some(out_hash);
        asset.status = AssetStatus::Clean;
        self.manifest.updated_unix = now_unix();
        Ok(())
    }

    /// Recompute SHA-256 hashes for every registered asset and update `status`.
    pub fn refresh_status(&mut self) -> usize {
        let mut dirty = 0;
        for asset in &mut self.manifest.assets {
            if asset.status == AssetStatus::PendingApproval {
                dirty += 1;
                continue;
            }
            let current_src = crate::library::resolve(&self.root, &asset.source_rel).ok().and_then(|p| sha2_file(&p).ok());
            let status = match current_src {
                None => AssetStatus::MissingSource,
                Some(ref cur) => match (&asset.source_sha256, &asset.compiled_rel) {
                    (Some(recorded), Some(out_rel)) if recorded == cur => {
                        let out_ok = crate::library::resolve(&self.root, out_rel).ok().and_then(|p| sha2_file(&p).ok());
                        match (out_ok, &asset.compiled_sha256) {
                            (Some(o), Some(rec_o)) if &o == rec_o => AssetStatus::Clean,
                            _ => AssetStatus::Dirty,
                        }
                    }
                    (_, None) => AssetStatus::Uncompiled,
                    _ => AssetStatus::Dirty,
                },
            };
            if status != AssetStatus::Clean {
                dirty += 1;
            }
            asset.status = status;
        }
        self.manifest.updated_unix = now_unix();
        dirty
    }

    /// Assets owned by a given app.
    pub fn assets_for(&self, app: AppId) -> Vec<&AssetRecord> {
        self.manifest.assets.iter().filter(|a| a.owner == app).collect()
    }

    /// Count of assets that are not `Clean`.
    pub fn dirty_count(&self) -> usize {
        self.manifest.assets.iter().filter(|a| a.status != AssetStatus::Clean).count()
    }
}

/// Lowercase hex SHA-256 digest of a byte slice.
pub fn sha2_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Lowercase hex SHA-256 digest of a file on disk.
pub fn sha2_file(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path)?;
    io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    use io::Write;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn normalize_rel(rel: &str) -> String {
    rel.trim().replace('\\', "/").trim_start_matches("./").to_owned()
}

fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}
