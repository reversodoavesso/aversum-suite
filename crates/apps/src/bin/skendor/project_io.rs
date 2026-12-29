//! Native project dialogs used by the scene editor and the approval inbox.
use std::{io::Write, path::{Path, PathBuf}};
use gpui::{AppContext as _, PathPromptOptions};
use suite::prelude::*;

pub fn pick<P: Part>(window: &mut Window, cx: &mut Context<P>, act: impl FnOnce(String) -> P::Act + 'static) {
    let asked = cx.prompt_for_paths(PathPromptOptions {
        files: false, directories: true, multiple: false, prompt: Some(t!("Selecionar").into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Some(path) = chosen(&this, asked, cx).await.and_then(|v| v.into_iter().next()) else { return };
        let _ = this.update_in(cx, |this, window, cx| {
            this.send(act(path.to_string_lossy().into_owned()), window, cx);
        });
    }).detach();
}

pub fn export<P: Part>(
    window: &mut Window, cx: &mut Context<P>, root: Option<PathBuf>, name: &str,
    encode: impl FnOnce(&mut std::fs::File) -> anyhow::Result<()> + Send + 'static,
) {
    let dir = root.unwrap_or_else(|| PathBuf::from("."));
    let asked = cx.prompt_for_new_path(&dir, Some(name));
    cx.spawn_in(window, async move |this, cx| {
        let Some(path) = chosen(&this, asked, cx).await else { return };
        let result = cx.background_spawn(async move { publish(&path, encode) }).await;
        if let Err(error) = result {
            let _ = this.update(cx, |_, cx| cx.emit(Note::Refused(Refusal::Failed(format!("{error:#}")))));
        }
    }).detach();
}

fn publish(path: &Path, encode: impl FnOnce(&mut std::fs::File) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    encode(temp.as_file_mut())?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    if let Err(err) = temp.persist_noclobber(path) {
        if err.error.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::bail!("{}", t!("Escolha outro nome para não substituir o arquivo."));
        }
        return Err(err.error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_exports_leave_no_partial_output_and_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("export.json");
        assert!(publish(&dest, |f| { f.write_all(b"partial")?; anyhow::bail!("failure") }).is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        publish(&dest, |f| Ok(f.write_all(b"original")?)).unwrap();
        assert!(publish(&dest, |f| Ok(f.write_all(b"replacement")?)).is_err());
        assert_eq!(std::fs::read(dest).unwrap(), b"original");
    }
}
