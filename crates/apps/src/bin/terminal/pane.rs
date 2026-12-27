//! One shell and the grid of cells it writes on.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::{StreamExt, channel::mpsc};
use gpui::{
    App, AppContext, Bounds, BorderStyle, ClipboardItem, Context, Corners, CursorStyle, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight, Hsla, ImageFrame, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    RenderImage, Role, ScrollEvent, ShapedLine, SharedString, Size, StatefulInteractiveElement, StrikethroughStyle, Styled, Subscription, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill, font, outline, point, px, size,
};
use kit::{Button, ButtonKind, FluentBuilder as _, IconName, Palette, empty_state, h_flex, style, tokens::{radius, space, typography}, v_flex};
use librio::{
    Action, ClipboardType, ColorRgb, CursorShape, Engine, ImageLayer, ImageProtocol, Key, KeyAction, KeyEvent, Modifiers,
    RenderState, SelectionKind, Side, StyleFlags, Surface, SurfaceDelegate, SurfaceDesc, SurfaceId,
};

use crate::{colors, shells::Shell};

const HISTORY: usize = 10_000;
const TEXT: f32 = 14.;

/// Start line and column, end line and column. Lines count from the first one of the session.
pub type Hit = (u64, u16, u64, u16);

pub enum PaneEvent {
    /// The title or the bell changed.
    Changed,
    Focused,
    Closed,
}

enum News {
    Draw,
    Title(String),
    Bell,
    Copy(String),
    Closed,
}

/// Called by the engine on its own thread.
struct Ear {
    say: mpsc::UnboundedSender<News>,
    dark: Arc<AtomicBool>,
}

impl SurfaceDelegate for Ear {
    fn wakeup(&self, _: SurfaceId) {
        let _ = self.say.unbounded_send(News::Draw);
    }

    fn action(&self, _: SurfaceId, action: Action) {
        let _ = self.say.unbounded_send(match action {
            Action::SetTitle { title, .. } => News::Title(title),
            Action::RingBell => News::Bell,
            _ => return,
        });
    }

    fn clipboard_write(&self, _: SurfaceId, _: ClipboardType, text: String) {
        let _ = self.say.unbounded_send(News::Copy(text));
    }

    fn close_surface(&self, _: SurfaceId) {
        let _ = self.say.unbounded_send(News::Closed);
    }

    fn color(&self, _: SurfaceId, index: usize) -> Option<ColorRgb> {
        colors::answer(index, self.dark.load(Ordering::Relaxed))
    }
}

struct Session {
    surface: Arc<Surface>,
    state: RenderState,
}

enum Stage {
    /// Waits for the first layout, which tells how many cells there are.
    New,
    Starting,
    Running(Session),
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grid {
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    cols: u16,
    rows: u16,
}

impl Grid {
    fn new(bounds: Bounds<Pixels>, cell: Size<Pixels>) -> Self {
        let count = |room: Pixels, one: Pixels, least: f32| (room / one).floor().clamp(least, 2000.) as u16;
        Self { bounds, cell, cols: count(bounds.size.width, cell.width, 2.), rows: count(bounds.size.height, cell.height, 1.) }
    }

    fn at(&self, line: usize, col: usize) -> Point<Pixels> {
        self.bounds.origin + point(self.cell.width * col as f32, self.cell.height * line as f32)
    }

    fn rect(&self, line: usize, cols: Range<usize>) -> Bounds<Pixels> {
        Bounds { origin: self.at(line, cols.start), size: size(self.cell.width * cols.len() as f32, self.cell.height) }
    }

