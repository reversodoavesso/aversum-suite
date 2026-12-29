//! Reusable atomic JSON document persistence, non-destructive reads and
//! automatic asset discovery under `<project>/raw/`.

use std::{
    fs,
    path::Path,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::project::{AssetKind, StudioProject, write_atomic};

/// Stateless helper for safe atomic JSON storage across all creative apps.
pub struct DocumentStore;

impl DocumentStore {
    /// Missing documents may start empty. Never treat a read or parse error as a new file.
    pub fn read_optional<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some)
                .with_context(|| format!("invalid document: {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// A failed read never moves the source or overwrites an earlier backup.
    pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
        Self::read_optional(path).ok().flatten()
    }

    /// Save a typed JSON document atomically (temp file + rename).
    pub fn save_json<T: Serialize>(path: &Path, doc: &T) -> Result<()> {
        let text = serde_json::to_string_pretty(doc).context("failed to serialize document")?;
        write_atomic(path, &text).with_context(|| format!("failed to write `{}`", path.display()))
    }

    /// Scan `<project>/raw/` for files not yet tracked in `studio.json`.
    pub fn discover_unregistered(project: &StudioProject) -> Vec<(String, AssetKind)> {
        let raw_dir = project.root.join(&project.manifest.paths.raw);
        let mut found = Vec::new();
        let tracked: std::collections::HashSet<_> = project.manifest.assets.iter().map(|a| a.source_rel.as_str()).chain(project.manifest.removed.iter().filter(|r| r.trash.is_none()).map(|r| r.asset.source_rel.as_str())).collect();
        walk_raw(&project.root, &raw_dir, &mut |rel| {
            let already = tracked.contains(rel.as_str());
            if !already && let Some(kind) = classify_asset(&rel) {
                found.push((rel, kind));
            }
        });
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }
}

fn walk_raw(root: &Path, dir: &Path, visit: &mut impl FnMut(String)) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ty) = entry.file_type() else { continue };
        if ty.is_symlink() { continue; }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if entry.metadata().map_or(true, |meta| meta.file_attributes() & 0x400 != 0) { continue; }
        }
        if ty.is_dir() {
            walk_raw(root, &path, visit);
        } else if let Ok(rel) = path.strip_prefix(root) {
            let norm = rel.to_string_lossy().replace('\\', "/");
            visit(norm);
        }
    }
}

pub fn classify_asset(rel: &str) -> Option<AssetKind> {
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".scene.json") || lower.ends_with(".prefab.json")
        || lower.ends_with(".gltf") || lower.ends_with(".glb")
        || lower.ends_with(".obj") || lower.ends_with(".fbx")
        || lower.ends_with(".lmesh") || lower.ends_with(".stl")
        || lower.ends_with(".anim.json")
    {
        return Some(AssetKind::Scene);
    }
    if lower.ends_with(".mat.json") || lower.ends_with(".material.json")
        || lower.ends_with(".surface.json") || lower.ends_with(".cube")
    {
        return Some(AssetKind::Material);
    }
    if lower.ends_with(".png") || lower.ends_with(".exr") || lower.ends_with(".hdr")
        || lower.ends_with(".tga") || lower.ends_with(".webp")
    {
        return Some(AssetKind::Texture);
    }
    if lower.ends_with(".vec.json") || lower.ends_with(".vector.json") || lower.ends_with(".svg") {
        return Some(AssetKind::Vector);
    }
    if lower.ends_with(".snd.json") || lower.ends_with(".audio.json")
        || lower.ends_with(".wav") || lower.ends_with(".ogg") || lower.ends_with(".flac")
    {
        return Some(AssetKind::Audio);
    }
    if lower.ends_with(".cut.json") || lower.ends_with(".motion.json")
        || lower.ends_with(".mp4") || lower.ends_with(".mkv") || lower.ends_with(".webm")
    {
        return Some(AssetKind::Motion);
    }
    if lower.ends_with(".plan.json") || lower.ends_with(".dxf") {
        return Some(AssetKind::Floorplan);
    }
    if lower.ends_with(".codex.json") || lower.ends_with(".dialogue.json")
        || lower.ends_with(".dialogue.txt") || lower.ends_with(".csv") || lower.ends_with(".tsv")
    {
        return Some(AssetKind::Codex);
    }
    if lower.ends_with(".muse.json") {
        return Some(AssetKind::Concept);
    }
    Some(match lower.rsplit('.').next()? {
        "jpg" | "jpeg" | "bmp" | "tiff" | "gif" | "ico" | "dds" | "ktx2" => AssetKind::Texture,
        "srt" | "vtt" | "mov" | "avi" => AssetKind::Motion,
        "xlsx" | "toml" | "yaml" | "yml" | "xml" => AssetKind::Codex,
        "mp3" | "aac" | "m4a" | "opus" => AssetKind::Audio,
        _ => AssetKind::Generic,
    })
}

