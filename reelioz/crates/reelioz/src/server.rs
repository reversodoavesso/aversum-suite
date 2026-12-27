//! O servidor Reelix dentro do processo do app: sem porta, sem página web, sem console.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use reelix_server::config::{CliOverrides, Config};
use tokio::runtime::Handle;
use tokio::sync::{oneshot, watch};

use crate::api::Stage;

/// Quanto o fechamento espera os trabalhos em andamento terminarem.
const STOP_GRACE: Duration = Duration::from_secs(15);

/// Pasta de dados padrão do app, por usuário.
pub fn default_data_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("Reelioz").join("data");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".reelioz").join("data");
    }
    PathBuf::from("data")
}

pub struct Embedded {
    pub stage: watch::Receiver<Stage>,
    pub secret_key: Option<PathBuf>,
    thread: Option<JoinHandle<()>>,
    _lock: Option<File>,
}

/// Dois servidores no mesmo banco rodariam cada tarefa duas vezes.
fn lock(dir: &Path) -> Result<File, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("não foi possível criar {}: {e}", dir.display()))?;
    let file = File::create(dir.join("desktop.lock")).map_err(|e| e.to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err("o Reelioz já está aberto com esta pasta de dados".into()),
        Err(TryLockError::Error(e)) => Err(e.to_string()),
    }
}

fn prepare(dir: PathBuf) -> Result<(File, Config), String> {
    let lock = lock(&dir)?;
    let overrides = CliOverrides { config: None, data_dir: Some(dir), port: None, bind: None };
    let config = Config::load(&overrides).map_err(|e| format!("configuração inválida: {e}"))?;
    Ok((lock, config))
}

/// Inicia o servidor em segundo plano. Falhas chegam por `stage`, para a janela mostrar.
pub fn start(dir: PathBuf, runtime: Handle) -> Embedded {
    let (tx, stage) = watch::channel(Stage::Starting);
    let (lock, config) = match prepare(dir) {
        Ok(ready) => ready,
        Err(e) => {
            tx.send_replace(Stage::Failed(e));
            return Embedded { stage, secret_key: None, thread: None, _lock: None };
        }
    };
    let secret_key = Some(config.secret_key_file.clone());
    let thread = std::thread::Builder::new().name("reelix-server".into()).spawn(move || {
        runtime.block_on(async move {
            let (ready, router) = oneshot::channel();
            let announce = async {
                if let Ok(router) = router.await {
                    tx.send_replace(Stage::Ready(router));
                }
            };
            let (result, ()) = tokio::join!(reelix_server::server::run_embedded(config, ready), announce);
            tx.send_replace(Stage::Failed(match result {
                Ok(()) => "o servidor foi encerrado".into(),
                Err(e) => format!("{e:#}"),
            }));
        });
    });
    Embedded { stage, secret_key, thread: thread.ok(), _lock: Some(lock) }
}

impl Embedded {
    /// Para os trabalhos e fecha o banco antes de o processo terminar.
    pub fn stop(mut self) {
        reelix_server::lifecycle::shutdown_token().cancel();
        let Some(thread) = self.thread.take() else { return };
        let started = Instant::now();
        while !thread.is_finished() && started.elapsed() < STOP_GRACE {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_folder_belongs_to_one_app_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let first = lock(dir.path()).unwrap();
        assert!(lock(dir.path()).unwrap_err().contains("já está aberto"));
        drop(first);
        assert!(lock(dir.path()).is_ok());
    }
}