    /// The cell under the pointer, and which half of it. Outside, the nearest one.
    fn cell_at(&self, p: Point<Pixels>) -> (u16, u16, Side) {
        let x = ((p.x - self.bounds.origin.x) / self.cell.width).clamp(0., f32::from(self.cols) - 0.01);
        let y = ((p.y - self.bounds.origin.y) / self.cell.height).clamp(0., f32::from(self.rows) - 0.01);
        (y as u16, x as u16, if x.fract() < 0.5 { Side::Left } else { Side::Right })
    }
}

/// Neighbouring cells that are drawn alike.
struct Batch {
    line: usize,
    col: usize,
    cells: usize,
    text: String,
    look: Look,
    /// Letters that take one cell each and can be joined.
    plain: bool,
}

#[derive(Clone, PartialEq)]
struct Look {
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: Option<UnderlineStyle>,
    strike: Option<StrikethroughStyle>,
}

struct Picture {
    layer: ImageLayer,
    visible: Bounds<Pixels>,
    whole: Bounds<Pixels>,
    image: Arc<RenderImage>,
}

/// One drawing of the grid.
#[derive(Default)]
struct Frame {
    cell: Size<Pixels>,
    fills: Vec<(Bounds<Pixels>, Hsla)>,
    marks: Vec<(Bounds<Pixels>, Hsla)>,
    lines: Vec<(Point<Pixels>, ShapedLine)>,
    pictures: Vec<Picture>,
    hollow: Option<(Bounds<Pixels>, Hsla)>,
}

struct Link {
    line: u16,
    cols: Range<usize>,
    target: String,
}

pub struct Pane {
    pub shell: Shell,
    folder: Option<String>,
    focus: FocusHandle,
    stage: Stage,
    grid: Grid,
    /// Set by the window, for all panes.
    pub zoom: f32,
    family: SharedString,
    title: String,
    pub rang: bool,
    dark: Arc<AtomicBool>,
    /// Words an input method has not finished.
    marked: String,
    /// Where the button went down, when the program does not want the mouse.
    dragging: bool,
    held: Option<u8>,
    wheel: f32,
    link: Option<Link>,
    images: HashMap<(bool, u64), (u64, Arc<RenderImage>)>,
    pub hits: Vec<Hit>,
    pub hit: usize,
    /// Text of many lines that waits for a yes: each line would run at once.
    paste: Option<String>,
    _subs: [Subscription; 1],
}

impl EventEmitter<PaneEvent> for Pane {}

impl Focusable for Pane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn mods(m: gpui::Modifiers) -> Modifiers {
    let mut out = Modifiers::empty();
    out.set(Modifiers::SHIFT, m.shift);
    out.set(Modifiers::CTRL, m.control);
    out.set(Modifiers::ALT, m.alt);
    out.set(Modifiers::SUPER, m.platform);
    out
}

fn key_of(name: &str) -> Option<Key> {
    Some(match name {
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        "space" => Key::Char(' '),
        _ => {
            let mut chars = name.chars();
            match (chars.next()?, chars.as_str()) {
                (c, "") => Key::Char(c),
                ('f', n) => Key::F(n.parse().ok().filter(|n| (1..=24).contains(n))?),
                _ => return None,
            }
        }
    })
}

/// What a key means for the engine. None leaves it to the text input, which knows dead keys, AltGr and input methods.
fn encode(e: &KeyDownEvent) -> Option<KeyEvent> {
    let m = e.keystroke.modifiers;
    let key = key_of(&e.keystroke.key)?;
    if e.prefer_character_input || (matches!(key, Key::Char(_)) && !m.control && !m.alt) {
        return None;
    }
    let text = matches!(key, Key::Char(_)).then(|| e.keystroke.key_char.clone()).flatten();
    Some(KeyEvent {
        action: if e.is_held { KeyAction::Repeat } else { KeyAction::Press },
        key: Some(key),
        mods: mods(m),
        text: text.filter(|_| !m.control),
        ..KeyEvent::default()
    })
}

/// Half and quarter blocks are filled exactly, so that they meet with no gap: left, top, width and height in the cell.
fn block(c: char) -> Option<[f32; 4]> {
    let eighths = |from: char| (c as u32 - from as u32 + 1) as f32 / 8.;
    Some(match c {
        '▀' => [0., 0., 1., 0.5],
        '▁'..='█' => { let h = eighths('▁'); [0., 1. - h, 1., h] }
        '▉'..='▏' => [0., 0., 1. - eighths('▉'), 1.],
        '▐' => [0.5, 0., 0.5, 1.],
        '▔' => [0., 0., 1., 0.125],
        '▕' => [0.875, 0., 0.125, 1.],
        '▖' => [0., 0.5, 0.5, 0.5],
        '▗' => [0.5, 0.5, 0.5, 0.5],
        '▘' => [0., 0., 0.5, 0.5],
        '▝' => [0.5, 0., 0.5, 0.5],
        _ => return None,
    })
}

/// Letters with a sure width. Others may come from another font and are placed one by one.
fn is_plain(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{a1}'..='\u{ac}' | '\u{ae}'..='\u{17f}' | '\u{2500}'..='\u{257f}')
}

/// What was written to be hidden stays out.
fn text_of(state: &RenderState) -> String {
    let line = |line: usize| {
        let mut out = String::new();
        for col in 0..state.columns() {
            let Some(square) = state.square(line, col) else { continue };
            if square.is_spacer() || square.is_leading_spacer() {
                continue;
            }
            if state.style_at(line, col, square).flags.contains(StyleFlags::HIDDEN) || square.is_bg_only() {
                out.push(' ');
            } else if let Some(cluster) = state.cell_cluster_text(line, col) {
                out.push_str(&cluster);
            } else {
                out.push(Some(square.c()).filter(|c| !c.is_control()).unwrap_or(' '));
            }
        }
        out.truncate(out.trim_end().len());
        out
    };
    let mut lines: Vec<_> = (0..state.lines()).map(line).collect();
    lines.truncate(lines.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1));
    lines.join("\n")
}

