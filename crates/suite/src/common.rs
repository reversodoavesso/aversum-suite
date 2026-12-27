//! What most parts need: something read from Windows, tables and short texts.

use std::rc::Rc;

use gpui::{AnyElement, App, AsyncApp, Context, Div, ElementId, IntoElement, ParentElement, SharedString, Styled, WeakEntity, Window, div, px};
use kit::{
    Column, IconName, Palette, Spinner, Table, empty_state, h_flex,
    tokens::{space, typography},
    v_flex,
};
use system::drives::{Drive, DriveKind};
use crate::{Note, Part, Refusal, job};

/// Something read from Windows.
pub enum Feed<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Feed<T> {
    pub fn from(read: Result<T, impl std::fmt::Display>) -> Self {
        read.map_or_else(|e| Self::Failed(e.to_string()), Self::Ready)
    }

    pub fn get(&self) -> Option<&T> {
        if let Self::Ready(it) = self { Some(it) } else { None }
    }

    /// Fills its room with what `draw` makes of it, or with why there is nothing.
    pub fn show<E: IntoElement>(&self, icon: IconName, cx: &App, draw: impl FnOnce(&T) -> E) -> AnyElement {
        let body = match self {
            Self::Loading => h_flex().size_full().justify_center().child(Spinner::new(t!("Lendo"))).into_any_element(),
            Self::Ready(it) => draw(it).into_any_element(),
            Self::Failed(why) => empty_state(icon, t!("Não foi possível ler"), why.clone(), cx).into_any_element(),
        };
        v_flex().flex_1().min_h_0().child(body).into_any_element()
    }
}

/// Stands where a piece is missing.
pub fn not_built(icon: IconName, plan: &'static str, cx: &App) -> Div {
    empty_state(icon, t!("Ainda não foi construído"), plan, cx)
}

/// A table of texts. A column of width 0 takes the room that is left.
pub fn table(
    id: impl Into<ElementId>, label: &'static str, columns: &[(&'static str, f32)], rows: Vec<Vec<SharedString>>, selected: Option<usize>,
    select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Table {
    let columns = columns.iter().map(|&(title, w)| if w > 0. { Column::new(title).width(px(w)) } else { Column::new(title) }).collect();
    let rows = Rc::new(rows);
    Table::new(id, label, columns, rows.len(), move |row, column, _, _| {
        div().truncate().child(rows.get(row).and_then(|r| r.get(column)).cloned().unwrap_or_default())
    })
    .selected(selected)
    .on_select(select)
}

pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    typography::BODY.apply(div()).text_color(Palette::get(cx).text_muted).child(kit::prose(text))
}

pub fn row() -> Div {
    h_flex().gap(space::SM)
}

/// "Dados (D:)"
pub fn drive_name(drive: &Drive) -> String {
    let label = match drive.kind {
        _ if !drive.label.is_empty() => drive.label.as_str(),
        DriveKind::Removable => t!("Unidade USB"),
        DriveKind::Network => t!("Unidade de rede"),
        DriveKind::Optical => t!("Unidade de DVD"),
        _ => t!("Disco local"),
    };
    format!("{label} ({}:)", drive.letter)
}

/// Have Windows start something, away from the interface. `rf-win` writes its errors in the language of the code it came from, so
/// the user gets ours and the original goes to the log.
pub fn launch<P: Part, E: std::fmt::Display>(cx: &mut Context<P>, work: impl FnOnce() -> Result<(), E> + Send + 'static) {
    job(cx, move || work().map_err(|e| eprintln!("{}: {e:#}", P::INFO.id)).is_ok(), |_, started, cx| {
        if !started {
            cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não conseguiu abrir.").into())));
        }
    });
}

/// What the user chose in a file dialog of the system. `None` when they gave it up, and when it did not open, as on a Linux desktop
/// without a file chooser portal: then they are told.
pub async fn chosen<P: Part, T, E>(this: &WeakEntity<P>, asked: impl Future<Output = Result<gpui::Result<Option<T>>, E>>, cx: &mut AsyncApp) -> Option<T> {
    match asked.await {
        Ok(Ok(chosen)) => chosen,
        Ok(Err(e)) => {
            let _ = this.update(cx, |_, cx| cx.emit(Note::Refused(Refusal::Failed(tf!("A janela de escolher arquivos não abriu: {e}")))));
            None
        }
        // The program is closing.
        Err(_) => None,
    }
}

/// The crates of the file manager write their messages in Turkish and ask for the translation. These are the ones that reach the
/// other apps.
fn borrowed(text: &'static str) -> &'static str {
    match text {
        "Hızlı dosya yöneticisi" => t!("Gerenciador de arquivos rápido"),
        "Sıkıştırılmış arşiv" => t!("Arquivo compactado"),
        "Bu RAW dosyasının tam resmi okunamadı: Windows'un \"Ham Görüntü Uzantısı\" gerekli (Microsoft Store)" => t!("Para ler fotos RAW, instale a Extensão de Imagem Bruta, da Loja da Microsoft."),
        "Öğeler Geri Dönüşüm Kutusu'nda bulunamadı" => t!("Isto não está na Lixeira."),
        "Geri Dönüşüm Kutusu zamanında yanıt vermedi" => t!("A Lixeira não respondeu a tempo."),
        "pano açılamadı" => t!("A área de transferência está ocupada."),
        _ => text,
    }
}

/// Before anything of the file manager's crates is used.
pub fn translate_borrowed() {
    system::tr::set_translator(borrowed);
}

/// "1,5 GB"
pub fn size_text(bytes: u64) -> String {
    let mut n = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if n < 1024. {
            break;
        }
        (n, unit) = (n / 1024., next);
    }
    let text = if unit == "B" || n >= 100. { format!("{n:.0}") } else { format!("{n:.1}") };
    format!("{} {unit}", decimals(&text))
}

/// A number that was written with a dot, with the mark that the language has.
pub fn decimals(text: &str) -> String {
    if lang::is_native() { text.replace('.', ",") } else { text.replace('.', &lang::dates::decimal()) }
}

pub fn on_off(on: bool) -> &'static str {
    if on { t!("Ligado") } else { t!("Desligado") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_are_short() {
        assert_eq!(super::size_text(900), "900 B");
        assert_eq!(super::size_text(1536), "1,5 KB");
        assert_eq!(super::size_text(250 << 30), "250 GB");
    }
}