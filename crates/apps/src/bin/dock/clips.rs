//! Clipboard history panel (`Win+V`): keeps entries in memory only and never logs clipboard content.

use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use crate::{Kind, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, Global, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Subscription, Window, div,
};
use kit::{
    Button, IconButton, IconName, InputState, ListRow, Palette, ScrollArea, Segmented, empty_state, h_flex,
    search_field, text_field,
    tokens::{space, typography},
    v_flex,
};
use rf_core::cliphist::{Kept, Limits, Store};
use rf_win::cliphist::{listener::Listener, paste};

pub const WIDTH: f32 = 420.;
pub const HEIGHT: f32 = 520.;

struct ClipHistory {
    store: Arc<Mutex<Store>>,
    listener: Option<Arc<Listener>>,
    _started: Instant,
}

impl Global for ClipHistory {}

pub fn init(cx: &mut App) {
    let store = Arc::new(Mutex::new(Store::new(Limits::default())));
    let started = Instant::now();
    let listener = if crate::apart() {
        None
    } else {
        let store_bg = store.clone();
        rf_win::cliphist::listener::start(move |kept| {
            let now_ms = started.elapsed().as_millis() as u64;
            if let Ok(mut s) = store_bg.lock() {
                s.add(kept, now_ms);
            }
        })
        .ok()
        .map(Arc::new)
    };
    cx.set_global(ClipHistory { store, listener, _started: started });
}

/// Shared clipboard listener handle so emoji insertion can avoid polluting clipboard history.
pub fn listener(cx: &App) -> Option<Arc<Listener>> {
    cx.try_global::<ClipHistory>().and_then(|h| h.listener.clone())
}

pub fn foreground_hwnd() -> isize {
    // SAFETY: plain read of the active foreground window handle.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize
}

fn center_x() -> f32 {
    win::screen().map_or(640., |s| s.left + s.width * 0.5)
}

pub fn toggle_at_center(cx: &mut App) {
    toggle(center_x(), cx);
}

pub fn toggle(x: f32, cx: &mut App) {
    let target = foreground_hwnd();
    toggle_panel(Kind::Clips, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Clips::new(target, window, cx)));
}

pub fn matches_filter(kept: &Kept, kind: usize, query: &str) -> bool {
    let kind_ok = match kind {
        1 => matches!(kept, Kept::Text(_)),
        2 => matches!(kept, Kept::Image { .. }),
        3 => matches!(kept, Kept::Files { .. }),
        _ => true,
    };
    if !kind_ok {
        return false;
    }
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    match kept {
        Kept::Text(s) => s.to_lowercase().contains(&q),
        Kept::Files { paths, .. } => paths.iter().any(|p| p.to_string_lossy().to_lowercase().contains(&q)),
        Kept::Image { .. } => "imagem image".contains(&q),
    }
}

pub fn preview_text(kept: &Kept) -> String {
    match kept {
        Kept::Text(s) => {
            let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut chars = line.chars();
            let short: String = chars.by_ref().take(120).collect();
            if chars.next().is_some() { format!("{short}…") } else { short }
        }
        Kept::Image { png_or_dib, .. } => tf!("Imagem · {} KB", (png_or_dib.len() / 1024).max(1)),
        Kept::Files { paths, .. } => match paths.as_slice() {
            [] => String::new(),
            [one] => one.file_name().unwrap_or(one.as_os_str()).to_string_lossy().into_owned(),
            [first, rest @ ..] => {
                let name = first.file_name().unwrap_or(first.as_os_str()).to_string_lossy();
                tf!("{name} (+{})", rest.len())
            }
        },
    }
}

struct RowItem {
    id: u64,
    label: String,
    icon: IconName,
    pinned: bool,
    kept: Kept,
}

pub struct Clips {
    target: isize,
    search: Entity<InputState>,
    kind: usize,
    focus: FocusHandle,
    _search: Subscription,
}