/// Addresses that a click may open. Others, such as `file:`, could start a program.
fn opens(target: &str) -> bool {
    let target = target.to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|s| target.starts_with(s))
}

impl Pane {
    pub fn new(shell: Shell, folder: Option<String>, zoom: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let names = cx.text_system().all_font_names();
        let family = ["Cascadia Mono", "Consolas"].into_iter().find(|n| names.iter().any(|f| f == n)).unwrap_or("Courier New");
        let _subs = [cx.on_focus(&focus, window, |this, _, cx| {
            this.rang = false;
            cx.emit(PaneEvent::Focused);
            cx.notify();
        })];
        Self {
            title: shell.name.clone(),
            shell,
            folder,
            focus,
            stage: Stage::New,
            grid: Grid::default(),
            zoom,
            family: family.into(),
            rang: false,
            dark: Arc::default(),
            marked: String::new(),
            dragging: false,
            held: None,
            wheel: 0.,
            link: None,
            images: HashMap::new(),
            hits: Vec::new(),
            hit: 0,
            paste: None,
            _subs,
        }
    }

    pub fn title(&self) -> SharedString {
        self.title.clone().into()
    }

    pub fn surface(&self) -> Option<Arc<Surface>> {
        match &self.stage {
            Stage::Running(s) => Some(s.surface.clone()),
            _ => None,
        }
    }

