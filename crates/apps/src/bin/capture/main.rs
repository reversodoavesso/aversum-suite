//! Unified screen capture app: screenshot (with crop), screen recording (MP4 + audio), OCR, and color picker.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod record;
mod stitch;

use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use apps::marks::{Colour as MarkColour, Doc as MarkDoc, Kind as MarkKind, Mark};

use gpui::{
    Bounds, ClipboardItem, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, Point, RenderImage, StyledImage, canvas, img,
};
use kit::{Palette, Select, card, empty_state, tokens::typography};
use record::ScreenRecorder;
use rf_core::desktop::geom::Rect;
use rf_win::{
    ocr::{self, OcrError},
    snip::{
        capture::{capture_all, list_windows, monitors},
        clip::{SystemClipboard, write as write_clip},
        encode::{Formats, png as encode_png},
        frame::Frame,
        geom::Monitor,
        save::{local_time, save_png, screenshots_dir},
    },
    thumbs::Bgra,
};
use suite::prelude::*;

const FPS_CHOICES: [f64; 3] = [15.0, 24.0, 30.0];
const MAX_SWATCHES: usize = 8;
const MARK_COLORS: [MarkColour; 5] = [
    [235, 64, 52],   // Red
    [255, 193, 7],   // Amber
    [46, 204, 113],  // Green
    [52, 152, 219],  // Blue
    [245, 245, 247], // White
];

#[derive(Clone)]
struct WinChoice {
    title: String,
    rect: Rect,
}

acts! {
    Tab(usize),
    Source(usize),
    Monitor(usize),
    Window(usize),
    Delay(i64),
    Refresh,
    Tool(usize),
    MarkKind(usize),
    MarkColor(usize),
    MarkWidth(i64),
    MarkUndo,
    MarkRedo,
    MarkClear,
    ResetCrop,
    ClearOcr,
    RecMonitor(usize),
    RecFps(usize),
    RecSystem(bool),
    RecMic(bool),
    Snap,
    ScrollAdd,
    Crop { x0: u32, y0: u32, x1: u32, y1: u32 },
    PickColor { x: u32, y: u32 },
    CopyColor { hex: String },
    CopyImage,
    SaveImage,
    OpenInDraw,
    RunOcr,
    CopyOcr,
    RecStart,
    RecStop,
    RevealLast,
    OpenLast,
}

fn mark_kind_of(index: usize) -> MarkKind {
    match index {
        1 => MarkKind::Marker,
        2 => MarkKind::Arrow,
        3 => MarkKind::Box { full: false },
        4 => MarkKind::Hide,
        _ => MarkKind::Pencil,
    }
}

/// Composites `apps::marks::Mark` overlays onto a BGRA [`Frame`].
pub fn flatten_marks(frame: &Frame, marks: &[Arc<Mark>]) -> Frame {
    if marks.is_empty() || !frame.is_consistent() {
        return frame.clone();
    }
    let mut rgba = Vec::with_capacity(frame.bgra.len());
    for px in frame.bgra.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let Some(paper) = image::RgbaImage::from_raw(frame.width, frame.height, rgba) else {
        return frame.clone();
    };
    let doc = MarkDoc { paper: Arc::new(paper), marks: marks.to_vec() };
    let flat = doc.flat(None);
    let mut bgra = Vec::with_capacity(frame.bgra.len());
    for px in flat.as_raw().chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    Frame { width: frame.width, height: frame.height, bgra }
}

/// Formats `[b, g, r, a]` as `#RRGGBB`.
pub fn format_hex(bgra: [u8; 4]) -> String {
    format!("#{:02X}{:02X}{:02X}", bgra[2], bgra[1], bgra[0])
}

/// Formats `[b, g, r, a]` as `rgb(r, g, b)`.
pub fn format_rgb(bgra: [u8; 4]) -> String {
    format!("rgb({}, {}, {})", bgra[2], bgra[1], bgra[0])
}

/// Formats `[b, g, r, a]` as `hsl(h, s%, l%)`.
pub fn format_hsl(bgra: [u8; 4]) -> String {
    let (r, g, b) = (f32::from(bgra[2]) / 255.0, f32::from(bgra[1]) / 255.0, f32::from(bgra[0]) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = (max + min) * 0.5;
    let (h, s) = if delta <= f32::EPSILON {
        (0.0, 0.0)
    } else {
        let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON);
        let h = if (max - r).abs() <= f32::EPSILON {
            60.0 * (((g - b) / delta).rem_euclid(6.0))
        } else if (max - g).abs() <= f32::EPSILON {
            60.0 * (((b - r) / delta) + 2.0)
        } else {
            60.0 * (((r - g) / delta) + 4.0)
        };
        (h, s)
    };
    format!("hsl({:.0}, {:.0}%, {:.0}%)", h.round(), (s * 100.0).round(), (l * 100.0).round())
}