impl Clips {
    pub fn new(target: isize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let search = text_field(t!("Buscar no histórico"), window, cx);
        let _search = cx.observe(&search, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        search.read(cx).focus_handle(cx).focus(window, cx);
        Self { target, search, kind: 0, focus, _search }
    }

    fn items(&self, cx: &App) -> Vec<RowItem> {
        let Some(hist) = cx.try_global::<ClipHistory>() else { return Vec::new() };
        let query = self.search.read(cx).value().to_string();
        let Ok(store) = hist.store.lock() else { return Vec::new() };
        store
            .entries()
            .filter(|e| matches_filter(&e.kept, self.kind, &query))
            .map(|e| {
                let icon = match &e.kept {
                    Kept::Text(_) => IconName::FileText,
                    Kept::Image { .. } => IconName::Image,
                    Kept::Files { .. } => IconName::Folder,
                };
                RowItem { id: e.id, label: preview_text(&e.kept), icon, pinned: e.pinned, kept: e.kept.clone() }
            })
            .collect()
    }

    fn paste_item(&self, kept: Kept, cx: &mut App) {
        let target = self.target;
        let listener = listener(cx);
        let fallback_text = match &kept {
            Kept::Text(s) => Some(s.clone()),
            _ => None,
        };
        close_panel(cx);
        if let Some(listener) = listener {
            cx.background_executor()
                .spawn(async move {
                    let _ = paste::paste(&kept, target, &listener);
                })
                .detach();
        } else if let Some(text) = fallback_text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
}

impl Render for Clips {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let items = self.items(cx);
        let total = items.len();
        let this = cx.entity();

        let body = if items.is_empty() {
            empty_state(IconName::ClipboardPaste, t!("Histórico vazio"), t!("O que você copiar aparece aqui."), cx).into_any_element()
        } else {
            let rows = items.into_iter().map(|item| {
                let id = item.id;
                let kept = item.kept;
                let this_paste = this.clone();
                let this_pin = this.clone();
                let this_del = this.clone();
                let pin_btn = IconButton::new(("clip-pin", id), IconName::Pin, if item.pinned { t!("Desafixar") } else { t!("Fixar") })
                    .selected(item.pinned)
                    .on_click(move |_, _, cx| {
                        if let Some(h) = cx.try_global::<ClipHistory>() && let Ok(mut s) = h.store.lock() {
                            s.toggle_pin(id);
                        }
                        this_pin.update(cx, |_, cx| cx.notify());
                    });
                let del_btn = IconButton::new(("clip-del", id), IconName::X, t!("Remover")).on_click(move |_, _, cx| {
                    if let Some(h) = cx.try_global::<ClipHistory>() && let Ok(mut s) = h.store.lock() {
                        s.remove(id);
                    }
                    this_del.update(cx, |_, cx| cx.notify());
                });
                h_flex()
                    .gap(space::XXS)
                    .child(
                        div().flex_1().min_w_0().child(
                            ListRow::new(("clip", id), item.label)
                                .icon(item.icon)
                                .on_click(move |_, _, cx| {
                                    let kept = kept.clone();
                                    this_paste.update(cx, |view, cx| view.paste_item(kept, cx));
                                }),
                        ),
                    )
                    .child(pin_btn)
                    .child(del_btn)
            });
            ScrollArea::new("clips-scroll", v_flex().gap(space::XXS).children(rows)).into_any_element()
        };

        v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(search_field(&self.search, t!("Limpar"), cx))
            .child(Segmented::new("clips-kind", [t!("Tudo"), t!("Textos"), t!("Imagens"), t!("Arquivos")], self.kind).on_select(kit::adapt(cx.listener(|this, i: &usize, _, cx| {
                this.kind = *i;
                cx.notify();
            }))))
            .child(div().flex_1().min_h_0().child(body))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .justify_between()
                    .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(tf!("{} itens", total)))
                    .child(
                        Button::new("clips-clear", t!("Limpar")).compact().icon(IconName::Trash).on_click(cx.listener(|_, _, _, cx| {
                            if let Some(h) = cx.try_global::<ClipHistory>() && let Ok(mut s) = h.store.lock() {
                                s.clear(true);
                            }
                            cx.notify();
                        })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn filter_and_preview_work_for_all_kinds() {
        let txt = Kept::Text("  hello\n   world  ".into());
        assert!(matches_filter(&txt, 0, "hello"));
        assert!(matches_filter(&txt, 1, "WORLD"));
        assert!(!matches_filter(&txt, 2, "hello"));
        assert_eq!(preview_text(&txt), "hello world");

        let img = Kept::Image { png_or_dib: vec![0; 2048], is_png: true };
        assert!(matches_filter(&img, 2, ""));
        assert!(!matches_filter(&img, 1, ""));

        let files = Kept::Files { paths: vec![PathBuf::from(r"C:\tmp\a.txt"), PathBuf::from(r"C:\tmp\b.txt")], move_: false };
        assert!(matches_filter(&files, 3, "a.txt"));
        assert!(!matches_filter(&files, 1, "a.txt"));
        assert!(preview_text(&files).contains("a.txt"));
    }
}
