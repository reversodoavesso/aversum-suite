//! The manifest owns metadata. Indexes contain only offsets into a snapshot.
use crate::{AssetRecord, StudioManifest, StudioProject, AssetStatus, sha2_bytes, sha2_file};
use anyhow::{Result, ensure, Context};
use serde::{Serialize, Deserialize};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, Component, PathBuf}};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    pub favorite: bool,
    pub previous_paths: Vec<String>,
    pub detected: Vec<String>,
    pub document_id: Option<String>,
    pub origin_app: Option<crate::AppId>,
    pub technical: serde_json::Value,
    pub collections: Vec<String>,
    pub dependencies: Vec<String>,
    pub subtype: String,
    pub provenance: String,
    pub license: Option<String>,
    pub size: u64,
    pub modified_unix: u64,
    pub modified_ns: u64,
    pub created_unix: u64,
    pub version: u64,
    pub observed_hash: Option<String>,
    pub build_key: Option<String>,
    pub import_settings: serde_json::Value,
    #[serde(flatten)]
    pub extra: std::collections::BTreeMap<String, serde_json::Value>,
}

pub fn check_relative(path: &str) -> Result<()> {
    ensure!(!path.is_empty() && !path.contains([':', '\0']) &&
        path.replace('\\', "/").split('/').all(|s| !s.is_empty() && s != "." && s != ".." && !s.ends_with([' ', '.'])) &&
        Path::new(path).components().all(|c| matches!(c, Component::Normal(_))), "invalid project path: {path}");
    Ok(())
}

pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    check_relative(rel)?;
    let mut path = root.to_owned();
    for part in Path::new(rel).components() {
        path.push(part);
        match path.symlink_metadata() {
            Ok(m) => ensure!(!linked(&m), "outside project: {rel}"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(root.join(rel))
}

pub fn validate(m: &StudioManifest) -> Result<()> {
    for dir in m.paths.all_dirs() { check_relative(dir)?; }
    let mut ids = HashSet::new();
    for a in &m.assets {
        check_relative(&a.id)?;
        ensure!(!a.id.contains(['/', '\\']) && ids.insert(a.id.to_lowercase()), "invalid or duplicate asset id: {}", a.id);
        check_relative(&a.source_rel)?;
        if let Some(rel) = &a.compiled_rel { check_relative(rel)?; }
    }
    Ok(())
}

pub struct Index {
    pub folders: Vec<String>,
    hashes: HashMap<String, usize>,
    rows: Vec<String>,
    ids: HashMap<String, usize>,
    reverse: HashMap<String, Vec<usize>>,
}

impl Index {
    pub fn new(assets: &[AssetRecord]) -> Self {
        let mut this = Self { folders: Vec::new(), hashes: HashMap::new(), rows: Vec::new(), ids: HashMap::new(), reverse: HashMap::new() };
        for (i, a) in assets.iter().enumerate() {
            this.ids.insert(a.id.clone(), i);
            if a.status != AssetStatus::MissingSource && let Some(hash) = a.details.observed_hash.as_ref().or(a.source_sha256.as_ref()) {
                *this.hashes.entry(hash.clone()).or_default() += 1;
            }
            for dep in a.details.dependencies.iter().chain(&a.details.detected) { this.reverse.entry(dep.clone()).or_default().push(i); }
            this.rows.push(format!("{} {} {} {:?} {} {:?} {} {} {} {}", a.id, a.name, a.source_rel, a.kind,
                a.owner.id(), a.status, a.tags.join(" "), a.details.collections.join(" "), a.details.subtype,
                if a.details.favorite { "★" } else { "" }).to_lowercase());
        }
        this
    }

    pub fn duplicates(&self, a: &AssetRecord) -> usize {
        a.details.observed_hash.as_ref().or(a.source_sha256.as_ref()).and_then(|h| self.hashes.get(h)).copied().unwrap_or_default()
    }

    pub fn load_folders(&mut self, project: &StudioProject) -> Result<()> {
        let mut stack = vec![resolve(&project.root,&project.manifest.paths.raw)?];
        self.folders.clear();
        while let Some(dir) = stack.pop() {
            self.folders.push(dir.strip_prefix(&project.root)?.to_string_lossy().replace('\\',"/"));
            for e in fs::read_dir(dir)? {
                let e = e?;
                if e.file_type()?.is_dir() && !linked(&e.metadata()?) { stack.push(e.path()); }
            }
        }
        self.folders.sort();
        Ok(())
    }

    pub fn search(&self, query: &str) -> impl Iterator<Item=usize> + '_ {
        let terms = query.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
        self.rows.iter().enumerate().filter(move |(_, row)| terms.iter().all(|q| row.contains(q))).map(|(i,_)| i)
    }

    pub fn search_filtered<'a>(
        &'a self,
        assets: &'a [AssetRecord],
        query: &str,
        kind: Option<crate::AssetKind>,
        owner: Option<crate::AppId>,
        status: Option<AssetStatus>,
        tag: Option<&'a str>,
        collection: Option<&'a str>,
    ) -> impl Iterator<Item=usize> + 'a {
        let terms = query.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
        self.rows.iter().enumerate().filter(move |(i, row)| {
            if !terms.iter().all(|q| row.contains(q)) { return false; }
            let a = &assets[*i];
            if kind.is_some_and(|k| a.kind != k) { return false; }
            if owner.is_some_and(|o| a.owner != o) { return false; }
            if status.is_some_and(|s| a.status != s) { return false; }
            if tag.is_some_and(|t| !a.tags.iter().any(|x| x.eq_ignore_ascii_case(t))) { return false; }
            if collection.is_some_and(|c| !a.details.collections.iter().any(|x| x.eq_ignore_ascii_case(c))) { return false; }
            true
        }).map(|(i, _)| i)
    }

    pub fn dependents(&self, id: &str) -> &[usize] {
        self.reverse.get(id).map_or(&[], Vec::as_slice)
    }

    /// Postorder with explicit stack to support deep projects.
    pub fn closure(&self, assets: &[AssetRecord], id: &str) -> Result<Vec<usize>> {
        let mut stack = vec![(id, false)];
        let mut done = HashSet::new();
        let mut active = HashSet::new();
        let mut order = Vec::new();
        while let Some((key, exit)) = stack.pop() {
            let &i = self.ids.get(key).with_context(|| format!("missing dependency {key}"))?;
            if done.contains(&i) { continue; }
            if exit {
                done.insert(i);
                active.remove(&i);
                order.push(i);
            } else {
                ensure!(active.insert(i), "dependency cycle at {key}");
                stack.push((key, true));
                stack.extend(assets[i].details.dependencies.iter().chain(&assets[i].details.detected).map(|d| (d.as_str(), false)));
            }
        }
        Ok(order)
    }
}

impl StudioProject {
    pub fn index_raw(&mut self) -> Result<usize> {
        self.scan(true, &Default::default(), &Default::default())
    }

    pub fn scan(&mut self, force: bool, stop: &std::sync::atomic::AtomicBool, count: &std::sync::atomic::AtomicUsize) -> Result<usize> {
        self.scan_tracked(force, stop, count).map(|(added, _)| added)
    }