    /// Where a new tab beside this one starts.
    pub fn folder(&self) -> Option<String> {
        self.surface().and_then(|s| s.working_dir()).filter(|d| !d.starts_with('/')).or_else(|| self.folder.clone())
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Starting;
        let (say, heard) = mpsc::unbounded();
        let ear = Arc::new(Ear { say, dark: self.dark.clone() });
        let (g, scale) = (self.grid, 1.);
        let env = [("COLORTERM", "truecolor"), ("TERM_PROGRAM", apps::SUITE)];
        let desc = SurfaceDesc {
            shell: Some(self.shell.command.clone()),
            working_dir: self.folder.clone(),
            cols: g.cols,
            rows: g.rows,
            pixel_width: pixels(g.cols, g.cell.width, scale),
            pixel_height: pixels(g.rows, g.cell.height, scale),
            scrollback: HISTORY,
            env: env.map(|(k, v)| (k.to_string(), v.to_string())).into(),
            ..SurfaceDesc::default()
        };
        cx.spawn(async move |this, cx| {
            let made = cx.background_spawn(async move { Engine::new(ear).create_surface(&desc).map_err(|e| e.to_string()) }).await;
            let ready = this.update(cx, |this, cx| {
                this.stage = match made {
                    Ok(surface) => Stage::Running(Session { state: RenderState::new(&surface), surface: Arc::new(surface) }),
                    Err(e) => Stage::Failed(e),
                };
                // The window may have changed size meanwhile.
                this.grid.cols = 0;
                cx.notify();
            });
            if ready.is_err() {
                return;
            }
            let mut heard = heard.ready_chunks(256);
            while let Some(news) = heard.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn hear(&mut self, news: Vec<News>, cx: &mut Context<Self>) {
        for one in news {
            match one {
                News::Draw => {}
                News::Title(title) => {
                    // Windows shells name themselves by their whole path until something better comes.
                    let own = title.is_empty() || title.to_ascii_lowercase().ends_with(".exe");
                    self.title = if own { self.shell.name.clone() } else { title };
                    cx.emit(PaneEvent::Changed);
                }
                News::Bell => {
                    self.rang = true;
                    cx.emit(PaneEvent::Changed);
                }
                News::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                News::Closed => cx.emit(PaneEvent::Closed),
            }
        }
        cx.notify();
    }

    fn cell(&self, window: &Window) -> (Font, Pixels, Size<Pixels>) {
        let face = Font { features: FontFeatures::disable_ligatures(), ..font(self.family.clone()) };
        let text = window.text_system();
        let height = px(TEXT * self.zoom * style::current().text_scale());
        let id = text.resolve_font(&face);
        let width = text.advance(id, height, 'm').map_or(height * 0.6, |a| a.width);
        // Whole pixels of the screen, so that fills of neighbouring cells meet.
        let scale = window.scale_factor();
        let whole = |v: Pixels| px((f32::from(v) * scale).round().max(1.) / scale);
        (face, height, size(whole(width), whole(text.ascent(id, height) + text.descent(id, height).abs())))
    }

    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Frame {
        let p = Palette::get(cx);
        self.dark.store(p.dark, Ordering::Relaxed);
        let (face, height, cell) = self.cell(window);
        let grid = Grid::new(bounds, cell);
        let resized = (grid.cols, grid.rows, grid.cell) != (self.grid.cols, self.grid.rows, self.grid.cell);
        self.grid = grid;
        if matches!(self.stage, Stage::New) {
            self.start(cx);
        }
        let Stage::Running(session) = &mut self.stage else { return Frame::default() };
        if resized {
            session.surface.resize(grid.cols, grid.rows, pixels(grid.cols, cell.width, 1.), pixels(grid.rows, cell.height, 1.));
        }
        session.state.update();
        let state = &session.state;
        let focused = self.focus.is_focused(window) && window.is_window_active();
        let mut frame = Frame { cell, ..Frame::default() };

        let cursor = state.cursor_visible().then(|| state.cursor());
        let solid = cursor.filter(|_| focused && state.cursor_shape() == CursorShape::Block && self.marked.is_empty());
        let mut batches: Vec<Batch> = Vec::new();
        for line in 0..state.lines().min(usize::from(grid.rows)) {
            let mut fill: Option<(Range<usize>, Hsla)> = None;
            for col in 0..state.columns().min(usize::from(grid.cols)) {
                let Some(square) = state.square(line, col) else { continue };
                let style = state.style_at(line, col, square);
                let mut paint = colors::paint(&style, state.term_colors(), &p);
                if solid == Some((line, col)) {
                    paint = colors::Paint { text: p.on_accent, ground: Some(p.accent) };
                }
                match (&mut fill, paint.ground) {
                    (Some((cols, color)), Some(ground)) if *color == ground => cols.end = col + 1,
                    (last, ground) => {
                        if let Some((cols, color)) = last.take() {
                            frame.fills.push((grid.rect(line, cols), color));
                        }
                        *last = ground.map(|g| (col..col + 1, g));
                    }
                }
                if square.is_spacer() || square.is_leading_spacer() {
                    continue;
                }
                let c = if square.is_bg_only() { ' ' } else { Some(square.c()).filter(|c| !c.is_control()).unwrap_or(' ') };
                if let Some([x, y, w, h]) = block(c) {
                    let at = grid.at(line, col) + point(cell.width * x, cell.height * y);
                    frame.marks.push((Bounds { origin: at, size: size(cell.width * w, cell.height * h) }, paint.text));
                    continue;
                }
                let linked = self.link.as_ref().is_some_and(|l| usize::from(l.line) == line && l.cols.contains(&col));
                let flags = style.flags;
                let lined = flags.intersects(StyleFlags::ALL_UNDERLINES) || linked;
                let look = Look {
                    color: paint.text,
                    bold: flags.contains(StyleFlags::BOLD),
                    italic: flags.contains(StyleFlags::ITALIC),
                    underline: lined.then(|| UnderlineStyle { thickness: px(1.), color: Some(paint.text), wavy: flags.contains(StyleFlags::UNDERCURL) }),
                    strike: flags.contains(StyleFlags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.), color: Some(paint.text) }),
                };
                let cluster = state.cell_cluster_text(line, col);
                let plain = cluster.is_none() && is_plain(c);
                if let Some(last) = batches.last_mut()
                    && (last.plain && plain && last.line == line && last.col + last.cells == col && last.look == look)
                {
                    last.text.push(c);
                    last.cells += 1;
                } else if c != ' ' || look.underline.is_some() || look.strike.is_some() {
                    batches.push(Batch { line, col, cells: 1, text: cluster.unwrap_or_else(|| c.into()), look, plain });
                }
            }
            if let Some((cols, color)) = fill {
                frame.fills.push((grid.rect(line, cols), color));
            }
        }

        let wash = |a: f32| Hsla { a, ..p.accent };
        if let Some(s) = state.selection() {
            for line in s.start_line..=s.end_line {
                let from = if s.is_block || line == s.start_line { s.start_col } else { 0 };
                let to = if s.is_block || line == s.end_line { s.end_col } else { grid.cols.saturating_sub(1) };
                frame.fills.push((grid.rect(line.into(), from.min(to).into()..usize::from(to.max(from)) + 1), wash(0.28)));
            }
        }
        if !self.hits.is_empty() {
            let top = state.first_line();
            for (i, &(l0, c0, l1, c1)) in self.hits.iter().enumerate() {
                for line in l0..=l1 {
                    let seen = line as i64 - top;
                    if (0..i64::from(grid.rows)).contains(&seen) {
                        let from = if line == l0 { c0 } else { 0 };
                        let to = if line == l1 { c1 } else { grid.cols.saturating_sub(1) };
                        let color = Hsla { a: if i == self.hit { 0.55 } else { 0.25 }, ..p.warning };
                        frame.fills.push((grid.rect(seen as usize, from.into()..usize::from(to) + 1), color));
                    }
                }
            }
        }

        let shape = |text: String, look: &Look, forced: bool| {
            let run = TextRun {
                len: text.len(),
                font: Font {
                    weight: if look.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                    style: if look.italic { FontStyle::Italic } else { FontStyle::Normal },
                    ..face.clone()
                },
                color: look.color,
                background_color: None,
                underline: look.underline,
                strikethrough: look.strike,
            };
            window.text_system().shape_line(text.into(), height, &[run], forced.then_some(cell.width))
        };
        for b in batches {
            let shaped = shape(b.text, &b.look, b.plain);
            frame.lines.push((grid.at(b.line, b.col), shaped));
        }

        if let Some((line, col)) = cursor.filter(|(line, _)| *line < usize::from(grid.rows)) {
            let col = col.min(usize::from(grid.cols) - 1);
            let rect = grid.rect(line, col..col + 1);
            if !self.marked.is_empty() {
                let look = Look { color: p.text, bold: false, italic: false, underline: Some(UnderlineStyle { thickness: px(1.), color: Some(p.accent), wavy: false }), strike: None };
                let shaped = shape(self.marked.clone(), &look, false);
                frame.fills.push((Bounds { origin: rect.origin, size: size(shaped.width(), cell.height) }, p.card));
                frame.lines.push((rect.origin, shaped));
            } else if !focused {
                frame.hollow = Some((rect, p.accent));
            } else {
                match state.cursor_shape() {
                    CursorShape::Beam => frame.marks.push((Bounds { size: size(px(2.), cell.height), ..rect }, p.accent)),
                    CursorShape::Underline => {
                        let origin = rect.origin + point(px(0.), cell.height - px(2.));
                        frame.marks.push((Bounds { origin, size: size(cell.width, px(2.)) }, p.accent));
                    }
                    _ => {}
                }
            }
        }

        // Where the view is in the history, while it is not at the end.
        let (offset, seen) = (state.display_offset() as f32, f32::from(grid.rows));
        if offset > 0. {
            let all = session.surface.history_size() as f32 + seen;
            let tall = (bounds.size.height * (seen / all)).max(px(24.));
            let top = (bounds.size.height - tall) * (1. - offset / (all - seen).max(1.));
            let origin = point(bounds.right() - px(4.), bounds.top() + top);
            frame.marks.push((Bounds { origin, size: size(px(4.), tall) }, p.text_faint));
        }

        let mut kept = HashMap::new();
        for i in 0..state.image_count() {
            let Some(placed) = state.image_placement(i, cell.width.into(), cell.height.into()) else { continue };
            let key = (placed.protocol == ImageProtocol::Kitty, placed.image_id);
            let known = kept.get(&key).or_else(|| self.images.get(&key)).filter(|(stamp, _)| *stamp == placed.image_stamp).cloned();
            let Some(held) = known.or_else(|| Some((placed.image_stamp, picture(state, placed.protocol, placed.image_id)?))) else { continue };
            kept.insert(key, held.clone());
            let at = placed.geometry;
            let visible = Bounds { origin: bounds.origin + point(px(at.x), px(at.y)), size: size(px(at.width), px(at.height)) };
            let [u0, v0, u1, v1] = at.source_rect;
            if u1 <= u0 || v1 <= v0 {
                continue;
            }
            let full = size(visible.size.width / (u1 - u0), visible.size.height / (v1 - v0));
            let whole = Bounds { origin: visible.origin - point(full.width * u0, full.height * v0), size: full };
            frame.pictures.push(Picture { layer: placed.layer, visible, whole, image: held.1 });
        }
        for (key, (stamp, image)) in std::mem::replace(&mut self.images, kept) {
            if self.images.get(&key).is_none_or(|(now, _)| *now != stamp) {
                cx.drop_image(image, Some(window));
            }
        }
        frame
    }

    /// The lines on the screen, without those above it.
    pub fn shown(&mut self) -> Option<String> {
        let Stage::Running(session) = &mut self.stage else { return None };
        session.state.update();
        Some(text_of(&session.state))
    }

    /// Writes one line where the user writes, and leaves the Enter to them.
    pub fn suggest(&mut self, line: &str, cx: &mut Context<Self>) {
        if let Some(surface) = self.surface() {
            surface.paste(line);
        }
        cx.notify();
    }

    /// A program fills the screen, such as an editor, where each letter may be an order.
    pub fn filled(&self) -> bool {
        self.surface().is_some_and(|s| s.mode_bits() & 1 << 2 != 0)
    }

    fn write(&mut self, event: &KeyEvent) -> bool {
        self.surface().is_some_and(|s| s.key(event))
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The input method is still using the keys.
        if !self.marked.is_empty() {
            return;
        }
        let m = e.keystroke.modifiers;
        let done = match (e.keystroke.key.as_str(), m.control, m.shift, m.alt) {
            ("c", true, true, false) => self.copy(cx) || true,
            ("c", true, false, false) if self.copy(cx) => true,
            ("v", true, _, false) | ("insert", false, true, false) => {
                self.paste(cx);
                true
            }
            ("pageup", false, true, false) => self.scroll(i32::from(self.grid.rows), cx),
            ("pagedown", false, true, false) => self.scroll(-i32::from(self.grid.rows), cx),
            _ => encode(e).is_some_and(|event| self.write(&event)),
        };
        if done {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// False when nothing is selected.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(surface) = self.surface() else { return false };
        let Some(text) = surface.selection_text().filter(|t| !t.is_empty()) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        surface.selection_clear();
        cx.notify();
        true
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
        let Some(surface) = self.surface() else { return };
        // A program that marks what was pasted does not run it.
        let marks = surface.mode_bits() & 1 << 3 != 0;
        if !marks && text.trim_end().contains('\n') {
            self.paste = Some(text);
        } else {
            surface.paste(&text);
        }
        cx.notify();
    }

    fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(text), true, Some(surface)) = (self.paste.take(), yes, self.surface()) {
            surface.paste(&text);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn scroll(&mut self, lines: i32, cx: &mut Context<Self>) -> bool {
        if let Some(surface) = self.surface() {
            surface.scroll(lines);
        }
        cx.notify();
        true
    }

    /// Bring the current hit into view.
    pub fn show_hit(&mut self, cx: &mut Context<Self>) {
        if let (Stage::Running(s), Some(hit)) = (&self.stage, self.hits.get(self.hit)) {
            s.surface.reveal(hit.0);
        }
        cx.notify();
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(surface) = self.surface() else { return };
        let (line, col, side) = self.grid.cell_at(e.position);
        let button = match e.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        if button == 0 && e.modifiers.control
            && let Some(link) = &self.link
        {
            cx.open_url(&link.target);
            return;
        }
        if surface.mouse_button(col, line, button, true, mods(e.modifiers)) {
            self.held = Some(button);
        } else if button == 0 {
            let kind = match e.click_count {
                2 => SelectionKind::Word,
                n if n >= 3 => SelectionKind::Line,
                _ if e.modifiers.alt => SelectionKind::Block,
                _ => SelectionKind::Simple,
            };
            surface.selection_begin(line.into(), col.into(), kind, side);
            self.dragging = true;
        } else if button == 2 && !self.copy(cx) {
            self.paste(cx);
        }
        cx.notify();
    }

    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(surface) = self.surface() else { return };
        let (line, col, side) = self.grid.cell_at(e.position);
        if self.dragging && e.dragging() {
            // Past an edge the history moves too.
            let over = if e.position.y < self.grid.bounds.top() { 1 } else if e.position.y > self.grid.bounds.bottom() { -1 } else { 0 };
            if over != 0 {
                surface.scroll(over);
            }
            surface.selection_update(line.into(), col.into(), side);
            return cx.notify();
        }
        let link = e.modifiers.control.then(|| self.link_at(line, col)).flatten();
        if link.is_some() != self.link.is_some() || link.as_ref().is_some_and(|l| self.link.as_ref().is_none_or(|o| o.line != l.line || o.cols != l.cols)) {
            self.link = link;
            cx.notify();
        }
        surface.mouse_motion(col, line, self.held.unwrap_or(3), mods(e.modifiers));
    }

    fn up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        if let (Some(button), Some(surface)) = (self.held.take(), self.surface()) {
            let (line, col, _) = self.grid.cell_at(e.position);
            surface.mouse_button(col, line, button, false, mods(e.modifiers));
        }
        cx.notify();
    }

