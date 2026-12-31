//! The bar: search, apps, status and clock on strips of glass, one or three as the user's style has it.

use crate::{close_panel, edge, hint, launcher, menu, notices, panel_open, peek, quick, tray, tiler::{News, Tiler}, win};
use apps::dock::{APPS, Dock, END, Plan, SEARCH, Search, Show};
use futures::{StreamExt, channel::mpsc};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, AsyncApp, Context, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Render, RenderImage, SharedString, Styled, Task, WeakEntity, Window, div, img, px,
};
use kit::{
    Activity, FluentBuilder as _, Icon, IconName, Palette, Tile, h_flex, moved_order, plate,
    tokens::{icon, space, typography},
    v_flex,
};
use rf_win::{
    dock::{
        identity, launch,
        model::{self, DockApp, DockItem, PinnedApp},
        attention,
        ownpins::PinFile,
        pinorder::Placed,
        pins,
    },
    sysstatus::{audio, network, power},
    tasklist,
};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

/// One sign of the status area, with its share of the room around it.
const SIGN: f32 = 28.;
/// Above and below the signs of an upright status area, together.
const AROUND: f32 = 10.;
const LOOK: Duration = Duration::from_millis(150);
const FRAME: Duration = Duration::from_millis(12);
const SLIDE_FRAMES: u32 = 10;
const SWELL_FRAMES: u32 = 8;
/// Looks without the pointer before a dock that hides goes.
const LINGER: u8 = 3;

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub audio: Option<audio::AudioSnapshot>,
    pub network: Option<network::NetworkSnapshot>,
    pub battery: Option<power::BatterySnapshot>,
}

enum Event {
    Tasks,
    /// A window asks for attention, or stopped.
    Asked,
    Status(Box<dyn FnOnce(&mut Status) + Send>),
    Tiling(bool),
    /// A dragged window would go here, or nowhere special.
    Zone(Option<(isize, apps::tiling::Rect)>),
    Windows,
    Clips,
    Emoji,
    Displays,
    Commands,
    Weather,
    Inputs,
    Step(apps::tiling::Side),
    /// The windows of the app at this place, from 0.
    Peek(usize),
    Volume(rf_win::winkey::queue::VolumeKey),
    Launcher,
    /// The settings wrote another style.
    Style,
    /// They wrote what the dock does with windows and keys.
    Settings,
    /// Turn Windows' taskbar hiding on or off live.
    Taskbar(bool),
    Noop,
    Quit,
}

/// For what has no bar at hand.
pub struct TheBar(pub WeakEntity<Bar>);

impl gpui::Global for TheBar {}

pub struct Bar {
    /// One for each piece of glass on the primary monitor, in the order of the plan.
    pieces: Vec<(isize, AnyWindowHandle)>,
    /// Secondary monitor docks keyed by monitor device name (e.g. `\\.\DISPLAY2`).
    secondary: HashMap<String, (rf_win::dock::system::MonitorInfo, Vec<(isize, AnyWindowHandle)>)>,
    /// Cached scaled overlay badge images keyed by `(badge.generation, factor)`.
    badges: HashMap<(u64, u32), Option<Arc<RenderImage>>>,
    apps: Vec<DockApp>,
    /// Order in which running apps were first seen, so that icons do not jump when windows change places.
    seen: Vec<String>,
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    pins: PinFile,
    pub status: Status,
    clock: apps::Clock,
    /// 0 on screen, 1 beyond its edge.
    away: f32,
    hiding: bool,
    /// Looks since the pointer left.
    left: u8,
    /// The app under the pointer, and how much larger each icon is drawn now.
    over: Option<usize>,
    swell: Vec<f32>,
    _swell: Option<Task<()>>,
    _tick: Option<Task<()>>,
    pub settings: apps::Settings,
    /// The one of [`crate::HOTKEYS`] that was free.
    hotkey: Option<&'static str>,
    tiler: Option<Tiler>,
    _tasks: Option<tasklist::TaskWatch>,
    _status: [rf_win::sysstatus::Subscription; 3],
}

fn pins_file() -> PathBuf {
    apps::data_dir().join("pins.json")
}

/// Our own list, copied once from the taskbar's pins. Windows' own list is only read.
fn read_pins() -> PinFile {
    let file = pins_file();
    let text = std::fs::read_to_string(&file);
    if let Some(found) = text.as_deref().ok().and_then(PinFile::parse) {
        return found;
    }
    if text.is_ok() {
        // Not readable as a list. Keep it aside, the user may want it back.
        let _ = std::fs::rename(&file, file.with_extension("old"));
    }
    let mut fresh = PinFile::default();
    fresh.seed(&pins::read_pins());
    save_pins(&fresh);
    fresh
}

fn save_pins(pins: &PinFile) {
    if let Err(e) = apps::write_whole(&pins_file(), &pins.to_json()) {
        eprintln!("pins were not saved: {e}");
    }
}

/// The clock along the edge. Its room follows the text size.
fn clock_long(dock: &Dock) -> f32 {
    let scale = kit::style::current().text_scale().max(1.);
    let long = match (dock.edge.upright(), dock.date, dock.seconds()) {
        (true, true, _) => 46.,
        (true, false, _) => 30.,
        (false, true, _) => 82.,
        (false, false, false) => 56.,
        (false, false, true) => 78.,
    };
    long * scale
}

fn running(pinned: &[PinnedApp], seen: &mut Vec<String>) -> Vec<DockApp> {
    let groups = model::keep_order(seen, identity::running_groups());
    model::merge(pinned, groups, rf_win::window::foreground())
        .into_iter()
        .filter_map(|item| match item {
            DockItem::App(app) => Some(app),
            DockItem::Separator | DockItem::Place(_) => None,
        })
        .collect()
}

pub use apps::icons::{load as load_icon, to_image};