    /// Work on a candidate snapshot. Cancellation or an unreadable directory leaves the caller unchanged.
    /// Returns `(added_count, manifest_changed)`.
    pub fn scan_tracked(&mut self, force: bool, stop: &std::sync::atomic::AtomicBool, count: &std::sync::atomic::AtomicUsize) -> Result<(usize, bool)> {
        use std::sync::atomic::Ordering::Relaxed;
        let mut next = self.clone();
        let mut ids = HashSet::new();
        let mut known = HashMap::new();
        let mut seen = HashSet::new();
        let mut new = Vec::new();
        for (i, a) in next.manifest.assets.iter().enumerate() {
            known.insert(a.source_rel.clone(), i);
            ids.insert(a.id.to_lowercase());
        }
        let excluded: HashSet<_> = self.manifest.removed.iter()
            .filter(|r| r.trash.is_none()).map(|r| r.asset.source_rel.as_str())
            .chain(self.manifest.assets.iter().filter(|a| !a.details.provenance.is_empty())
                .filter(|a| a.details.previous_paths.contains(&a.details.provenance)).map(|a| a.details.provenance.as_str())).collect();
        ids.extend(self.manifest.removed.iter().map(|r| r.asset.id.to_lowercase()));
        let raw = &self.manifest.paths.raw;
        let mut dirs = vec![resolve(&self.root, raw)?];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir)? {
                ensure!(!stop.load(Relaxed), "cancelled");
                let entry = entry?;
                let meta = entry.metadata()?;
                if linked(&meta) { continue; }
                let path = entry.path();
                if meta.is_dir() { dirs.push(path); continue; }
                if !meta.is_file() { continue; }
                let rel = path.strip_prefix(&self.root)?.to_str().context("non-UTF8 project path")?.replace('\\',"/");
                if excluded.contains(rel.as_str()) { continue; }
                check_relative(&rel)?;
                count.fetch_add(1, Relaxed);
                let modified = meta.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                let stamp = modified.as_nanos() as u64;
                let hash = if let Some(&i) = known.get(&rel) {
                    seen.insert(i);
                    let a = &next.manifest.assets[i];
                    if a.status == AssetStatus::PendingApproval { continue; }
                    if !force && stamp != 0 && stamp == a.details.modified_ns && meta.len() == a.details.size
                        && a.details.observed_hash.is_some() && a.status != AssetStatus::MissingSource { continue; }
                    sha2_file(&path)?
                } else { sha2_file(&path)? };
                let a = if let Some(&i) = known.get(&rel) { &mut next.manifest.assets[i] } else {
                    let id = format!("asset-{}", &sha2_bytes(rel.as_bytes())[..20]);
                    let mut key = id.clone();
                    let mut n = 0;
                    while !ids.insert(key.clone()) { n += 1; key = format!("{id}-{n}"); }
                    let kind = crate::persistence::classify_asset(&rel).unwrap_or(crate::AssetKind::Generic);
                    let record = AssetRecord {
                        id:key, kind, owner:kind.default_owner(), name: entry.file_name().to_string_lossy().into_owned(),
                        source_rel:rel.clone(), source_sha256:Some(hash.clone()), compiled_rel:None, compiled_sha256:None,
                        tags:vec![], notes:String::new(), status:AssetStatus::Uncompiled, details:Default::default(),
                    };
                    new.push(record);
                    new.last_mut().unwrap()
                };
                a.details.size = meta.len();
                a.details.modified_unix = modified.as_secs();
                a.details.modified_ns = stamp;
                a.details.created_unix = epoch(meta.created());
                if a.details.subtype.is_empty() || a.details.subtype == "generic" {
                    a.details.subtype = crate::persistence::classify_subtype(&rel).to_owned();
                }
                if a.details.observed_hash.as_ref() != Some(&hash) {
                    a.details.observed_hash = Some(hash.clone());
                    a.details.version = a.details.version.saturating_add(1);
                }
                a.status = match &a.compiled_rel {
                    None => AssetStatus::Uncompiled,
                    Some(out) if a.source_sha256.as_ref() == Some(&hash) &&
                        a.compiled_sha256.is_some() && sha2_file(&resolve(&self.root, out)?).ok() == a.compiled_sha256 => AssetStatus::Clean,
                    _ => AssetStatus::Dirty,
                };
            }
        }
        let mut absent: HashMap<String,Vec<usize>> = HashMap::new();
        for (i,a) in next.manifest.assets.iter_mut().enumerate() {
            if !seen.contains(&i) && Path::new(&a.source_rel).starts_with(raw) && a.status != AssetStatus::PendingApproval {
                a.status = AssetStatus::MissingSource;
                if let Some(hash) = a.details.observed_hash.as_ref().or(a.source_sha256.as_ref()) {
                    absent.entry(hash.clone()).or_default().push(i);
                }
            }
        }
        let mut added = 0;
        let mut counts = HashMap::new();
        for a in &new { *counts.entry(a.source_sha256.clone()).or_insert(0usize) += 1; }
        new.sort_by(|a,b| a.source_rel.cmp(&b.source_rel));
        for candidate in new {
            if counts[&candidate.source_sha256] == 1
                && let Some(hash) = &candidate.source_sha256
                && let Some(rows) = absent.get(hash)
                && let [i] = rows.as_slice()
                && let old = &mut next.manifest.assets[*i]
                && Path::new(&old.source_rel).extension() == Path::new(&candidate.source_rel).extension() {
                old.details.previous_paths.push(old.source_rel.clone());
                old.source_rel = candidate.source_rel;
                old.name = candidate.name;
                old.status = if old.compiled_rel.is_some() { AssetStatus::Dirty } else { AssetStatus::Uncompiled };
                old.details.modified_ns = 0;
                continue;
            }
            next.manifest.assets.push(candidate);
            added += 1;
        }
        ensure!(!stop.load(Relaxed), "cancelled");
        let changed = force || next.manifest.assets != self.manifest.assets;
        if changed { next.refresh_links(); }
        let final_changed = next.manifest.assets != self.manifest.assets;
        *self = next;
        Ok((added, final_changed))
    }

    /// Re-hash a single asset from disk and refresh its metadata and links.
    pub fn reimport_asset(&mut self, id: &str) -> Result<()> {
        let i = self.row(id)?;
        let rel = self.manifest.assets[i].source_rel.clone();
        let path = resolve(&self.root, &rel)?;
        if !path.is_file() {
            self.manifest.assets[i].status = AssetStatus::MissingSource;
            self.manifest.updated_unix = crate::project::now_unix();
            return self.save();
        }
        let meta = path.metadata()?;
        let hash = sha2_file(&path)?;
        let modified = meta.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let stamp = modified.as_nanos() as u64;
        let a = &mut self.manifest.assets[i];
        let content_changed = a.details.observed_hash.as_ref() != Some(&hash) || a.source_sha256.as_ref() != Some(&hash);
        a.details.size = meta.len();
        a.details.modified_unix = modified.as_secs();
        a.details.modified_ns = stamp;
        a.details.created_unix = epoch(meta.created());
        a.details.subtype = crate::persistence::classify_subtype(&rel).to_owned();
        if content_changed {
            a.details.observed_hash = Some(hash.clone());
            a.details.version = a.details.version.saturating_add(1);
            a.details.build_key = None;
        }
        a.status = if a.status == AssetStatus::PendingApproval {
            AssetStatus::PendingApproval
        } else {
            match &a.compiled_rel {
                None => AssetStatus::Uncompiled,
                Some(out) if a.source_sha256.as_ref() == Some(&hash)
                    && a.compiled_sha256.is_some()
                    && resolve(&self.root, out).ok().and_then(|p| sha2_file(&p).ok()) == a.compiled_sha256 => AssetStatus::Clean,
                _ => AssetStatus::Dirty,
            }
        };
        self.refresh_links();
        self.manifest.updated_unix = crate::project::now_unix();
        self.save()
    }

    /// Add or remove a manual dependency edge, rejecting self-references and cycles.
    pub fn set_dependency(&mut self, id: &str, dep_id: &str, add: bool) -> Result<()> {
        ensure!(id != dep_id, "asset cannot depend on itself");
        let i = self.row(id)?;
        if add {
            let _ = self.row(dep_id)?;
            let mut candidate = self.clone();
            let deps = &mut candidate.manifest.assets[i].details.dependencies;
            if !deps.iter().any(|d| d == dep_id) {
                deps.push(dep_id.to_owned());
                deps.sort();
            }
            let index = Index::new(&candidate.manifest.assets);
            index.closure(&candidate.manifest.assets, id)?;
            candidate.manifest.assets[i].details.build_key = None;
            candidate.manifest.updated_unix = crate::project::now_unix();
            candidate.save()?;
            *self = candidate;
        } else {
            let deps = &mut self.manifest.assets[i].details.dependencies;
            let before = deps.len();
            deps.retain(|d| d != dep_id);
            if deps.len() != before {
                self.manifest.assets[i].details.build_key = None;
                self.manifest.updated_unix = crate::project::now_unix();
                self.save()?;
            }
        }
        Ok(())
    }

    /// Relinking never writes the source. Restrict automatic repairs to identical bytes.
    pub fn reconnect(&mut self, id: &str, rel: &str) -> Result<()> {
        self.reconnect_with_policy(id, rel, false)
    }

    /// Relink a missing asset to a project-relative file. Set `allow_modified` only after explicit user confirmation.
    pub fn reconnect_with_policy(&mut self, id: &str, rel: &str, allow_modified: bool) -> Result<()> {
        let rel = rel.trim().replace('\\', "/");
        let path = resolve(&self.root, &rel)?;
        let a = self.manifest.assets.iter_mut().find(|a| a.id == id).context("unknown id")?;
        ensure!(!resolve(&self.root, &a.source_rel)?.try_exists()?, "source still present");
        let hash = sha2_file(&path)?;
        if !allow_modified {
            ensure!(a.details.observed_hash.as_ref().or(a.source_sha256.as_ref()) == Some(&hash), "different content");
        }
        a.details.previous_paths.push(a.source_rel.clone());
        a.source_rel = rel;
        a.name = path.file_name().and_then(|n| n.to_str()).unwrap_or(&a.name).to_owned();
        if allow_modified && a.details.observed_hash.as_ref() != Some(&hash) {
            a.details.observed_hash = Some(hash);
            a.details.build_key = None;
            a.details.modified_ns = 0;
            a.details.version = a.details.version.saturating_add(1);
        }
        self.refresh_status();
        self.refresh_links();
        Ok(())
    }

    pub fn import_file(&mut self, source: &Path) -> Result<()> {
        let name = source.file_name().and_then(|n| n.to_str()).context("invalid name")?;
        let rel = format!("{}/{name}", self.manifest.paths.raw);
        let path = resolve(&self.root, &rel)?;
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        std::io::copy(&mut fs::File::open(source)?, &mut tmp)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)?;
        self.index_raw()?;
        self.save()
    }
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return true; }
    }
    meta.is_symlink()
}