/// Crops a [`Frame`] to the normalized rectangle between `(x0, y0)` and `(x1, y1)`.
pub fn crop_frame(frame: &Frame, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<Frame> {
    if !frame.is_consistent() {
        return None;
    }
    let left = x0.min(x1).min(frame.width);
    let right = x0.max(x1).min(frame.width);
    let top = y0.min(y1).min(frame.height);
    let bottom = y0.max(y1).min(frame.height);
    let w = right.saturating_sub(left);
    let h = bottom.saturating_sub(top);
    if w < 2 || h < 2 {
        return None;
    }
    let mut bgra = Vec::with_capacity(w as usize * h as usize * 4);
    let src_stride = frame.width as usize * 4;
    let row_bytes = w as usize * 4;
    for y in top..bottom {
        let start = y as usize * src_stride + left as usize * 4;
        bgra.extend_from_slice(&frame.bgra[start..start + row_bytes]);
    }
    Some(Frame { width: w, height: h, bgra })
}

/// Maps a pointer position inside an `ObjectFit::Contain` box to exact pixel coordinates of the image.
pub fn screen_to_image(pos: Point<Pixels>, bounds: Bounds<Pixels>, img_w: u32, img_h: u32) -> Option<(u32, u32)> {
    let bw = f32::from(bounds.size.width);
    let bh = f32::from(bounds.size.height);
    if bw <= 0.0 || bh <= 0.0 || img_w == 0 || img_h == 0 {
        return None;
    }
    let iw = img_w as f32;
    let ih = img_h as f32;
    let scale = (bw / iw).min(bh / ih);
    let drawn_w = iw * scale;
    let drawn_h = ih * scale;
    let origin_x = f32::from(bounds.origin.x) + (bw - drawn_w) * 0.5;
    let origin_y = f32::from(bounds.origin.y) + (bh - drawn_h) * 0.5;
    let lx = f32::from(pos.x) - origin_x;
    let ly = f32::from(pos.y) - origin_y;
    if lx < 0.0 || ly < 0.0 || lx > drawn_w || ly > drawn_h {
        return None;
    }
    let px_x = ((lx / scale).floor() as u32).min(img_w - 1);
    let px_y = ((ly / scale).floor() as u32).min(img_h - 1);
    Some((px_x, px_y))
}

fn to_render_image(frame: &Frame) -> Option<Arc<RenderImage>> {
    if !frame.is_consistent() {
        return None;
    }
    let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra.clone())?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(img)])))
}

fn monitor_label(index: usize, m: &Monitor) -> String {
    format!("Monitor {} ({} × {})", index + 1, m.rect.width(), m.rect.height())
}

fn read_windows() -> Vec<WinChoice> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::InternalGetWindowText;
    let mut out = Vec::new();
    for w in list_windows() {
        let mut buf = [0u16; 256];
        // SAFETY: InternalGetWindowText reads the cached title without messaging the target window.
        let len = unsafe { InternalGetWindowText(HWND(w.hwnd as *mut _), &mut buf) };
        let title = if len > 0 { String::from_utf16_lossy(&buf[..len as usize]).trim().to_owned() } else { String::new() };
        if !title.is_empty() && !w.rect.is_empty() {
            out.push(WinChoice { title, rect: w.rect });
        }
    }
    out
}

fn shots_folder() -> PathBuf {
    if std::env::var_os("SUITE_DATA_DIR").is_some() {
        return apps::data_dir();
    }
    screenshots_dir().unwrap_or_else(apps::data_dir)
}

fn videos_folder() -> PathBuf {
    if std::env::var_os("SUITE_DATA_DIR").is_some() {
        return apps::data_dir();
    }
    let base = dirs::video_dir().unwrap_or_else(apps::data_dir);
    apps::own_folder("capture", base, m!("Capturas"))
}

fn new_mp4_path() -> std::io::Result<PathBuf> {
    let dir = videos_folder();
    std::fs::create_dir_all(&dir)?;
    let name = format!("{} {}", t!("Gravação"), apps::now_for_a_file());
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { format!("{name}.mp4") } else { format!("{name} ({n}).mp4") });
        if !path.exists() {
            return Ok(path);
        }
        n += 1;
    }
}