    fn link_at(&self, line: u16, col: u16) -> Option<Link> {
        let Stage::Running(s) = &self.stage else { return None };
        let (l, c) = (usize::from(line), usize::from(col));
        let marked = s.state.link_at(l, c).map(|t| {
            let (from, to) = s.state.link_run(l, c).unwrap_or((c, c));
            Link { line, cols: from..to + 1, target: t.into() }
        });
        marked
            .or_else(|| s.surface.url_at(line, col).map(|(target, from, to)| Link { line, cols: from.into()..usize::from(to) + 1, target }))
            .filter(|l| opens(&l.target))
    }

    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // With Ctrl the window changes the size of the text.
        if e.modifiers.control || self.grid.cell.height <= px(0.) {
            return;
        }
        let Some(surface) = self.surface() else { return };
        self.wheel += e.delta.pixel_delta(self.grid.cell.height).y / self.grid.cell.height;
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        if lines != 0. {
            let (line, col, _) = self.grid.cell_at(e.position);
            surface.scroll_wheel(lines as i32, col, line, mods(e.modifiers));
            cx.notify();
        }
    }
}

fn pixels(cells: u16, one: Pixels, scale: f32) -> u16 {
    (f32::from(cells) * f32::from(one) * scale).round() as u16
}

fn picture(state: &RenderState, protocol: ImageProtocol, id: u64) -> Option<Arc<RenderImage>> {
    let (w, h, _) = state.image_info(protocol, id)?;
    let mut data = vec![0; w * h * 4];
    if state.image_rgba(protocol, id, &mut data) != data.len() {
        return None;
    }
    data.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
    let frame = ImageFrame::from_bgra(w as u32, h as u32, data, Duration::ZERO).ok()?;
    Some(Arc::new(RenderImage::from_frames([frame])))
}