fn epoch(time: std::io::Result<std::time::SystemTime>) -> u64 {
    time.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs())
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub asset: AssetRecord,
    pub trash: Option<String>,
}

/// Link first so no existing destination can be overwritten, even by a racing move.
fn relocate(from: &Path, to: &Path) -> Result<()> {
    ensure!(from.is_file(), "missing source {}", from.display());
    fs::hard_link(from, to)?;
    if let Err(e) = fs::remove_file(from) {
        let _ = fs::remove_file(to);
        return Err(e.into());
    }
    Ok(())
}

impl StudioProject {
    fn raw_path(&self, rel: &str) -> Result<PathBuf> {
        ensure!(Path::new(rel).starts_with(&self.manifest.paths.raw), "outside raw: {rel}");
        resolve(&self.root, rel)
    }

    fn row(&self, id: &str) -> Result<usize> {
        self.manifest.assets.iter().position(|a| a.id == id).context("unknown asset")
    }

    pub fn create_folder(&self, rel: &str) -> Result<()> {
        fs::create_dir_all(self.raw_path(rel)?)?;
        Ok(())
    }

    pub fn relocate_asset(&mut self, id: &str, dest: &str, copy: bool) -> Result<String> {
        let mut next = self.clone();
        let i = self.row(id)?;
        let a = &self.manifest.assets[i];
        let from = self.raw_path(&a.source_rel)?;
        let to = self.raw_path(dest)?;
        ensure!(!self.manifest.assets.iter().any(|r| r.source_rel.eq_ignore_ascii_case(dest)), "path already registered");
        ensure!(from.extension() == to.extension(), "cannot change format by renaming");
        ensure!(from.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.is_empty()), "invalid source");
        let mut updated = a.clone();
        updated.name = to.file_name().context("invalid name")?.to_string_lossy().into_owned();
        updated.source_rel = dest.replace('\\', "/");
        if copy {
            updated.id = format!("copy-{}", &sha2_bytes(format!("{id}:{dest}:{:?}", std::time::SystemTime::now()).as_bytes())[..24]);
            updated.details.provenance = id.to_owned();
            updated.compiled_rel = None;
            updated.compiled_sha256 = None;
            updated.details.build_key = None;
            updated.status = AssetStatus::Uncompiled;
            next.manifest.assets.push(updated.clone());
            copy_new(&from, &to)?;
        } else {
            updated.details.previous_paths.push(a.source_rel.clone());
            next.manifest.assets[i] = updated.clone();
            relocate(&from, &to)?;
        }
        if let Err(e) = next.save() {
            if !copy { relocate(&to, &from)?; }
            // Preserve an unregistered copy for the next scan if the manifest changed.
            return Err(e);
        }
        *self = next;
        Ok(updated.id)
    }

    /// Caller presents reverse dependencies and asks for explicit confirmation before trashing.
    pub fn remove_asset(&mut self, id: &str, trash: bool) -> Result<()> {
        let mut next = self.clone();
        let asset = next.manifest.assets.remove(self.row(id)?);
        let from = self.raw_path(&asset.source_rel)?;
        let mut rollback = None;
        let trash = if trash {
            let rel = format!(".aversum/trash/{id}-{}", sha2_file(&from)?);
            let to = resolve(&self.root, &rel)?;
            fs::create_dir_all(to.parent().unwrap())?;
            relocate(&from, &to)?;
            rollback = Some(to);
            Some(rel)
        } else { None };
        next.manifest.removed.push(Removed { asset, trash });
        if let Err(e) = next.save() {
            if let Some(to) = rollback { relocate(&to, &from)?; }
            return Err(e);
        }
        *self = next;
        Ok(())
    }

    pub fn restore_last_removed(&mut self) -> Result<String> {
        let mut next = self.clone();
        let Removed { asset, trash } = next.manifest.removed.pop().context("nothing to restore")?;
        let id = asset.id.clone();
        ensure!(!self.manifest.assets.iter().any(|r| r.source_rel == asset.source_rel || r.id == id), "already registered");
        let dest = self.raw_path(&asset.source_rel)?;
        let mut rollback = None;
        if let Some(rel) = trash {
            ensure!(rel.starts_with(".aversum/trash/"), "invalid trash entry");
            let from = resolve(&self.root, &rel)?;
            fs::create_dir_all(dest.parent().unwrap())?;
            relocate(&from,&dest)?;
            rollback = Some(from);
        }
        next.manifest.assets.push(asset);
        if let Err(e) = next.save() {
            if let Some(from) = rollback { relocate(&dest, &from)?; }
            return Err(e);
        }
        *self = next;
        Ok(id)
    }
}

