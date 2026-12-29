// Drafts are separate from published assets and from the project's manifest.
use std::{fs, io, path::{Path, PathBuf}};
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use crate::{AppId, brand::META_DIR, sha2_bytes};

#[derive(Clone, Debug)]
pub struct DraftFile {
    path: PathBuf,
    revision: Option<String>,
    retention: usize,
}

fn contents(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

const KEEP: usize = 10;

fn revisions(dir: &Path) -> Result<Vec<u64>> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() { continue; }
        let name = entry.file_name();
        if let Some(stem) = name.to_str().and_then(|s| s.strip_suffix(".json"))
            && stem.len() == 20 && stem.bytes().all(|b| b.is_ascii_digit())
            && let Ok(id) = stem.parse() {
            ids.push(id);
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

fn event_origin(path: &Path) -> Option<String> {
    let event = path.with_extension("event");
    if !event.symlink_metadata().ok()?.is_file() { return None; }
    let data: serde_json::Value = serde_json::from_slice(&fs::read(event).ok()?).ok()?;
    if data["schema"] != "aversum.history.v1" { return None; }
    data["replaced_by"].as_str().map(str::to_owned)
}

pub const TEMP_PREFIX: &str = ".aversum-tmp-";

/// Remove only stale temporary files created by Aversum (never symlinks or unknown files).
pub fn cleanup_stale_temps(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    let cutoff = std::time::Duration::from_secs(3600);
    let now = std::time::SystemTime::now();
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_file() { continue; }
        let name = entry.file_name();
        let Some(text) = name.to_str() else { continue };
        if !text.starts_with(TEMP_PREFIX) { continue; }
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        if now.duration_since(modified).is_ok_and(|age| age > cutoff) && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn snapshot(dir: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut tmp = tempfile::Builder::new().prefix(TEMP_PREFIX).tempfile_in(dir)?;
    io::Write::write_all(&mut tmp, bytes)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

impl DraftFile {
    /// The caller holds the editor lock. Only prune our own numbered files after publication.
    fn archive(&self, old: &[u8], origin: &str) -> Result<Vec<PathBuf>> {
        let dir = self.path.with_extension("history");
        fs::create_dir_all(&dir)?;
        let ids = revisions(&dir)?;
        let next = ids.last().copied().unwrap_or(0).checked_add(1).context("draft revision limit")?;
        let path = dir.join(format!("{next:020}.json"));
        let event = path.with_extension("event");
        let data = serde_json::to_vec(&serde_json::json!({"schema":"aversum.history.v1","replaced_by":origin}))?;
        let prepared = snapshot(&dir, &data)?;
        snapshot(&dir, old)?.persist_noclobber(&path)?;
        prepared.persist_noclobber(event)?;
        let excess = (ids.len() + 1).saturating_sub(self.retention);
        Ok(ids.into_iter().take(excess).map(|id| dir.join(format!("{id:020}.json"))).collect())
    }

    pub fn set_retention(&mut self, count: usize) {
        self.retention = count.max(1);
    }

    /// Newest first. Legacy snapshots use the same filesystem timestamp.
    pub fn timestamps(&self) -> Result<Vec<std::time::SystemTime>> {
        let dir = self.path.with_extension("history");
        if !dir.try_exists()? { return Ok(Vec::new()); }
        revisions(&dir)?.into_iter().rev().take(self.retention)
            .map(|id| Ok(fs::metadata(dir.join(format!("{id:020}.json")))?.modified()?)).collect()
    }

    pub fn events(&self) -> Result<Vec<(std::time::SystemTime,Option<String>)>> {
        let dir = self.path.with_extension("history");
        if !dir.try_exists()? { return Ok(Vec::new()); }
        revisions(&dir)?.into_iter().rev().take(self.retention).map(|id| {
            let path = dir.join(format!("{id:020}.json"));
            let origin = event_origin(&path);
            Ok((fs::metadata(path)?.modified()?,origin))
        }).collect()
    }

    pub fn count(&self) -> Result<usize> {
        let dir = self.path.with_extension("history");
        if !dir.try_exists()? { return Ok(0); }
        Ok(revisions(&dir)?.len().min(self.retention))
    }

    /// Read an older snapshot as a candidate for a new edit. The active file stays intact.
    pub fn previous<T: DeserializeOwned>(&self, index: usize) -> Result<T> {
        let dir = self.path.with_extension("history");
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).read(true)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        ensure!(contents(&self.path)?.as_deref().map(sha2_bytes) == self.revision, "draft changed in another window");
        let id = revisions(&dir)?.into_iter().rev().nth(index).context("unknown draft revision")?;
        Ok(serde_json::from_slice(&fs::read(dir.join(format!("{id:020}.json")))?)?)
    }

    pub fn open<T: DeserializeOwned>(data: &Path, project: Option<&Path>, app: AppId) -> Result<(Self, Option<T>)> {
        let root = project.map(|p| p.join(META_DIR)).unwrap_or_else(|| data.to_owned());
        let path = root.join("drafts").join(format!("{}.json", app.id()));
        Self::open_at(path)
    }

    pub fn retention(&self) -> usize {
        self.retention
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn open_at<T: DeserializeOwned>(path: PathBuf) -> Result<(Self, Option<T>)> {
        if let Some(dir) = path.parent() {
            let _ = cleanup_stale_temps(dir);
        }
        let bytes = contents(&path).with_context(|| format!("cannot open {}", path.display()))?;
        let doc = bytes.as_deref().map(serde_json::from_slice).transpose()
            .with_context(|| format!("invalid draft: {}", path.display()))?;
        let revision = bytes.as_deref().map(sha2_bytes);
        Ok((Self { path, revision, retention: std::env::var("AVERSUM_HISTORY_LIMIT").ok()
            .and_then(|value| value.parse::<usize>().ok()).map(|n| n.clamp(1, 1000)).unwrap_or(KEEP) }, doc))
    }

    /// Serialize before taking the lock. A stale window must never replace a newer draft.
    pub fn write<T: Serialize>(&mut self, doc: &T) -> Result<()> {
        self.write_from(doc,"autosave")
    }

    pub fn write_from<T: Serialize>(&mut self, doc: &T, origin: &str) -> Result<()> {
        let bytes = serde_json::to_vec(doc)?;
        let dir = self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).read(true)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        let old = contents(&self.path)?;
        ensure!(old.as_deref().map(sha2_bytes) == self.revision, "draft changed in another window: {}", self.path.display());
        if old.as_deref() == Some(bytes.as_slice()) { return Ok(()); }
        if old.is_some() {
            ensure!(!fs::metadata(&self.path)?.permissions().readonly(), "read-only: {}", self.path.display());
        }
        let tmp = snapshot(dir, &bytes)?;
        let prune = match old { Some(data) => self.archive(&data, origin)?, None => Vec::new() };
        tmp.persist(&self.path)?;
        for path in prune {
            if event_origin(&path).is_some() { let _ = fs::remove_file(path.with_extension("event")); }
            if let Err(e) = fs::remove_file(&path) { eprintln!("cannot prune {}: {e}", path.display()); }
        }
        self.revision = Some(sha2_bytes(&bytes));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_are_scoped_by_project_and_app() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("studio");
        let open = |app, project| DraftFile::open::<Vec<u32>>(root.path(), project, app).unwrap();
        let (mut file, _) = open(AppId::Glifora, Some(&project));
        file.write(&vec![1, 2]).unwrap();
        file.write(&vec![3]).unwrap();
        assert_eq!(open(AppId::Glifora, Some(&project)).1, Some(vec![3]));
        assert_eq!(open(AppId::Glifora, None).1, None);
        assert_eq!(open(AppId::Plandra, Some(&project)).1, None);
    }

    #[test]
    fn a_stale_writer_cannot_replace_or_recreate_a_draft() {
        let root = tempfile::tempdir().unwrap();
        let open = || DraftFile::open::<u32>(root.path(), None, AppId::Tablen).unwrap();
        let (mut first, _) = open();
        let (mut second, _) = open();
        first.write(&12).unwrap();
        assert!(second.write(&13).is_err());
        assert_eq!(open().1, Some(12));
        fs::remove_file(&first.path).unwrap();
        assert!(first.write(&14).is_err());
        assert!(open().1.is_none());
    }

    #[test]
    fn invalid_json_stays_untouched() {
        let root = tempfile::tempdir().unwrap();
        let open = || DraftFile::open::<u32>(root.path(), None, AppId::Tablen);
        let (mut file, _) = open().unwrap();
        file.write(&1).unwrap();
        fs::write(&file.path, b"{").unwrap();
        assert!(open().is_err());
        assert_eq!(fs::read(&file.path).unwrap(), b"{");
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn recent_versions_survive_reopen_and_restore_without_erasing_current() {
        let root = tempfile::tempdir().unwrap();
        let open = || DraftFile::open::<u32>(root.path(), None, AppId::Glifora).unwrap();
        let (mut file, _) = open();
        file.write(&0).unwrap();
        file.write(&1).unwrap();
        let other = file.path.with_extension("history").join("notes.json");
        fs::write(&other, "keep").unwrap();
        for n in 2..=15 { file.write(&n).unwrap(); }
        file.write(&15).unwrap();
        let (mut file, current) = open();
        assert_eq!(current, Some(15));
        assert_eq!(file.previous::<u32>(0).unwrap(), 14);
        assert!(file.previous::<u32>(KEEP).is_err());
        let oldest = file.previous::<u32>(KEEP - 1).unwrap();
        assert_eq!(oldest, 5);
        assert_eq!(open().1, Some(15));
        file.write(&oldest).unwrap();
        assert_eq!(open().1, Some(5));
        assert_eq!(file.previous::<u32>(0).unwrap(), 15);
        assert_eq!(fs::read(&other).unwrap(), b"keep");
    }

    #[test]
    fn archive_failure_keeps_the_current_draft() {
        let root = tempfile::tempdir().unwrap();
        let (mut file, _) = DraftFile::open::<u32>(root.path(), None, AppId::Tablen).unwrap();
        file.write(&1).unwrap();
        fs::write(file.path.with_extension("history"), "occupied").unwrap();
        assert!(file.write(&2).is_err());
        assert_eq!(fs::read(file.path).unwrap(), b"1");
    }
}
