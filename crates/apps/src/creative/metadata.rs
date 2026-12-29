//! Optional metadata in otherwise unchanged native JSON objects.
use super::*;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocumentInfo {
    pub id: String,
    pub version: u32,
    pub editor: AppId,
    #[serde(default)]
    pub created_unix: u64,
    #[serde(default)]
    pub updated_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(flatten)]
    pub extra: std::collections::BTreeMap<String, serde_json::Value>,
}

impl DocumentInfo {
    pub fn new(editor: AppId) -> anyhow::Result<Self> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
        let now = now_unix();
        Ok(Self {
            id: format!("{:032x}", u128::from_be_bytes(bytes)),
            version: 1,
            editor,
            created_unix: now,
            updated_unix: now,
            project_id: None,
            extra: Default::default(),
        })
    }

    pub fn touch(&mut self, project_id: Option<String>) {
        let now = now_unix();
        if self.created_unix == 0 {
            self.created_unix = now;
        }
        self.updated_unix = now;
        if project_id.is_some() {
            self.project_id = project_id;
        }
    }

    pub fn read(bytes: &[u8], editor: AppId) -> anyhow::Result<Option<Self>> {
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') { return Ok(None); }
        #[derive(Deserialize)]
        struct Header {
            #[serde(default)]
            _aversum: Option<DocumentInfo>,
        }
        let header: Header = serde_json::from_slice(bytes)?;
        if let Some(info) = &header._aversum {
            anyhow::ensure!(info.version == 1 && info.editor == editor && !info.id.trim().is_empty(),
                "{}", t!("Formato inválido."));
        }
        Ok(header._aversum)
    }

    pub fn attach(&self, encoded: Vec<u8>) -> anyhow::Result<Vec<u8>> {
        // Insert only the header. The original codec controls numeric precision and field order.
        anyhow::ensure!(encoded.first() == Some(&b'{') && encoded.last() == Some(&b'}'), "{}", t!("Formato inválido."));
        let mut bytes = Vec::with_capacity(encoded.len() + 256);
        bytes.extend_from_slice(b"{\n  \"_aversum\": ");
        serde_json::to_writer(&mut bytes, self)?;
        if encoded[1..encoded.len() - 1].iter().any(|b| !b.is_ascii_whitespace()) { bytes.push(b','); }
        bytes.extend_from_slice(&encoded[1..]);
        Ok(bytes)
    }
}

#[test]
fn identity_survives_a_move_and_future_versions_are_refused() -> anyhow::Result<()> {
    let mut meta = DocumentInfo::new(AppId::Glifora)?;
    assert!(meta.created_unix > 0);
    let created = meta.created_unix;
    meta.touch(Some("demo".into()));
    assert_eq!(meta.created_unix, created);
    assert_eq!(meta.project_id.as_deref(), Some("demo"));
    let bytes = meta.attach(serde_json::to_vec(&creative::VectorDoc::default())?)?;
    let decoded = DocumentInfo::read(&bytes, AppId::Glifora)?.unwrap();
    assert_eq!(decoded.id, meta.id);
    assert_eq!(decoded.project_id.as_deref(), Some("demo"));
    assert!(DocumentInfo::read(&bytes, AppId::Cromel).is_err());
    assert!(DocumentInfo::read(b"{}", AppId::Glifora)?.is_none());
    // Older v1 headers without timestamps or project_id remain readable.
    let legacy = br#"{"_aversum":{"id":"legacy-1","version":1,"editor":"glifora"}}"#;
    let decoded = DocumentInfo::read(legacy, AppId::Glifora)?.unwrap();
    assert_eq!(decoded.id, "legacy-1");
    assert_eq!(decoded.created_unix, 0);
    assert!(decoded.project_id.is_none());
    meta.version += 1;
    assert!(DocumentInfo::read(&meta.attach(b"{}".to_vec())?, AppId::Glifora).is_err());
    Ok(())
}
