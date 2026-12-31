//! Native Desktop background for `--shell` mode (and isolated `--desktop-preview` smoke testing).
//!
//! Renders the user's current wallpaper and Desktop icon grid behind all normal windows (`HWND_BOTTOM`, excluded
//! from Alt+Tab) using the neutral-glass palette and Lucide 1.75 icons. All disk, shell, and image decoding work
//! runs off the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, AppContext, Bounds, Context, ElementId, ExternalPaths, FocusHandle, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Window, div, img, px, rgba, size,
};
use kit::{
    FluentBuilder as _, Icon, IconName, ListRow, Palette, ScrollArea,
    tokens::{icon, radius, space, typography},
    v_flex,
};
use rf_core::desktop::{cover::bare::Route, geom::Rect as CoreRect, items::FolderOrigin};
use rf_win::desktop::{
    items::{Folders, SystemFolders},
    registry::SystemRegistry,
    render::{Decoder, ImageDecoder},
    wallpaper,
};

/// Sort order for desktop icons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Name,
    Kind,
    Modified,
    Size,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopEntry {
    pub name: String,
    pub label: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub ext: String,
    pub size: u64,
    pub modified: u64,
}

#[derive(Clone)]
struct BackdropData {
    image: Option<Arc<RenderImage>>,
    color: Hsla,
}

#[derive(Clone)]
struct MenuState {
    at: Point<Pixels>,
    target: Option<DesktopEntry>,
}

/// Strips `.lnk` / `.url` extensions from shortcut labels just like Windows Desktop.
pub fn display_label(file_name: &str, is_dir: bool) -> String {
    if is_dir {
        return file_name.to_string();
    }
    for suffix in [".lnk", ".url"] {
        if file_name.len() > suffix.len()
            && file_name[file_name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            return file_name[..file_name.len() - suffix.len()].to_string();
        }
    }
    file_name.to_string()
}

/// Deterministic icon ordering.
pub fn sort_entries(entries: &mut [DesktopEntry], by: SortBy) {
    entries.sort_by(|a, b| match by {
        SortBy::Name => b.is_dir.cmp(&a.is_dir).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())),
        SortBy::Kind => b
            .is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.ext.cmp(&b.ext))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())),
        SortBy::Modified => b.modified.cmp(&a.modified).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())),
        SortBy::Size => b.size.cmp(&a.size).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())),
    });
}

/// Lucide icon category for a desktop entry.
pub fn icon_for(entry: &DesktopEntry) -> IconName {
    if entry.is_dir {
        return IconName::Folder;
    }
    match entry.ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" => IconName::Image,
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" => IconName::Film,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "opus" => IconName::Music,
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" => IconName::Archive,
        "pdf" => IconName::BookOpen,
        "txt" | "md" | "log" | "json" | "toml" | "yaml" | "yml" | "rs" | "js" | "ts" | "py" => IconName::FileText,
        "lnk" | "exe" | "url" => IconName::AppWindow,
        _ => IconName::File,
    }
}

/// Finds a non-colliding path in `dir` (e.g. `Nova pasta`, `Nova pasta (2)`).
pub fn next_free_name(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let first = if ext.is_empty() { dir.join(base) } else { dir.join(format!("{base}.{ext}")) };
    if !first.exists() {
        return first;
    }
    for n in 2..1000 {
        let candidate = if ext.is_empty() {
            dir.join(format!("{base} ({n})"))
        } else {
            dir.join(format!("{base} ({n}).{ext}"))
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    first
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Moves or copies a file or directory into `dest_dir` with collision-free naming.
/// Refuses dropping a directory into itself or any of its descendants.
pub fn transfer_entry(src: &Path, dest_dir: &Path, copy: bool) -> std::io::Result<PathBuf> {
    if !src.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "source does not exist"));
    }
    if !dest_dir.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "destination folder does not exist"));
    }
    if src.is_dir() {
        let src_canon = src.canonicalize().unwrap_or_else(|_| src.to_path_buf());
        let dst_canon = dest_dir.canonicalize().unwrap_or_else(|_| dest_dir.to_path_buf());
        if dst_canon == src_canon || dst_canon.starts_with(&src_canon) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot move or copy a folder into itself",
            ));
        }
    }
    let file_name = src
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid file name"))?
        .to_string_lossy();
    let target = if src.is_dir() {
        next_free_name(dest_dir, &file_name, "")
    } else if let Some((stem, ext)) = file_name.rsplit_once('.') {
        next_free_name(dest_dir, stem, ext)
    } else {
        next_free_name(dest_dir, &file_name, "")
    };
    if !copy {
        if src.parent() == Some(dest_dir) {
            return Ok(src.to_path_buf());
        }
        if std::fs::rename(src, &target).is_ok() {
            return Ok(target);
        }
    }
    if src.is_dir() {
        copy_dir_recursive(src, &target)?;
        if !copy {
            std::fs::remove_dir_all(src)?;
        }
    } else {
        std::fs::copy(src, &target)?;
        if !copy {
            std::fs::remove_file(src)?;
        }
    }
    Ok(target)
}