pub fn copy_new(from: &Path, to: &Path) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(to.parent().context("invalid path")?)?;
    std::io::copy(&mut fs::File::open(from)?, &mut tmp)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(to)?;
    Ok(())
}

/// Metadata-only observation. No polling of caches, drafts or build outputs.
pub fn watch_stamp(root: &Path, raw: &str) -> Result<u64> {
    use std::hash::{Hash, Hasher};
    let mut entries = Vec::new();
    let mut stack = vec![resolve(root, raw)?];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if linked(&meta) { continue; }
            if meta.is_dir() { stack.push(entry.path()); }
            entries.push((entry.path(), meta.len(), meta.modified()?));
        }
    }
    entries.sort_unstable();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hash);
    root.join(crate::project::MANIFEST_FILE).metadata()?.modified()?.hash(&mut hash);
    Ok(hash.finish())
}

/// Reference fields from the native scene, audio, sequence, plan and dialogue models.
fn collect_ids(value: &serde_json::Value, ids: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => for (key,item) in map {
            if (key == "asset_id" || key.ends_with("_asset_id")) && let Some(id) = item.as_str() {
                ids.push(id.to_owned());
            } else if key == "scripts" && let Some(map) = item.as_object() {
                ids.extend(map.keys().cloned());
            } else { collect_ids(item,ids); }
        },
        serde_json::Value::Array(items) => for item in items { collect_ids(item,ids); },
        _ => {}
    }
}