fn format_elapsed(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn virtual_bounds(mons: &[Monitor]) -> Option<Rect> {
    let first = mons.first()?.rect;
    Some(mons.iter().skip(1).fold(first, |acc, m| {
        Rect::new(acc.left.min(m.rect.left), acc.top.min(m.rect.top), acc.right.max(m.rect.right), acc.bottom.max(m.rect.bottom))
    }))
}

fn save_frame_png(frame: &Frame) -> anyhow::Result<PathBuf> {
    let bytes = encode_png(frame);
    anyhow::ensure!(!bytes.is_empty(), "failed to encode PNG");
    let path = save_png(&shots_folder(), &bytes, t!("Captura"), &local_time())?;
    Ok(path)
}

fn write_frame_to_clipboard(frame: &Frame) -> Result<(), String> {
    let formats = Formats::of(frame);
    let mut clip = SystemClipboard::new()?;
    write_clip(&mut clip, &formats).map(|_| ())
}

fn run_frame_ocr(frame: &Frame) -> Result<String, String> {
    let bgra = Bgra { width: frame.width, height: frame.height, data: frame.bgra.clone() };
    match ocr::recognize(&bgra) {
        Ok(text) => Ok(text.all()),
        Err(OcrError::NoLanguage) => Err(t!("Nenhum idioma de OCR está instalado no Windows.").into()),
        Err(OcrError::Failed(e)) => Err(e),
    }
}

pub struct Capture {
    tab: usize,
    // Screenshot state
    source: usize,
    mons: Vec<Monitor>,
    mon_index: usize,
    wins: Vec<WinChoice>,
    win_index: usize,
    delay: i64,
    tool: usize,
    original: Option<Frame>,
    current: Option<Frame>,
    preview: Option<Arc<RenderImage>>,
    preview_bounds: Rc<Cell<Bounds<Pixels>>>,
    drag_start: Option<(u32, u32)>,
    drag_now: Option<(u32, u32)>,
    hover_color: Option<[u8; 4]>,
    swatches: Vec<[u8; 4]>,
    ocr_text: Option<String>,
    ocr_busy: bool,
    snapping: bool,
    // Integrated annotation state (`apps::marks`)
    mark_kind: usize,
    mark_color: usize,
    mark_width: i64,
    marks: Vec<Arc<Mark>>,
    undone_marks: Vec<Arc<Mark>>,
    active_mark: Option<Mark>,
    // Scrolled stitching state
    stitched_count: usize,
    // Video recording state
    rec_mon_index: usize,
    rec_fps_index: usize,
    rec_system: bool,
    rec_mic: bool,
    recorder: Option<ScreenRecorder>,
    rec_elapsed: f64,
    rec_frames: u64,
    // Shared
    last_file: Option<PathBuf>,
}

impl EventEmitter<Note> for Capture {}

impl Capture {
    fn refresh_sources(&mut self, cx: &mut Context<Self>) {
        job(cx, || (monitors(), read_windows()), |this, (mons, wins), _| {
            this.mons = mons;
            this.mon_index = this.mon_index.min(this.mons.len().saturating_sub(1));
            this.rec_mon_index = this.rec_mon_index.min(this.mons.len().saturating_sub(1));
            this.wins = wins;
            this.win_index = this.win_index.min(this.wins.len().saturating_sub(1));
        });
    }

    fn set_frame(&mut self, frame: Frame, as_original: bool) {
        self.preview = to_render_image(&frame);
        if as_original {
            self.original = Some(frame.clone());
            self.marks.clear();
            self.undone_marks.clear();
            self.active_mark = None;
            self.stitched_count = 1;
        }
        self.current = Some(frame);
        self.drag_start = None;
        self.drag_now = None;
        self.hover_color = None;
    }

    fn output_frame(&self) -> Option<Frame> {
        let cur = self.current.as_ref()?;
        Some(flatten_marks(cur, &self.marks))
    }

    fn refresh_annotated_preview(&mut self) {
        if let Some(cur) = &self.current {
            let mut list = self.marks.clone();
            if let Some(active) = &self.active_mark {
                list.push(Arc::new(active.clone()));
            }
            let flat = flatten_marks(cur, &list);
            self.preview = to_render_image(&flat);
        }
    }

    fn undo_mark(&mut self) {
        if let Some(m) = self.marks.pop() {
            self.undone_marks.push(m);
            self.refresh_annotated_preview();
        }
    }

    fn redo_mark(&mut self) {
        if let Some(m) = self.undone_marks.pop() {
            self.marks.push(m);
            self.refresh_annotated_preview();
        }
    }

    fn scroll_add(&mut self, cx: &mut Context<Self>) -> Outcome {
        if self.snapping {
            return done();
        }
        let Some(base) = self.current.clone() else {
            return self.snap(cx);
        };
        self.snapping = true;
        let source = self.source;
        let target_mon = self.mons.get(self.mon_index).copied().map(|m| m.rect);
        let target_win = self.wins.get(self.win_index).map(|w| w.rect);
        job(
            cx,
            move || -> Result<stitch::StitchResult, String> {
                let captured = capture_all()?;
                let region = match source {
                    1 => target_mon.or_else(|| captured.monitors.first().map(|m| m.rect)),
                    2 => target_win.or_else(|| captured.windows.first().map(|w| w.rect)),
                    _ => virtual_bounds(&captured.monitors),
                }
                .ok_or_else(|| t!("Nenhum monitor encontrado.").to_string())?;
                let next = captured.shot.crop(region).ok_or_else(|| t!("Não foi possível capturar a área escolhida.").to_string())?;
                Ok(stitch::stitch_frames(&base, &next))
            },
            |this, res, cx| {
                this.snapping = false;
                match res {
                    Ok(stitch::StitchResult::Stitched(merged)) | Ok(stitch::StitchResult::NoOverlapAppended(merged)) => {
                        this.stitched_count += 1;
                        this.ocr_text = None;
                        this.set_frame(merged, false);
                        this.refresh_annotated_preview();
                        cx.emit(Note::Done(tn!(this.stitched_count, "1 quadro unido", "{} quadros unidos", this.stitched_count).into()));
                    }
                    Ok(stitch::StitchResult::IdenticalEnd) => {
                        cx.emit(Note::Done(t!("Fim da rolagem detectado.").into()));
                    }
                    Ok(stitch::StitchResult::WidthMismatch) => {
                        cx.emit(Note::Refused(Refusal::Failed(t!("A largura da captura mudou; não foi possível unir.").into())));
                    }
                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(e))),
                }
            },
        );
        done()
    }

    fn is_cropped(&self) -> bool {
        match (&self.original, &self.current) {
            (Some(a), Some(b)) => a.width != b.width || a.height != b.height,
            _ => false,
        }
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) -> Outcome {
        if self.recorder.is_some() {
            return done();
        }
        let Some(mon) = self.mons.get(self.rec_mon_index).copied() else {
            return failed(t!("Nenhum monitor encontrado."));
        };
        let fps = FPS_CHOICES[self.rec_fps_index.min(FPS_CHOICES.len() - 1)];
        let (system_audio, mic_audio) = (self.rec_system, self.rec_mic);
        job(
            cx,
            move || {
                let path = new_mp4_path()?;
                ScreenRecorder::start(path, mon.rect, fps, system_audio, mic_audio)
            },
            |this, res, cx| match res {
                Ok(rec) => {
                    this.recorder = Some(rec);
                    this.rec_elapsed = 0.0;
                    this.rec_frames = 0;
                    this.watch_recording(cx);
                }
                Err(e) => {
                    cx.emit(Note::Refused(Refusal::Failed(e.to_string())));
                }
            },
        );
        done()
    }

    fn watch_recording(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let keep_going = this.update(cx, |this, cx| {
                    let Some(rec) = &this.recorder else { return false };
                    this.rec_elapsed = rec.elapsed();
                    this.rec_frames = rec.frames();
                    let ended = rec.ended();
                    cx.notify();
                    if ended {
                        let _ = this.stop_recording(cx);
                        return false;
                    }
                    true
                });
                if !keep_going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) -> Outcome {
        let Some(rec) = self.recorder.take() else { return done() };
        job(cx, move || rec.finish(), |this, res, cx| match res {
            Ok(path) => {
                this.last_file = Some(path);
                cx.emit(Note::Done(t!("Vídeo salvo").into()));
            }
            Err(e) => {
                cx.emit(Note::Refused(Refusal::Failed(e.to_string())));
            }
        });
        done()
    }

    fn snap(&mut self, cx: &mut Context<Self>) -> Outcome {
        if self.snapping {
            return done();
        }
        self.snapping = true;
        let source = self.source;
        let delay = self.delay.clamp(0, 10) as u64;
        let target_mon = self.mons.get(self.mon_index).copied().map(|m| m.rect);
        let target_win = self.wins.get(self.win_index).map(|w| w.rect);
        job(
            cx,
            move || -> Result<Frame, String> {
                if delay > 0 {
                    std::thread::sleep(Duration::from_secs(delay));
                }
                let captured = capture_all()?;
                let region = match source {
                    1 => target_mon.or_else(|| captured.monitors.first().map(|m| m.rect)),
                    2 => target_win.or_else(|| captured.windows.first().map(|w| w.rect)),
                    _ => virtual_bounds(&captured.monitors),
                }
                .ok_or_else(|| t!("Nenhum monitor encontrado.").to_string())?;
                captured.shot.crop(region).ok_or_else(|| t!("Não foi possível capturar a área escolhida.").to_string())
            },
            |this, res, cx| {
                this.snapping = false;
                match res {
                    Ok(frame) => {
                        this.ocr_text = None;
                        this.set_frame(frame, true);
                    }
                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(e))),
                }
            },
        );
        done()
    }
}