#[derive(Clone)]
struct DragState {
    entry: DesktopEntry,
    origin: Point<Pixels>,
    at: Point<Pixels>,
    active: bool,
    copy: bool,
}

fn load_backdrop(shell_mode: bool) -> BackdropData {
    let reg = Arc::new(SystemRegistry);
    let monitors: Vec<(String, CoreRect)> = rf_win::dock::monitors::displays()
        .into_iter()
        .map(|d| (d.name, CoreRect::new(d.info.rect.left, d.info.rect.top, d.info.rect.right, d.info.rect.bottom)))
        .collect();
    let route = if shell_mode { Route::RegistryOnly } else { Route::ComThenRegistry };
    let wall = wallpaper::current_via(route, reg, &monitors);
    let bg = wall.background;
    let color: Hsla = rgba(((bg.0 as u32) << 24) | ((bg.1 as u32) << 16) | ((bg.2 as u32) << 8) | 0xFF).into();
    let picture_path = wall.monitors.iter().find_map(|m| m.picture.as_ref());
    let image = picture_path
        .and_then(|p| ImageDecoder.decode(p).ok())
        .and_then(crate::bar::to_image);
    BackdropData { image, color }
}

fn read_folder_entries(dir: &Path, out: &mut Vec<DesktopEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size = meta.as_ref().map_or(0, |m| if is_dir { 0 } else { m.len() });
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let label = display_label(&name, is_dir);
        out.push(DesktopEntry { name, label, path, is_dir, ext, size, modified });
    }
}

fn load_entries(override_dir: Option<PathBuf>) -> (Option<PathBuf>, Vec<DesktopEntry>) {
    let mut entries = Vec::new();
    if let Some(dir) = override_dir {
        read_folder_entries(&dir, &mut entries);
        return (Some(dir), entries);
    }
    let folders = SystemFolders::new();
    let user_dir = folders.dir(FolderOrigin::User);
    if let Some(dir) = &user_dir {
        read_folder_entries(dir, &mut entries);
    }
    if let Some(pub_dir) = folders.dir(FolderOrigin::Public)
        && user_dir.as_ref() != Some(&pub_dir)
    {
        read_folder_entries(&pub_dir, &mut entries);
    }
    (user_dir, entries)
}

fn pin_to_bottom(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW,
        SetWindowPos, WS_EX_TOOLWINDOW,
    };
    let h = HWND(hwnd as _);
    // SAFETY: style and z-order calls on a window owned by this process.
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_TOOLWINDOW.0 as isize;
        let _ = SetWindowLongPtrW(h, GWL_EXSTYLE, style);
        let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

fn open_entry(entry: DesktopEntry, cx: &App) {
    let files_exe = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("current").join(format!("{}.exe", apps::SUITE))))
        .filter(|p| p.is_file());
    cx.background_executor()
        .spawn(async move {
            if entry.is_dir
                && let Some(fm) = files_exe
                && std::process::Command::new(fm).arg(&entry.path).spawn().is_ok()
            {
                return;
            }
            crate::win::open_path(&entry.path);
        })
        .detach();
}

fn open_terminal_at(dir: PathBuf, cx: &App) {
    let term = apps::beside("terminal.exe", "Terminal.exe");
    cx.background_executor()
        .spawn(async move {
            if let Some(exe) = term {
                let _ = std::process::Command::new(exe).arg(&dir).spawn();
            }
        })
        .detach();
}

