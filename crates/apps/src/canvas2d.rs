//! The shared interactive 2D canvas of the creative apps: a thin GPUI layer over `creative::view2d`.
//!
//! Every editor that draws in two dimensions (plans, vectors, pictures, whiteboards) uses this instead of
//! its own canvas, so that they all pan, zoom and feel alike. It has four parts:
//!
//! * [`Canvas2D`], the state the app keeps: camera, measured size, navigation and pointer. It is plain
//!   data without a window, so an editor's controller is tested by calling its `pointer_*` and `scroll`.
//! * [`CanvasView`], the element ([`Canvas2D::element`]): it measures itself, paints the background, the
//!   adaptive grid, the axes, the app's content and overlay, and the rulers; it pans and zooms by itself
//!   and hands the app [`PointerEvent`]s and [`KeyEvent`]s that carry no toolkit types.
//! * [`Painter`], what the app draws with: world coordinates in, line widths and marks in screen pixels.
//! * [`zoom_bar`] and [`readout`], the controls every editor shows beside its canvas.
//!
//! ```ignore
//! struct Plan { canvas: Canvas2D, walls: Vec<(Vec2, Vec2)>, tool: Tool }
//!
//! // Once: 100 % is 50 pixels a metre, y grows upwards, the grid is 10 cm in tens. The fit waits for the first frame.
//! let mut canvas = Canvas2D::new(50.0, true).with_grid(0.1, 10).with_unit("m");
//! canvas.fit(bounds_of_the_document);
//!
//! // In `render`:
//! let view = self.canvas.element("canvas", |this: &mut Self| &mut this.canvas, cx)
//!     .content(|this, p| p.segments(&this.walls, Stroke::new(p.palette().text, 2.0)))
//!     .overlay(|this, p| this.tool.draw(p))
//!     .on_pointer(|this, event, _, _| this.tool.pointer(event, this.canvas.camera()))
//!     .on_key(|this, key, _, _| this.tool.key(key));
//! v_flex().size_full()
//!     .child(div().flex_1().min_h_0().child(view))
//!     .child(status_bar(cx)
//!         .child(canvas2d::readout(&self.canvas))
//!         .child(div().flex_1())
//!         .child(canvas2d::zoom_bar(&self.canvas, |this: &mut Self| &mut this.canvas, |this| Some(this.bounds()), cx)))
//! ```
//!
//! # What the canvas does by itself
//!
//! * The wheel zooms about the pointer, [`NOTCH_ZOOM`] a notch (with Windows' usual three lines a notch);
//!   a tilted wheel or Shift+wheel pans sideways. A touchpad pans, and zooms with Ctrl.
//! * The middle button drags the view, and so does the left button while Space is held. The cursor is the
//!   closed hand meanwhile. None of this reaches the app.
//! * It takes the keyboard on a press. Space is its own; Escape, Enter, Delete, Backspace, Tab, the arrows,
//!   Home, End, Page Up and Down and keys of one character go to [`CanvasView::on_key`], and a key the app
//!   does not use goes on to whoever else wants it.
//! * A held button owns the pointer: its moves and its release arrive from anywhere, also outside the window.
//!
//! # Two spaces
//!
//! WORLD is the document's own unit. VIEW is pixels from the top-left corner of the drawing area, which is
//! the element without its rulers. [`PointerEvent`] carries both; [`Canvas2D::camera`] converts.
//! Tolerances are pixels: `canvas.camera().view_len_to_world(6.0)` is six pixels in world units.
//!
//! # Not here
//!
//! * The app is not told when the pointer leaves: ask [`Canvas2D::pointer_world`] while drawing, it is `None`
//!   then. When the pointer leaves the window straight from the canvas, the last place stays until it is back.
//! * The toolkit has no four-way arrow, so `CursorHint::Move` shows the open hand, and it cannot turn
//!   text, so the numbers of the left ruler stand one digit under the other.
//! * Numbers are written with a point, as `view2d::format_length` writes them.

use std::rc::Rc;

use creative::geom2d::{Rect2, Vec2};
use creative::vector_edit::{FillRule, PathData, PathSeg};
use creative::view2d::{self, Camera2D, CursorHint, MarqueeMode, SnapKind, SnapResult};
use gpui::{
    App, BorderStyle, Bounds, ClickEvent, ContentMask, Context, CursorStyle, DispatchPhase, Entity, FillOptions, FocusHandle, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    PathBuilder, PathStyle, Pixels, Point, Role, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, TextRun, Window, canvas, div,
    fill, point, px, quad, size,
};
use kit::{Button, IconButton, IconName, Palette, h_flex};

// ---------------------------------------------------------------------------
// Measures
// ---------------------------------------------------------------------------

/// Thickness of the rulers along the top and left edges, in pixels.
pub const RULER_PX: f32 = 20.0;
/// Free room, in pixels, that [`Canvas2D::fit`] leaves around the rectangle.
pub const FIT_MARGIN_PX: f32 = 32.0;
/// Zoom factor of one notch of a mouse wheel.
pub const NOTCH_ZOOM: f32 = 1.1;
/// Lines one wheel notch scrolls with Windows' default setting: that many lines zoom by [`NOTCH_ZOOM`].
const LINES_PER_NOTCH: f32 = 3.0;
/// Pixels of a precise (touchpad) scroll that zoom by [`NOTCH_ZOOM`] while Ctrl is held.
const PIXELS_PER_NOTCH: f32 = 60.0;
/// Pixels one line of a horizontal wheel pans.
const LINE_PAN_PX: f32 = 40.0;

fn finite(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

// ---------------------------------------------------------------------------
// Events, free of GPUI types
// ---------------------------------------------------------------------------

/// What happened to the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerKind {
    /// A button went down inside the canvas. `button` is `Left` or `Right`.
    Down,
    /// The pointer moved: with `button` `None` it hovers, otherwise that button is held (and the pointer may be outside the canvas).
    Move,
    /// The held button was released, anywhere.
    Up,
    /// The held button is gone without a release (it was let go where the window could not see it): abandon the gesture.
    Cancel,
}

/// A drag previews one change against the original snapshot. Never accumulate rounding
/// errors across frames or commit a preview on top of a newer edit.
pub struct ObjectDrag<T> {
    start: Vec2,
    stamp: u64,
    index: usize,
    preview: Option<T>,
}

impl<T: Clone + PartialEq> ObjectDrag<T> {
    pub fn begin(history: &creative::History<T>, start: Vec2, index: usize) -> Self {
        Self { start, stamp: history.stamp(), index, preview: None }
    }

    pub fn displayed<'a>(drag: Option<&'a Self>, history: &'a creative::History<T>) -> &'a T {
        drag.filter(|d| d.stamp == history.stamp()).and_then(|d| d.preview.as_ref()).unwrap_or(history.current())
    }

    pub fn update(
        drag: &mut Option<Self>, history: &mut creative::History<T>, kind: PointerKind, world: Vec2,
        threshold: f32, label: &str, edit: impl FnOnce(&mut T, usize, Vec2) -> bool,
    ) {
        let Some(d) = drag.as_mut() else { return };
        if kind == PointerKind::Cancel || d.stamp != history.stamp() {
            *drag = None;
            return;
        }
        let delta = world.sub(d.start);
        d.preview = None;
        if delta.x.hypot(delta.y) >= threshold {
            let mut doc = history.current().clone();
            if edit(&mut doc, d.index, delta) { d.preview = Some(doc); }
        }
        if kind == PointerKind::Up {
            if let Some(doc) = d.preview.take() {
                history.push(label, creative::Actor::Human, doc);
            }
            *drag = None;
        }
    }
}

/// A mouse button, or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerButton {
    /// No button (a hover move).
    #[default]
    None,
    /// The left button.
    Left,
    /// The right button.
    Right,
    /// The middle button. The canvas pans with it, so apps never receive it.
    Middle,
}

/// The modifier keys held during an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    /// Shift.
    pub shift: bool,
    /// Ctrl.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
}

/// A pointer event of the canvas, in both coordinate spaces of `creative::view2d`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerEvent {
    /// What happened.
    pub kind: PointerKind,
    /// The button it is about: pressed (`Down`), held (`Move`, `None` when hovering), released (`Up`) or lost (`Cancel`).
    pub button: PointerButton,
    /// Pointer position in VIEW pixels: origin at the top-left of the drawing area (inside the rulers), y down.
    pub view: Vec2,
    /// The same position in WORLD units, through the camera as it was when the event arrived.
    pub world: Vec2,
    /// Modifier keys held.
    pub mods: Mods,
    /// 1 for a single press, 2 for a double click, and so on (0 for moves).
    pub clicks: u8,
}

/// A key the canvas hands to the app while it has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// Esc.
    Escape,
    /// Enter.
    Enter,
    /// Delete.
    Delete,
    /// Backspace.
    Backspace,
    /// Tab.
    Tab,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// A key that prints one character, in lower case: `Char('a')`, `Char('0')`, `Char('+')`.
    Char(char),
}

impl Key {
    /// The key GPUI calls `name` (`"escape"`, `"left"`, `"a"`); `None` for keys the canvas does not hand over, Space among them.
    pub fn from_name(name: &str) -> Option<Key> {
        Some(match name {
            "escape" => Key::Escape,
            "enter" => Key::Enter,
            "delete" => Key::Delete,
            "backspace" => Key::Backspace,
            "tab" => Key::Tab,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            _ => {
                let mut chars = name.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_control() && c != ' ' => Key::Char(c.to_lowercase().next().unwrap_or(c)),
                    _ => return None,
                }
            }
        })
    }
}

/// A key press while the canvas has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    /// The key.
    pub key: Key,
    /// Modifier keys held.
    pub mods: Mods,
    /// The key is held down and repeats.
    pub repeat: bool,
}

/// A wheel or touchpad movement, as [`Canvas2D::scroll`] takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    /// Lines of a mouse wheel: `y` zooms about the pointer, `x` (a tilted wheel, or Shift+wheel) pans sideways.
    Lines(Vec2),
    /// Exact pixels of a touchpad: pans, or zooms about the pointer while Ctrl is held.
    Pixels(Vec2),
}

/// Zoom factor for a wheel movement of `lines` lines: one notch of three lines gives [`NOTCH_ZOOM`], and parts of a notch multiply up to it.
pub fn wheel_zoom_factor(lines: f32) -> f32 {
    if !lines.is_finite() {
        return 1.0;
    }
    NOTCH_ZOOM.powf((lines / LINES_PER_NOTCH).clamp(-48.0, 48.0))
}

/// Zoom factor for a precise scroll of `pixels` while Ctrl is held: 60 pixels give [`NOTCH_ZOOM`].
pub fn pixel_zoom_factor(pixels: f32) -> f32 {
    if !pixels.is_finite() {
        return 1.0;
    }
    NOTCH_ZOOM.powf((pixels / PIXELS_PER_NOTCH).clamp(-48.0, 48.0))
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// What the canvas shows besides the app's content.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasOptions {
    /// The document's own grid step, in world units: the grid is never finer than this.
    pub grid_step: f32,
    /// How many steps of one grid level make one of the next (5 or 10 for decimal units, 2 or 4 for pixels).
    pub grid_subdivisions: u32,
    /// Unit shown in the corner of the rulers and in the readout, such as `"m"` or `"px"`. May be empty.
    pub unit: String,
    /// Draw the adaptive grid.
    pub show_grid: bool,
    /// Draw the rulers along the top and left edges. They take [`RULER_PX`] from the drawing area.
    pub show_rulers: bool,
    /// Draw the two axes through the world origin.
    pub show_axes: bool,
}