/// Specific subtype label covering all Aversum Creative asset categories.
pub fn classify_subtype(rel: &str) -> &'static str {
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".scene.json") { return "scene"; }
    if lower.ends_with(".prefab.json") { return "prefab"; }
    if lower.ends_with(".anim.json") { return "animation"; }
    if lower.ends_with(".mat.json") || lower.ends_with(".material.json") { return "material"; }
    if lower.ends_with(".surface.json") { return "surface"; }
    if lower.ends_with(".cube") { return "lut"; }
    if lower.ends_with(".vec.json") || lower.ends_with(".vector.json") { return "vector"; }
    if lower.ends_with(".svg") { return "svg"; }
    if lower.ends_with(".plan.json") { return "floorplan"; }
    if lower.ends_with(".dxf") { return "cad"; }
    if lower.ends_with(".snd.json") || lower.ends_with(".audio.json") { return "audio_session"; }
    if lower.ends_with(".cut.json") || lower.ends_with(".motion.json") { return "sequence"; }
    if lower.ends_with(".codex.json") { return "codex"; }
    if lower.ends_with(".dialogue.json") || lower.ends_with(".dialogue.txt") { return "dialogue"; }
    if lower.ends_with(".muse.json") { return "concept"; }
    if lower.contains("_albedo") || lower.contains("_normal") || lower.contains("_roughness")
        || lower.contains("_metallic") || lower.contains("_ao.")
    {
        return "pbr_map";
    }
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "ico" => "icon",
        "gltf" | "glb" | "obj" | "fbx" => "model_3d",
        "lmesh" | "stl" => "mesh",
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tiff" | "gif" => "image",
        "exr" | "hdr" | "tga" | "dds" | "ktx2" => "texture",
        "wav" | "flac" | "ogg" | "mp3" | "aac" | "m4a" | "opus" => {
            if lower.contains("/sfx/") || lower.contains("_sfx") { "sfx" }
            else if lower.contains("/music/") || lower.contains("_bgm") { "music" }
            else { "audio" }
        }
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "video",
        "srt" | "vtt" => "subtitle",
        "ttf" | "otf" | "woff" | "woff2" => "font",
        "xlsx" | "csv" | "tsv" => "spreadsheet",
        "lua" | "rs" | "js" | "ts" | "py" | "rhai" => "script",
        "json" | "toml" | "yaml" | "yml" | "xml" => "structured_data",
        "" => "generic",
        _ => "generic",
    }
}

/// Bounded MRU list of recently opened `studio.json` project folders.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProjects {
    #[serde(default)]
    pub paths: Vec<String>,
}

impl RecentProjects {
    /// Insert `path` at the front, removing duplicates and trimming to `max`.
    pub fn push(&mut self, path: impl Into<String>, max: usize) {
        let p = path.into();
        let trimmed = p.trim();
        if trimmed.is_empty() {
            return;
        }
        self.paths.retain(|existing| existing != trimmed);
        self.paths.insert(0, trimmed.to_owned());
        self.paths.truncate(max.max(1));
    }
}