pub fn open(cx: &mut App) -> anyhow::Result<()> {
    let screen = win::screen().ok_or_else(|| anyhow::anyhow!("no monitor"))?;
    let (tx, rx) = mpsc::unbounded();
    let bar = cx.new(|cx| Bar::new(tx, cx));
    fit(&bar, &screen, cx)?;
    crate::keep_place(screen.scale, cx);
    cx.on_app_quit({
        let bar = bar.clone();
        move |cx| {
            bar.update(cx, |bar, _| bar.end());
            async {}
        }
    })
    .detach();
    let weak = bar.downgrade();
    cx.set_global(TheBar(weak.clone()));
    let wanted = wanted(&bar.read(cx).settings);
    let hotkey = bar.read(cx).hotkey;
    crate::keys::set(wanted, cx);
    crate::keys::record_launcher_hotkey(hotkey, cx);
    let tray = bar.read(cx).settings.tray || crate::shell::is_shell();
    tray::set(tray, cx);
    notices::start(cx);
    if !crate::apart() {
        crate::glance::follow_music(cx);
    }
    cx.spawn({
        let weak = weak.clone();
        async move |cx| listen(weak, rx, cx).await
    })
    .detach();
    cx.spawn(async move |cx| dodge(weak, cx).await).detach();
    if !crate::apart() {
        let weak = bar.downgrade();
        cx.spawn(async move |cx| {
            loop {
                let snap = cx.background_spawn(async { crate::inputs::read_snapshot() }).await;
                let alive = cx.update(|cx| {
                    let Some(bar) = weak.upgrade() else { return false };
                    let changed = crate::inputs::current(cx) != snap;
                    if changed {
                        crate::inputs::update(snap, cx);
                        bar.update(cx, |_, cx| cx.notify());
                    }
                    true
                });
                if !alive {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
        .detach();
    }
    Ok(())
}

/// Start and length of each piece of glass.
type Spans = Vec<(f32, f32)>;

/// A window for each piece on the primary monitor, no more and no less.
fn fit(bar: &Entity<Bar>, screen: &win::Screen, cx: &mut App) -> anyhow::Result<Spans> {
    let dock = edge::dock();
    let spans: Spans = bar.read(cx).plan(screen, cx).pieces.iter().map(|p| (p.0, p.1)).collect();
    while bar.read(cx).pieces.len() > spans.len() {
        if let Some((_, window)) = bar.update(cx, |bar, _| bar.pieces.pop()) {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
    while bar.read(cx).pieces.len() < spans.len() {
        let at = bar.read(cx).pieces.len();
        let place = edge::piece(screen, &dock, spans[at].0, spans[at].1, 0.);
        let of = bar.clone();
        let (window, _) = kit::popup(place, false, cx, |window, cx| {
            let hwnd = kit::hwnd(window);
            win::never_activate(hwnd);
            rf_win::window::look_active(hwnd);
            of.update(cx, |bar, _| bar.pieces.push((hwnd, window.window_handle())));
            cx.new(|cx| {
                cx.observe(&of, |_, _, cx| cx.notify()).detach();
                Piece { bar: of, at, monitor: None }
            })
        })?;
        let _ = window.update(cx, |_, window, cx| kit::flush(window, edge::flush(&dock), cx));
    }
    Ok(spans)
}

/// Reconciles secondary monitor dock windows against currently connected displays.
fn fit_secondary(bar: &Entity<Bar>, dock: &Dock, displays: &[rf_win::dock::monitors::Display], cx: &mut App) {
    use rf_win::dock::monitors::{Change, reconcile};
    let current: Vec<(String, rf_win::dock::system::MonitorInfo)> = bar
        .read(cx)
        .secondary
        .iter()
        .map(|(n, (info, _))| (n.clone(), *info))
        .collect();
    let changes = reconcile(&current, displays, dock.all_monitors);
    for change in changes {
        match change {
            Change::Close(name) => {
                if let Some((_, wins)) = bar.update(cx, |bar, _| bar.secondary.remove(&name)) {
                    for (_, window) in wins {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                }
            }
            Change::Open(name) | Change::Refresh(name) => {
                let Some(disp) = displays.iter().find(|d| d.name == name) else { continue };
                let screen = win::screen_of(&disp.info);
                let spans: Spans = bar.read(cx).plan_for(&screen, Some(disp.info.handle), cx).pieces.iter().map(|p| (p.0, p.1)).collect();
                let mut wins = bar.update(cx, |bar, _| bar.secondary.remove(&name).map(|(_, w)| w).unwrap_or_default());
                while wins.len() > spans.len() {
                    if let Some((_, w)) = wins.pop() {
                        let _ = w.update(cx, |_, window, _| window.remove_window());
                    }
                }
                while wins.len() < spans.len() {
                    let at = wins.len();
                    let place = edge::piece(&screen, dock, spans[at].0, spans[at].1, 0.);
                    let of = bar.clone();
                    let mon_name = name.clone();
                    let made = kit::popup(place, false, cx, |window, cx| {
                        let hwnd = kit::hwnd(window);
                        win::never_activate(hwnd);
                        rf_win::window::look_active(hwnd);
                        wins.push((hwnd, window.window_handle()));
                        cx.new(|cx| {
                            cx.observe(&of, |_, _, cx| cx.notify()).detach();
                            Piece { bar: of, at, monitor: Some(mon_name) }
                        })
                    });
                    if made.is_err() {
                        break;
                    }
                    if let Ok((w, _)) = made {
                        let _ = w.update(cx, |_, window, cx| kit::flush(window, edge::flush(dock), cx));
                    }
                }
                for ((hwnd, handle), span) in wins.iter().zip(&spans) {
                    win::place(*hwnd, edge::device(edge::piece(&screen, dock, span.0, span.1, 0.), screen.scale));
                    let _ = handle.update(cx, |_, window, cx| kit::flush(window, edge::flush(dock), cx));
                    rf_win::dock::island::raise(*hwnd);
                }
                bar.update(cx, |bar, _| {
                    bar.secondary.insert(name, (disp.info, wins));
                });
            }
        }
    }
}

/// One strip of glass of the dock, in its own window.
struct Piece {
    bar: Entity<Bar>,
    at: usize,
    monitor: Option<String>,
}

impl Render for Piece {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What is here is placed by hand, and the pointer is counted from the left.
        window.keep_left_to_right(true);
        let at = self.at;
        let mon = self.monitor.clone();
        self.bar.update(cx, |bar, cx| bar.piece(at, mon.as_deref(), cx))
    }
}

async fn listen(bar: WeakEntity<Bar>, mut rx: mpsc::UnboundedReceiver<Event>, cx: &mut AsyncApp) {
    while let Some(event) = rx.next().await {
        let alive = cx.update(|cx| {
            let Some(bar) = bar.upgrade() else { return false };
            match event {
                Event::Tasks => bar.update(cx, |bar, cx| {
                    if let Some(t) = &bar.tiler {
                        t.refresh();
                    }
                    bar.refresh(cx);
                }),
                Event::Asked => bar.update(cx, |_, cx| cx.notify()),
                Event::Tiling(on) => bar.update(cx, |bar, cx| bar.keep_tiling(on, cx)),
                Event::Zone(at) => crate::zone::show(at, cx),
                Event::Status(set) => bar.update(cx, |bar, cx| {
                    set(&mut bar.status);
                    cx.notify();
                }),
                Event::Windows => crate::switcher::overview(cx),
                Event::Clips => crate::clips::toggle_at_center(cx),
                Event::Emoji => crate::emoji::toggle_at_center(cx),
                Event::Displays => crate::displays::toggle_at_center(cx),
                Event::Commands => crate::commands::toggle_at_center(cx),
                Event::Weather => crate::weather::toggle_at_center(cx),
                Event::Inputs => {
                    let x = bar.read(cx).foot_places(cx).map_or_else(edge::middle, |(s, _)| s);
                    crate::inputs::toggle(x, cx);
                }
                Event::Step(side) => bar.read(cx).step(side),
                Event::Volume(key) => turn_volume(&bar, key, cx),
                Event::Peek(n) => peek_at(&bar, n, cx),
                Event::Launcher => launcher::toggle(cx),
                Event::Style => bar.update(cx, |_, cx| {
                    let read = cx.background_spawn(async { Dock::load() });
                    cx.spawn(async move |bar, cx| {
                        let dock = read.await;
                        let _ = bar.update(cx, |bar, cx| bar.wear(dock, cx));
                    })
                    .detach();
                }),
                Event::Settings => bar.update(cx, |_, cx| {
                    let read = cx.background_spawn(async { apps::Settings::load() });
                    cx.spawn(async move |bar, cx| {
                        let settings = read.await;
                        let (city, loc) = (settings.weather_city.clone(), settings.weather_location);
                        let _ = bar.update(cx, |bar, cx| bar.adopt(settings, cx));
                        let _ = cx.update(|cx| crate::weather::apply_config(city, loc, cx));
                    })
                    .detach();
                }),
                Event::Taskbar(on) => crate::set_taskbar_hiding(on, cx),
                Event::Noop => {}
                Event::Quit => cx.quit(),
            }
            true
        });
        if !alive {
            return;
        }
    }
}

async fn tick(bar: WeakEntity<Bar>, seconds: bool, cx: &mut AsyncApp) {
    loop {
        let clock = apps::clock_with(seconds);
        let next = clock.next;
        let set = bar.update(cx, |bar, cx| {
            bar.clock = clock;
            cx.notify();
        });
        if set.is_err() {
            return;
        }
        cx.background_executor().timer(next).await;
    }
}

/// Whether the dock leaves: `touched` by the pointer or wanted for something, with a window that covers its place or fills the screen.
fn leaves(show: Show, front: win::Front, panel: bool, touched: bool) -> bool {
    // Nothing brings it over a film or a game but a panel the user opened.
    !panel && (front.fullscreen || !touched && match show {
        Show::Always => false,
        Show::Dodge => front.covers,
        Show::Hide => true,
    })
}

/// Follow the plan and the user's style, and step aside as it says.
async fn dodge(bar: WeakEntity<Bar>, cx: &mut AsyncApp) {
    let mut drawn: Option<(win::Screen, Dock, Spans)> = None;
    loop {
        cx.background_executor().timer(LOOK).await;
        let Some(screen) = win::screen() else { continue };
        let dock = edge::dock();
        let step = cx.update(|cx| {
            let bar = bar.upgrade()?;
            let spans = fit(&bar, &screen, cx).inspect_err(|e| eprintln!("a piece of the dock did not open: {e:#}")).unwrap_or_default();
            if dock.all_monitors || !bar.read(cx).secondary.is_empty() {
                let displays = win::displays();
                fit_secondary(&bar, &dock, &displays, cx);
            }
            let (open, peeking) = (panel_open(cx), peek::is_open(cx));
            bar.update(cx, |bar, _| {
                let (first, last) = (*spans.first()?, *spans.last()?);
                let home = edge::device(edge::piece(&screen, &dock, first.0, last.0 + last.1 - first.0, 0.), screen.scale);
                let touched = peeking || win::cursor().is_some_and(|at| win::holds(edge::reach(&screen, &dock, home, bar.hiding), at));
                bar.left = if touched { 0 } else { bar.left.saturating_add(1) };
                let near = touched || dock.show() == Show::Hide && !bar.hiding && bar.left < LINGER;
                // A window that asks for the user brings the dock up too, for a while.
                let hide = leaves(dock.show(), win::front(home), open, near || attention::any_wanting());
                let moved = hide != bar.hiding;
                bar.hiding = hide;
                Some((spans, moved, hide, bar.pieces.iter().map(|p| p.0).collect::<Vec<_>>(), bar.away))
            })
        });
        let Some((spans, moved, hide, windows, from)) = step else {
            if bar.upgrade().is_none() {
                return;
            }
            continue;
        };
        let put = |away: f32| {
            for (window, span) in windows.iter().zip(&spans) {
                win::place(*window, edge::device(edge::piece(&screen, &dock, span.0, span.1, away), screen.scale));
            }
        };
        let cloak = |on: bool| windows.iter().for_each(|w| rf_win::window::set_cloaked(*w, on));
        let to = if hide { 1. } else { 0. };
        if moved && drawn.is_some() {
            cloak(false);
            if cx.update(|cx| kit::style::moves(cx)) {
                for i in 1..=SLIDE_FRAMES {
                    let t = i as f32 / SLIDE_FRAMES as f32;
                    let eased = 1. - (1. - t).powi(3);
                    put(from + (to - from) * eased);
                    cx.background_executor().timer(FRAME).await;
                }
            }
        }
        let now = (screen, dock, spans.clone());
        if moved || drawn.as_ref() != Some(&now) {
            put(to);
            // Beyond the edge there can be another monitor.
            cloak(hide);
            for window in &windows {
                rf_win::dock::island::raise(*window);
                rf_win::window::look_active(*window);
            }
            let styled = drawn.as_ref().is_none_or(|d| (d.0, d.1) != (screen, dock));
            drawn = Some(now);
            let kept = bar.update(cx, |bar, cx| {
                bar.away = to;
                cx.notify();
                bar.pieces.iter().map(|p| p.1).collect::<Vec<_>>()
            });
            let Ok(handles) = kept else { return };
            if styled {
                cx.update(|cx| {
                    crate::keep_place(screen.scale, cx);
                    for window in handles {
                        let _ = window.update(cx, |_, window, cx| kit::flush(window, edge::flush(&dock), cx));
                    }
                });
            }
        }
    }
}

impl Bar {
    fn new(tx: mpsc::UnboundedSender<Event>, cx: &mut Context<Self>) -> Self {
        let send = tx.clone();
        let _tasks = tasklist::watch(move |_| {
            let _ = send.unbounded_send(Event::Tasks);
        })
        .map_err(|e| eprintln!("windows are not followed: {e:#}"))
        .ok();
        let asked = tx.clone();
        attention::start(move || {
            let _ = asked.unbounded_send(Event::Asked);
        });
        let badged = tx.clone();
        rf_win::dock::badges::on_change(move || {
            let _ = badged.unbounded_send(Event::Asked);
        });
        let (a, n, b) = (tx.clone(), tx.clone(), tx.clone());
        let _status = [
            audio::subscribe(move |s| {
                let s = s.clone();
                let _ = a.unbounded_send(Event::Status(Box::new(move |to| to.audio = Some(s))));
            }),
            network::subscribe(move |s| {
                let s = s.clone();
                let _ = n.unbounded_send(Event::Status(Box::new(move |to| to.network = Some(s))));
            }),
            power::subscribe(move |s| {
                let _ = b.unbounded_send(Event::Status(Box::new(move |to| to.battery = Some(s))));
            }),
        ];
        let key = tx.clone();
        rf_win::hotkey::set_handler(move || {
            let _ = key.unbounded_send(Event::Launcher);
        });
        let hotkey = crate::HOTKEYS.into_iter().find(|k| rf_win::hotkey::set(Some(k)).is_ok());
        match hotkey {
            Some(k) => eprintln!("launcher on {k}"),
            None => eprintln!("no shortcut is free for the launcher"),
        }
        let settings = apps::Settings::load();
        let turned = tx.clone();
        let tiler = Tiler::start(settings.tiling, settings.snap, settings.gap, move |news| {
            let _ = turned.unbounded_send(match news {
                News::Tiling(on) => Event::Tiling(on),
                News::Zone(at) => Event::Zone(at),
            });
        });
        rf_win::single_instance::serve_app(apps::dock::app_name(), move |message| {
            let _ = tx.unbounded_send(match message.as_str() {
                "quit" => Event::Quit,
                "shell" => Event::Noop,
                "taskbar-on" => Event::Taskbar(true),
                "taskbar-off" => Event::Taskbar(false),
                apps::dock::CHANGED => Event::Style,
                apps::dock::SETTINGS => Event::Settings,
                "windows" => Event::Windows,
                "clips" => Event::Clips,
                "emoji" => Event::Emoji,
                "displays" => Event::Displays,
                "commands" => Event::Commands,
                "weather" => Event::Weather,
                "inputs" => Event::Inputs,
                other => crate::side(other).map(Event::Step)
                    .or_else(|| Some(Event::Peek(other.strip_prefix("peek-")?.parse::<usize>().ok()?.checked_sub(1)?)))
                    .or(crate::volume_key(other).map(Event::Volume)).unwrap_or(Event::Launcher),
            });
        });
        let pins = cx.background_spawn(async { read_pins() });
        cx.spawn(async move |this, cx| {
            let pins = pins.await;
            let _ = this.update(cx, |this, cx| {
                this.pins = pins;
                this.refresh(cx);
            });
        })
        .detach();
        let mut bar = Self {
            pieces: Vec::new(), secondary: HashMap::new(), badges: HashMap::new(), apps: Vec::new(), seen: Vec::new(), icons: HashMap::new(), pins: PinFile::default(),
            status: Status::default(), clock: apps::clock(), away: 0., hiding: false, left: 0, over: None, swell: Vec::new(), _swell: None, _tick: None,
            settings, hotkey, tiler, _tasks, _status,
        };
        bar.keep_time(cx);
        bar
    }

    fn keep_time(&mut self, cx: &mut Context<Self>) {
        let seconds = edge::dock().seconds();
        self._tick = Some(cx.spawn(async move |this, cx| tick(this, seconds, cx).await));
    }

    /// Another style, at once. [`dodge`] moves the windows.
    fn wear(&mut self, dock: Dock, cx: &mut Context<Self>) {
        let before = edge::dock();
        edge::set(dock);
        if (before.size, before.grow) != (dock.size, dock.grow) {
            // Drawn for another size.
            self.icons.clear();
        }
        self.swell.clear();
        self.keep_time(cx);
        if let Some(t) = &self.tiler {
            t.refresh();
        }
        cx.defer(close_panel);
        self.refresh(cx);
        cx.notify();
    }

    /// The pointer came to the app at this place, or left it. Its icon grows, and those beside it a little.
    fn hover(&mut self, i: usize, on: bool, cx: &mut Context<Self>) {
        let most = edge::dock().grow.most();
        // The next one can be told before the last one.
        if most == 0. || !on && self.over != Some(i) {
            return;
        }
        self.over = on.then_some(i);
        let (from, over) = (self.swell.clone(), self.over);
        let frames = if kit::style::moves(cx) { SWELL_FRAMES } else { 1 };
        let count = self.apps.len();
        self._swell = Some(cx.spawn(async move |this, cx| {
            for f in 1..=frames {
                let t = 1. - (1. - f as f32 / frames as f32).powi(2);
                let now = (0..count).map(|i| {
                    let to = over.map_or(0., |o| most * [1., 0.4, 0.12].get(i.abs_diff(o)).copied().unwrap_or(0.));
                    let was = from.get(i).copied().unwrap_or(0.);
                    was + (to - was) * t
                });
                let now = now.collect();
                if this.update(cx, |this, cx| { this.swell = now; cx.notify() }).is_err() {
                    return;
                }
                cx.background_executor().timer(FRAME).await;
            }
        }));
    }

    /// The status area along the edge.
    fn status_long(&self, dock: &Dock) -> f32 {
        let battery = self.status.battery.is_some_and(|b| b.present);
        if dock.edge.upright() {
            return (2 + usize::from(battery)) as f32 * SIGN + AROUND;
        }
        let digits = if battery && dock.percent() { 38. * kit::style::current().text_scale().max(1.) } else { 0. };
        92. + digits
    }

    /// Compact width of the keyboard-layout / mic-cam / USB indicator button.
    fn inputs_long(&self, dock: &Dock, cx: &App) -> f32 {
        let snap = crate::inputs::current(cx);
        if snap.active_code.is_empty() && snap.microphone.is_empty() && snap.camera.is_empty() && snap.removable.is_empty() {
            return 0.;
        }
        if dock.edge.upright() {
            return SIGN;
        }
        let scale = kit::style::current().text_scale().max(1.);
        let extra = if snap.removable.is_empty() { 0. } else { 18. }
            + if snap.microphone.is_empty() && snap.camera.is_empty() { 0. } else { 10. };
        36. * scale + extra
    }

    /// Apps shown on `monitor_handle` (when `None`, returns all apps).
    fn apps_for(&self, monitor_handle: Option<isize>) -> Vec<DockApp> {
        let dock = edge::dock();
        if !dock.apps_per_monitor {
            return self.apps.clone();
        }
        let Some(target) = monitor_handle else { return self.apps.clone() };
        self.apps
            .iter()
            .filter(|a| {
                a.pinned
                    || a.windows
                        .iter()
                        .any(|&w| rf_win::dock::monitors::monitor_of_window(w).is_none_or(|m| m == target))
            })
            .cloned()
            .collect()
    }

    /// Where everything stands on this screen.
    fn plan(&self, screen: &win::Screen, cx: &App) -> Plan {
        self.plan_for(screen, None, cx)
    }

    fn plan_for(&self, screen: &win::Screen, monitor_handle: Option<isize>, cx: &App) -> Plan {
        let dock = edge::dock();
        let m = dock.measures();
        let search = match dock.search() {
            Search::Hidden => 0.,
            Search::Icon => m.slot,
            Search::Field => 150. * kit::style::current().text_scale().max(1.),
        };
        let end = if monitor_handle.is_none() {
            tray::width(&self.settings.tray_shown, cx) + self.inputs_long(&dock, cx) + self.status_long(&dock) + clock_long(&dock)
        } else {
            clock_long(&dock)
        };
        let apps = self.apps_for(monitor_handle);
        let running: Vec<bool> = apps.iter().map(|a| a.running()).collect();
        apps::dock::plan(&dock, edge::line(screen, &dock).1, &running, search, end)
    }

    /// The centre and the length of the app at this place, on the screen.
    fn seat(&self, plan: &Plan, screen: &win::Screen, i: usize) -> (f32, f32) {
        let dock = edge::dock();
        let slot = dock.measures().slot;
        let long = |i: usize| if i < plan.shown && self.apps[i].running() { plan.named } else { slot };
        let before: f32 = (0..i).map(long).sum();
        (edge::line(screen, &dock).0 + plan.starts[APPS] + before + long(i) / 2., long(i))
    }

    /// The centres of the status area and of the clock.
    fn foot_places(&self, cx: &App) -> Option<(f32, f32)> {
        let screen = win::screen()?;
        let dock = edge::dock();
        let plan = self.plan(&screen, cx);
        let end = edge::line(&screen, &dock).0 + plan.starts[END] + plan.lengths[END];
        let clock = clock_long(&dock);
        Some((end - clock - self.status_long(&dock) / 2., end - clock / 2.))
    }

    fn keep_tiling(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.tiling = on;
        cx.background_spawn(async move { apps::Settings::change(|s| s.tiling = on) }).detach();
        cx.notify();
    }

    pub fn set_tiling(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(t) = &self.tiler {
            t.set(on);
            self.keep_tiling(on, cx);
        }
    }

    /// Change what the dock does with windows and keys, now and from the next start on.
    pub fn choose(&mut self, change: impl Fn(&mut apps::Settings) + Send + 'static, cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.obey(cx);
        cx.background_spawn(async move { apps::Settings::change(change) }).detach();
    }

    /// The settings app chose, and wrote it.
    fn adopt(&mut self, settings: apps::Settings, cx: &mut Context<Self>) {
        if let Some(t) = self.tiler.as_ref().filter(|_| settings.tiling != self.settings.tiling) {
            t.set(settings.tiling);
        }
        self.settings = settings;
        self.obey(cx);
    }

    fn obey(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = &self.tiler {
            t.set_gap(self.settings.gap);
            t.set_snap(self.settings.snap);
        }
        crate::keys::set(wanted(&self.settings), cx);
        // Later: it draws this bar again.
        let on = self.settings.tray || crate::shell::is_shell();
        cx.defer(move |cx| tray::set(on, cx));
        cx.notify();
    }

    pub fn step(&self, side: apps::tiling::Side) {
        if let Some(t) = &self.tiler {
            t.step(side);
        }
    }

    /// The app at this place, from the left.
    pub fn nth(&self, n: usize) -> Option<DockApp> {
        self.apps.get(n).cloned()
    }

    /// Put the windows back and stop. Called before the process ends.
    pub fn end(&mut self) {
        self.tiler = None;
    }

    /// Read the open windows again, then load icons that are new.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let pins = self.pins.clone();
        let mut seen = self.seen.clone();
        cx.spawn(async move |this, cx| {
            let (list, seen) = cx
                .background_spawn(async move {
                    let pinned = pins.alive(|p| p.exists());
                    (running(&pinned, &mut seen), seen)
                })
                .await;
            let missing = this.update(cx, |this, cx| {
                this.seen = seen;
                if this.apps != list {
                    this.apps = list;
                    cx.notify();
                }
                let missing: Vec<_> = this.apps.iter().filter(|a| !this.icons.contains_key(&a.key)).cloned().collect();
                // Claimed now, so that the next refresh does not load them a second time.
                this.icons.extend(missing.iter().map(|a| (a.key.clone(), None)));
                missing
            });
            let Ok(missing) = missing else { return };
            let scale = win::screen().map_or(1., |s| s.scale);
            let dock = edge::dock();
            let side = dock.measures().icon * (1. + dock.grow.most());
            for app in missing {
                let key = app.key.clone();
                let Some(icon) = cx.background_spawn(async move { load_icon(&app.icon_chain(), side, scale) }).await else { continue };
                let _ = this.update(cx, |this, cx| {
                    this.icons.insert(key, to_image(icon));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The apps that found no place on the bar.
    pub fn rest(&self, cx: &App) -> Vec<DockApp> {
        let shown = win::screen().map_or(self.apps.len(), |s| self.plan(&s, cx).shown);
        self.apps[shown..].to_vec()
    }

    pub fn is_pinned(&self, app: &DockApp) -> bool {
        self.pins.is_pinned(app)
    }

    pub fn toggle_pin(&mut self, app: &DockApp, cx: &mut Context<Self>) {
        let changed = if self.pins.is_pinned(app) { self.pins.unpin(app) } else { self.pins.pin(app) };
        if changed {
            self.keep_pins(cx);
        }
    }

    /// Whether an app of the launcher is pinned, from what is known without asking the disk.
    pub fn has_pin(&self, app: &rf_win::apps::App) -> bool {
        self.pins.pins.iter().any(|p| p.name == app.name || p.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&app.id)))
    }

    /// Pin an app of the launcher, or take its pin away.
    pub fn pin_app(&mut self, app: rf_win::apps::App, on: bool, cx: &mut Context<Self>) {
        use rf_win::dock::startdrag::{add_to_dock, dock_pin_of, remove_from_dock, shortcut_of};
        cx.spawn(async move |this, cx| {
            // Finding the app's shortcut can take seconds. The list is the one there is afterwards.
            let Some(pin) = cx.background_spawn(async move { dock_pin_of(&app, shortcut_of(&app).as_deref()) }).await else { return };
            let _ = this.update(cx, |this, cx| {
                let changed = if on { add_to_dock(&mut this.pins, &pin, |p| p) } else { remove_from_dock(&mut this.pins, &pin) };
                if changed {
                    this.keep_pins(cx);
                }
            });
        })
        .detach();
    }

    fn keep_pins(&mut self, cx: &mut Context<Self>) {
        let pins = self.pins.clone();
        cx.background_spawn(async move { save_pins(&pins) }).detach();
        self.refresh(cx);
    }

    pub fn press(app: &DockApp, cx: &mut App) {
        close_panel(cx);
        let front = rf_win::window::foreground();
        let action = model::click_action(&app.windows, front, rf_win::window::is_minimized(front));
        Self::act(action, app.launch.clone(), cx);
    }

    pub fn act(action: model::ClickAction, start: Option<model::Launch>, cx: &mut App) {
        cx.background_spawn(async move {
            if let Err(e) = launch::perform(action, start.as_ref()) {
                eprintln!("did not start: {e:#}");
            }
        })
        .detach();
    }


    /// Put the app at `from` in the place of the one at `to`. Among the pinned ones the order is kept, and an app dropped there is pinned.
    fn shift(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let pinned = self.apps.iter().take_while(|a| a.pinned).count();
        let Some(placed) = places(&self.apps, pinned, from, to) else {
            // Both only run: that order lasts while they do.
            let running = moved_order(self.apps.len() - pinned, from - pinned, to - pinned);
            self.seen = running.into_iter().map(|i| self.apps[pinned + i].key.clone()).collect();
            return self.refresh(cx);
        };
        let mut pins = self.pins.clone();
        cx.spawn(async move |this, cx| {
            let pins = cx
                .background_spawn(async move {
                    let before: Vec<_> = pins.alive(|p| p.exists()).into_iter().map(|p| p.name).collect();
                    pins.apply_order(&placed, &before, |p| p.exists()).then(|| {
                        save_pins(&pins);
                        pins
                    })
                })
                .await;
            let Some(pins) = pins else { return };
            let _ = this.update(cx, |this, cx| {
                this.pins = pins;
                this.refresh(cx);
            });
        })
        .detach();
    }

    pub fn picture(&self, app: &DockApp, side: f32) -> impl Fn() -> gpui::AnyElement + use<> {
        let icon = self.icons.get(&app.key).cloned().flatten();
        let first: SharedString = app.name.chars().next().unwrap_or('?').to_uppercase().to_string().into();
        move || match icon.clone() {
            Some(picture) => img(picture).size(px(side)).into_any_element(),
            None => typography::LABEL.apply(div()).size(px(side)).flex().items_center().justify_center().child(first.clone()).into_any_element(),
        }
    }

    /// The icons of other programs that are always in sight, and the arrow to the rest. `left` is where they start.
    fn tray(&self, left: f32, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let (items, any) = tray::on_bar(&self.settings.tray_shown, cx);
        if !any {
            return Vec::new();
        }
        let side = px(tray::SLOT - 2.);
        let place = move |i: usize| left + (i as f32 + 0.5) * tray::SLOT;
        let named = |name: SharedString, x: f32| move |over: bool, window: &mut Window, cx: &mut App| if over { hint::show(name.clone(), x, window, cx) } else { hint::hide(cx) };
        let arrow = place(items.len());
        if let Some(screen) = win::screen() {
            let dock = edge::dock();
            let home = edge::piece(&screen, &dock, arrow - tray::SLOT / 2. - edge::line(&screen, &dock).0, tray::SLOT, 0.);
            tray::tell_place(edge::device(home, screen.scale), cx);
        }
        let more = Tile::icon("tray", t!("Ícones em segundo plano"), IconName::ChevronUp).side(side)
            .on_click(move |_, cx| tray::toggle(arrow, cx)).on_hover(named(t!("Ícones em segundo plano").into(), arrow));
        items.into_iter().enumerate().map(|(i, item)| {
            let (left, middle, right, shown) = (item.clone(), item.clone(), item.clone(), item.clone());
            // On release: the program's menu opens under the pointer and would take the release for a choice.
            div().m(px(1.)).on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Right, move |_, _, cx| tray::menu(&right, cx)).child(
                Tile::new(SharedString::from(format!("tray-{}", item.key)), item.name.clone(), move || tray::picture(&shown, 18.)).side(side)
                    .on_click(move |_, cx| tray::press(&left, cx))
                    .on_middle_click(move |_, cx| tray::middle(&middle, cx))
                    .on_hover(named(item.name.clone(), place(i))),
            ).into_any_element()
        }).chain([div().m(px(1.)).child(more).into_any_element()]).collect()
    }

    /// Its icon at any size, for the cards of its windows.
    fn drawn(&self, app: &DockApp) -> peek::Drawn {
        let icon = self.icons.get(&app.key).cloned().flatten();
        std::rc::Rc::new(move |side| match icon.clone() {
            Some(picture) => img(picture).size(px(side)).flex_shrink_0().into_any_element(),
            None => Icon::new(IconName::AppWindow).size(px(side)).into_any_element(),
        })
    }

    /// `x` is its centre and `long` its room along the edge.
    fn slot(&mut self, i: usize, app: &DockApp, (x, long): (f32, f32), scale: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let m = edge::dock().measures();
        let side = m.icon * (1. + self.swell.get(i).copied().unwrap_or(0.));
        let over = cx.entity();
        let asking = app.windows.iter().any(|&w| attention::wants(w));
        let badge_elem = rf_win::dock::badges::of(&app.windows).and_then(|b| {
            let (factor, side_dev) = rf_win::dock::badges::drawn(b.picture.width, side * scale, rf_win::dock::badges::MAX_FACTOR);
            let cache_key = (b.generation, factor);
            let pic = if let Some(cached) = self.badges.get(&cache_key) {
                cached.clone()
            } else {
                let built = rf_win::dock::badges::enlarged(&b.picture, factor)
                    .and_then(|bmp| to_image(rf_win::thumbs::Bgra { width: bmp.width, height: bmp.height, data: bmp.bgra }));
                self.badges.insert(cache_key, built.clone());
                built
            }?;
            let badge_px = (side_dev / scale.max(1.)).clamp(10., 22.);
            Some(
                img(pic)
                    .absolute()
                    .right(px(2.))
                    .bottom(px(2.))
                    .size(px(badge_px))
                    .into_any_element(),
            )
        });
        let name: SharedString = match app.windows.len() {
            _ if asking => tf!("{} pede sua atenção", app.name).into(),
            0 | 1 => app.name.clone().into(),
            n => tn!(n, "{} · 1 janela", "{} · {n} janelas", app.name).into(),
        };
        let (left, middle, right, bar) = (app.clone(), app.clone(), app.clone(), cx.entity());
        let moved = bar.clone();
        let hovered = app.clone();
        let drawn = self.drawn(app);
        let tile = Tile::new(SharedString::from(format!("app-{}", app.key)), name.clone(), self.picture(app, side)).side(px(m.slot - 4.));
        div().relative().m(px(2.)).child(
            if long > m.slot { tile.text(app.name.clone(), px(long - 4.)) } else { tile }
                .activity(if app.active { Activity::Front } else if app.running() { Activity::Open } else { Activity::None })
                .asking(asking)
                .on_click(move |_, cx| {
                    peek::pressed(cx);
                    Self::press(&left, cx);
                })
                .on_middle_click(move |_, cx| Self::act(model::ClickAction::Start, middle.launch.clone(), cx))
                .on_menu(move |_, cx| {
                    let (bar, app) = (bar.clone(), right.clone());
                    cx.defer(move |cx| menu::open(bar, app, x, cx));
                })
                .on_hover(move |on, window, cx| {
                    over.update(cx, |bar, cx| bar.hover(i, on, cx));
                    match on {
                        // Its windows carry their names.
                        true if hovered.running() => peek::over(Some((hovered.clone(), x, drawn.clone())), cx),
                        true => hint::show(name.clone(), x, window, cx),
                        false => {
                            peek::over(None, cx);
                            hint::hide(cx);
                        }
                    }
                })
                .movable("dock", i, move |from, to, _, cx| moved.update(cx, |bar, cx| bar.shift(from, to, cx))),
        ).children(badge_elem)
    }
}

pub fn wanted(s: &apps::Settings) -> crate::keys::Wanted {
    let shell = crate::shell::is_shell();
    crate::keys::Wanted { keys: s.keys || shell, switcher: s.switcher || shell, snap: s.snap, shell }
}


/// The notices, beside the clock.
pub fn open_notices(bar: Entity<Bar>, cx: &mut App) {
    if let Some((_, clock)) = bar.read(cx).foot_places(cx) {
        notices::toggle(clock, cx);
    }
}

/// The quick settings, beside the status area.
pub fn open_quick(bar: Entity<Bar>, cx: &mut App) {
    if let Some((status, _)) = bar.read(cx).foot_places(cx) {
        quick::toggle(bar, status, cx);
    }
}

/// The pinned apps after a move, or none when it only touches apps that are not pinned.
fn places(apps: &[DockApp], pinned: usize, from: usize, to: usize) -> Option<Vec<Placed>> {
    if from >= pinned && to >= pinned {
        return None;
    }
    let mut placed: Vec<_> = (0..pinned).map(Placed::Existing).collect();
    let item = if from < pinned { placed.remove(from) } else { Placed::New(Box::new(apps[from].clone())) };
    placed.insert(to.min(placed.len()), item);
    Some(placed)
}

/// As if the pointer rested on the app at this place for a moment.
fn peek_at(bar: &Entity<Bar>, n: usize, cx: &mut App) {
    let (Some(screen), at) = (win::screen(), bar.read(cx)) else { return };
    let Some(app) = at.nth(n).filter(|a| a.running()) else { return };
    let plan = at.plan(&screen, cx);
    if n >= plan.shown {
        return;
    }
    let asked = (app.clone(), at.seat(&plan, &screen, n).0, at.drawn(&app));
    peek::over(Some(asked), cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(3)).await;
        cx.update(|cx| peek::over(None, cx));
    })
    .detach();
}

/// One step of the volume, from a key or from the wheel over the status area.
pub fn turn_volume(bar: &Entity<Bar>, key: rf_win::winkey::queue::VolumeKey, cx: &mut App) {
    let now = bar.read(cx).status.audio.clone();
    crate::glance::volume(key, now.as_ref(), cx);
}

pub fn network_icon(s: Option<&network::NetworkSnapshot>) -> IconName {
    match s.map(network::glyph) {
        None | Some(network::NetworkGlyph::Off) => IconName::WifiOff,
        Some(network::NetworkGlyph::Ethernet) => IconName::EthernetPort,
        Some(network::NetworkGlyph::WiFi(0)) => IconName::WifiZero,
        Some(network::NetworkGlyph::WiFi(1)) => IconName::WifiLow,
        Some(network::NetworkGlyph::WiFi(2)) => IconName::WifiHigh,
        Some(network::NetworkGlyph::WiFi(_)) => IconName::Wifi,
        Some(network::NetworkGlyph::Other) => IconName::Globe,
        Some(network::NetworkGlyph::NoInternet) => IconName::GlobeOff,
    }
}

pub fn volume_icon(s: Option<&audio::AudioSnapshot>) -> IconName {
    match s.map(audio::glyph) {
        None | Some(audio::VolumeGlyph::Unavailable | audio::VolumeGlyph::Muted) => IconName::VolumeX,
        Some(audio::VolumeGlyph::Silent) => IconName::Volume,
        Some(audio::VolumeGlyph::Low) => IconName::Volume1,
        Some(audio::VolumeGlyph::High) => IconName::Volume2,
    }
}

pub fn battery_icon(b: &power::BatterySnapshot) -> IconName {
    match b.percent.unwrap_or(100) {
        _ if b.charging => IconName::BatteryCharging,
        0..=10 => IconName::BatteryWarning,
        11..=35 => IconName::BatteryLow,
        36..=80 => IconName::BatteryMedium,
        _ => IconName::BatteryFull,
    }
}

impl Bar {
    /// The parts of the dock on the piece of glass at this place.
    fn piece(&mut self, at: usize, monitor: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::get(cx);
        let ground = div().id("dock").size_full().relative().bg(p.window).text_color(p.text).on_mouse_down(MouseButton::Right, |_, _, cx| {
            let x = edge::pointer();
            cx.defer(move |cx| menu::open_dock(x, cx));
        });
        let (screen, mon_handle) = match monitor {
            None => match win::screen() {
                Some(s) => (s, None),
                None => return ground.into_any_element(),
            },
            Some(name) => match self.secondary.get(name) {
                Some((info, _)) => (win::screen_of(info), Some(info.handle)),
                None => return ground.into_any_element(),
            },
        };
        let (dock, plan) = (edge::dock(), self.plan_for(&screen, mon_handle, cx));
        let Some((start, _, parts)) = plan.pieces.get(at).cloned() else { return ground.into_any_element() };
        let (m, upright) = (dock.measures(), dock.edge.upright());
        let mut last = None;
        let visible_apps = self.apps_for(mon_handle);
        ground.children(parts.into_iter().map(|part| {
            let inside = match part {
                SEARCH => vec![self.search(&dock, &plan, &screen).into_any_element()],
                APPS => self.app_tiles(&visible_apps, &plan, &screen, cx),
                _ => self.end_parts(&dock, &plan, &screen, mon_handle.is_none(), cx),
            };
            let from = plan.starts[part] - start;
            // Parts that stand side by side have a line between them.
            let line = last.replace(from + plan.lengths[part]).filter(|end| from - end < m.gap + 1.).map(|end| px((end + from - 1.) / 2.));
            let (long, half) = (px(plan.lengths[part]), px(24.));
            let row = div().absolute().flex().items_center().map(|d| match upright {
                true => d.flex_col().top(px(from)).left_0().right_0().h(long),
                false => d.left(px(from)).top_0().bottom_0().w(long),
            });
            let line = line.map(|at| {
                div().absolute().bg(p.border).map(|d| match upright {
                    true => d.top(at).left(px((m.thick - 24.) / 2.)).w(half).h(px(1.)),
                    false => d.left(at).top(px((m.thick - 24.) / 2.)).h(half).w(px(1.)),
                })
            });
            div().absolute().top_0().left_0().size_full().children(line).child(row.children(inside)).into_any_element()
        }).collect::<Vec<_>>()).into_any_element()
    }

    fn search(&self, dock: &Dock, plan: &Plan, screen: &win::Screen) -> impl IntoElement + use<> {
        let x = edge::line(screen, dock).0 + plan.starts[SEARCH] + plan.lengths[SEARCH] / 2.;
        let tile = Tile::icon("search", t!("Buscar"), IconName::Search).side(px(dock.measures().slot - 4.));
        let tile = if dock.search() == Search::Field { tile.text(t!("Buscar"), px(plan.lengths[SEARCH] - 4.)) } else { tile };
        let name = match self.hotkey {
            Some("alt-space") => t!("Buscar  (Alt+Espaço)"),
            Some(_) => t!("Buscar  (Ctrl+Alt+Espaço)"),
            None => t!("Buscar"),
        };
        div().m(px(2.)).child(tile.on_click(|_, cx| launcher::toggle(cx))
            .on_hover(move |over, window, cx| if over { hint::show(name.into(), x, window, cx) } else { hint::hide(cx) }))
    }

    fn app_tiles(&mut self, apps: &[DockApp], plan: &Plan, screen: &win::Screen, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = plan.shown.min(apps.len());
        let mut tiles: Vec<_> = apps[..shown].iter().enumerate().map(|(i, app)| self.slot(i, app, self.seat(plan, screen, i), screen.scale, cx).into_any_element()).collect();
        if plan.more > 0 {
            let (bar, x) = (cx.entity(), self.seat(plan, screen, shown).0);
            let name: SharedString = tn!(plan.more, "Mais 1 app", "Mais {} apps", plan.more).into();
            tiles.push(div().m(px(2.)).child(
                Tile::icon("more", name.clone(), IconName::Ellipsis)
                    .side(px(edge::dock().measures().slot - 4.))
                    .on_click(move |_, cx| menu::open_rest(bar.clone(), x, cx))
                    .on_hover(move |over, window, cx| if over { hint::show(name.clone(), x, window, cx) } else { hint::hide(cx) }),
            ).into_any_element());
        }
        tiles
    }

    /// The icons of other programs, keyboard/device status, the status area and the clock.
    fn end_parts(&self, dock: &Dock, plan: &Plan, screen: &win::Screen, primary: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use rf_win::winkey::queue::VolumeKey;
        let p = Palette::get(cx);
        let upright = dock.edge.upright();
        let start = edge::line(screen, dock).0 + plan.starts[END];
        let (status, clock) = (self.status_long(dock), clock_long(dock));
        let status_x = start + plan.lengths[END] - clock - status / 2.;
        let clock_x = start + plan.lengths[END] - clock / 2.;
        let across = px(dock.measures().slot - 4.);
        let glyph = |name: IconName| Icon::new(name).size(icon::LG).text_color(p.text);

        let waiting = notices::waiting(cx);
        let day = dock.date.then(|| if upright { self.clock.day.clone() } else { self.clock.short.clone() });
        let words = v_flex().w_full().map(|d| if upright || !dock.date { d.items_center() } else { d.items_end().pr(space::SM) })
            .child(typography::BODY.apply(div()).whitespace_nowrap().child(self.clock.time.clone()))
            .children(day.map(|day| typography::CAPTION.apply(div()).whitespace_nowrap().text_color(p.text_muted).child(day)));
        let clock_btn = plate("clock", match waiting {
            0 => tf!("{}, sem avisos", self.clock.time),
            n => tn!(n, "{}, 1 aviso", "{}, {n} avisos", self.clock.time),
        }, cx, move |_, cx| notices::toggle(clock_x, cx))
            .relative().flex_shrink_0()
            .map(|d| if upright { d.w(across).h(px(clock)) } else { d.h(across).w(px(clock)) })
            .when(waiting > 0, |d| d.child(div().absolute().top(px(3.)).left(px(3.)).size(px(6.)).rounded_full().bg(p.accent)))
            .child(words);

        if !primary {
            return vec![clock_btn.into_any_element()];
        }

        let (bar, turned, pressed) = (cx.entity(), cx.entity(), cx.entity());
        let wheel = move |e: &gpui::ScrollEvent, _: &mut Window, cx: &mut App| {
            let y = f32::from(e.delta.pixel_delta(px(20.)).y);
            if y != 0. {
                turn_volume(&turned, if y > 0. { VolumeKey::Up } else { VolumeKey::Down }, cx);
            }
        };
        let mute = move |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| turn_volume(&pressed, VolumeKey::Mute, cx);
        let battery = self.status.battery.filter(|b| b.present);
        let charge = battery.and_then(|b| b.percent).filter(|_| dock.percent()).map(|n| typography::CAPTION.apply(div()).whitespace_nowrap().child(format!("{n}%")));
        let signs = div().flex().items_center().justify_center().gap(space::SM).when(upright, |d| d.flex_col())
            .child(glyph(network_icon(self.status.network.as_ref())))
            .child(glyph(volume_icon(self.status.audio.as_ref())))
            .children(battery.map(|b| h_flex().gap(space::XS).child(glyph(battery_icon(&b))).children(charge)));
        let status_btn = plate("status", t!("Ajustes rápidos"), cx, move |_, cx| quick::toggle(bar.clone(), status_x, cx))
            .flex_shrink_0().justify_center().on_scroll(wheel).on_mouse_down(MouseButton::Middle, mute).child(signs)
            .map(|d| if upright { d.w(across).h(px(status)) } else { d.h(across).w(px(status)) });

        let mut parts = self.tray(start, cx);
        let inputs_w = self.inputs_long(dock, cx);
        if inputs_w > 0. {
            let snap = crate::inputs::current(cx);
            let inputs_x = start + plan.lengths[END] - clock - status - inputs_w / 2.;
            let in_use = !snap.microphone.is_empty() || !snap.camera.is_empty();
            let has_usb = !snap.removable.is_empty();
            let content = h_flex().gap(px(4.)).items_center().justify_center()
                .child(typography::CAPTION.apply(div()).whitespace_nowrap().child(snap.active_code.clone()))
                .when(in_use, |d| d.child(div().size(px(6.)).rounded_full().bg(p.accent)))
                .when(has_usb, |d| d.child(Icon::new(IconName::Usb).size(icon::SM).text_color(p.text)));
            let inputs_btn = plate("inputs", t!("Teclado e aparelhos"), cx, move |_, cx| crate::inputs::toggle(inputs_x, cx))
                .flex_shrink_0().justify_center()
                .map(|d| if upright { d.w(across).h(px(inputs_w)) } else { d.h(across).w(px(inputs_w)) })
                .child(content);
            parts.push(inputs_btn.into_any_element());
        }
        parts.extend([status_btn.into_any_element(), clock_btn.into_any_element()]);
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_leaves_as_the_user_chose() {
        let front = |covers, fullscreen| win::Front { covers, fullscreen };
        let (free, under, film) = (front(false, false), front(true, false), front(true, true));
        assert!(!leaves(Show::Dodge, free, false, false) && leaves(Show::Dodge, under, false, false) && !leaves(Show::Dodge, under, false, true));
        assert!(!leaves(Show::Always, under, false, false));
        assert!(leaves(Show::Hide, free, false, false) && !leaves(Show::Hide, free, false, true));
        for show in [Show::Dodge, Show::Always, Show::Hide] {
            assert!(leaves(show, film, false, true), "{show:?} stays over a film");
            assert!(!leaves(show, film, true, false), "{show:?} goes under an open panel");
        }
    }

    #[test]
    fn a_running_app_is_pinned_where_it_is_dropped() {
        let app = |key: &str| DockApp {
            key: key.into(), name: key.into(), pinned: false, launch: None, icon: model::IconSource::Shell(String::new()), windows: vec![1], active: false,
        };
        let apps: Vec<_> = ["a", "b", "c", "d"].map(app).into();
        let order = |from, to| {
            places(&apps, 2, from, to).map(|p| {
                p.iter().map(|p| match p { Placed::Existing(i) => i.to_string(), Placed::New(a) => a.key.clone() }).collect::<Vec<_>>().join(" ")
            })
        };
        assert_eq!(order(0, 1).as_deref(), Some("1 0"));
        assert_eq!(order(3, 0).as_deref(), Some("d 0 1"));
        assert_eq!(order(0, 3).as_deref(), Some("1 0"));
        assert_eq!(order(2, 3), None);
    }

    #[test]
    fn multi_monitor_reconcile_handles_connect_disconnect_and_mixed_dpi() {
        use rf_win::dock::{layout::Rect, monitors::{Change, Display, reconcile}, system::MonitorInfo};
        let d1 = Display {
            name: r"\\.\DISPLAY1".into(),
            info: MonitorInfo { handle: 1, rect: Rect::new(0, 0, 1920, 1080), work: Rect::new(0, 0, 1920, 1040), dpi: 96 },
            primary: true,
        };
        let d2 = Display {
            name: r"\\.\DISPLAY2".into(),
            info: MonitorInfo { handle: 2, rect: Rect::new(1920, 0, 4480, 1440), work: Rect::new(1920, 0, 4480, 1400), dpi: 144 },
            primary: false,
        };
        assert_eq!(reconcile(&[], &[d1.clone(), d2.clone()], true), vec![Change::Open(r"\\.\DISPLAY2".into())]);
        assert!(reconcile(&[], &[d1.clone(), d2.clone()], false).is_empty());
        let cur = vec![(r"\\.\DISPLAY2".into(), d2.info)];
        assert_eq!(reconcile(&cur, &[d1.clone()], true), vec![Change::Close(r"\\.\DISPLAY2".into())]);
        let mut d2_scaled = d2.clone();
        d2_scaled.info.dpi = 120;
        assert_eq!(reconcile(&cur, &[d1, d2_scaled], true), vec![Change::Refresh(r"\\.\DISPLAY2".into())]);
    }
}