impl Default for CanvasOptions {
    fn default() -> Self {
        Self { grid_step: 1.0, grid_subdivisions: 5, unit: String::new(), show_grid: true, show_rulers: true, show_axes: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    Idle,
    /// The layer pans: the button that holds it and the last pointer position in view pixels.
    Pan { button: PointerButton, last: Vec2 },
    /// The app has a button down.
    App(PointerButton),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pending {
    Fit(Rect2),
    Center(Vec2),
}

/// The state of one canvas, kept by the app in its own state: camera, measured size, navigation gesture, pointer and options.
///
/// Everything here is plain data and plain methods, so an editor can be driven in a unit test without a
/// window: feed [`pointer_down`](Self::pointer_down), [`pointer_move`](Self::pointer_move),
/// [`pointer_up`](Self::pointer_up) and [`scroll`](Self::scroll) by hand. In a window the element does that.
#[derive(Clone, Debug)]
pub struct Canvas2D {
    camera: Camera2D,
    /// Grid, rulers, axes and unit. Change them freely; the next frame shows it.
    pub options: CanvasOptions,
    view_size: Vec2,
    pending: Option<Pending>,
    gesture: Gesture,
    space: bool,
    pointer: Option<Vec2>,
    cursor: CursorHint,
    focus: Option<FocusHandle>,
}

impl Canvas2D {
    /// A canvas whose 100 % is `unit_zoom` view pixels per world unit, with world Y growing upwards (CAD) or downwards (pixels).
    pub fn new(unit_zoom: f32, y_up: bool) -> Self {
        Self {
            camera: Camera2D::new(unit_zoom, y_up),
            options: CanvasOptions::default(),
            view_size: Vec2::ZERO,
            pending: None,
            gesture: Gesture::Idle,
            space: false,
            pointer: None,
            cursor: CursorHint::Default,
            focus: None,
        }
    }

    /// The same canvas with another grid: the document's step in world units and the steps per level.
    pub fn with_grid(mut self, step: f32, subdivisions: u32) -> Self {
        (self.options.grid_step, self.options.grid_subdivisions) = (step, subdivisions);
        self
    }

    /// The same canvas with a unit for the rulers and the readout.
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.options.unit = unit.into();
        self
    }

    /// The camera: `world_to_view`, `view_to_world`, `zoom`, `view_len_to_world` for pixel tolerances.
    pub fn camera(&self) -> &Camera2D {
        &self.camera
    }

    /// Put back a camera that was saved with the document. Repaired when it holds unusable numbers; a waiting fit is dropped.
    pub fn set_camera(&mut self, camera: Camera2D) {
        self.camera = camera.sanitized();
        self.pending = None;
    }

    /// Size of the drawing area in pixels (inside the rulers). Zero until the first frame measured it.
    pub fn view_size(&self) -> Vec2 {
        self.view_size
    }

    /// Whether the size is known, that is, a frame was drawn.
    pub fn is_measured(&self) -> bool {
        self.view_size.x > 0.0 && self.view_size.y > 0.0
    }

    /// The world rectangle in sight.
    pub fn visible_world(&self) -> Rect2 {
        self.camera.visible_world(self.view_size)
    }

    /// Where the pointer is in view pixels; `None` while it is not over the canvas (and holds nothing of it).
    pub fn pointer_view(&self) -> Option<Vec2> {
        self.pointer
    }

    /// Where the pointer is in world units, through the camera as it is now.
    pub fn pointer_world(&self) -> Option<Vec2> {
        self.pointer.map(|p| self.camera.view_to_world(p))
    }

    /// The zoom as a percentage (100 at the unit zoom).
    pub fn zoom_percent(&self) -> f32 {
        self.camera.zoom_percent()
    }

    fn center(&self) -> Vec2 {
        self.view_size.scale(0.5)
    }

    /// Step to the next round percentage above, about the centre of the view. Returns whether the zoom changed.
    pub fn zoom_in(&mut self) -> bool {
        self.camera.step_zoom(self.center(), true)
    }

    /// Step to the next round percentage below, about the centre of the view. Returns whether the zoom changed.
    pub fn zoom_out(&mut self) -> bool {
        self.camera.step_zoom(self.center(), false)
    }

    /// Back to 100 %, about the centre of the view. Returns whether the zoom changed.
    pub fn zoom_reset(&mut self) -> bool {
        self.camera.set_zoom_about(self.center(), self.camera.unit_zoom)
    }

    /// Show the whole of `world`, with [`FIT_MARGIN_PX`] around it. Before the first frame the size is not
    /// known: the fit then waits and is applied as soon as it is, so call it right after opening a document.
    pub fn fit(&mut self, world: Rect2) {
        if self.is_measured() {
            self.camera.fit(world, self.view_size, FIT_MARGIN_PX);
            self.pending = None;
        } else {
            self.pending = Some(Pending::Fit(world));
        }
    }

    /// Put `world` at the centre of the view without changing the zoom. Waits for the size like [`fit`](Self::fit).
    pub fn center_on(&mut self, world: Vec2) {
        if self.is_measured() {
            self.camera.center_on(world, self.view_size);
            self.pending = None;
        } else {
            self.pending = Some(Pending::Center(world));
        }
    }

    /// The cursor the app wants over the canvas (a resize arrow over a handle, a crosshair for a drawing tool).
    /// The layer shows the hands by itself while Space is held or the view is panned.
    pub fn set_cursor(&mut self, hint: CursorHint) {
        self.cursor = hint;
    }

    /// The cursor to show now: the grabbing hand while panning, the open hand while Space is held, else the app's.
    pub fn cursor(&self) -> CursorHint {
        match self.gesture {
            Gesture::Pan { .. } => CursorHint::Grabbing,
            Gesture::App(_) => self.cursor,
            Gesture::Idle if self.space => CursorHint::Grab,
            Gesture::Idle => self.cursor,
        }
    }

    /// Whether the layer is panning (middle button, or Space with the left button).
    pub fn is_panning(&self) -> bool {
        matches!(self.gesture, Gesture::Pan { .. })
    }

    /// The button the app holds on the canvas, `None` when there is none.
    pub fn held_button(&self) -> PointerButton {
        match self.gesture {
            Gesture::App(button) => button,
            _ => PointerButton::None,
        }
    }

    /// Whether a button is held on the canvas, by the app or by the layer: the pointer is captured.
    pub fn is_captured(&self) -> bool {
        self.gesture != Gesture::Idle
    }

    /// Whether Space is held.
    pub fn is_space_held(&self) -> bool {
        self.space
    }

    fn inside(&self, view: Vec2) -> bool {
        finite(view) && view.x >= 0.0 && view.y >= 0.0 && view.x <= self.view_size.x && view.y <= self.view_size.y
    }

    fn event(&self, kind: PointerKind, button: PointerButton, view: Vec2, mods: Mods, clicks: u8) -> PointerEvent {
        PointerEvent { kind, button, view, world: self.camera.view_to_world(view), mods, clicks }
    }

    // ----- What the element feeds in. A controller test can call them too. -----

    /// The drawing area was measured. Applies a waiting [`fit`](Self::fit) or [`center_on`](Self::center_on).
    /// Returns whether anything changed. The world point at the top-left corner stays where it is when the size changes.
    pub fn set_view_size(&mut self, size: Vec2) -> bool {
        let size = if finite(size) { Vec2::new(size.x.max(0.0), size.y.max(0.0)) } else { Vec2::ZERO };
        if size == self.view_size {
            return false;
        }
        self.view_size = size;
        if self.is_measured() {
            match self.pending.take() {
                Some(Pending::Fit(rect)) => drop(self.camera.fit(rect, size, FIT_MARGIN_PX)),
                Some(Pending::Center(point)) => self.camera.center_on(point, size),
                None => {}
            }
        }
        true
    }

    /// A button went down at `view`. Returns the event for the app, or `None` when the layer keeps the press:
    /// the middle button and Space+left pan, a press outside the drawing area or during another gesture is ignored.
    pub fn pointer_down(&mut self, button: PointerButton, view: Vec2, mods: Mods, clicks: u8) -> Option<PointerEvent> {
        if self.gesture != Gesture::Idle || !self.inside(view) {
            return None;
        }
        self.pointer = Some(view);
        match button {
            PointerButton::Middle => self.gesture = Gesture::Pan { button, last: view },
            PointerButton::Left if self.space => self.gesture = Gesture::Pan { button, last: view },
            PointerButton::Left | PointerButton::Right => {
                self.gesture = Gesture::App(button);
                return Some(self.event(PointerKind::Down, button, view, mods, clicks.max(1)));
            }
            PointerButton::None => {}
        }
        None
    }

    /// The pointer moved to `view` with `pressed` held (as the system reports it). Returns the event for the app:
    /// a hover move inside the drawing area, a move of the button the app holds (anywhere), a `Cancel` when
    /// that button is no longer held, and `None` while the layer pans or the pointer is elsewhere.
    pub fn pointer_move(&mut self, view: Vec2, pressed: PointerButton, mods: Mods) -> Option<PointerEvent> {
        if !finite(view) {
            return None;
        }
        match self.gesture {
            Gesture::Pan { button, last } => {
                self.pointer = Some(view);
                if pressed == button {
                    self.camera.pan_by_view(view.sub(last));
                    self.gesture = Gesture::Pan { button, last: view };
                } else {
                    self.gesture = Gesture::Idle;
                }
                None
            }
            Gesture::App(button) => {
                self.pointer = Some(view);
                if pressed == button {
                    Some(self.event(PointerKind::Move, button, view, mods, 0))
                } else {
                    self.gesture = Gesture::Idle;
                    Some(self.event(PointerKind::Cancel, button, view, mods, 0))
                }
            }
            Gesture::Idle if self.inside(view) => {
                self.pointer = Some(view);
                Some(self.event(PointerKind::Move, PointerButton::None, view, mods, 0))
            }
            Gesture::Idle => {
                self.pointer = None;
                None
            }
        }
    }

    /// A button was released at `view`. Returns the `Up` for the app when it is the button the app holds.
    pub fn pointer_up(&mut self, button: PointerButton, view: Vec2, mods: Mods, clicks: u8) -> Option<PointerEvent> {
        match self.gesture {
            Gesture::Pan { button: held, last } if held == button => {
                if finite(view) {
                    self.camera.pan_by_view(view.sub(last));
                    self.pointer = Some(view);
                }
                self.gesture = Gesture::Idle;
                None
            }
            Gesture::App(held) if held == button => {
                let view = if finite(view) { view } else { self.pointer.unwrap_or(Vec2::ZERO) };
                self.pointer = Some(view);
                self.gesture = Gesture::Idle;
                Some(self.event(PointerKind::Up, button, view, mods, clicks.max(1)))
            }
            _ => None,
        }
    }

    /// The pointer left the canvas without holding anything of it.
    pub fn pointer_leave(&mut self) -> bool {
        if self.gesture == Gesture::Idle && self.pointer.is_some() {
            self.pointer = None;
            return true;
        }
        false
    }

    /// The wheel or the touchpad moved with the pointer at `view`: see [`Scroll`]. Returns whether the camera changed.
    /// A zoom keeps the world point under the pointer where it is.
    pub fn scroll(&mut self, view: Vec2, delta: Scroll, mods: Mods) -> bool {
        if !finite(view) {
            return false;
        }
        let before = self.camera;
        match delta {
            Scroll::Lines(lines) => {
                if lines.y != 0.0 {
                    self.camera.zoom_about(view, wheel_zoom_factor(lines.y));
                }
                if lines.x != 0.0 && lines.x.is_finite() {
                    self.camera.pan_by_view(Vec2::new(lines.x * LINE_PAN_PX, 0.0));
                }
            }
            Scroll::Pixels(pixels) if mods.ctrl => {
                self.camera.zoom_about(view, pixel_zoom_factor(pixels.y));
            }
            Scroll::Pixels(pixels) => self.camera.pan_by_view(pixels),
        }
        if self.gesture != Gesture::Idle || self.inside(view) {
            self.pointer = Some(view);
        }
        self.camera != before
    }

    /// The camera moved under a resting pointer, so the same place on screen is another place of the world:
    /// the move to tell the app, as [`pointer_move`](Self::pointer_move) would give it.
    pub fn pointer_refresh(&mut self, mods: Mods) -> Option<PointerEvent> {
        let view = self.pointer?;
        match self.gesture {
            Gesture::Pan { .. } => None,
            Gesture::App(button) => Some(self.event(PointerKind::Move, button, view, mods, 0)),
            Gesture::Idle => self.inside(view).then(|| self.event(PointerKind::Move, PointerButton::None, view, mods, 0)),
        }
    }

    /// Space went down or up. While it is held, a left press pans instead of reaching the app.
    pub fn set_space_held(&mut self, held: bool) -> bool {
        std::mem::replace(&mut self.space, held) != held
    }

    /// The text of the readout: the pointer's world position, when it is over the canvas, and the zoom.
    /// Lengths carry as many decimals as one pixel is worth at this zoom.
    pub fn readout_text(&self) -> String {
        let zoom = zoom_text(self.zoom_percent());
        match self.pointer_world() {
            Some(world) => {
                let step = view2d::nice_step(self.camera.view_len_to_world(1.0));
                let unit = self.options.unit.as_str();
                format!("x {}   y {}   {zoom}", view2d::format_length(world.x, unit, step), view2d::format_length(world.y, unit, step))
            }
            None => zoom,
        }
    }
}

/// A zoom percentage as people read it: whole numbers from 10 % up, one decimal below.
pub fn zoom_text(percent: f32) -> String {
    if !percent.is_finite() {
        "--".into()
    } else if percent >= 9.95 {
        format!("{percent:.0}%")
    } else {
        format!("{percent:.1}%")
    }
}

// ---------------------------------------------------------------------------
// Geometry of what is painted, free of GPUI types
// ---------------------------------------------------------------------------

/// The part of the segment `a`-`b` inside `rect`, as a parameter range (0 at `a`, 1 at `b`); `None` when it misses.
fn clip_range(a: Vec2, b: Vec2, rect: Rect2) -> Option<(f32, f32)> {
    if !(finite(a) && finite(b)) {
        return None;
    }
    let d = b.sub(a);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-d.x, a.x - rect.min.x), (d.x, rect.max.x - a.x), (-d.y, a.y - rect.min.y), (d.y, rect.max.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    Some((t0, t1))
}

/// A stretch of a polyline that is in sight.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    points: Vec<Vec2>,
    /// The whole closed outline is in sight: the last point joins the first.
    closed: bool,
}

/// The stretches of a polyline inside `rect`, cut at its edges. Corners that are in sight stay inside one
/// stretch, so their joins are drawn; what is out of sight costs nothing.
fn visible_runs(points: &[Vec2], closed: bool, rect: Rect2) -> Vec<Run> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let closed = closed && n > 2;
    let segments = if closed { n } else { n - 1 };
    let mut runs: Vec<Run> = Vec::new();
    let mut current: Vec<Vec2> = Vec::new();
    fn flush(current: &mut Vec<Vec2>, runs: &mut Vec<Run>) {
        if current.len() >= 2 {
            runs.push(Run { points: std::mem::take(current), closed: false });
        } else {
            current.clear();
        }
    }
    // Whether anything was cut, and whether the outline passes through its first point in sight.
    let (mut cut, mut starts_whole, mut ends_whole) = (false, false, false);
    for i in 0..segments {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let Some((t0, t1)) = clip_range(a, b, rect) else {
            cut = true;
            flush(&mut current, &mut runs);
            continue;
        };
        let d = b.sub(a);
        if t0 > 0.0 {
            cut = true;
            flush(&mut current, &mut runs);
        }
        if current.is_empty() {
            current.push(if t0 > 0.0 { a.add(d.scale(t0)) } else { a });
            starts_whole |= i == 0 && t0 <= 0.0;
        }
        current.push(if t1 < 1.0 { a.add(d.scale(t1)) } else { b });
        ends_whole = i == segments - 1 && t1 >= 1.0;
        if t1 < 1.0 {
            cut = true;
            flush(&mut current, &mut runs);
        }
    }
    if closed && !cut {
        current.pop();
        return vec![Run { points: current, closed: true }];
    }
    flush(&mut current, &mut runs);
    if closed && starts_whole && ends_whole && runs.len() >= 2 {
        let mut tail = runs.pop().map(|r| r.points).unwrap_or_default();
        let head = runs.remove(0).points;
        tail.extend_from_slice(&head[1..]);
        runs.insert(0, Run { points: tail, closed: false });
    }
    runs
}

/// A polygon cut to `rect` (Sutherland-Hodgman). Inside the rectangle the result covers exactly what the polygon covers.
fn clip_polygon(points: &[Vec2], rect: Rect2) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = points.iter().copied().filter(|p| finite(*p)).collect();
    for edge in 0..4 {
        if out.len() < 3 {
            return Vec::new();
        }
        let input = std::mem::take(&mut out);
        let inside = |p: Vec2| match edge {
            0 => p.x >= rect.min.x,
            1 => p.x <= rect.max.x,
            2 => p.y >= rect.min.y,
            _ => p.y <= rect.max.y,
        };
        let cross = |a: Vec2, b: Vec2| match edge {
            0 | 1 => {
                let x = if edge == 0 { rect.min.x } else { rect.max.x };
                Vec2::new(x, a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
            }
            _ => {
                let y = if edge == 2 { rect.min.y } else { rect.max.y };
                Vec2::new(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y), y)
            }
        };
        let mut previous = input[input.len() - 1];
        for &p in &input {
            match (inside(previous), inside(p)) {
                (true, true) => out.push(p),
                (true, false) => out.push(cross(previous, p)),
                (false, true) => {
                    out.push(cross(previous, p));
                    out.push(p);
                }
                (false, false) => {}
            }
            previous = p;
        }
    }
    if out.len() < 3 { Vec::new() } else { out }
}