pub struct DesktopView {
    preview: bool,
    override_dir: Option<PathBuf>,
    user_dir: Option<PathBuf>,
    backdrop: BackdropData,
    entries: Vec<DesktopEntry>,
    selected: Option<PathBuf>,
    sort: SortBy,
    menu: Option<MenuState>,
    drag: Option<DragState>,
    drop_target: Option<PathBuf>,
    focus: FocusHandle,
}

impl DesktopView {
    fn new(preview: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let override_dir = std::env::var_os("SUITE_DESKTOP_PREVIEW_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        if !preview {
            let hwnd = kit::hwnd(window);
            pin_to_bottom(hwnd);
            cx.observe_window_activation(window, move |_, window, _| {
                pin_to_bottom(kit::hwnd(window));
            })
            .detach();
        } else {
            focus.focus(window, cx);
        }
        let mut this = Self {
            preview,
            override_dir,
            user_dir: None,
            backdrop: BackdropData { image: None, color: rgba(0x181a1eff).into() },
            entries: Vec::new(),
            selected: None,
            sort: SortBy::Name,
            menu: None,
            drag: None,
            drop_target: None,
            focus,
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let shell_mode = !self.preview && crate::shell::is_shell();
        let override_dir = self.override_dir.clone();
        let sort = self.sort;
        let read = cx.background_spawn(async move {
            let backdrop = load_backdrop(shell_mode);
            let (user_dir, mut entries) = load_entries(override_dir);
            sort_entries(&mut entries, sort);
            (backdrop, user_dir, entries)
        });
        cx.spawn(async move |this, cx| {
            let (backdrop, user_dir, entries) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.backdrop = backdrop;
                this.user_dir = user_dir;
                this.entries = entries;
                cx.notify();
            });
        })
        .detach();
    }

    fn set_sort(&mut self, by: SortBy, cx: &mut Context<Self>) {
        self.sort = by;
        self.menu = None;
        sort_entries(&mut self.entries, by);
        cx.notify();
    }

    fn create_new(&mut self, folder: bool, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(dir) = self.user_dir.clone() else { return };
        let base: String = if folder { t!("Nova pasta").into() } else { t!("Novo documento").into() };
        let ext = if folder { "" } else { "txt" };
        let task = cx.background_spawn(async move {
            let target = next_free_name(&dir, &base, ext);
            if folder {
                let _ = std::fs::create_dir_all(&target);
            } else {
                let _ = std::fs::write(&target, b"");
            }
            target
        });
        cx.spawn(async move |this, cx| {
            let created = task.await;
            let _ = this.update(cx, |this, cx| {
                this.selected = Some(created);
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn render_menu(&self, menu: &MenuState, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        if let Some(target) = menu.target.clone() {
            let open_target = target.clone();
            rows.push(
                ListRow::new("desk-menu-open", t!("Abrir"))
                    .icon(IconName::FolderOpen)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        open_entry(open_target.clone(), cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            let term_dir = if target.is_dir {
                target.path.clone()
            } else {
                target.path.parent().map(Path::to_path_buf).or_else(|| self.user_dir.clone()).unwrap_or_else(|| PathBuf::from("."))
            };
            rows.push(
                ListRow::new("desk-menu-term-item", t!("Abrir no Terminal"))
                    .icon(IconName::Terminal)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        open_terminal_at(term_dir.clone(), cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        } else {
            rows.push(
                ListRow::new("desk-menu-new-folder", t!("Nova pasta"))
                    .icon(IconName::FolderPlus)
                    .on_click(cx.listener(|this, _, _, cx| this.create_new(true, cx)))
                    .into_any_element(),
            );
            rows.push(
                ListRow::new("desk-menu-new-text", t!("Novo documento"))
                    .icon(IconName::FilePlus)
                    .on_click(cx.listener(|this, _, _, cx| this.create_new(false, cx)))
                    .into_any_element(),
            );
            rows.push(
                ListRow::new("desk-menu-sort-name", t!("Ordenar por nome"))
                    .icon(IconName::FileText)
                    .on_click(cx.listener(|this, _, _, cx| this.set_sort(SortBy::Name, cx)))
                    .into_any_element(),
            );
            rows.push(
                ListRow::new("desk-menu-sort-kind", t!("Ordenar por tipo"))
                    .icon(IconName::LayoutGrid)
                    .on_click(cx.listener(|this, _, _, cx| this.set_sort(SortBy::Kind, cx)))
                    .into_any_element(),
            );
            rows.push(
                ListRow::new("desk-menu-sort-date", t!("Ordenar por data"))
                    .icon(IconName::Clock)
                    .on_click(cx.listener(|this, _, _, cx| this.set_sort(SortBy::Modified, cx)))
                    .into_any_element(),
            );
            rows.push(
                ListRow::new("desk-menu-sort-size", t!("Ordenar por tamanho"))
                    .icon(IconName::HardDrive)
                    .on_click(cx.listener(|this, _, _, cx| this.set_sort(SortBy::Size, cx)))
                    .into_any_element(),
            );
            if let Some(dir) = self.user_dir.clone() {
                rows.push(
                    ListRow::new("desk-menu-term", t!("Abrir no Terminal"))
                        .icon(IconName::Terminal)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            open_terminal_at(dir.clone(), cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            rows.push(
                ListRow::new("desk-menu-personalize", t!("Personalizar"))
                    .icon(IconName::Palette)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        crate::open_settings("look", cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        rows.push(
            ListRow::new("desk-menu-refresh", t!("Atualizar"))
                .icon(IconName::RefreshCw)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.refresh(cx);
                }))
                .into_any_element(),
        );

        let left = menu.at.x.max(px(12.));
        let top = menu.at.y.max(px(12.));
        v_flex()
            .id("desktop-context-menu")
            .absolute()
            .left(left)
            .top(top)
            .w(px(228.))
            .p(space::XS)
            .gap(space::XXS)
            .rounded(radius::LARGE)
            .bg(p.window)
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(rows)
    }
}

impl Render for DesktopView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let tile_bg_selected = p.selected;
        let tile_bg_hover = p.hover;

        let tiles = self.entries.iter().enumerate().map(|(i, entry)| {
            let selected = self.selected.as_ref() == Some(&entry.path);
            let is_drop_target = entry.is_dir
                && self.drag.as_ref().is_some_and(|d| d.active && d.entry.path != entry.path)
                && self.drop_target.as_ref() == Some(&entry.path);
            let click_entry = entry.clone();
            let menu_entry = entry.clone();
            let hover_path = entry.is_dir.then(|| entry.path.clone());
            let leave_path = entry.is_dir.then(|| entry.path.clone());
            let path = entry.path.clone();
            let label: SharedString = entry.label.clone().into();
            v_flex()
                .id(ElementId::Name(format!("desktop-icon-{i}").into()))
                .w(px(96.))
                .h(px(94.))
                .p(space::XS)
                .gap(space::XS)
                .items_center()
                .justify_center()
                .rounded(radius::MEDIUM)
                .when(selected, |d| d.bg(tile_bg_selected).border_1().border_color(p.border))
                .when(is_drop_target, |d| d.bg(p.accent.opacity(0.22)).border_2().border_color(p.accent))
                .hover(|s| s.bg(tile_bg_hover))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if let Some(dir) = &hover_path {
                        if *over {
                            if this.drag.as_ref().is_some_and(|d| d.active) {
                                this.drop_target = Some(dir.clone());
                                cx.notify();
                            }
                        } else if this.drop_target.as_ref() == leave_path.as_ref() {
                            this.drop_target = None;
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = None;
                        this.selected = Some(path.clone());
                        if e.click_count >= 2 {
                            this.drag = None;
                            this.drop_target = None;
                            open_entry(click_entry.clone(), cx);
                        } else {
                            this.drag = Some(DragState {
                                entry: click_entry.clone(),
                                origin: e.position,
                                at: e.position,
                                active: false,
                                copy: e.modifiers.control,
                            });
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.selected = Some(menu_entry.path.clone());
                        this.menu = Some(MenuState { at: e.position, target: Some(menu_entry.clone()) });
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .size(px(42.))
                        .rounded(radius::MEDIUM)
                        .bg(p.card)
                        .border_1()
                        .border_color(p.border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon_for(entry)).size(icon::LG).text_color(p.text)),
                )
                .child(
                    typography::CAPTION
                        .apply(div())
                        .max_w_full()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(radius::SMALL)
                        .bg(rgba(0x00000058))
                        .text_center()
                        .text_color(rgba(0xf4f4f6ff))
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(label),
                )
        });

        let grid = div()
            .id("desktop-grid")
            .size_full()
            .p(space::LG)
            .pb(px(96.))
            .flex()
            .flex_wrap()
            .content_start()
            .gap(space::SM)
            .children(tiles);

        div()
            .id("desktop-surface")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(self.backdrop.color)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => {
                        this.drag = None;
                        this.drop_target = None;
                        this.menu = None;
                        this.selected = None;
                        cx.notify();
                    }
                    "enter" => {
                        if let Some(sel) = this.selected.as_ref()
                            && let Some(entry) = this.entries.iter().find(|i| &i.path == sel).cloned()
                        {
                            open_entry(entry, cx);
                        }
                    }
                    "f5" => this.refresh(cx),
                    _ => {}
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(d) = this.drag.as_mut() else { return };
                let dx = f32::from(e.position.x - d.origin.x);
                let dy = f32::from(e.position.y - d.origin.y);
                d.at = e.position;
                d.copy = e.modifiers.control;
                if !d.active && (dx * dx + dy * dy).sqrt() >= 6.0 {
                    d.active = true;
                }
                if d.active {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let drag = this.drag.take();
                    let target = this.drop_target.take();
                    if let (Some(d), Some(dest_dir)) = (drag, target)
                        && d.active
                        && d.entry.path != dest_dir
                    {
                        let src = d.entry.path;
                        let copy = d.copy;
                        let task = cx.background_spawn(async move { transfer_entry(&src, &dest_dir, copy) });
                        cx.spawn(async move |this, cx| {
                            let _ = task.await;
                            let _ = this.update(cx, |this: &mut DesktopView, cx| this.refresh(cx));
                        })
                        .detach();
                    }
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let Some(dest_dir) = this.user_dir.clone() else { return };
                let items: Vec<PathBuf> = paths.paths().to_vec();
                let task = cx.background_spawn(async move {
                    for src in items {
                        let _ = transfer_entry(&src, &dest_dir, true);
                    }
                });
                cx.spawn(async move |this, cx| {
                    task.await;
                    let _ = this.update(cx, |this: &mut DesktopView, cx| this.refresh(cx));
                })
                .detach();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.selected = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.menu = Some(MenuState { at: e.position, target: None });
                    cx.notify();
                }),
            )
            .children(
                self.backdrop
                    .image
                    .clone()
                    .map(|pic| img(pic).absolute().inset_0().size_full().object_fit(ObjectFit::Cover)),
            )
            // Subtle neutral wash so glass icon tiles and labels stay legible over bright or dark wallpapers.
            .child(div().absolute().inset_0().bg(rgba(0x00000024)))
            .child(ScrollArea::new("desktop-scroll", grid))
            .children(self.drag.as_ref().filter(|d| d.active).map(|d| {
                let action = if d.copy { t!("Copiar") } else { t!("Mover") };
                div()
                    .absolute()
                    .left(d.at.x + px(14.))
                    .top(d.at.y + px(14.))
                    .px(space::SM)
                    .py(space::XS)
                    .rounded(radius::MEDIUM)
                    .bg(p.window)
                    .border_1()
                    .border_color(p.accent)
                    .text_color(p.text)
                    .child(typography::CAPTION.apply(div()).child(format!("{action}: {}", d.entry.label)))
            }))
            .children(self.menu.as_ref().map(|m| self.render_menu(m, cx)))
    }
}

/// Opens the native full-monitor desktop background behind all normal windows (used in `--shell` mode).
pub fn open(cx: &mut App) -> anyhow::Result<()> {
    let screen = crate::win::screen().ok_or_else(|| anyhow::anyhow!("no primary monitor"))?;
    let bounds = Bounds {
        origin: gpui::point(px(screen.left), px(screen.top)),
        size: size(px(screen.width), px(screen.height)),
    };
    let (window, _) = kit::popup(bounds, false, cx, |window, cx| cx.new(|cx| DesktopView::new(false, window, cx)))?;
    let _ = window.update(cx, |_, window, cx| {
        kit::flush(window, true, cx);
        pin_to_bottom(kit::hwnd(window));
    });
    Ok(())
}

/// Opens an isolated Desktop preview window for safe smoke testing (`--desktop-preview` + `SUITE_DATA_DIR`).
pub fn open_preview(cx: &mut App) -> anyhow::Result<()> {
    kit::open(t!("Área de trabalho"), size(px(1100.), px(680.)), cx, |window, cx| {
        cx.new(|cx| DesktopView::new(true, window, cx))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_label_strips_shortcut_extensions_only_for_files() {
        assert_eq!(display_label("Chrome.lnk", false), "Chrome");
        assert_eq!(display_label("Game.URL", false), "Game");
        assert_eq!(display_label("Notes.txt", false), "Notes.txt");
        assert_eq!(display_label("Folder.lnk", true), "Folder.lnk");
    }

    #[test]
    fn sort_entries_orders_folders_first_by_name_and_respects_other_modes() {
        let mut items = vec![
            DesktopEntry { name: "b.txt".into(), label: "b.txt".into(), path: "b.txt".into(), is_dir: false, ext: "txt".into(), size: 100, modified: 10 },
            DesktopEntry { name: "Docs".into(), label: "Docs".into(), path: "Docs".into(), is_dir: true, ext: "".into(), size: 0, modified: 5 },
            DesktopEntry { name: "a.png".into(), label: "a.png".into(), path: "a.png".into(), is_dir: false, ext: "png".into(), size: 500, modified: 20 },
        ];
        sort_entries(&mut items, SortBy::Name);
        assert_eq!(items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), vec!["Docs", "a.png", "b.txt"]);
        sort_entries(&mut items, SortBy::Size);
        assert_eq!(items[0].label, "a.png");
        sort_entries(&mut items, SortBy::Modified);
        assert_eq!(items[0].label, "a.png");
    }

    #[test]
    fn next_free_name_avoids_collisions() {
        let dir = std::env::temp_dir().join(format!("dock-desktop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let first = next_free_name(&dir, "Nova pasta", "");
        assert_eq!(first, dir.join("Nova pasta"));
        std::fs::create_dir(&first).unwrap();
        assert_eq!(next_free_name(&dir, "Nova pasta", ""), dir.join("Nova pasta (2)"));
        let doc = next_free_name(&dir, "Novo documento", "txt");
        assert_eq!(doc, dir.join("Novo documento.txt"));
        std::fs::write(&doc, b"").unwrap();
        assert_eq!(next_free_name(&dir, "Novo documento", "txt"), dir.join("Novo documento (2).txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transfer_entry_moves_copies_renames_and_refuses_self_drop() {
        let root = std::env::temp_dir().join(format!("dock-dnd-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("Sub");
        let nested = folder.join("Inner");
        std::fs::create_dir_all(&nested).unwrap();
        let file = root.join("note.txt");
        std::fs::write(&file, b"aversum").unwrap();

        // Copy with collision rename
        let copied1 = transfer_entry(&file, &folder, true).unwrap();
        assert_eq!(copied1, folder.join("note.txt"));
        assert!(file.exists());
        let copied2 = transfer_entry(&file, &folder, true).unwrap();
        assert_eq!(copied2, folder.join("note (2).txt"));

        // Move removes source
        let moved = transfer_entry(&file, &nested, false).unwrap();
        assert_eq!(moved, nested.join("note.txt"));
        assert!(!file.exists());

        // Recursive directory copy
        let other = root.join("Dest");
        std::fs::create_dir_all(&other).unwrap();
        let dir_copy = transfer_entry(&folder, &other, true).unwrap();
        assert!(dir_copy.join("Inner").join("note.txt").exists());

        // Refuse moving/copying a folder into itself or descendant
        assert!(transfer_entry(&folder, &folder, false).is_err());
        assert!(transfer_entry(&folder, &nested, true).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
