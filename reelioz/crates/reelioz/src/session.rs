//! A sessão de "Manter conectado", cifrada com a mesma chave que protege os segredos do banco.

use std::io::Write;
use std::path::PathBuf;

use reelix_db::secrets::{SecretBox, create_private_file};

pub struct SessionFile {
    key: PathBuf,
    path: PathBuf,
}

impl SessionFile {
    /// Fica na mesma pasta da chave do servidor.
    pub fn beside(key: PathBuf) -> Self {
        Self { path: key.with_file_name("desktop-session"), key }
    }

    pub fn load(&self) -> Option<String> {
        let sealed = std::fs::read_to_string(&self.path).ok()?;
        SecretBox::load_or_create(&self.key).ok()?.decrypt(sealed.trim()).ok()
    }

    /// Sem conseguir gravar, o próximo uso só pede a senha de novo.
    pub fn save(&self, cookie: &str) {
        self.clear();
        let Some(sealed) = SecretBox::load_or_create(&self.key).ok().and_then(|b| b.encrypt(cookie).ok()) else {
            return;
        };
        if let Ok(mut file) = create_private_file(&self.path) {
            let _ = file.write_all(sealed.as_bytes());
        }
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_is_sealed_on_disk_and_can_be_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let file = SessionFile::beside(dir.path().join("secret.key"));
        assert_eq!(file.load(), None);
        file.save("token-em-claro");
        assert!(!std::fs::read_to_string(&file.path).unwrap().contains("token-em-claro"));
        assert_eq!(file.load().as_deref(), Some("token-em-claro"));
        file.clear();
        assert_eq!(file.load(), None);
    }
}