/// The dashes of a polyline, `on` long and `off` apart, that are inside `clip`.
///
/// The pattern runs along the whole polyline from its first point and goes on around corners, so the
/// dashes stay where they are when the view is panned and only those in sight are made.
fn dash_polyline(points: &[Vec2], closed: bool, on: f32, off: f32, clip: Rect2) -> Vec<(Vec2, Vec2)> {
    let n = points.len();
    let mut out = Vec::new();
    if n < 2 {
        return out;
    }
    let segments = if closed && n > 2 { n } else { n - 1 };
    let dashed = on.is_finite() && off.is_finite() && on > 0.0 && off > 0.0;
    let (on, period) = if dashed { (on.max(0.5) as f64, (on.max(0.5) + off.max(0.5)) as f64) } else { (1.0, 1.0) };
    let mut walked = 0.0f64;
    for i in 0..segments {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let d = b.sub(a);
        let len = d.len() as f64;
        if !(len.is_finite() && len > 0.0) {
            continue;
        }
        if let Some((t0, t1)) = clip_range(a, b, clip) {
            let at = |s: f64| a.add(d.scale(((s - walked) / len) as f32));
            let (s0, s1) = (walked + t0 as f64 * len, walked + t1 as f64 * len);
            if !dashed {
                out.push((at(s0), at(s1)));
            } else {
                let mut k = (s0 / period).floor();
                loop {
                    let start = k * period;
                    if start >= s1 {
                        break;
                    }
                    let (from, to) = (start.max(s0), (start + on).min(s1));
                    // A sliver left by rounding at the edge of the view is not a dash.
                    if to > from + 0.01 {
                        out.push((at(from), at(to)));
                    }
                    k += 1.0;
                }
            }
        }
        walked += len;
    }
    out
}

/// Most chords one arc is drawn with.
const ARC_MAX_CHORDS: usize = 2048;

/// Points of an elliptical arc about `center`, close enough that no chord is further than `tolerance` from the curve.
///
/// Angles are in degrees as `atan2(y, x)` measures them; `sweep_deg` is signed and limited to one turn.
/// The first and last points are exactly the arc's ends (a full turn repeats the first point).
fn arc_points(center: Vec2, rx: f32, ry: f32, start_deg: f32, sweep_deg: f32, tolerance: f32) -> Vec<Vec2> {
    if !(finite(center) && rx.is_finite() && ry.is_finite() && start_deg.is_finite() && sweep_deg.is_finite()) {
        return Vec::new();
    }
    let (rx, ry) = (rx.abs() as f64, ry.abs() as f64);
    let r = rx.max(ry);
    let sweep = (sweep_deg.clamp(-360.0, 360.0) as f64).to_radians();
    if !(r > 0.0) || sweep == 0.0 {
        return Vec::new();
    }
    let tol = if tolerance.is_finite() && tolerance > 0.0 { tolerance as f64 } else { r * 0.01 };
    // A chord of angle `step` is `r * (1 - cos(step / 2))` away from its arc.
    let coarsest = std::f64::consts::FRAC_PI_4;
    let step = if tol >= r { coarsest } else { (2.0 * (1.0 - tol / r).acos()).clamp(1e-4, coarsest) };
    let chords = ((sweep.abs() / step).ceil() as usize).clamp(1, ARC_MAX_CHORDS);
    let start = (start_deg as f64).to_radians();
    (0..=chords)
        .map(|i| {
            let angle = start + sweep * (i as f64 / chords as f64);
            Vec2::new((center.x as f64 + rx * angle.cos()) as f32, (center.y as f64 + ry * angle.sin()) as f32)
        })
        .collect()
}

/// Gap between a measured point and the start of its extension line, in pixels.
const DIMENSION_GAP_PX: f32 = 3.0;
/// How far an extension line goes past the dimension line, in pixels.
const DIMENSION_OVER_PX: f32 = 5.0;
/// Half length of the slash at each end of a dimension line, in pixels.
const DIMENSION_TICK_PX: f32 = 5.0;

/// The lines of a dimension, in view pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DimensionGeometry {
    /// The dimension line, parallel to the measured distance.
    line: (Vec2, Vec2),
    /// From near each measured point to a little past the dimension line.
    extensions: [(Vec2, Vec2); 2],
    /// The slash at each end.
    ticks: [(Vec2, Vec2); 2],
    /// Middle of the dimension line: the text is centred here.
    text_at: Vec2,
}

/// Lay out a dimension between the view points `a` and `b`, its line `offset_px` away from them: to the right of
/// the way from `a` to `b` as the screen shows it for a positive offset, to the left for a negative one.
fn dimension_geometry(a: Vec2, b: Vec2, offset_px: f32) -> Option<DimensionGeometry> {
    if !(finite(a) && finite(b) && offset_px.is_finite()) {
        return None;
    }
    let along = b.sub(a).normalized();
    if along == Vec2::ZERO {
        return None;
    }
    let side = if offset_px < 0.0 { -1.0 } else { 1.0 };
    let normal = along.perp().scale(side);
    let reach = offset_px.abs();
    let (la, lb) = (a.add(normal.scale(reach)), b.add(normal.scale(reach)));
    let extension = |p: Vec2| (p.add(normal.scale(DIMENSION_GAP_PX.min(reach))), p.add(normal.scale(reach + DIMENSION_OVER_PX)));
    let slash = along.add(normal).normalized().scale(DIMENSION_TICK_PX);
    let tick = |p: Vec2| (p.sub(slash), p.add(slash));
    Some(DimensionGeometry { line: (la, lb), extensions: [extension(a), extension(b)], ticks: [tick(la), tick(lb)], text_at: la.add(lb).scale(0.5) })
}

// ---------------------------------------------------------------------------
// Painter
// ---------------------------------------------------------------------------

/// Room around the drawing area, in pixels, in which things are still drawn. Lines that leave it are cut there.
const CULL_MARGIN_PX: f32 = 64.0;
/// Widest stroke, in pixels. Less than the room above, so that a cut is never seen.
const MAX_STROKE_PX: f32 = 48.0;
/// How far a flattened curve may be from the true one, in pixels.
const CURVE_TOLERANCE_PX: f32 = 0.2;
/// Curves whose box stays within this many pixels of the view go to the toolkit as curves; others are flattened and cut.
const CURVE_SAFE_PX: f32 = 16000.0;
/// Text sized in world units is not drawn below this height in pixels, and not larger than the second.
const WORLD_TEXT_MIN_PX: f32 = 2.0;
const WORLD_TEXT_MAX_PX: f32 = 400.0;
/// Side of a handle, in pixels.
pub const HANDLE_PX: f32 = 8.0;

/// How a line is drawn. Width and dashes are in screen pixels, whatever the zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// The colour, from the palette.
    pub color: Hsla,
    /// Width in pixels.
    pub width: f32,
    /// Lengths of a dash and of the gap after it, in pixels. `None` draws a solid line.
    pub dash: Option<(f32, f32)>,
}

impl Stroke {
    /// A solid line.
    pub fn new(color: Hsla, width: f32) -> Self {
        Self { color, width, dash: None }
    }

    /// The same line in dashes `on` pixels long and `off` pixels apart.
    pub fn dashed(mut self, on: f32, off: f32) -> Self {
        self.dash = Some((on, off));
        self
    }
}

/// Where a text stands sideways of its point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    /// It begins at the point.
    #[default]
    Start,
    /// Its middle is at the point.
    Center,
    /// It ends at the point.
    End,
}

/// Where a text stands above or below its point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// The point is on the line the letters stand on.
    #[default]
    Baseline,
    /// The point is at half the height of the line.
    Middle,
}

/// How a text is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Label {
    /// Height of the font in pixels. [`Painter::text_world`] sets it from the zoom instead.
    pub size: f32,
    /// The colour, from the palette.
    pub color: Hsla,
    /// Sideways placement.
    pub align: Align,
    /// Vertical placement.
    pub anchor: Anchor,
    /// Colour of a rounded background behind the text, so that it reads over the drawing.
    pub pill: Option<Hsla>,
    /// Shift in pixels after everything else, such as `(8, -8)` to stand beside a point.
    pub offset: Vec2,
}

impl Label {
    /// A text that begins at its point and stands on it.
    pub fn new(size: f32, color: Hsla) -> Self {
        Self { size, color, align: Align::Start, anchor: Anchor::Baseline, pill: None, offset: Vec2::ZERO }
    }

    /// Sideways placement.
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// Centred on its point in both directions.
    pub fn centered(mut self) -> Self {
        (self.align, self.anchor) = (Align::Center, Anchor::Middle);
        self
    }

    /// At half height of its point instead of standing on it.
    pub fn middle(mut self) -> Self {
        self.anchor = Anchor::Middle;
        self
    }

    /// With a rounded background of this colour.
    pub fn pill(mut self, background: Hsla) -> Self {
        self.pill = Some(background);
        self
    }

    /// Shifted by this many pixels.
    pub fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = Vec2::new(x, y);
        self
    }
}

/// How a handle looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HandleState {
    /// At rest.
    #[default]
    Normal,
    /// The pointer is over it, or it is being dragged.
    Hot,
    /// It is selected (a node of a path, say).
    Selected,
}

/// Strokes of one colour and width that wait to be painted as one path.
struct Batch {
    color: Hsla,
    width: f32,
    builder: PathBuilder,
    used: bool,
}

fn window_point(origin: Vec2, view: Vec2) -> Point<Pixels> {
    point(px(origin.x + view.x), px(origin.y + view.y))
}

impl Batch {
    fn segment(&mut self, origin: Vec2, a: Vec2, b: Vec2) {
        self.builder.move_to(window_point(origin, a));
        self.builder.line_to(window_point(origin, b));
        self.used = true;
    }

    fn run(&mut self, origin: Vec2, points: &[Vec2], closed: bool) {
        let Some((first, rest)) = points.split_first() else { return };
        self.builder.move_to(window_point(origin, *first));
        for p in rest {
            self.builder.line_to(window_point(origin, *p));
        }
        if closed {
            self.builder.close();
        }
        self.used = true;
    }
}

/// The ends of the part `t0..t1` of the segment `a`-`b`, exact where nothing was cut.
fn cut(a: Vec2, b: Vec2, (t0, t1): (f32, f32)) -> (Vec2, Vec2) {
    let d = b.sub(a);
    (if t0 > 0.0 { a.add(d.scale(t0)) } else { a }, if t1 < 1.0 { a.add(d.scale(t1)) } else { b })
}

fn rect_inside(inner: Rect2, outer: Rect2) -> bool {
    inner.min.x >= outer.min.x && inner.min.y >= outer.min.y && inner.max.x <= outer.max.x && inner.max.y <= outer.max.y
}

fn path_is_finite(path: &PathData) -> bool {
    path.subpaths.iter().all(|s| {
        finite(s.start)
            && s.segments.iter().all(|seg| match *seg {
                PathSeg::LineTo(p) => finite(p),
                PathSeg::QuadTo(c, p) => finite(c) && finite(p),
                PathSeg::CubicTo(c1, c2, p) => finite(c1) && finite(c2) && finite(p),
            })
    })
}

/// Put a path into a builder with its curves as curves.
fn trace(builder: &mut PathBuilder, path: &PathData, camera: &Camera2D, origin: Vec2) {
    let at = |p: Vec2| window_point(origin, camera.world_to_view(p));
    for sub in &path.subpaths {
        if sub.segments.is_empty() && !sub.closed {
            continue;
        }
        builder.move_to(at(sub.start));
        for segment in &sub.segments {
            match *segment {
                PathSeg::LineTo(p) => builder.line_to(at(p)),
                PathSeg::QuadTo(c, p) => builder.curve_to(at(p), at(c)),
                PathSeg::CubicTo(c1, c2, p) => builder.cubic_bezier_to(at(p), at(c1), at(c2)),
            }
        }
        if sub.closed {
            builder.close();
        }
    }
}

fn identity_camera() -> Camera2D {
    Camera2D { zoom: 1.0, origin: Vec2::ZERO, y_up: false, min_zoom: 1.0, max_zoom: 1.0, unit_zoom: 1.0 }
}

/// Draws on the canvas in WORLD coordinates, with line widths, dashes, text and marks sized in screen pixels.
///
/// The app gets one in the closures of [`CanvasView::content`] and [`CanvasView::overlay`]. Everything is cut to
/// the drawing area, and what lies outside costs next to nothing: a plan with thousands of walls is cheap to
/// draw when zoomed in on one room. Lines of one colour and width that follow each other go to the screen as
/// one path, so draw things of one style together ([`segments`](Self::segments) takes them all at once).
///
/// Inside [`in_view`](Self::in_view) the same methods take VIEW pixels instead.
pub struct Painter<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
    palette: Palette,
    camera: Camera2D,
    /// Window position of the drawing area's top-left corner.
    origin: Vec2,
    view_size: Vec2,
    /// The drawing area and the room around it, in view pixels.
    clip: Rect2,
    font: gpui::Font,
    batch: Option<Batch>,
}

impl<'a> Painter<'a> {
    fn new(window: &'a mut Window, cx: &'a mut App, camera: Camera2D, origin: Vec2, view_size: Vec2, palette: Palette) -> Self {
        let font = window.text_style().to_run(0).font;
        let clip = Rect2 { min: Vec2::new(-CULL_MARGIN_PX, -CULL_MARGIN_PX), max: Vec2::new(view_size.x + CULL_MARGIN_PX, view_size.y + CULL_MARGIN_PX) };
        Self { window, cx, palette, camera, origin, view_size, clip, font, batch: None }
    }

    /// The colours of the suite. Take every colour from here.
    pub fn palette(&self) -> Palette {
        self.palette
    }

    /// The camera drawn through.
    pub fn camera(&self) -> &Camera2D {
        &self.camera
    }

    /// View pixels per world unit.
    pub fn zoom(&self) -> f32 {
        self.camera.zoom
    }

    /// Size of the drawing area in pixels.
    pub fn view_size(&self) -> Vec2 {
        self.view_size
    }

    /// The world rectangle in sight, to skip what is elsewhere before even handing it over.
    pub fn visible(&self) -> Rect2 {
        self.camera.visible_world(self.view_size)
    }

    /// Whether any of `world` is in sight.
    pub fn sees(&self, world: Rect2) -> bool {
        view2d::rect_intersects_rect(self.camera.world_rect_to_view(world), self.clip)
    }

    /// A length of `pixels` on screen, in world units: for sizes that must not change with the zoom.
    pub fn px(&self, pixels: f32) -> f32 {
        self.camera.view_len_to_world(pixels)
    }

    /// Where a world point is in view pixels.
    pub fn to_view(&self, world: Vec2) -> Vec2 {
        self.camera.world_to_view(world)
    }

    /// Draw in VIEW pixels (origin at the top-left of the drawing area, y down) for the length of `draw`:
    /// every method takes pixels where it takes world units otherwise. For things that belong to the screen,
    /// such as a hint beside the pointer.
    pub fn in_view<R>(&mut self, draw: impl FnOnce(&mut Self) -> R) -> R {
        let world = std::mem::replace(&mut self.camera, identity_camera());
        let result = draw(self);
        self.camera = world;
        result
    }

    fn batch(&mut self, stroke: Stroke) -> &mut Batch {
        let width = if stroke.width.is_finite() { stroke.width.clamp(0.25, MAX_STROKE_PX) } else { 1.0 };
        if self.batch.as_ref().is_some_and(|b| b.color != stroke.color || b.width != width) {
            self.flush();
        }
        self.batch.get_or_insert_with(|| Batch { color: stroke.color, width, builder: PathBuilder::stroke(px(width)), used: false })
    }