impl Frame {
    fn paint(self, window: &mut Window, cx: &mut App) {
        let draw = |under: bool, window: &mut Window| {
            for p in self.pictures.iter().filter(|p| (p.layer != ImageLayer::AboveText) == under) {
                if let Err(e) = window.paint_image(p.visible, p.whole, Corners::default(), p.image.clone(), 0, false) {
                    eprintln!("an image was not drawn: {e:#}");
                }
            }
        };
        for (b, color) in &self.fills {
            window.paint_quad(fill(*b, *color));
        }
        draw(true, window);
        for (b, color) in &self.marks {
            window.paint_quad(fill(*b, *color));
        }
        for (at, line) in &self.lines {
            if let Err(e) = line.paint(*at, self.cell.height, TextAlign::Left, None, window, cx) {
                eprintln!("a line was not drawn: {e:#}");
            }
        }
        draw(false, window);
        if let Some((b, color)) = self.hollow {
            window.paint_quad(outline(b, color, BorderStyle::Solid));
        }
    }
}

impl EntityInputHandler for Pane {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        if let Some(surface) = self.surface().filter(|_| !text.is_empty()) {
            surface.text(text);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = text.into();
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let Stage::Running(s) = &self.stage else { return None };
        let (line, col) = s.state.cursor();
        Some(self.grid.rect(line, col..col + 1))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

fn screen(pane: Entity<Pane>) -> impl IntoElement {
    let ready = pane.clone();
    canvas(
        move |bounds, window, cx| ready.update(cx, |pane, cx| pane.prepare(bounds, window, cx)),
        move |bounds, frame, window, cx| {
            let focus = pane.read(cx).focus.clone();
            window.handle_input(&focus, ElementInputHandler::new(bounds, pane), cx);
            frame.paint(window, cx);
        },
    )
    .size_full()
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let failed = match &self.stage {
            Stage::Failed(why) => Some(empty_state(IconName::CircleAlert, tf!("{} não abriu", self.shell.name), why.clone(), cx)),
            _ => None,
        };
        let ask = self.paste.as_ref().map(|text| {
            let lines = text.trim_end().lines().count();
            h_flex().absolute().bottom(space::SM).left(space::SM).right(space::SM).p(space::SM).gap(space::SM)
                .occlude().bg(p.card).border_1().border_color(p.border).rounded(radius::LARGE)
                .child(typography::BODY.apply(div()).flex_1().min_w_0().pl(space::XS).child(tn!(lines, "Colar 1 linha? Ela pode ser executada na hora.", "Colar {lines} linhas? Cada uma pode ser executada na hora.")))
                .child(Button::new("paste-no", t!("Cancelar")).kind(ButtonKind::Ghost).on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx))))
                .child(Button::new("paste-yes", t!("Colar")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx))))
        });
        v_flex()
            .id("pane")
            .role(Role::Terminal)
            .aria_label(self.title())
            .relative()
            .size_full()
            .overflow_hidden()
            .p(space::SM)
            .track_focus(&self.focus)
            .cursor(if self.link.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .on_scroll(cx.listener(Self::wheel))
            .map(|d| match failed {
                Some(failed) => d.child(failed),
                None => d.child(screen(cx.entity())),
            })
            .children(ask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(keys: &'static str, typed: Option<&str>, prefer: bool) -> KeyDownEvent {
        let mut keystroke = gpui::Keystroke::parse(keys).unwrap();
        keystroke.key_char = typed.map(Into::into);
        KeyDownEvent { keystroke, is_held: false, prefer_character_input: prefer }
    }

    #[test]
    fn typing_goes_through_the_text_input() {
        assert_eq!(encode(&stroke("a", Some("a"), false)), None);
        assert_eq!(encode(&stroke("shift-a", Some("A"), false)), None);
        assert_eq!(encode(&stroke("space", Some(" "), false)), None);
        // AltGr+2 on a Brazilian keyboard.
        assert_eq!(encode(&stroke("ctrl-alt-2", Some("²"), true)), None);
    }

    #[test]
    fn other_keys_go_to_the_engine() {
        let key = |k: &'static str| encode(&stroke(k, None, false)).map(|e| (e.key.unwrap(), e.mods));
        assert_eq!(key("ctrl-c"), Some((Key::Char('c'), Modifiers::CTRL)));
        assert_eq!(key("ctrl-space"), Some((Key::Char(' '), Modifiers::CTRL)));
        assert_eq!(key("alt-left"), Some((Key::Left, Modifiers::ALT)));
        assert_eq!(key("f12"), Some((Key::F(12), Modifiers::empty())));
        assert_eq!(key("enter"), Some((Key::Enter, Modifiers::empty())));
        assert_eq!(key("f"), None);
    }

    #[test]
    fn the_pointer_finds_its_cell() {
        let g = Grid::new(Bounds { origin: point(px(10.), px(20.)), size: size(px(805.), px(170.)) }, size(px(8.), px(17.)));
        assert_eq!((g.cols, g.rows), (100, 10));
        assert_eq!(g.cell_at(point(px(10.), px(20.))), (0, 0, Side::Left));
        assert_eq!(g.cell_at(point(px(23.), px(40.))), (1, 1, Side::Right));
        assert_eq!(g.cell_at(point(px(9999.), px(-5.))), (0, 99, Side::Right));
        // A collapsed window still has a cell.
        let none = Grid::new(Bounds::default(), size(px(8.), px(17.)));
        assert_eq!((none.cols, none.rows), (2, 1));
    }

    /// The history is full, so each new line drops an old one.
    #[test]
    fn a_hit_is_found_again_after_the_history_moved() {
        let (say, _heard) = mpsc::unbounded();
        let desc = SurfaceDesc { shell: Some("cmd.exe /q /k prompt $h".into()), cols: 40, rows: 10, scrollback: 100, ..SurfaceDesc::default() };
        let surface = Engine::new(Arc::new(Ear { say, dark: Arc::default() })).create_surface(&desc).unwrap();
        let mut state = RenderState::new(&surface);
        let lines = |from: usize, to: usize| (from..to).map(|i| format!("n{i}\r\n")).collect::<String>();
        surface.inject_output(lines(1000, 1500).as_bytes());
        let hits = surface.search("n1480", 9).unwrap();
        assert_eq!(hits.len(), 1);
        surface.inject_output(lines(1500, 1550).as_bytes());
        surface.reveal(hits[0].0);
        state.update();
        let row = usize::try_from(hits[0].0 as i64 - state.first_line()).unwrap();
        let text: String = (0..5).map(|c| state.square(row, c).unwrap().c()).collect();
        assert_eq!(text, "n1480");
        // In view already: nothing moves.
        surface.reveal(hits[0].0 + 1);
        let before = state.display_offset();
        state.update();
        assert_eq!(state.display_offset(), before);
        // Of too many, the newest stay.
        let last = surface.search("n1549", 1).unwrap()[0];
        assert_eq!(surface.search(r"n\d+", 3).unwrap().last(), Some(&last));
    }

    #[test]
    fn blocks_fill_their_part_of_the_cell() {
        assert_eq!(block('█'), Some([0., 0., 1., 1.]));
        assert_eq!(block('▄'), Some([0., 0.5, 1., 0.5]));
        assert_eq!(block('▌'), Some([0., 0., 0.5, 1.]));
        assert_eq!(block('▏'), Some([0., 0., 0.125, 1.]));
        assert_eq!(block('a'), None);
    }

    /// A real shell in a real pseudoconsole.
    #[test]
    fn a_shell_runs_answers_and_ends() {
        let (say, mut heard) = mpsc::unbounded();
        let ear = Ear { say, dark: Arc::new(AtomicBool::new(true)) };
        let desc = SurfaceDesc { shell: Some("cmd.exe /q /k".into()), env: vec![("LIOZ_TEST".into(), "olá".into())], ..SurfaceDesc::default() };
        let surface = Engine::new(Arc::new(ear)).create_surface(&desc).unwrap();
        let wait = |what: &str| {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            while !surface.dump().contains(what) {
                assert!(std::time::Instant::now() < end, "no {what:?} in {:?}", surface.dump());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        surface.text("echo [%LIOZ_TEST%]\r");
        wait("[olá]");
        assert_eq!(surface.search(r"\[olá\]", 9).unwrap().len(), 1);
        surface.resize(100, 30, 800, 510);
        surface.text("echo depois\r");
        wait("\ndepois");
        let mut state = RenderState::new(&surface);
        state.update();
        assert_eq!((state.columns(), state.lines()), (100, 30));
        assert!(text_of(&state).contains("\ndepois"));
        surface.text("cls\r");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while text_of(&state).contains("depois") {
            assert!(std::time::Instant::now() < end, "what left the screen is still told");
            std::thread::sleep(Duration::from_millis(20));
            state.update();
        }
        surface.text("exit\r");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            assert!(std::time::Instant::now() < end, "the end was not told");
            match heard.try_recv() {
                Ok(News::Closed) => break,
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    #[test]
    fn only_web_and_mail_links_open() {
        assert!(opens("https://a.b") && opens("HTTP://a.b") && opens("mailto:a@b"));
        for bad in ["file:///C:/Windows/System32/calc.exe", "ssh://host", "calc.exe", "javascript:1"] {
            assert!(!opens(bad), "{bad}");
        }
    }
}