impl Part for Capture {
    type Act = Act;
    const INFO: Info = Info::app("capture", m!("Captura"), IconName::Scissors, Group::Windows, 920., 640.)
        .step("2.7 2.8", "rf-win: snip, ocr, film, capture")
        .moves(&["tab", "source", "monitor", "window", "delay", "refresh", "tool", "mark-kind", "mark-color", "mark-width", "mark-undo", "mark-redo", "mark-clear", "reset-crop", "clear-ocr", "rec-monitor", "rec-fps", "rec-system", "rec-mic"])
        .own(&["snap", "scroll-add", "crop", "pick-color", "copy-color", "copy-image", "save-image", "open-in-draw", "run-ocr", "copy-ocr", "rec-start", "rec-stop", "reveal-last", "open-last"])
        .built();

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            tab: 0,
            source: 1,
            mons: Vec::new(),
            mon_index: 0,
            wins: Vec::new(),
            win_index: 0,
            delay: 0,
            tool: 0,
            original: None,
            current: None,
            preview: None,
            preview_bounds: Rc::new(Cell::new(Bounds::default())),
            drag_start: None,
            drag_now: None,
            hover_color: None,
            swatches: Vec::new(),
            ocr_text: None,
            ocr_busy: false,
            snapping: false,
            mark_kind: 0,
            mark_color: 0,
            mark_width: 4,
            marks: Vec::new(),
            undone_marks: Vec::new(),
            active_mark: None,
            stitched_count: 0,
            rec_mon_index: 0,
            rec_fps_index: 1,
            rec_system: true,
            rec_mic: false,
            recorder: None,
            rec_elapsed: 0.0,
            rec_frames: 0,
            last_file: None,
        };
        this.refresh_sources(cx);
        this
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.refresh_sources(cx);
    }

    fn act(&mut self, act: Act, _: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Tab(i) => self.tab = i.min(1),
            Act::Source(i) => self.source = i.min(2),
            Act::Monitor(i) => self.mon_index = i.min(self.mons.len().saturating_sub(1)),
            Act::Window(i) => self.win_index = i.min(self.wins.len().saturating_sub(1)),
            Act::Delay(d) => self.delay = d.clamp(0, 10),
            Act::Refresh => self.refresh_sources(cx),
            Act::Tool(i) => {
                self.tool = i.min(2);
                self.drag_start = None;
                self.drag_now = None;
                self.hover_color = None;
                self.active_mark = None;
            }
            Act::MarkKind(i) => self.mark_kind = i.min(4),
            Act::MarkColor(i) => self.mark_color = i.min(MARK_COLORS.len() - 1),
            Act::MarkWidth(w) => self.mark_width = w.clamp(1, 32),
            Act::MarkUndo => self.undo_mark(),
            Act::MarkRedo => self.redo_mark(),
            Act::MarkClear => {
                self.marks.clear();
                self.undone_marks.clear();
                self.active_mark = None;
                self.refresh_annotated_preview();
            }
            Act::ResetCrop => {
                if let Some(orig) = self.original.clone() {
                    self.marks.clear();
                    self.undone_marks.clear();
                    self.active_mark = None;
                    self.stitched_count = 1;
                    self.set_frame(orig, false);
                }
            }
            Act::ClearOcr => self.ocr_text = None,
            Act::RecMonitor(i) => self.rec_mon_index = i.min(self.mons.len().saturating_sub(1)),
            Act::RecFps(i) => self.rec_fps_index = i.min(FPS_CHOICES.len() - 1),
            Act::RecSystem(on) => self.rec_system = on,
            Act::RecMic(on) => self.rec_mic = on,
            Act::Snap => return self.snap(cx),
            Act::ScrollAdd => return self.scroll_add(cx),
            Act::Crop { x0, y0, x1, y1 } => {
                if let Some(cur) = &self.current && let Some(cropped) = crop_frame(cur, x0, y0, x1, y1) {
                    self.ocr_text = None;
                    self.set_frame(cropped, false);
                }
            }
            Act::PickColor { x, y } => {
                if let Some(cur) = &self.current && x < cur.width && y < cur.height {
                    let px_col = cur.pixel(x, y);
                    let hex = format_hex(px_col);
                    self.swatches.retain(|&c| c != px_col);
                    self.swatches.insert(0, px_col);
                    self.swatches.truncate(MAX_SWATCHES);
                    cx.write_to_clipboard(ClipboardItem::new_string(hex.clone()));
                    cx.emit(Note::Done(tf!("Cor copiada: {hex}").into()));
                }
            }
            Act::CopyColor { hex } => {
                cx.write_to_clipboard(ClipboardItem::new_string(hex.clone()));
                cx.emit(Note::Done(tf!("Cor copiada: {hex}").into()));
            }
            Act::CopyImage => {
                if let Some(frame) = self.output_frame() {
                    job(cx, move || write_frame_to_clipboard(&frame), |_, res, cx| match res {
                        Ok(()) => cx.emit(Note::Done(t!("Imagem copiada").into())),
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(e))),
                    });
                }
            }
            Act::SaveImage => {
                if let Some(frame) = self.output_frame() {
                    job(cx, move || save_frame_png(&frame), |this, res, cx| match res {
                        Ok(path) => {
                            this.last_file = Some(path);
                            cx.emit(Note::Done(t!("Imagem salva").into()));
                        }
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                    });
                }
            }
            Act::OpenInDraw => {
                if let Some(frame) = self.output_frame() {
                    job(
                        cx,
                        move || -> anyhow::Result<PathBuf> {
                            let path = save_frame_png(&frame)?;
                            if let Some(exe) = apps::roster::file_of("draw") {
                                let _ = std::process::Command::new(exe).arg(&path).spawn();
                            }
                            Ok(path)
                        },
                        |this, res, cx| match res {
                            Ok(path) => this.last_file = Some(path),
                            Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                        },
                    );
                }
            }
            Act::RunOcr => {
                if self.ocr_busy {
                    return done();
                }
                if let Some(frame) = self.output_frame() {
                    self.ocr_busy = true;
                    job(cx, move || run_frame_ocr(&frame), |this, res, cx| {
                        this.ocr_busy = false;
                        match res {
                            Ok(text) => this.ocr_text = Some(text),
                            Err(e) => cx.emit(Note::Refused(Refusal::Failed(e))),
                        }
                    });
                }
            }
            Act::CopyOcr => {
                if let Some(text) = self.ocr_text.clone().filter(|t| !t.is_empty()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    cx.emit(Note::Done(t!("Texto copiado").into()));
                }
            }
            Act::RecStart => return self.start_recording(cx),
            Act::RecStop => return self.stop_recording(cx),
            Act::RevealLast => {
                if let Some(path) = self.last_file.clone() {
                    cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
                }
            }
            Act::OpenLast => {
                if let Some(path) = self.last_file.clone() {
                    let with = if path.extension().is_some_and(|e| e == "mp4") { "player" } else { "viewer" };
                    job(
                        cx,
                        move || {
                            let opened = apps::roster::file_of(with).is_some_and(|exe| std::process::Command::new(exe).arg(&path).spawn().is_ok());
                            (path, opened)
                        },
                        |_, (path, opened), cx| {
                            if !opened {
                                cx.open_with_system(&path);
                            }
                        },
                    );
                }
            }
        }
        done()
    }
}