    /// Paint the lines that wait. The canvas does it by itself before anything that is not a line, and at the end.
    fn flush(&mut self) {
        if let Some(batch) = self.batch.take()
            && batch.used
            && let Ok(path) = batch.builder.build()
        {
            self.window.paint_path(path, batch.color);
        }
    }

    // ----- In view pixels -----

    fn line_view(&mut self, a: Vec2, b: Vec2, stroke: Stroke) {
        if stroke.dash.is_some() {
            return self.stroke_view(&[a, b], false, stroke);
        }
        if let Some(range) = clip_range(a, b, self.clip) {
            let (origin, (a, b)) = (self.origin, cut(a, b, range));
            self.batch(stroke).segment(origin, a, b);
        }
    }

    fn stroke_view(&mut self, points: &[Vec2], closed: bool, stroke: Stroke) {
        if points.len() < 2 || stroke.color.a <= 0.0 {
            return;
        }
        let (origin, clip) = (self.origin, self.clip);
        match stroke.dash {
            Some((on, off)) => {
                let dashes = dash_polyline(points, closed, on, off, clip);
                let batch = self.batch(stroke);
                for (a, b) in dashes {
                    batch.segment(origin, a, b);
                }
            }
            None => {
                let runs = visible_runs(points, closed, clip);
                let batch = self.batch(stroke);
                for run in runs {
                    batch.run(origin, &run.points, run.closed);
                }
            }
        }
    }

    fn fill_view(&mut self, contours: &[Vec<Vec2>], color: Hsla, rule: gpui::FillRule) {
        if color.a <= 0.0 {
            return;
        }
        self.flush();
        let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule: rule }));
        let mut any = false;
        for contour in contours {
            let whole = view2d::bounding_rect(contour).is_some_and(|b| rect_inside(b, self.clip)) && contour.iter().all(|p| finite(*p));
            let cut_to_view;
            let points = if whole {
                contour.as_slice()
            } else {
                cut_to_view = clip_polygon(contour, self.clip);
                cut_to_view.as_slice()
            };
            if points.len() < 3 {
                continue;
            }
            builder.move_to(window_point(self.origin, points[0]));
            for p in &points[1..] {
                builder.line_to(window_point(self.origin, *p));
            }
            builder.close();
            any = true;
        }
        if any && let Ok(path) = builder.build() {
            self.window.paint_path(path, color);
        }
    }

    fn shape_view(&mut self, points: Vec<Vec2>, fill: Option<Hsla>, stroke: Option<Stroke>) {
        if let Some(stroke) = stroke {
            if let Some(color) = fill {
                self.fill_view(std::slice::from_ref(&points), color, gpui::FillRule::NonZero);
            }
            self.stroke_view(&points, true, stroke);
        } else if let Some(color) = fill {
            self.fill_view(&[points], color, gpui::FillRule::NonZero);
        }
    }

    fn quad_view(&mut self, rect: Rect2, radius: f32, fill: Hsla, border: f32, border_color: Hsla) {
        self.flush();
        // On whole pixels, so that small marks are sharp.
        let (left, top) = ((self.origin.x + rect.min.x).round(), (self.origin.y + rect.min.y).round());
        let bounds = Bounds { origin: point(px(left), px(top)), size: size(px(rect.width().round().max(1.0)), px(rect.height().round().max(1.0))) };
        self.window.paint_quad(quad(bounds, radius, fill, border, border_color, BorderStyle::default()));
    }

    fn text_view(&mut self, anchor: Vec2, text: &str, label: &Label, font_px: f32) -> f32 {
        if text.is_empty() || !finite(anchor) || !(font_px.is_finite() && font_px > 0.0) || label.color.a <= 0.0 {
            return 0.0;
        }
        // Before the cost of shaping: a generous guess of the room the text takes.
        let reach = (text.chars().count() as f32 + 2.0) * font_px;
        if anchor.x - reach > self.view_size.x || anchor.x + reach < 0.0 || anchor.y - 2.0 * font_px > self.view_size.y || anchor.y + 2.0 * font_px < 0.0 {
            return 0.0;
        }
        self.flush();
        let text = if text.contains(['\n', '\r']) { text.replace(['\n', '\r'], " ") } else { text.to_owned() };
        let run = TextRun { len: text.len(), font: self.font.clone(), color: label.color, background_color: None, underline: None, strikethrough: None };
        let line = self.window.text_system().shape_line(SharedString::from(text), px(font_px), &[run], None);
        let (width, ascent, descent) = (f32::from(line.width), f32::from(line.ascent), f32::from(line.descent));
        let height = ascent + descent;
        let left = match label.align {
            Align::Start => anchor.x,
            Align::Center => anchor.x - width / 2.0,
            Align::End => anchor.x - width,
        };
        let top = match label.anchor {
            Anchor::Baseline => anchor.y - ascent,
            Anchor::Middle => anchor.y - height / 2.0,
        };
        if let Some(background) = label.pill {
            let (pad_x, pad_y) = (font_px * 0.5, font_px * 0.15);
            let behind = Rect2 { min: Vec2::new(left - pad_x, top - pad_y), max: Vec2::new(left + width + pad_x, top + height + pad_y) };
            self.quad_view(behind, height / 2.0 + pad_y, background, 0.0, gpui::transparent_black());
        }
        let origin = point(px((self.origin.x + left).round()), px((self.origin.y + top).round()));
        let _ = line.paint(origin, px(height), gpui::TextAlign::Left, None, self.window, self.cx);
        width
    }

    // ----- Shapes -----

    /// A straight line.
    pub fn line(&mut self, a: Vec2, b: Vec2, stroke: Stroke) {
        let (a, b) = (self.to_view(a), self.to_view(b));
        self.line_view(a, b, stroke);
    }

    /// Many separate lines of one style, such as the walls of a plan: they become one path. Those out of sight are skipped.
    pub fn segments(&mut self, segments: &[(Vec2, Vec2)], stroke: Stroke) {
        let (camera, clip, origin) = (self.camera, self.clip, self.origin);
        if stroke.dash.is_some() {
            for &(a, b) in segments {
                let (a, b) = (camera.world_to_view(a), camera.world_to_view(b));
                if clip_range(a, b, clip).is_some() {
                    self.stroke_view(&[a, b], false, stroke);
                }
            }
            return;
        }
        let batch = self.batch(stroke);
        for &(a, b) in segments {
            let (a, b) = (camera.world_to_view(a), camera.world_to_view(b));
            if let Some(range) = clip_range(a, b, clip) {
                let (a, b) = cut(a, b, range);
                batch.segment(origin, a, b);
            }
        }
    }

    /// A line through `points`, back to the first when `closed`. Corners are joined.
    pub fn polyline(&mut self, points: &[Vec2], closed: bool, stroke: Stroke) {
        let points: Vec<Vec2> = points.iter().map(|p| self.to_view(*p)).collect();
        self.stroke_view(&points, closed, stroke);
    }

    /// A polygon, filled and/or outlined. Where it overlaps itself it is filled too (non-zero rule).
    pub fn polygon(&mut self, points: &[Vec2], fill: Option<Hsla>, stroke: Option<Stroke>) {
        let points: Vec<Vec2> = points.iter().map(|p| self.to_view(*p)).collect();
        self.shape_view(points, fill, stroke);
    }

    /// A rectangle, filled and/or outlined.
    pub fn rect(&mut self, rect: Rect2, fill: Option<Hsla>, stroke: Option<Stroke>) {
        let r = self.camera.world_rect_to_view(rect);
        if !view2d::rect_intersects_rect(r, self.clip) {
            return;
        }
        self.shape_view(vec![r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)], fill, stroke);
    }

    /// A raster image mapped onto world rectangle `rect`.
    pub fn image(&mut self, rect: Rect2, image: &std::sync::Arc<gpui::RenderImage>) {
        let r = self.camera.world_rect_to_view(rect);
        if !view2d::rect_intersects_rect(r, self.clip) || r.width() <= 0.0 || r.height() <= 0.0 {
            return;
        }
        self.flush();
        let bounds = Bounds {
            origin: point(px(self.origin.x + r.min.x), px(self.origin.y + r.min.y)),
            size: size(px(r.width()), px(r.height())),
        };
        let _ = self.window.paint_image(bounds, bounds, gpui::Corners::default(), image.clone(), 0, false);
    }

    /// A circle of `radius` world units, filled and/or outlined.
    pub fn circle(&mut self, center: Vec2, radius: f32, fill: Option<Hsla>, stroke: Option<Stroke>) {
        self.ellipse(center, radius, radius, fill, stroke);
    }

    /// An ellipse with its axes along x and y, radii in world units, filled and/or outlined.
    pub fn ellipse(&mut self, center: Vec2, rx: f32, ry: f32, fill: Option<Hsla>, stroke: Option<Stroke>) {
        let c = self.to_view(center);
        let (rx, ry) = (self.camera.world_len_to_view(rx.abs()), self.camera.world_len_to_view(ry.abs()));
        self.ellipse_view(c, rx, ry, fill, stroke);
    }

    fn ellipse_view(&mut self, c: Vec2, rx: f32, ry: f32, fill: Option<Hsla>, stroke: Option<Stroke>) {
        if !(finite(c) && rx.is_finite() && ry.is_finite()) {
            return;
        }
        let bounds = Rect2 { min: Vec2::new(c.x - rx, c.y - ry), max: Vec2::new(c.x + rx, c.y + ry) };
        if !view2d::rect_intersects_rect(bounds, self.clip) {
            return;
        }
        let mut points = arc_points(c, rx, ry, 0.0, 360.0, CURVE_TOLERANCE_PX);
        points.pop();
        self.shape_view(points, fill, stroke);
    }

    /// Part of a circle: from `start_deg`, `sweep_deg` degrees on. Angles are those of the world, as
    /// `atan2(y, x)` gives them: a positive sweep turns anticlockwise on screen when y grows upwards and
    /// clockwise when it grows downwards.
    pub fn arc(&mut self, center: Vec2, radius: f32, start_deg: f32, sweep_deg: f32, stroke: Stroke) {
        let c = self.to_view(center);
        let r = self.camera.world_len_to_view(radius.abs());
        if !(finite(c) && r.is_finite()) || !view2d::rect_intersects_rect(Rect2 { min: Vec2::new(c.x - r, c.y - r), max: Vec2::new(c.x + r, c.y + r) }, self.clip) {
            return;
        }
        let turn = if self.camera.y_up { -1.0 } else { 1.0 };
        let points = arc_points(c, r, r, turn * start_deg, turn * sweep_deg, CURVE_TOLERANCE_PX);
        self.stroke_view(&points, false, stroke);
    }

    /// A path of `creative::vector_edit`, filled by `rule` and/or outlined.
    ///
    /// Curves are handed over as true curves, quadratic and cubic, and both fill rules are honoured
    /// exactly: the toolkit fills by winding number. Three cases are flattened to lines first, within a
    /// fifth of a pixel: a dashed outline, a path zoomed so far that its box is tens of thousands of
    /// pixels away, and nothing else. An open outline is closed for filling, as everywhere.
    pub fn path(&mut self, path: &PathData, fill: Option<Hsla>, rule: FillRule, stroke: Option<Stroke>) {
        let Some(bounds) = path.bbox() else { return };
        let seen = self.camera.world_rect_to_view(bounds);
        if !path_is_finite(path) || !view2d::rect_intersects_rect(seen, self.clip) {
            return;
        }
        let near = rect_inside(seen, Rect2 { min: Vec2::new(-CURVE_SAFE_PX, -CURVE_SAFE_PX), max: Vec2::new(CURVE_SAFE_PX, CURVE_SAFE_PX) });
        let dashed = stroke.is_some_and(|s| s.dash.is_some());
        let flat: Vec<(Vec<Vec2>, bool)> = if !near || dashed {
            let tolerance = self.camera.view_len_to_world(CURVE_TOLERANCE_PX);
            path.flatten(tolerance).into_iter().map(|line| (line.points.iter().map(|p| self.to_view(*p)).collect(), line.closed)).collect()
        } else {
            Vec::new()
        };
        let rule = match rule {
            FillRule::NonZero => gpui::FillRule::NonZero,
            FillRule::EvenOdd => gpui::FillRule::EvenOdd,
        };
        if let Some(color) = fill.filter(|c| c.a > 0.0) {
            if near {
                self.flush();
                let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule: rule }));
                trace(&mut builder, path, &self.camera, self.origin);
                if let Ok(path) = builder.build() {
                    self.window.paint_path(path, color);
                }
            } else {
                let contours: Vec<Vec<Vec2>> = flat.iter().map(|(points, _)| points.clone()).collect();
                self.fill_view(&contours, color, rule);
            }
        }
        if let Some(stroke) = stroke.filter(|s| s.color.a > 0.0) {
            if near && !dashed {
                let (camera, origin) = (self.camera, self.origin);
                let batch = self.batch(stroke);
                trace(&mut batch.builder, path, &camera, origin);
                batch.used = true;
            } else {
                for (points, closed) in &flat {
                    self.stroke_view(points, *closed, stroke);
                }
            }
        }
    }

    // ----- Text -----

    /// A text at a world point, in a size of screen pixels. Returns its width in pixels (0 when it is out of sight).
    pub fn text(&mut self, at: Vec2, text: &str, label: &Label) -> f32 {
        let anchor = self.to_view(at).add(label.offset);
        self.text_view(anchor, text, label, label.size)
    }

    /// A text that belongs to the drawing: `height` is its font size in world units, so it grows with the zoom.
    /// Too small to read it is left out; `label.size` is not used.
    pub fn text_world(&mut self, at: Vec2, text: &str, height: f32, label: &Label) -> f32 {
        let font_px = self.camera.world_len_to_view(height.abs());
        if !(font_px.is_finite() && font_px >= WORLD_TEXT_MIN_PX) {
            return 0.0;
        }
        // In steps, so that a zoom does not shape every size in between.
        let step = if font_px < 24.0 { 0.5 } else { 1.0 };
        let font_px = ((font_px / step).round() * step).min(WORLD_TEXT_MAX_PX);
        let anchor = self.to_view(at).add(label.offset);
        self.text_view(anchor, text, label, font_px)
    }

    /// Width and height in pixels a text of `size` pixels takes.
    pub fn text_size(&mut self, text: &str, size: f32) -> Vec2 {
        if text.is_empty() || !(size.is_finite() && size > 0.0) {
            return Vec2::ZERO;
        }
        let run = TextRun { len: text.len(), font: self.font.clone(), color: self.palette.text, background_color: None, underline: None, strikethrough: None };
        let line = self.window.text_system().shape_line(SharedString::from(text.to_owned()), px(size), &[run], None);
        Vec2::new(f32::from(line.width), f32::from(line.ascent) + f32::from(line.descent))
    }

    // ----- Marks of an editor, sized in pixels -----

    fn handle(&mut self, at: Vec2, state: HandleState, round: bool) {
        let c = self.to_view(at);
        if !(finite(c) && self.clip.contains(c)) {
            return;
        }
        let p = self.palette;
        let (side, fill, border, border_color) = match state {
            HandleState::Normal => (HANDLE_PX, p.card, 1.0, p.accent),
            HandleState::Hot => (HANDLE_PX + 4.0, p.card, 2.0, p.accent),
            HandleState::Selected => (HANDLE_PX + 2.0, p.accent, 1.0, p.card),
        };
        let half = side / 2.0;
        let bounds = Rect2 { min: Vec2::new(c.x - half, c.y - half), max: Vec2::new(c.x + half, c.y + half) };
        self.quad_view(bounds, if round { half } else { 1.0 }, fill, border, border_color);
    }

    /// A square handle, as on the corners and sides of a selection.
    pub fn square_handle(&mut self, at: Vec2, state: HandleState) {
        self.handle(at, state, false);
    }

    /// A round handle, as on the nodes of a path.
    pub fn round_handle(&mut self, at: Vec2, state: HandleState) {
        self.handle(at, state, true);
    }

    /// An upright cross `size_px` pixels wide, centred on a world point.
    pub fn cross(&mut self, at: Vec2, size_px: f32, stroke: Stroke) {
        let (c, half) = (self.to_view(at), size_px / 2.0);
        self.line_view(Vec2::new(c.x - half, c.y), Vec2::new(c.x + half, c.y), stroke);
        self.line_view(Vec2::new(c.x, c.y - half), Vec2::new(c.x, c.y + half), stroke);
    }

    /// The mark of a snap at a world point, one shape per kind: a cross on the grid, a square on a point, a
    /// triangle on a midpoint, a saltire on a crossing, a circle on a line. Nothing for a free point.
    pub fn snap_marker(&mut self, at: Vec2, kind: SnapKind) {
        let c = self.to_view(at);
        let stroke = Stroke::new(self.palette.accent, 1.5);
        let r = 5.0;
        match kind {
            SnapKind::Free => {}
            SnapKind::Grid | SnapKind::Alignment | SnapKind::Angle => {
                self.line_view(Vec2::new(c.x - r, c.y), Vec2::new(c.x + r, c.y), stroke);
                self.line_view(Vec2::new(c.x, c.y - r), Vec2::new(c.x, c.y + r), stroke);
            }
            SnapKind::Point(_) => self.stroke_view(&[Vec2::new(c.x - r, c.y - r), Vec2::new(c.x + r, c.y - r), Vec2::new(c.x + r, c.y + r), Vec2::new(c.x - r, c.y + r)], true, stroke),
            SnapKind::Midpoint(_) => self.stroke_view(&[Vec2::new(c.x, c.y - r - 1.0), Vec2::new(c.x + r + 1.0, c.y + r), Vec2::new(c.x - r - 1.0, c.y + r)], true, stroke),
            SnapKind::Intersection(..) => {
                self.line_view(Vec2::new(c.x - r, c.y - r), Vec2::new(c.x + r, c.y + r), stroke);
                self.line_view(Vec2::new(c.x - r, c.y + r), Vec2::new(c.x + r, c.y - r), stroke);
            }
            SnapKind::OnSegment(_) => {
                let mut ring = arc_points(c, r, r, 0.0, 360.0, CURVE_TOLERANCE_PX);
                ring.pop();
                self.stroke_view(&ring, true, stroke);
            }
        }
    }

    /// What a snap found: its guide lines in dashes and its mark at the snapped point.
    pub fn snap_guides(&mut self, snap: &SnapResult) {
        let guide = Stroke::new(self.palette.accent.opacity(0.8), 1.0).dashed(5.0, 4.0);
        for line in &snap.guides {
            self.line(line.from, line.to, guide);
        }
        self.snap_marker(snap.point, snap.kind);
    }

    /// The rubber band of a selection between two world corners. `Window` (only what is inside) has a solid
    /// outline, `Crossing` (all it touches) a dashed one and a lighter wash.
    pub fn marquee(&mut self, a: Vec2, b: Vec2, mode: MarqueeMode) {
        let r = Rect2::from_points(self.to_view(a), self.to_view(b));
        if !(finite(r.min) && finite(r.max)) {
            return;
        }
        let accent = self.palette.accent;
        let (wash, stroke) = match mode {
            MarqueeMode::Window => (accent.opacity(0.14), Stroke::new(accent, 1.0)),
            MarqueeMode::Crossing => (accent.opacity(0.07), Stroke::new(accent, 1.0).dashed(5.0, 3.0)),
        };
        // On half pixels, where a line one pixel wide is sharp.
        let snap = |v: f32| v.floor() + 0.5;
        let r = Rect2 { min: Vec2::new(snap(r.min.x), snap(r.min.y)), max: Vec2::new(snap(r.max.x), snap(r.max.y)) };
        self.shape_view(vec![r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)], Some(wash), Some(stroke));
    }

    /// A dimension between two world points: extension lines, the line itself `offset_px` pixels beside them
    /// (to the right of the way from `a` to `b` on screen, to the left when negative), a slash at each end and
    /// `text` centred on it.
    pub fn dimension(&mut self, a: Vec2, b: Vec2, offset_px: f32, text: &str, color: Hsla) {
        let Some(lines) = dimension_geometry(self.to_view(a), self.to_view(b), offset_px) else { return };
        let stroke = Stroke::new(color, 1.0);
        for (from, to) in [lines.line, lines.extensions[0], lines.extensions[1], lines.ticks[0], lines.ticks[1]] {
            self.line_view(from, to, stroke);
        }
        let label = Label::new(11.0, color).centered().pill(self.palette.card);
        self.text_view(lines.text_at, text, &label, label.size);
    }
}