pub fn model_metadata(path: &Path) -> Result<serde_json::Value> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let glb = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb"));
    let len = file.metadata()?.len();
    let size = if glb {
        let mut head = [0u8;20];
        file.read_exact(&mut head)?;
        ensure!(&head[..4] == b"glTF" && &head[4..8] == 2u32.to_le_bytes().as_slice()
            && u32::from_le_bytes(head[8..12].try_into()?) as u64 == len && &head[16..] == b"JSON", "invalid GLB header");
        u32::from_le_bytes(head[12..16].try_into()?) as u64
    } else { len };
    ensure!(size <= 32*1024*1024, "model metadata too large");
    let mut bytes = vec![0;size as usize];
    file.read_exact(&mut bytes)?;
    let model: serde_json::Value = serde_json::from_slice(&bytes)?;
    ensure!(model["asset"]["version"] == "2.0", "unsupported glTF version");
    let mut result = serde_json::json!({"format":"glTF 2.0"});
    for key in ["scenes","nodes","meshes","materials","animations","images"] {
        result[key] = model[key].as_array().map_or(0,Vec::len).into();
    }
    let files: Vec<_> = ["buffers","images"].iter().filter_map(|k| model[*k].as_array()).flatten()
        .filter_map(|v| v["uri"].as_str()).filter(|s| !s.starts_with("data:") && check_relative(s).is_ok()).collect();
    result["files"] = serde_json::json!(files);
    Ok(result)
}