impl Capture {
    fn render_selection(&self, frame: &Frame, bounds: Bounds<Pixels>, cx: &gpui::App) -> Option<gpui::AnyElement> {
        let (a, b) = (self.drag_start?, self.drag_now?);
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        if bw <= 0.0 || bh <= 0.0 {
            return None;
        }
        let scale = (bw / frame.width as f32).min(bh / frame.height as f32);
        let off_x = (bw - frame.width as f32 * scale) * 0.5;
        let off_y = (bh - frame.height as f32 * scale) * 0.5;
        let left = off_x + a.0.min(b.0) as f32 * scale;
        let top = off_y + a.1.min(b.1) as f32 * scale;
        let w = (a.0.max(b.0) - a.0.min(b.0)) as f32 * scale;
        let h = (a.1.max(b.1) - a.1.min(b.1)) as f32 * scale;
        let p = Palette::get(cx);
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .bg(p.accent.opacity(0.18))
                .border_2()
                .border_color(p.accent)
                .into_any_element(),
        )
    }

    fn render_image_tab(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mon_names: Vec<String> = self.mons.iter().enumerate().map(|(i, m)| monitor_label(i, m)).collect();
        let win_names: Vec<String> = self.wins.iter().map(|w| w.title.clone()).collect();

        let source_picker = match self.source {
            1 => Some(Select::new("monitor", t!("Monitor"), mon_names, Some(self.mon_index)).on_select(pick(cx, Act::Monitor)).into_any_element()),
            2 => Some(Select::new("window", t!("Janela"), win_names, (!self.wins.is_empty()).then_some(self.win_index)).on_select(pick(cx, Act::Window)).into_any_element()),
            _ => None,
        };

        let controls = row()
            .flex_wrap()
            .child(Segmented::new("source", [t!("Tela inteira"), t!("Monitor"), t!("Janela")], self.source).on_select(pick(cx, Act::Source)))
            .children(source_picker)
            .child(IconButton::new("refresh", IconName::RefreshCw, t!("Atualizar")).on_click(press(cx, Act::Refresh)))
            .child(kit::Stepper::new("delay", t!("Espera"), self.delay, 0..=10).unit("s").on_change(pick(cx, Act::Delay)))
            .child(div().flex_1())
            .child(
                Button::new("scroll-add", t!("Adicionar quadro"))
                    .icon(IconName::ArrowDown)
                    .disabled(self.snapping || self.current.is_none())
                    .on_click(press(cx, Act::ScrollAdd)),
            )
            .child(
                Button::new("snap", if self.snapping { t!("Capturando...") } else { t!("Capturar") })
                    .kind(ButtonKind::Primary)
                    .icon(IconName::Camera)
                    .disabled(self.snapping)
                    .on_click(press(cx, Act::Snap)),
            );

        let Some(frame) = self.current.clone() else {
            return column()
                .flex_1()
                .min_h_0()
                .child(controls)
                .child(div().flex_1().child(empty_state(IconName::Crop, t!("Nenhuma captura"), t!("Escolha a origem e clique em Capturar."), cx)))
                .into_any_element();
        };

        let actions = row()
            .flex_wrap()
            .child(Segmented::new("tool", [t!("Recortar"), t!("Anotar"), t!("Conta-gotas")], self.tool).on_select(pick(cx, Act::Tool)))
            .when(self.is_cropped() || !self.marks.is_empty(), |r| r.child(Button::new("reset-crop", t!("Restaurar")).icon(IconName::RotateCcw).on_click(press(cx, Act::ResetCrop))))
            .child(div().flex_1())
            .child(Button::new("copy-image", t!("Copiar")).icon(IconName::Copy).on_click(press(cx, Act::CopyImage)))
            .child(Button::new("save-image", t!("Salvar")).icon(IconName::Save).on_click(press(cx, Act::SaveImage)))
            .child(Button::new("open-in-draw", t!("Abrir no Desenho")).icon(IconName::Paintbrush).on_click(press(cx, Act::OpenInDraw)))
            .child(
                Button::new("run-ocr", if self.ocr_busy { t!("Lendo...") } else { t!("Ler texto") })
                    .icon(IconName::ScanEye)
                    .disabled(self.ocr_busy)
                    .on_click(press(cx, Act::RunOcr)),
            )
            .when(self.last_file.is_some(), |r| {
                r.child(IconButton::new("reveal-last", IconName::FolderOpen, t!("Abrir pasta")).on_click(press(cx, Act::RevealLast)))
            });

        let mark_bar = (self.tool == 1).then(|| {
            let swatches = MARK_COLORS.iter().enumerate().map(|(i, &_c)| {
                let selected = self.mark_color == i;
                Button::new(("mark-col", i), "")
                    .compact()
                    .kind(if selected { ButtonKind::Primary } else { ButtonKind::Secondary })
                    .icon(IconName::Circle)
                    .on_click(press(cx, Act::MarkColor(i)))
            });
            h_flex()
                .flex_shrink_0()
                .flex_wrap()
                .gap(space::SM)
                .child(Segmented::new("mark-kind", [t!("Lápis"), t!("Marca-texto"), t!("Seta"), t!("Retângulo"), t!("Censurar")], self.mark_kind).on_select(pick(cx, Act::MarkKind)))
                .child(kit::Stepper::new("mark-width", t!("Espessura"), self.mark_width, 1..=32).unit("px").on_change(pick(cx, Act::MarkWidth)))
                .children(swatches)
                .child(div().flex_1())
                .child(IconButton::new("mark-undo", IconName::Undo2, t!("Desfazer")).disabled(self.marks.is_empty()).on_click(press(cx, Act::MarkUndo)))
                .child(IconButton::new("mark-redo", IconName::Redo2, t!("Refazer")).disabled(self.undone_marks.is_empty()).on_click(press(cx, Act::MarkRedo)))
                .child(Button::new("mark-clear", t!("Limpar")).compact().disabled(self.marks.is_empty()).on_click(press(cx, Act::MarkClear)))
        });

        let preview_bounds = self.preview_bounds.clone();
        let (fw, fh) = (frame.width, frame.height);
        let frame_for_move = frame.clone();
        let frame_for_down = frame.clone();
        let sel_overlay = self.render_selection(&frame, self.preview_bounds.get(), cx);
        let p = Palette::get(cx);

        let measure = canvas(
            {
                let store = preview_bounds.clone();
                move |bounds, _, _| {
                    store.set(bounds);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let stage = div()
            .id("preview-stage")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .rounded(kit::tokens::radius::MEDIUM)
            .bg(p.pane)
            .child(measure)
            .children(self.preview.clone().map(|image| img(image).size_full().object_fit(ObjectFit::Contain)))
            .children(sel_overlay)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    let Some((px_x, px_y)) = screen_to_image(e.position, this.preview_bounds.get(), frame_for_down.width, frame_for_down.height) else {
                        return;
                    };
                    if this.tool == 0 {
                        this.drag_start = Some((px_x, px_y));
                        this.drag_now = Some((px_x, px_y));
                    } else if this.tool == 1 {
                        let color = MARK_COLORS[this.mark_color.min(MARK_COLORS.len() - 1)];
                        this.active_mark = Some(Mark::new(mark_kind_of(this.mark_kind), (px_x as f32, px_y as f32), color, this.mark_width as f32));
                        this.refresh_annotated_preview();
                    } else {
                        let _ = this.act(Act::PickColor { x: px_x, y: px_y }, window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let Some((px_x, px_y)) = screen_to_image(e.position, this.preview_bounds.get(), frame_for_move.width, frame_for_move.height) else {
                    return;
                };
                if this.tool == 0 {
                    if this.drag_start.is_some() {
                        this.drag_now = Some((px_x, px_y));
                        cx.notify();
                    }
                } else if this.tool == 1 {
                    if let Some(m) = this.active_mark.as_mut() {
                        m.go((px_x as f32, px_y as f32), e.modifiers.shift);
                        this.refresh_annotated_preview();
                        cx.notify();
                    }
                } else {
                    this.hover_color = Some(frame_for_move.pixel(px_x, px_y));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                    if this.tool == 0 && let (Some(a), Some(b)) = (this.drag_start.take(), this.drag_now.take()) {
                        if let Some(cur) = &this.current && let Some(cropped) = crop_frame(cur, a.0, a.1, b.0, b.1) {
                            this.ocr_text = None;
                            this.marks.clear();
                            this.undone_marks.clear();
                            this.active_mark = None;
                            this.set_frame(cropped, false);
                        }
                        cx.notify();
                    } else if this.tool == 1 && let Some(finished) = this.active_mark.take() {
                        this.marks.push(Arc::new(finished));
                        this.undone_marks.clear();
                        this.refresh_annotated_preview();
                        cx.notify();
                    }
                }),
            );

        let color_bar = (self.hover_color.is_some() || !self.swatches.is_empty()).then(|| {
            let live = self.hover_color.map(|c| {
                h_flex()
                    .gap(space::SM)
                    .child(div().w(px(18.)).h(px(18.)).rounded(px(4.)).bg(gpui::rgba(u32::from_be_bytes([c[2], c[1], c[0], 0xFF]))))
                    .child(typography::CAPTION.apply(div()).child(format!("{}  ·  {}  ·  {}", format_hex(c), format_rgb(c), format_hsl(c))))
            });
            let recent = self.swatches.iter().enumerate().map(|(i, &c)| {
                let hex = format_hex(c);
                Button::new(("swatch", i), hex.clone())
                    .compact()
                    .on_click(press(cx, Act::CopyColor { hex }))
            });
            card(cx)
                .flex_shrink_0()
                .child(h_flex().flex_wrap().gap(space::SM).children(live).child(div().flex_1()).children(recent))
        });

        let ocr_card = self.ocr_text.as_ref().map(|text| {
            let body = if text.trim().is_empty() {
                muted(t!("Nenhum texto encontrado."), cx).into_any_element()
            } else {
                typography::BODY.apply(div()).child(text.clone()).into_any_element()
            };
            card(cx)
                .flex_shrink_0()
                .max_h(px(180.))
                .gap(space::XS)
                .child(
                    h_flex()
                        .gap(space::SM)
                        .child(section_label(t!("Texto reconhecido"), cx))
                        .child(div().flex_1())
                        .when(!text.trim().is_empty(), |r| r.child(Button::new("copy-ocr", t!("Copiar texto")).compact().icon(IconName::Copy).on_click(press(cx, Act::CopyOcr))))
                        .child(Button::new("clear-ocr", t!("Limpar")).compact().on_click(press(cx, Act::ClearOcr))),
                )
                .child(kit::ScrollArea::new("ocr-scroll", body))
        });

        let size_note = muted(format!("{fw} × {fh} px"), cx);

        column()
            .flex_1()
            .min_h_0()
            .child(controls)
            .child(actions)
            .children(mark_bar)
            .child(stage)
            .children(color_bar)
            .children(ocr_card)
            .child(h_flex().flex_shrink_0().justify_end().child(size_note))
            .into_any_element()
    }

    fn render_video_tab(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mon_names: Vec<String> = self.mons.iter().enumerate().map(|(i, m)| monitor_label(i, m)).collect();
        let recording = self.recorder.is_some();

        let action_btn = if recording {
            Button::new("rec-stop", t!("Parar")).kind(ButtonKind::Danger).icon(IconName::Square).on_click(press(cx, Act::RecStop))
        } else {
            Button::new("rec-start", t!("Gravar")).kind(ButtonKind::Primary).icon(IconName::Video).on_click(press(cx, Act::RecStart))
        };

        let mut groups = vec![
            kit::setting_group(
                t!("Gravação de tela"),
                [
                    SettingRow::new(t!("Monitor"), Select::new("rec-monitor", t!("Monitor"), mon_names, Some(self.rec_mon_index)).disabled(recording).on_select(pick(cx, Act::RecMonitor))).into_any_element(),
                    SettingRow::new(t!("Quadros por segundo"), Segmented::new("rec-fps", ["15 fps", "24 fps", "30 fps"], self.rec_fps_index).on_select(pick(cx, Act::RecFps))).into_any_element(),
                    SettingRow::new(t!("Som do computador"), Switch::new("rec-system", t!("Som do computador"), self.rec_system).bare().on_change(pick(cx, Act::RecSystem))).icon(IconName::Volume2).into_any_element(),
                    SettingRow::new(t!("Microfone"), Switch::new("rec-mic", t!("Microfone"), self.rec_mic).bare().on_change(pick(cx, Act::RecMic))).icon(IconName::Mic).into_any_element(),
                ],
                cx,
            )
            .into_any_element(),
        ];

        let status_row = if recording {
            h_flex()
                .gap(space::MD)
                .child(Badge::new(t!("Gravando"), Tone::Danger))
                .child(typography::TITLE.apply(div()).child(format_elapsed(self.rec_elapsed)))
                .child(muted(tf!("{} quadros", self.rec_frames), cx))
                .child(div().flex_1())
                .child(action_btn)
                .into_any_element()
        } else {
            h_flex()
                .gap(space::SM)
                .children(self.last_file.as_ref().filter(|p| p.extension().is_some_and(|e| e == "mp4")).map(|_| {
                    h_flex()
                        .gap(space::SM)
                        .child(Button::new("open-last", t!("Reproduzir")).icon(IconName::Play).on_click(press(cx, Act::OpenLast)))
                        .child(Button::new("reveal-last", t!("Abrir pasta")).icon(IconName::FolderOpen).on_click(press(cx, Act::RevealLast)))
                }))
                .child(div().flex_1())
                .child(action_btn)
                .into_any_element()
        };

        groups.push(card(cx).child(status_row).into_any_element());
        page(v_flex().gap(space::MD).children(groups)).into_any_element()
    }
}

impl Render for Capture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = h_flex()
            .flex_shrink_0()
            .gap(space::SM)
            .child(Segmented::new("tab", [t!("Imagem"), t!("Vídeo")], self.tab).on_select(pick(cx, Act::Tab)))
            .child(div().flex_1());
        let body = if self.tab == 0 { self.render_image_tab(cx) } else { self.render_video_tab(cx) };
        column().flex_1().min_h_0().child(tabs).child(body)
    }
}