// ---------------------------------------------------------------------------
// The element
// ---------------------------------------------------------------------------

/// Closest the minor grid lines come, in pixels.
const GRID_MIN_PX: f32 = 8.0;
/// Most grid lines drawn in one direction.
const GRID_MAX_LINES: usize = 600;
/// Opacity of the major grid lines over the background.
const GRID_ALPHA: f32 = 0.13;
/// Opacity of the two axes through the origin.
const AXIS_ALPHA: f32 = 0.42;
/// Room between two numbers of a ruler, in pixels.
const RULER_LABEL_PX: f32 = 72.0;
/// Height of the numbers of a ruler, in pixels.
const RULER_TEXT_PX: f32 = 9.5;

type Draw<V> = Box<dyn Fn(&V, &mut Painter<'_>)>;
type OnPointer<V> = Rc<dyn Fn(&mut V, &PointerEvent, &mut Window, &mut Context<V>)>;
type OnKey<V> = Rc<dyn Fn(&mut V, &KeyEvent, &mut Window, &mut Context<V>) -> bool>;

/// The canvas as an element, made by [`Canvas2D::element`]. It fills its parent.
pub struct CanvasView<V: 'static> {
    id: &'static str,
    name: SharedString,
    entity: Entity<V>,
    state: fn(&mut V) -> &mut Canvas2D,
    focus: FocusHandle,
    content: Option<Draw<V>>,
    overlay: Option<Draw<V>>,
    pointer: Option<OnPointer<V>>,
    key: Option<OnKey<V>>,
}

impl Canvas2D {
    /// The canvas element for this frame, in the `render` of the view that keeps this state.
    ///
    /// `id` names it for programs that drive the window (`canvas` by convention), and `state` tells where the
    /// view keeps this very `Canvas2D`: `self.canvas.element("canvas", |this: &mut Self| &mut this.canvas, cx)`.
    pub fn element<V: 'static>(&mut self, id: &'static str, state: fn(&mut V) -> &mut Canvas2D, cx: &mut Context<V>) -> CanvasView<V> {
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        CanvasView { id, name: t!("Área de desenho").into(), entity: cx.entity(), state, focus, content: None, overlay: None, pointer: None, key: None }
    }

    /// The keyboard focus of the canvas, once it was shown: `handle.focus(window, cx)` gives it the keys.
    pub fn focus_handle(&self) -> Option<&FocusHandle> {
        self.focus.as_ref()
    }
}