fn normalize_joined(base: &Path, rel: &str) -> Option<String> {
    let mut parts = Vec::<String>::new();
    for seg in base.to_string_lossy().replace('\\', "/").split('/')
        .chain(rel.replace('\\', "/").split('/'))
    {
        match seg {
            "" | "." => {}
            ".." => { parts.pop()?; }
            other => parts.push(other.to_owned()),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn extract_svg_refs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find("<image") {
        let start = search_from + pos;
        let Some(end_rel) = text[start..].find('>') else { break };
        let tag = &text[start..start + end_rel];
        for attr in ["xlink:href=", "href="] {
            if let Some(a) = tag.to_ascii_lowercase().find(attr) {
                let rest = tag[a + attr.len()..].trim_start();
                let quote = rest.as_bytes().first().copied();
                if matches!(quote, Some(b'"' | b'\'')) {
                    let q = quote.unwrap() as char;
                    if let Some(close) = rest[1..].find(q) {
                        let value = rest[1..1 + close].trim();
                        if !value.is_empty() && !value.starts_with("data:") && !value.contains("://") && !value.starts_with('#') {
                            out.push(value.to_owned());
                        }
                    }
                }
                break;
            }
        }
        search_from = start + end_rel + 1;
    }
    out
}

impl StudioProject {
    pub fn refresh_links(&mut self) {
        let mut paths = HashMap::new();
        for a in &self.manifest.assets {
            for old in &a.details.previous_paths { paths.insert(old.clone(), a.id.clone()); }
        }
        for a in &self.manifest.assets { paths.insert(a.source_rel.clone(), a.id.clone()); }
        for a in &mut self.manifest.assets {
            if matches!(a.status, AssetStatus::PendingApproval | AssetStatus::MissingSource) { continue; }
            let lower = a.source_rel.to_ascii_lowercase();
            if !(lower.ends_with(".json") || lower.ends_with(".gltf") || lower.ends_with(".glb") || lower.ends_with(".svg")) { continue; }
            let Ok(path) = resolve(&self.root, &a.source_rel) else { continue };
            let mut ids = Vec::new();
            if lower.ends_with(".svg") {
                let Ok(meta) = path.metadata() else { continue };
                if meta.len() > 8 * 1024 * 1024 { continue; }
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let dir = Path::new(&a.source_rel).parent().unwrap_or(Path::new(""));
                for rel in extract_svg_refs(&text) {
                    if let Some(joined) = normalize_joined(dir, &rel) && check_relative(&joined).is_ok() {
                        ids.push(paths.get(&joined).cloned().unwrap_or(joined));
                    }
                }
                let path_count = text.to_ascii_lowercase().matches("<path").count();
                a.details.technical = serde_json::json!({"format":"SVG","paths":path_count,"refs":ids.len()});
            } else if lower.ends_with(".json") {
                if a.kind == crate::AssetKind::Generic { continue; }
                let Ok(Some(doc)) = crate::DocumentStore::read_optional::<serde_json::Value>(&path) else { continue };
                collect_ids(&doc, &mut ids);
                a.details.document_id = doc["_aversum"]["id"].as_str().map(str::to_owned);
                a.details.origin_app = serde_json::from_value(doc["_aversum"]["editor"].clone()).ok();
                if let Some(channels) = doc["channels"].as_object() {
                    for rel in channels.values().filter_map(|v| v.as_str()).filter(|v| !v.is_empty()) {
                        ids.push(paths.get(rel).cloned().unwrap_or_else(|| rel.to_owned()));
                    }
                }
            } else {
                let meta = match model_metadata(&path) {
                    Ok(info) => info,
                    Err(e) => { a.details.technical = serde_json::json!({"error":e.to_string()}); continue; }
                };
                let dir = Path::new(&a.source_rel).parent().unwrap();
                for rel in meta["files"].as_array().into_iter().flatten().filter_map(|v| v.as_str()) {
                    let source = dir.join(rel).to_string_lossy().replace('\\',"/");
                    ids.push(paths.get(&source).cloned().unwrap_or(source));
                }
                a.details.technical = meta;
            }
            ids.sort();
            ids.dedup();
            a.details.detected = ids;
        }
    }

    /// Switch to a new private copy. The old source remains byte-for-byte intact.
    pub fn replace_origin(&mut self, id: &str, file: &Path) -> Result<()> {
        let i = self.row(id)?;
        let a = &self.manifest.assets[i];
        ensure!(a.status != AssetStatus::PendingApproval, "pending approval");
        let previous = self.raw_path(&a.source_rel)?;
        ensure!(file.is_file() && file.extension() == previous.extension(), "incompatible format");
        let name = file.file_name().and_then(|n| n.to_str()).context("invalid name")?;
        let hash = sha2_file(file)?;
        let rel = format!("{}/references/{}-{name}",self.manifest.paths.raw,&hash[..16]);
        let target = self.raw_path(&rel)?;
        fs::create_dir_all(target.parent().unwrap())?;
        copy_new(file,&target)?;
        let mut next = self.clone();
        let a = &mut next.manifest.assets[i];
        let old = std::mem::replace(&mut a.source_rel,rel);
        a.details.previous_paths.push(old.clone());
        a.details.provenance = old;
        a.details.modified_ns = 0;
        a.details.build_key = None;
        a.name = name.to_string();
        next.index_raw()?;
        next.save()?;
        *self = next;
        Ok(())
    }
}