fn main() {
    suite::run::<Capture>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Capture>().check)().unwrap();
    }

    #[test]
    fn color_formats_match_expected_values() {
        let red = [0, 0, 255, 255];
        assert_eq!(format_hex(red), "#FF0000");
        assert_eq!(format_rgb(red), "rgb(255, 0, 0)");
        assert_eq!(format_hsl(red), "hsl(0, 100%, 50%)");

        let gray = [128, 128, 128, 255];
        assert_eq!(format_hex(gray), "#808080");
        assert_eq!(format_rgb(gray), "rgb(128, 128, 128)");
        assert_eq!(format_hsl(gray), "hsl(0, 0%, 50%)");
    }

    #[test]
    fn crop_frame_extracts_exact_subregion() {
        let mut data = Vec::new();
        for y in 0..4u8 {
            for x in 0..4u8 {
                data.extend_from_slice(&[x, y, x + y, 255]);
            }
        }
        let frame = Frame { width: 4, height: 4, bgra: data };
        let cut = crop_frame(&frame, 3, 3, 1, 1).unwrap();
        assert_eq!((cut.width, cut.height), (2, 2));
        assert_eq!(cut.pixel(0, 0), [1, 1, 2, 255]);
        assert_eq!(cut.pixel(1, 1), [2, 2, 4, 255]);
        assert!(crop_frame(&frame, 1, 1, 1, 3).is_none());
    }

    #[test]
    fn screen_to_image_maps_letterboxed_coordinates() {
        // 200x100 image fitted into a 200x200 box -> drawn at y in [50, 150]
        let bounds = Bounds::new(Point::new(px(0.), px(0.)), gpui::size(px(200.), px(200.)));
        assert_eq!(screen_to_image(Point::new(px(100.), px(25.)), bounds, 200, 100), None);
        assert_eq!(screen_to_image(Point::new(px(100.), px(100.)), bounds, 200, 100), Some((100, 50)));
        assert_eq!(screen_to_image(Point::new(px(0.), px(50.)), bounds, 200, 100), Some((0, 0)));
    }

    #[test]
    fn flatten_marks_composites_annotations_preserving_bgra_order() {
        let base = Frame {
            width: 32,
            height: 32,
            bgra: vec![255; 32 * 32 * 4],
        };
        let mut line = Mark::new(MarkKind::Line, (4., 16.), [255, 0, 0], 4.);
        line.go((28., 16.), false);
        let out = flatten_marks(&base, &[Arc::new(line)]);
        assert_eq!((out.width, out.height), (32, 32));
        // Red RGB [255, 0, 0] in BGRA order is [0, 0, 255, 255].
        assert_eq!(out.pixel(16, 16), [0, 0, 255, 255]);
        assert_eq!(out.pixel(16, 2), [255, 255, 255, 255]);
    }
}