impl<V: 'static> CanvasView<V> {
    /// What the app draws: the document. Over the grid and the axes, under the overlay and the rulers.
    pub fn content(mut self, draw: impl Fn(&V, &mut Painter<'_>) + 'static) -> Self {
        self.content = Some(Box::new(draw));
        self
    }

    /// What the app draws over its content: handles, guides, the rubber band.
    pub fn overlay(mut self, draw: impl Fn(&V, &mut Painter<'_>) + 'static) -> Self {
        self.overlay = Some(Box::new(draw));
        self
    }

    /// Presses of the left and right buttons, every move (with a button and without) and the release. The view
    /// is drawn again after each event. Navigation never arrives here.
    pub fn on_pointer(mut self, handle: impl Fn(&mut V, &PointerEvent, &mut Window, &mut Context<V>) + 'static) -> Self {
        self.pointer = Some(Rc::new(handle));
        self
    }

    /// Keys pressed while the canvas has the keyboard (it takes it on a press). Return whether the key was
    /// used: one that was not goes on to whoever else wants it. Space never arrives: it is the hand.
    pub fn on_key(mut self, handle: impl Fn(&mut V, &KeyEvent, &mut Window, &mut Context<V>) -> bool + 'static) -> Self {
        self.key = Some(Rc::new(handle));
        self
    }

    /// The name screen readers say for the canvas.
    pub fn named(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }
}

fn mods_of(m: Modifiers) -> Mods {
    Mods { shift: m.shift, ctrl: m.control, alt: m.alt }
}

fn button_of(button: MouseButton) -> Option<PointerButton> {
    match button {
        MouseButton::Left => Some(PointerButton::Left),
        MouseButton::Right => Some(PointerButton::Right),
        MouseButton::Middle => Some(PointerButton::Middle),
        _ => None,
    }
}

fn clicks_of(count: usize) -> u8 {
    count.clamp(1, 255) as u8
}

fn cursor_style(hint: CursorHint) -> CursorStyle {
    match hint {
        CursorHint::Default => CursorStyle::Arrow,
        CursorHint::Pointer => CursorStyle::PointingHand,
        CursorHint::Crosshair => CursorStyle::Crosshair,
        // The toolkit has no four-way arrow: the open hand says "this moves".
        CursorHint::Move | CursorHint::Grab => CursorStyle::OpenHand,
        CursorHint::Grabbing => CursorStyle::ClosedHand,
        CursorHint::ResizeEw => CursorStyle::ResizeLeftRight,
        CursorHint::ResizeNs => CursorStyle::ResizeUpDown,
        CursorHint::ResizeNwse => CursorStyle::ResizeUpLeftDownRight,
        CursorHint::ResizeNesw => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// What a frame is painted from.
struct Frame {
    camera: Camera2D,
    options: CanvasOptions,
    size: Vec2,
    pointer: Option<Vec2>,
    cursor: CursorHint,
    captured: bool,
}

fn bar(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds { origin: point(px(left), px(top)), size: size(px(width), px(height)) }
}

fn paint_grid(window: &mut Window, frame: &Frame, origin: Vec2, p: &Palette) {
    let (camera, view) = (&frame.camera, frame.size);
    let world = camera.visible_world(view);
    let upright = |window: &mut Window, x: f32, color: Hsla| {
        let at = camera.world_to_view(Vec2::new(x, world.min.y)).x;
        window.paint_quad(fill(bar((origin.x + at).round(), origin.y, 1.0, view.y), color));
    };
    let level = |window: &mut Window, y: f32, color: Hsla| {
        let at = camera.world_to_view(Vec2::new(world.min.x, y)).y;
        window.paint_quad(fill(bar(origin.x, (origin.y + at).round(), view.x, 1.0), color));
    };
    let axes = frame.options.show_axes;
    if frame.options.show_grid {
        let levels = view2d::adaptive_grid(frame.options.grid_step, camera.zoom, GRID_MIN_PX, frame.options.grid_subdivisions);
        let major = p.text.opacity(GRID_ALPHA);
        let minor = p.text.opacity(GRID_ALPHA * levels.minor_strength);
        let faint = levels.minor_strength < 0.04;
        let color = |at: f32| -> Option<Hsla> {
            if axes && at == 0.0 {
                None
            } else if view2d::is_major(at, levels.major) {
                Some(major)
            } else if faint {
                None
            } else {
                Some(minor)
            }
        };
        for x in view2d::grid_lines(world.min.x, world.max.x, levels.minor, GRID_MAX_LINES) {
            if let Some(color) = color(x) {
                upright(window, x, color);
            }
        }
        for y in view2d::grid_lines(world.min.y, world.max.y, levels.minor, GRID_MAX_LINES) {
            if let Some(color) = color(y) {
                level(window, y, color);
            }
        }
    }
    if axes {
        let color = p.text.opacity(AXIS_ALPHA);
        if world.min.x <= 0.0 && world.max.x >= 0.0 {
            upright(window, 0.0, color);
        }
        if world.min.y <= 0.0 && world.max.y >= 0.0 {
            level(window, 0.0, color);
        }
    }
}

fn paint_rulers(window: &mut Window, cx: &mut App, bounds: Bounds<Pixels>, frame: &Frame, p: &Palette) {
    let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let font = window.text_style().to_run(0).font;
    let write = |window: &mut Window, cx: &mut App, text: &str, x: f32, y: f32, centered: bool, color: Hsla| {
        let run = TextRun { len: text.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
        let line = window.text_system().shape_line(SharedString::from(text.to_owned()), px(RULER_TEXT_PX), &[run], None);
        let x = if centered { x - f32::from(line.width) / 2.0 } else { x };
        let line_height = line.ascent + line.descent;
        let _ = line.paint(point(px(x.round()), px(y.round())), line_height, gpui::TextAlign::Left, None, window, cx);
    };
    window.paint_quad(fill(bar(left, top, width, RULER_PX), p.pane));
    window.paint_quad(fill(bar(left, top + RULER_PX, RULER_PX, height - RULER_PX), p.pane));
    let (tick, ink) = (p.text_faint, p.text_muted);

    // Along the top.
    window.with_content_mask(Some(ContentMask { bounds: bar(left + RULER_PX, top, width - RULER_PX, RULER_PX) }), |window| {
        for t in view2d::ruler_ticks(frame.size.x, &frame.camera, view2d::Axis::X, RULER_LABEL_PX, "") {
            let x = (left + RULER_PX + t.view).round();
            let long = if t.level == view2d::TickLevel::Major { RULER_PX } else { 5.0 };
            window.paint_quad(fill(bar(x, top + RULER_PX - long, 1.0, long), tick));
            if let Some(label) = &t.label {
                write(window, cx, label, x + 4.0, top + 2.0, false, ink);
            }
        }
        if let Some(pointer) = frame.pointer {
            window.paint_quad(fill(bar((left + RULER_PX + pointer.x).round(), top, 1.0, RULER_PX), p.text));
        }
    });
    // Down the left side. The toolkit cannot turn text, so the digits stand one under the other.
    window.with_content_mask(Some(ContentMask { bounds: bar(left, top + RULER_PX, RULER_PX, height - RULER_PX) }), |window| {
        for t in view2d::ruler_ticks(frame.size.y, &frame.camera, view2d::Axis::Y, RULER_LABEL_PX, "") {
            let y = (top + RULER_PX + t.view).round();
            let long = if t.level == view2d::TickLevel::Major { RULER_PX } else { 5.0 };
            window.paint_quad(fill(bar(left + RULER_PX - long, y, long, 1.0), tick));
            if let Some(label) = &t.label {
                let mut letter = [0u8; 4];
                for (i, c) in label.chars().enumerate() {
                    write(window, cx, c.encode_utf8(&mut letter), left + (RULER_PX - 5.0) / 2.0, y + 3.0 + i as f32 * (RULER_TEXT_PX - 0.5), true, ink);
                }
            }
        }
        if let Some(pointer) = frame.pointer {
            window.paint_quad(fill(bar(left, (top + RULER_PX + pointer.y).round(), RULER_PX, 1.0), p.text));
        }
    });
    // The lines that part the rulers from the drawing, and the corner with the unit.
    window.paint_quad(fill(bar(left, top + RULER_PX - 1.0, width, 1.0), p.border));
    window.paint_quad(fill(bar(left + RULER_PX - 1.0, top, 1.0, height), p.border));
    let unit: String = frame.options.unit.chars().take(3).collect();
    if !unit.is_empty() {
        write(window, cx, &unit, left + (RULER_PX - 1.0) / 2.0, top + 4.0, true, ink);
    }
}

impl<V: 'static> IntoElement for CanvasView<V> {
    type Element = gpui::Stateful<gpui::Div>;

    fn into_element(self) -> Self::Element {
        let CanvasView { id, name, entity, state, focus, content, overlay, pointer, key } = self;

        let key_down = {
            let entity = entity.clone();
            move |e: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                let stroke = &e.keystroke;
                if stroke.key == "space" {
                    // With Ctrl or Alt it is somebody's shortcut, not the hand.
                    if !(stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform) {
                        entity.update(cx, |this, cx| {
                            if state(this).set_space_held(true) {
                                cx.notify();
                            }
                        });
                        cx.stop_propagation();
                    }
                    return;
                }
                let (Some(name), Some(handle)) = (Key::from_name(&stroke.key), key.as_ref()) else { return };
                let event = KeyEvent { key: name, mods: mods_of(stroke.modifiers), repeat: e.is_held };
                let used = entity.update(cx, |this, cx| {
                    let used = handle(this, &event, window, cx);
                    if used {
                        cx.notify();
                    }
                    used
                });
                if used {
                    cx.stop_propagation();
                }
            }
        };
        let key_up = {
            let entity = entity.clone();
            move |e: &KeyUpEvent, _: &mut Window, cx: &mut App| {
                if e.keystroke.key == "space" {
                    entity.update(cx, |this, cx| {
                        if state(this).set_space_held(false) {
                            cx.notify();
                        }
                    });
                }
            }
        };

        let prepaint = {
            let (entity, focus) = (entity.clone(), focus.clone());
            move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| -> Hitbox {
                let has_keys = focus.is_focused(window) && window.is_window_active();
                let (changed, ruler) = entity.update(cx, |this, _| {
                    let canvas = state(this);
                    let ruler = if canvas.options.show_rulers { RULER_PX } else { 0.0 };
                    let mut changed = canvas.set_view_size(Vec2::new(f32::from(bounds.size.width) - ruler, f32::from(bounds.size.height) - ruler));
                    // A Space whose release went to another window would leave the hand on for ever.
                    if !has_keys {
                        changed |= canvas.set_space_held(false);
                    }
                    (changed, ruler)
                });
                if changed {
                    // The view was rendered before this was known, and a window ignores a notify while it draws.
                    let entity = entity.clone();
                    cx.defer(move |cx| entity.update(cx, |_, cx| cx.notify()));
                }
                let inner = bar(f32::from(bounds.origin.x) + ruler, f32::from(bounds.origin.y) + ruler, (f32::from(bounds.size.width) - ruler).max(0.0), (f32::from(bounds.size.height) - ruler).max(0.0));
                window.insert_hitbox(inner, HitboxBehavior::Normal)
            }
        };

        let keys = focus.clone();
        let paint = move |bounds: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, cx: &mut App| {
            let palette = Palette::get(cx);
            let frame = entity.update(cx, |this, _| {
                let canvas = state(this);
                Frame { camera: canvas.camera, options: canvas.options.clone(), size: canvas.view_size, pointer: canvas.pointer, cursor: canvas.cursor(), captured: canvas.is_captured() }
            });
            let ruler = if frame.options.show_rulers { RULER_PX } else { 0.0 };
            let origin = Vec2::new(f32::from(bounds.origin.x) + ruler, f32::from(bounds.origin.y) + ruler);

            window.paint_quad(fill(bounds, palette.pane));
            window.with_content_mask(Some(ContentMask { bounds: bar(origin.x, origin.y, frame.size.x, frame.size.y) }), |window| {
                paint_grid(window, &frame, origin, &palette);
                entity.update(cx, |this, cx| {
                    let mut painter = Painter::new(window, &mut **cx, frame.camera, origin, frame.size, palette);
                    if let Some(draw) = &content {
                        draw(this, &mut painter);
                        painter.flush();
                    }
                    if let Some(draw) = &overlay {
                        draw(this, &mut painter);
                        painter.flush();
                    }
                });
            });
            if ruler > 0.0 {
                paint_rulers(window, cx, bounds, &frame, &palette);
            }

            // While a button is held the cursor stays whatever is under the pointer, also outside the window.
            let style = cursor_style(frame.cursor);
            if frame.captured {
                window.set_window_cursor_style(style);
            } else {
                window.set_cursor_style(style, &hitbox);
            }

            let to_view = move |position: Point<Pixels>| Vec2::new(f32::from(position.x) - origin.x, f32::from(position.y) - origin.y);

            window.on_mouse_event({
                let (entity, pointer, hitbox, focus) = (entity.clone(), pointer.clone(), hitbox.clone(), focus.clone());
                move |e: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    let Some(button) = button_of(e.button) else { return };
                    window.prevent_default();
                    focus.focus(window, cx);
                    let (view, mods, clicks) = (to_view(e.position), mods_of(e.modifiers), clicks_of(e.click_count));
                    entity.update(cx, |this, cx| {
                        if let (Some(event), Some(handle)) = (state(this).pointer_down(button, view, mods, clicks), &pointer) {
                            handle(this, &event, window, cx);
                        }
                        cx.notify();
                    });
                    cx.stop_propagation();
                }
            });

            window.on_mouse_event({
                let (entity, pointer, hitbox) = (entity.clone(), pointer.clone(), hitbox.clone());
                move |e: &MouseMoveEvent, phase, window, cx| {
                    let (view, mods) = (to_view(e.position), mods_of(e.modifiers));
                    let pressed = e.pressed_button.and_then(button_of).unwrap_or_default();
                    let over = hitbox.is_hovered(window);
                    entity.update(cx, |this, cx| {
                        let canvas = state(this);
                        let captured = canvas.is_captured();
                        let event = match phase {
                            // A held button owns the pointer wherever it goes, before anything under it hears of the move.
                            DispatchPhase::Capture if captured => canvas.pointer_move(view, pressed, mods),
                            DispatchPhase::Bubble if !captured && over => canvas.pointer_move(view, pressed, mods),
                            DispatchPhase::Bubble if !captured => {
                                if canvas.pointer_leave() {
                                    cx.notify();
                                }
                                return;
                            }
                            _ => return,
                        };
                        if let (Some(event), Some(handle)) = (event, &pointer) {
                            handle(this, &event, window, cx);
                        }
                        cx.notify();
                    });
                }
            });

            window.on_mouse_event({
                let (entity, pointer) = (entity.clone(), pointer.clone());
                move |e: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let Some(button) = button_of(e.button) else { return };
                    let (view, mods, clicks) = (to_view(e.position), mods_of(e.modifiers), clicks_of(e.click_count));
                    entity.update(cx, |this, cx| {
                        let canvas = state(this);
                        if !canvas.is_captured() {
                            return;
                        }
                        if let (Some(event), Some(handle)) = (canvas.pointer_up(button, view, mods, clicks), &pointer) {
                            handle(this, &event, window, cx);
                        }
                        cx.notify();
                    });
                }
            });

            window.on_mouse_event({
                let (entity, pointer) = (entity.clone(), pointer.clone());
                move |e: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let (view, mods) = (to_view(e.position), mods_of(e.modifiers));
                    let delta = match e.delta {
                        ScrollDelta::Lines(lines) => Scroll::Lines(Vec2::new(lines.x, lines.y)),
                        ScrollDelta::Pixels(pixels) => Scroll::Pixels(Vec2::new(f32::from(pixels.x), f32::from(pixels.y))),
                    };
                    entity.update(cx, |this, cx| {
                        let canvas = state(this);
                        if canvas.scroll(view, delta, mods) {
                            // The same place on screen is another place of the world now.
                            if let (Some(event), Some(handle)) = (canvas.pointer_refresh(mods), &pointer) {
                                handle(this, &event, window, cx);
                            }
                            cx.notify();
                        }
                    });
                    cx.stop_propagation();
                }
            });
        };

        div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Canvas)
            .aria_label(name)
            .track_focus(&keys)
            .size_full()
            .overflow_hidden()
            .on_key_down(key_down)
            .on_key_up(key_up)
            .child(canvas(prepaint, paint).size_full())
    }
}

// ---------------------------------------------------------------------------
// Controls every editor shows beside its canvas
// ---------------------------------------------------------------------------

/// The zoom controls: out, the percentage (a press goes back to 100 %), in, and fit.
///
/// `state` tells where the view keeps its [`Canvas2D`], as for [`Canvas2D::element`]; `fit` gives the world
/// rectangle to show whole (the bounds of the document), or `None` when there is nothing to fit.
/// The buttons are `canvas-zoom-out`, `canvas-zoom-label`, `canvas-zoom-in` and `canvas-zoom-fit`.
pub fn zoom_bar<V: 'static>(canvas: &Canvas2D, state: fn(&mut V) -> &mut Canvas2D, fit: impl Fn(&V) -> Option<Rect2> + 'static, cx: &mut Context<V>) -> gpui::Div {
    fn act<V: 'static>(view: &gpui::WeakEntity<V>, state: fn(&mut V) -> &mut Canvas2D, change: fn(&mut Canvas2D) -> bool) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<V> {
        let view = view.clone();
        move |_, _, cx| {
            let _ = view.update(cx, |this, cx| {
                change(state(this));
                cx.notify();
            });
        }
    }
    let view = cx.weak_entity();
    let camera = canvas.camera();
    let (lowest, highest) = camera.zoom_limits();
    h_flex()
        .flex_shrink_0()
        .gap(px(2.))
        .child(IconButton::new("canvas-zoom-out", IconName::ZoomOut, t!("Diminuir o zoom")).disabled(camera.zoom <= lowest).on_click(act(&view, state, Canvas2D::zoom_out)))
        .child(
            h_flex().id("canvas-zoom-reset").min_w(px(52.)).justify_center().tooltip(|_, cx| kit::tooltip::text(t!("Voltar para 100%"), cx)).child(
                Button::new("canvas-zoom-label", zoom_text(canvas.zoom_percent())).compact().on_click(act(&view, state, Canvas2D::zoom_reset)),
            ),
        )
        .child(IconButton::new("canvas-zoom-in", IconName::ZoomIn, t!("Aumentar o zoom")).disabled(camera.zoom >= highest).on_click(act(&view, state, Canvas2D::zoom_in)))
        .child(IconButton::new("canvas-zoom-fit", IconName::Maximize, t!("Ajustar à janela")).on_click(move |_, _, cx| {
            let _ = view.update(cx, |this, cx| {
                if let Some(world) = fit(this) {
                    state(this).fit(world);
                }
                cx.notify();
            });
        }))
}

/// The place of the pointer in the world and the zoom, as text: `x 3.20 m   y 1.50 m   125%`.
/// Its id is `canvas-readout`, and programs that drive the window read the same text as its name.
pub fn readout(canvas: &Canvas2D) -> gpui::Stateful<gpui::Div> {
    let text = SharedString::from(canvas.readout_text());
    // A label is named by its value, not by its label.
    div().id("canvas-readout").accessibility_id("canvas-readout").role(Role::Label).aria_value(text.clone()).flex_shrink_0().whitespace_nowrap().child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_is_one_edit_and_cannot_replace_a_newer_snapshot() {
        let mut history = creative::History::new(Vec2::ZERO, 8);
        let mut drag = Some(ObjectDrag::begin(&history, Vec2::ZERO, 0));
        let edit = |point: &mut Vec2, _, delta| { *point = point.add(delta); true };
        for x in [3., 5., 11.] {
            ObjectDrag::update(&mut drag, &mut history, PointerKind::Move, Vec2::new(x, 0.), 2., "move", edit);
            assert_eq!(history.len(), 1);
            assert_eq!(ObjectDrag::displayed(drag.as_ref(), &history).x, x);
        }
        ObjectDrag::update(&mut drag, &mut history, PointerKind::Up, Vec2::new(12., 0.), 2., "move", edit);
        assert_eq!(history.current().x, 12.);
        assert_eq!(history.len(), 2);
        drag = Some(ObjectDrag::begin(&history, Vec2::ZERO, 0));
        history.undo();
        ObjectDrag::update(&mut drag, &mut history, PointerKind::Up, Vec2::new(20., 0.), 2., "move", edit);
        assert_eq!(*history.current(), Vec2::ZERO);
        assert!(history.can_redo());
    }

    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
    const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };

    fn v(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    fn close(a: Vec2, b: Vec2, eps: f32) -> bool {
        (a.x - b.x).abs() <= eps && (a.y - b.y).abs() <= eps
    }

    fn canvas(y_up: bool) -> Canvas2D {
        let mut c = Canvas2D::new(50.0, y_up);
        c.set_view_size(v(800.0, 600.0));
        c
    }

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect2 {
        Rect2::from_points(v(x0, y0), v(x1, y1))
    }

    #[test]
    fn one_notch_zooms_by_a_tenth_however_it_is_sliced() {
        assert!((wheel_zoom_factor(3.0) - 1.1).abs() < 1e-6);
        assert!((wheel_zoom_factor(-3.0) - 1.0 / 1.1).abs() < 1e-6);
        let sliced: f32 = [0.4, 0.9, 1.1, 0.6].iter().map(|l| wheel_zoom_factor(*l)).product();
        assert!((sliced - 1.1).abs() < 1e-5);
        assert_eq!(wheel_zoom_factor(0.0), 1.0);
        assert_eq!(wheel_zoom_factor(f32::NAN), 1.0);
        assert!((pixel_zoom_factor(60.0) - 1.1).abs() < 1e-6);
        assert_eq!(pixel_zoom_factor(f32::INFINITY), 1.0);
    }

    #[test]
    fn the_wheel_zooms_about_the_pointer() {
        for y_up in [false, true] {
            let mut c = canvas(y_up);
            c.fit(rect(-3.0, -2.0, 9.0, 7.0));
            let pointer = v(613.0, 127.0);
            let under = c.camera().view_to_world(pointer);
            let zoom = c.camera().zoom;
            // Up and down again, in the slices a smooth wheel arrives in.
            for lines in [3.0, 3.0, 0.7, 1.3, 1.0, -3.0, -6.0, 3.0, 2.5] {
                assert!(c.scroll(pointer, Scroll::Lines(v(0.0, lines)), NONE));
                assert!(close(c.camera().view_to_world(pointer), under, 1e-3), "{y_up} {lines}");
                assert!(close(c.camera().world_to_view(under), pointer, 0.05));
            }
            assert!((c.camera().zoom / zoom - 1.1f32.powf(5.5 / 3.0)).abs() < 1e-3);
            assert_eq!(c.pointer_world().map(|w| close(w, under, 1e-3)), Some(true));
        }
    }

    #[test]
    fn the_zoom_stops_at_its_limits_and_the_point_stays() {
        let mut c = canvas(true);
        let pointer = v(100.0, 500.0);
        let under = c.camera().view_to_world(pointer);
        for _ in 0..200 {
            c.scroll(pointer, Scroll::Lines(v(0.0, 3.0)), NONE);
        }
        assert_eq!(c.camera().zoom, c.camera().max_zoom);
        assert!(close(c.camera().view_to_world(pointer), under, 1e-3));
        assert!(!c.scroll(pointer, Scroll::Lines(v(0.0, 3.0)), NONE));
    }

    #[test]
    fn a_touchpad_pans_and_zooms_with_ctrl() {
        let mut c = canvas(true);
        let pointer = v(300.0, 200.0);
        let under = c.camera().view_to_world(pointer);
        assert!(c.scroll(pointer, Scroll::Pixels(v(12.0, -30.0)), NONE));
        assert_eq!(c.zoom_percent(), 100.0);
        assert!(close(c.camera().world_to_view(under), v(312.0, 170.0), 1e-3));
        let under = c.camera().view_to_world(pointer);
        assert!(c.scroll(pointer, Scroll::Pixels(v(0.0, 60.0)), CTRL));
        assert!((c.zoom_percent() - 110.0).abs() < 1e-3);
        assert!(close(c.camera().view_to_world(pointer), under, 1e-3));
        // A tilted wheel pans sideways.
        let under = c.camera().view_to_world(pointer);
        assert!(c.scroll(pointer, Scroll::Lines(v(1.0, 0.0)), NONE));
        assert!(close(c.camera().world_to_view(under), v(340.0, 200.0), 1e-3));
    }

    #[test]
    fn the_middle_button_pans_and_the_app_never_hears_of_it() {
        let mut c = canvas(true);
        let start = v(400.0, 300.0);
        let under = c.camera().view_to_world(start);
        assert_eq!(c.pointer_down(PointerButton::Middle, start, NONE, 1), None);
        assert!(c.is_panning() && c.is_captured());
        assert_eq!(c.cursor(), CursorHint::Grabbing);
        assert_eq!(c.pointer_move(v(430.0, 320.0), PointerButton::Middle, NONE), None);
        // Outside the canvas and the window: still held.
        assert_eq!(c.pointer_move(v(-70.0, 900.0), PointerButton::Middle, NONE), None);
        assert!(close(c.camera().world_to_view(under), v(-70.0, 900.0), 1e-3));
        assert_eq!(c.pointer_up(PointerButton::Middle, v(520.0, 180.0), NONE, 1), None);
        assert!(!c.is_panning());
        assert!(close(c.camera().world_to_view(under), v(520.0, 180.0), 1e-3));
        assert_eq!(c.zoom_percent(), 100.0);
    }

    #[test]
    fn space_turns_the_left_button_into_the_hand() {
        let mut c = canvas(false);
        assert!(c.set_space_held(true));
        assert!(!c.set_space_held(true));
        assert_eq!(c.cursor(), CursorHint::Grab);
        let under = c.camera().view_to_world(v(10.0, 10.0));
        assert_eq!(c.pointer_down(PointerButton::Left, v(10.0, 10.0), NONE, 1), None);
        assert_eq!(c.cursor(), CursorHint::Grabbing);
        // Space let go in the middle: the pan goes on until the button does.
        c.set_space_held(false);
        assert_eq!(c.pointer_move(v(60.0, 45.0), PointerButton::Left, NONE), None);
        assert_eq!(c.pointer_up(PointerButton::Left, v(60.0, 45.0), NONE, 1), None);
        assert!(close(c.camera().world_to_view(under), v(60.0, 45.0), 1e-3));
        // Without Space the same press is the app's. The right button always is.
        assert!(c.pointer_down(PointerButton::Left, v(10.0, 10.0), NONE, 1).is_some());
        c.pointer_up(PointerButton::Left, v(10.0, 10.0), NONE, 1);
        c.set_space_held(true);
        assert!(c.pointer_down(PointerButton::Right, v(10.0, 10.0), NONE, 1).is_some());
    }

    #[test]
    fn the_app_gets_press_moves_and_release_in_both_spaces() {
        let mut c = canvas(true);
        c.set_cursor(CursorHint::Crosshair);
        let shift = Mods { shift: true, ..NONE };
        let hover = c.pointer_move(v(100.0, 100.0), PointerButton::None, NONE).unwrap();
        assert_eq!((hover.kind, hover.button, hover.clicks), (PointerKind::Move, PointerButton::None, 0));
        assert_eq!(hover.world, v(2.0, -2.0));
        let down = c.pointer_down(PointerButton::Left, v(100.0, 100.0), shift, 2).unwrap();
        assert_eq!((down.kind, down.button, down.clicks, down.mods), (PointerKind::Down, PointerButton::Left, 2, shift));
        assert_eq!((down.view, down.world), (v(100.0, 100.0), v(2.0, -2.0)));
        assert_eq!((c.held_button(), c.cursor()), (PointerButton::Left, CursorHint::Crosshair));
        // Captured: a move far outside still arrives, with the world point it stands for.
        let far = c.pointer_move(v(-250.0, 1000.0), PointerButton::Left, NONE).unwrap();
        assert_eq!((far.kind, far.button, far.world), (PointerKind::Move, PointerButton::Left, v(-5.0, -20.0)));
        assert_eq!(c.pointer_view(), Some(v(-250.0, 1000.0)));
        let up = c.pointer_up(PointerButton::Left, v(-250.0, 1000.0), NONE, 1).unwrap();
        assert_eq!((up.kind, up.button), (PointerKind::Up, PointerButton::Left));
        assert!(!c.is_captured());
        // Free again: outside is nobody's.
        assert_eq!(c.pointer_move(v(-250.0, 1000.0), PointerButton::None, NONE), None);
        assert_eq!(c.pointer_view(), None);
        assert_eq!(c.pointer_up(PointerButton::Left, v(5.0, 5.0), NONE, 1), None);
    }

    #[test]
    fn presses_outside_or_during_a_gesture_are_ignored() {
        let mut c = canvas(true);
        assert_eq!(c.pointer_down(PointerButton::Left, v(-5.0, 20.0), NONE, 1), None);
        assert_eq!(c.pointer_down(PointerButton::Left, v(801.0, 20.0), NONE, 1), None);
        assert!(!c.is_captured());
        assert!(c.pointer_down(PointerButton::Left, v(20.0, 20.0), NONE, 1).is_some());
        let camera = *c.camera();
        assert_eq!(c.pointer_down(PointerButton::Middle, v(30.0, 30.0), NONE, 1), None);
        assert_eq!(c.pointer_down(PointerButton::Right, v(30.0, 30.0), NONE, 1), None);
        assert_eq!(c.pointer_up(PointerButton::Middle, v(90.0, 90.0), NONE, 1), None);
        assert_eq!((c.held_button(), *c.camera()), (PointerButton::Left, camera));
        // The button let go where the window did not see it: the next move says so.
        let lost = c.pointer_move(v(40.0, 40.0), PointerButton::None, NONE).unwrap();
        assert_eq!((lost.kind, lost.button), (PointerKind::Cancel, PointerButton::Left));
        assert!(!c.is_captured());
        // The same for a pan.
        c.pointer_down(PointerButton::Middle, v(30.0, 30.0), NONE, 1);
        assert_eq!(c.pointer_move(v(50.0, 50.0), PointerButton::None, NONE), None);
        assert!(!c.is_panning());
        assert_eq!(*c.camera(), camera);
    }

    #[test]
    fn a_fit_waits_for_the_size() {
        let mut c = Canvas2D::new(50.0, true);
        let room = rect(0.0, 0.0, 10.0, 5.0);
        c.fit(room);
        assert!(!c.is_measured());
        assert_eq!(c.zoom_percent(), 100.0);
        assert!(c.set_view_size(v(1064.0, 600.0)));
        assert!(!c.set_view_size(v(1064.0, 600.0)));
        // 1000 px for 10 units after the margin on both sides.
        assert!((c.camera().zoom - 100.0).abs() < 1e-3);
        assert!(close(c.camera().world_to_view(v(5.0, 2.5)), v(532.0, 300.0), 1e-2));
        // A later change of size keeps the corner, and fits nothing again.
        let corner = c.camera().view_to_world(Vec2::ZERO);
        c.set_view_size(v(500.0, 400.0));
        assert_eq!(c.camera().view_to_world(Vec2::ZERO), corner);
        let mut c = Canvas2D::new(1.0, false);
        c.center_on(v(40.0, -10.0));
        c.set_view_size(v(200.0, 100.0));
        assert!(close(c.camera().world_to_view(v(40.0, -10.0)), v(100.0, 50.0), 1e-3));
        assert_eq!(c.visible_world(), rect(-60.0, -60.0, 140.0, 40.0));
    }

    #[test]
    fn the_buttons_zoom_about_the_centre() {
        let mut c = canvas(true);
        c.center_on(v(7.0, 3.0));
        let centre = v(400.0, 300.0);
        assert!(c.zoom_in());
        assert_eq!(c.zoom_percent(), 125.0);
        assert!(c.zoom_in() && c.zoom_in());
        assert_eq!(c.zoom_percent(), 200.0);
        assert!(close(c.camera().view_to_world(centre), v(7.0, 3.0), 1e-4));
        assert!(c.zoom_out());
        assert_eq!(c.zoom_percent(), 150.0);
        assert!(c.zoom_reset());
        assert!(!c.zoom_reset());
        assert_eq!(c.zoom_percent(), 100.0);
        assert!(close(c.camera().view_to_world(centre), v(7.0, 3.0), 1e-4));
    }

    #[test]
    fn keys_are_named_without_the_toolkit() {
        assert_eq!(Key::from_name("escape"), Some(Key::Escape));
        assert_eq!(Key::from_name("delete"), Some(Key::Delete));
        assert_eq!(Key::from_name("enter"), Some(Key::Enter));
        assert_eq!(Key::from_name("left"), Some(Key::Left));
        assert_eq!(Key::from_name("pagedown"), Some(Key::PageDown));
        assert_eq!(Key::from_name("A"), Some(Key::Char('a')));
        assert_eq!(Key::from_name("+"), Some(Key::Char('+')));
        // Space is the layer's own, and names it does not know are left to others.
        assert_eq!(Key::from_name("space"), None);
        assert_eq!(Key::from_name(" "), None);
        assert_eq!(Key::from_name("f5"), None);
        assert_eq!(Key::from_name(""), None);
    }

    #[test]
    fn the_readout_tells_the_place_and_the_zoom() {
        let mut c = canvas(true).with_unit("m");
        assert_eq!(c.readout_text(), "100%");
        c.pointer_move(v(160.0, 75.0), PointerButton::None, NONE);
        // 50 px per metre: a pixel is 2 cm, so two decimals.
        assert_eq!(c.readout_text(), "x 3.20 m   y -1.50 m   100%");
        c.scroll(v(160.0, 75.0), Scroll::Lines(v(0.0, 3.0)), NONE);
        assert_eq!(c.readout_text(), "x 3.20 m   y -1.50 m   110%");
        assert_eq!((zoom_text(8.04), zoom_text(1250.4), zoom_text(f32::NAN)), ("8.0%".into(), "1250%".into(), "--".into()));
    }

    #[test]
    fn segments_are_cut_to_what_is_seen() {
        let r = rect(0.0, 0.0, 100.0, 50.0);
        assert_eq!(clip_range(v(10.0, 10.0), v(90.0, 40.0), r), Some((0.0, 1.0)));
        assert_eq!(clip_range(v(-100.0, 25.0), v(300.0, 25.0), r), Some((0.25, 0.5)));
        assert_eq!(clip_range(v(-10.0, -10.0), v(-5.0, 80.0), r), None);
        assert_eq!(clip_range(v(50.0, 60.0), v(150.0, 60.0), r), None);
        assert_eq!(clip_range(v(f32::NAN, 0.0), v(1.0, 1.0), r), None);
        // A point is a segment too.
        assert_eq!(clip_range(v(5.0, 5.0), v(5.0, 5.0), r), Some((0.0, 1.0)));
    }

    #[test]
    fn a_polyline_keeps_its_corners_in_sight_and_drops_the_rest() {
        let r = rect(0.0, 0.0, 100.0, 100.0);
        // All inside: one run, the corner in it.
        let inside = [v(10.0, 10.0), v(50.0, 10.0), v(50.0, 60.0)];
        assert_eq!(visible_runs(&inside, false, r), vec![Run { points: inside.to_vec(), closed: false }]);
        // Leaves through the right edge and comes back: two runs, cut at the edge.
        let leaves = [v(10.0, 10.0), v(150.0, 10.0), v(150.0, 80.0), v(20.0, 80.0)];
        assert_eq!(
            visible_runs(&leaves, false, r),
            vec![Run { points: vec![v(10.0, 10.0), v(100.0, 10.0)], closed: false }, Run { points: vec![v(100.0, 80.0), v(20.0, 80.0)], closed: false }]
        );
        // Far away: nothing, however many points.
        let far: Vec<Vec2> = (0..5000).map(|i| v(500.0 + i as f32, 300.0 + (i % 7) as f32)).collect();
        assert!(visible_runs(&far, false, r).is_empty());
        // A closed outline in sight stays closed, so that its last corner is joined too.
        let square = [v(10.0, 10.0), v(90.0, 10.0), v(90.0, 90.0), v(10.0, 90.0)];
        assert_eq!(visible_runs(&square, true, r), vec![Run { points: square.to_vec(), closed: true }]);
        // One that is cut elsewhere still passes through its first point in one piece.
        let cut = [v(50.0, 50.0), v(50.0, 150.0), v(20.0, 150.0), v(20.0, 50.0)];
        assert_eq!(visible_runs(&cut, true, r), vec![Run { points: vec![v(20.0, 100.0), v(20.0, 50.0), v(50.0, 50.0), v(50.0, 100.0)], closed: false }]);
        assert!(visible_runs(&[v(1.0, 1.0)], false, r).is_empty());
    }

    #[test]
    fn a_polygon_is_cut_to_the_rectangle() {
        let r = rect(0.0, 0.0, 10.0, 10.0);
        let area = |p: &[Vec2]| (0..p.len()).map(|i| p[i].x * p[(i + 1) % p.len()].y - p[(i + 1) % p.len()].x * p[i].y).sum::<f32>().abs() / 2.0;
        // A huge triangle over the whole rectangle leaves the rectangle.
        let big = clip_polygon(&[v(-1e6, -1e6), v(1e6, -1e6), v(0.0, 1e6)], r);
        assert!((area(&big) - 100.0).abs() < 1e-2, "{big:?}");
        // One that covers the left half leaves that half.
        let half = clip_polygon(&[v(-50.0, -50.0), v(5.0, -50.0), v(5.0, 50.0), v(-50.0, 50.0)], r);
        assert!((area(&half) - 50.0).abs() < 1e-4);
        assert!(half.iter().all(|p| r.contains(*p)));
        // Inside stays as it is; outside is gone.
        let inside = [v(1.0, 1.0), v(4.0, 1.0), v(4.0, 4.0)];
        assert_eq!(clip_polygon(&inside, r), inside.to_vec());
        assert!(clip_polygon(&[v(20.0, 20.0), v(30.0, 20.0), v(30.0, 30.0)], r).is_empty());
    }

    #[test]
    fn dashes_run_along_the_whole_line_and_around_corners() {
        let all = rect(-1e4, -1e4, 1e4, 1e4);
        let line = [v(0.0, 0.0), v(30.0, 0.0)];
        assert_eq!(dash_polyline(&line, false, 6.0, 4.0, all), vec![(v(0.0, 0.0), v(6.0, 0.0)), (v(10.0, 0.0), v(16.0, 0.0)), (v(20.0, 0.0), v(26.0, 0.0))]);
        // The pattern goes on around the corner: the dash that starts at 10 is cut in two by it.
        let corner = [v(0.0, 0.0), v(13.0, 0.0), v(13.0, 20.0)];
        assert_eq!(
            dash_polyline(&corner, false, 6.0, 4.0, all),
            vec![(v(0.0, 0.0), v(6.0, 0.0)), (v(10.0, 0.0), v(13.0, 0.0)), (v(13.0, 0.0), v(13.0, 3.0)), (v(13.0, 7.0), v(13.0, 13.0)), (v(13.0, 17.0), v(13.0, 20.0))]
        );
        // Only what is in sight is made, and it is where it would be anyway.
        let long = [v(-20000.0, 5.0), v(20000.0, 5.0)];
        let seen = dash_polyline(&long, false, 6.0, 4.0, rect(0.0, 0.0, 100.0, 100.0));
        assert_eq!(seen.len(), 10);
        assert!(seen.iter().all(|(a, b)| a.y == 5.0 && b.y == 5.0 && a.x >= 0.0 && b.x <= 100.0 && (b.x - a.x - 6.0).abs() < 0.1));
        // Panning the window over the line does not move the dashes.
        let panned = dash_polyline(&long, false, 6.0, 4.0, rect(3.0, 0.0, 103.0, 100.0));
        assert!((panned[1].0.x - seen[1].0.x).abs() < 0.1);
        // A closed outline goes back to its start; no pattern means the line itself.
        assert_eq!(dash_polyline(&[v(0.0, 0.0), v(4.0, 0.0), v(4.0, 4.0)], true, 100.0, 1.0, all).len(), 3);
        assert_eq!(dash_polyline(&line, false, 0.0, 4.0, all), vec![(v(0.0, 0.0), v(30.0, 0.0))]);
        assert!(dash_polyline(&[v(0.0, 0.0)], false, 6.0, 4.0, all).is_empty());
    }

    #[test]
    fn arcs_are_flattened_within_the_tolerance() {
        for (r, tol) in [(5.0f32, 0.25f32), (100.0, 0.25), (4000.0, 0.25), (0.1, 0.25)] {
            let points = arc_points(v(10.0, -4.0), r, r, 30.0, 240.0, tol);
            assert!(points.len() >= 2);
            // Every point is on the circle, and the middle of every chord within the tolerance of it.
            for pair in points.windows(2) {
                assert!((pair[0].distance(v(10.0, -4.0)) - r).abs() < r * 1e-4 + 1e-4);
                let mid = pair[0].add(pair[1]).scale(0.5);
                assert!(r - mid.distance(v(10.0, -4.0)) <= tol.min(r) + r * 1e-4, "{r}");
            }
            let end = |deg: f32| v(10.0 + r * deg.to_radians().cos(), -4.0 + r * deg.to_radians().sin());
            assert!(close(points[0], end(30.0), r * 1e-4 + 1e-4) && close(points[points.len() - 1], end(270.0), r * 1e-4 + 1e-4));
        }
        // More chords for a larger arc, never an absurd number.
        assert!(arc_points(Vec2::ZERO, 100.0, 100.0, 0.0, 360.0, 0.25).len() < arc_points(Vec2::ZERO, 1000.0, 1000.0, 0.0, 360.0, 0.25).len());
        assert!(arc_points(Vec2::ZERO, 1e9, 1e9, 0.0, 360.0, 0.25).len() <= ARC_MAX_CHORDS + 1);
        // A negative sweep goes the other way; an ellipse has two radii.
        let back = arc_points(Vec2::ZERO, 10.0, 10.0, 0.0, -90.0, 0.1);
        assert!(close(back[back.len() - 1], v(0.0, -10.0), 1e-4));
        let oval = arc_points(Vec2::ZERO, 20.0, 5.0, 0.0, 360.0, 0.1);
        assert!(close(oval[oval.len() / 4], v(0.0, 5.0), 0.5) && close(oval[0], oval[oval.len() - 1], 1e-4));
        assert!(arc_points(Vec2::ZERO, 0.0, 0.0, 0.0, 90.0, 0.1).is_empty());
        assert!(arc_points(Vec2::ZERO, 5.0, 5.0, 0.0, 0.0, 0.1).is_empty());
        assert!(arc_points(v(f32::NAN, 0.0), 5.0, 5.0, 0.0, 90.0, 0.1).is_empty());
    }

    #[test]
    fn a_dimension_stands_beside_what_it_measures() {
        // From left to right on screen: a positive offset is below.
        let d = dimension_geometry(v(100.0, 100.0), v(300.0, 100.0), 24.0).unwrap();
        assert_eq!(d.line, (v(100.0, 124.0), v(300.0, 124.0)));
        assert_eq!(d.text_at, v(200.0, 124.0));
        assert_eq!(d.extensions[0], (v(100.0, 103.0), v(100.0, 129.0)));
        assert_eq!(d.extensions[1], (v(300.0, 103.0), v(300.0, 129.0)));
        // The slashes cross the ends of the line.
        for (tick, end) in d.ticks.iter().zip([d.line.0, d.line.1]) {
            assert!(close(tick.0.add(tick.1).scale(0.5), end, 1e-4));
            assert!((tick.0.distance(tick.1) - 10.0).abs() < 1e-4);
        }
        // A negative offset is on the other side.
        let up = dimension_geometry(v(100.0, 100.0), v(300.0, 100.0), -24.0).unwrap();
        assert_eq!(up.line, (v(100.0, 76.0), v(300.0, 76.0)));
        assert_eq!(dimension_geometry(v(5.0, 5.0), v(5.0, 5.0), 24.0), None);
    }

    #[test]
    fn a_camera_that_moves_under_a_resting_pointer_tells_the_app() {
        let mut c = canvas(true);
        // Nothing to tell before the pointer was ever over the canvas.
        assert_eq!(c.pointer_refresh(NONE), None);
        c.pointer_move(v(200.0, 100.0), PointerButton::None, NONE);
        // A touchpad pans: the same place on screen is another place of the world.
        assert!(c.scroll(v(200.0, 100.0), Scroll::Pixels(v(-50.0, 0.0)), NONE));
        let hover = c.pointer_refresh(NONE).unwrap();
        assert_eq!((hover.kind, hover.button, hover.view, hover.world), (PointerKind::Move, PointerButton::None, v(200.0, 100.0), v(5.0, -2.0)));
        // With a button held it is a move of that button, so that a drag follows a zoom.
        c.pointer_down(PointerButton::Left, v(200.0, 100.0), NONE, 1);
        c.scroll(v(200.0, 100.0), Scroll::Lines(v(0.0, 3.0)), NONE);
        let held = c.pointer_refresh(CTRL).unwrap();
        assert_eq!((held.kind, held.button, held.mods), (PointerKind::Move, PointerButton::Left, CTRL));
        assert!(close(held.world, v(5.0, -2.0), 1e-4));
        c.pointer_up(PointerButton::Left, v(200.0, 100.0), NONE, 1);
        // While the layer pans there is nothing for the app, and nothing once the pointer left.
        c.pointer_down(PointerButton::Middle, v(200.0, 100.0), NONE, 1);
        assert_eq!(c.pointer_refresh(NONE), None);
        c.pointer_up(PointerButton::Middle, v(200.0, 100.0), NONE, 1);
        assert!(c.pointer_leave());
        assert!(!c.pointer_leave());
        assert_eq!((c.pointer_refresh(NONE), c.pointer_world()), (None, None));
    }

    #[test]
    fn the_wheel_is_heard_where_the_pointer_is_not_known_yet() {
        // A wheel turned before any move: the zoom is about the place the wheel names, and the place is known from then on.
        let mut c = canvas(false);
        assert_eq!(c.pointer_view(), None);
        assert!(c.scroll(v(400.0, 300.0), Scroll::Lines(v(0.0, -3.0)), NONE));
        assert_eq!(c.pointer_view(), Some(v(400.0, 300.0)));
        assert!(close(c.pointer_world().unwrap(), v(8.0, 6.0), 1e-4));
        // Nonsense moves nothing.
        let camera = *c.camera();
        assert!(!c.scroll(v(f32::NAN, 0.0), Scroll::Lines(v(0.0, 3.0)), NONE));
        assert!(!c.scroll(v(10.0, 10.0), Scroll::Lines(v(0.0, f32::NAN)), NONE));
        assert!(!c.scroll(v(10.0, 10.0), Scroll::Lines(Vec2::ZERO), NONE));
        assert_eq!(*c.camera(), camera);
    }

    #[test]
    fn the_toolkit_s_events_become_ours() {
        assert_eq!(button_of(MouseButton::Left), Some(PointerButton::Left));
        assert_eq!(button_of(MouseButton::Right), Some(PointerButton::Right));
        assert_eq!(button_of(MouseButton::Middle), Some(PointerButton::Middle));
        assert_eq!(button_of(MouseButton::Navigate(gpui::NavigationDirection::Back)), None);
        let held = Modifiers { control: true, shift: true, ..Modifiers::default() };
        assert_eq!(mods_of(held), Mods { shift: true, ctrl: true, alt: false });
        assert_eq!(mods_of(Modifiers { alt: true, platform: true, ..Modifiers::default() }), Mods { shift: false, ctrl: false, alt: true });
        assert_eq!((clicks_of(0), clicks_of(2), clicks_of(1000)), (1, 2, 255));
    }

    #[test]
    fn every_hint_has_a_cursor() {
        assert_eq!(cursor_style(CursorHint::Default), CursorStyle::Arrow);
        assert_eq!(cursor_style(CursorHint::Pointer), CursorStyle::PointingHand);
        assert_eq!(cursor_style(CursorHint::Crosshair), CursorStyle::Crosshair);
        assert_eq!(cursor_style(CursorHint::Grab), CursorStyle::OpenHand);
        assert_eq!(cursor_style(CursorHint::Move), CursorStyle::OpenHand);
        assert_eq!(cursor_style(CursorHint::Grabbing), CursorStyle::ClosedHand);
        assert_eq!(cursor_style(CursorHint::ResizeEw), CursorStyle::ResizeLeftRight);
        assert_eq!(cursor_style(CursorHint::ResizeNs), CursorStyle::ResizeUpDown);
        assert_eq!(cursor_style(CursorHint::ResizeNwse), CursorStyle::ResizeUpLeftDownRight);
        assert_eq!(cursor_style(CursorHint::ResizeNesw), CursorStyle::ResizeUpRightDownLeft);
        // The hand of the layer comes before the app's hint, and the app's hint stays through its own drag.
        let mut c = canvas(true);
        c.set_cursor(CursorHint::ResizeEw);
        assert_eq!(c.cursor(), CursorHint::ResizeEw);
        c.set_space_held(true);
        assert_eq!(c.cursor(), CursorHint::Grab);
        c.set_space_held(false);
        c.pointer_down(PointerButton::Left, v(5.0, 5.0), NONE, 1);
        c.set_space_held(true);
        assert_eq!(c.cursor(), CursorHint::ResizeEw);
    }

    #[test]
    fn view_space_is_the_world_of_a_plain_camera() {
        let camera = identity_camera();
        for p in [v(0.0, 0.0), v(12.5, -3.0), v(-400.0, 9000.0)] {
            assert_eq!(camera.world_to_view(p), p);
            assert_eq!(camera.view_to_world(p), p);
        }
        assert_eq!(camera.world_len_to_view(7.0), 7.0);
        // The parts of a segment that were not cut keep their exact ends.
        let (a, b) = (v(1.0 / 3.0, 2.0 / 3.0), v(10.0, 20.0));
        assert_eq!(cut(a, b, (0.0, 1.0)), (a, b));
        assert_eq!(cut(v(0.0, 0.0), v(10.0, 20.0), (0.5, 1.0)), (v(5.0, 10.0), v(10.0, 20.0)));
        assert!(rect_inside(rect(1.0, 1.0, 2.0, 2.0), rect(0.0, 0.0, 2.0, 2.0)));
        assert!(!rect_inside(rect(1.0, 1.0, 2.5, 2.0), rect(0.0, 0.0, 2.0, 2.0)));
    }

    #[test]
    fn a_path_with_a_broken_point_is_told_apart() {
        let mut path = PathData::new();
        path.move_to(v(0.0, 0.0)).line_to(v(1.0, 0.0)).quad_to(v(2.0, 1.0), v(3.0, 0.0)).cubic_to(v(4.0, 1.0), v(5.0, -1.0), v(6.0, 0.0));
        assert!(path_is_finite(&path));
        path.subpaths[0].segments.push(PathSeg::QuadTo(v(f32::NAN, 0.0), v(7.0, 0.0)));
        assert!(!path_is_finite(&path));
    }
}
