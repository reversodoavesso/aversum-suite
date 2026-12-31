//! The icons other programs keep beside the clock.
//!
//! `rf_win::trayhost` stands before Windows' own notification area, hears what programs send there and hands every message on, so
//! Windows keeps its icons too. Here they are drawn and pressed. Those the user pinned are on the bar, the others behind the arrow.

use crate::{Kind, bar::TheBar, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, Context, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement, Render, RenderImage, SharedString, Styled, Task, Window, div, img, px,
};
use kit::{Icon, IconButton, IconName, ListRow, Palette, ScrollArea, empty_state, section_label, tokens::{icon, space}, v_flex};
use rf_win::{
    tray_wire::{Point, Rect, click::HostEvent, rect::RectPacking},
    trayhost::{
        ClickRequest, IconBitmap, IconId, OwnerRef, StableKey, TrayHost, TrayHostConfig, TrayIcon, TrayView,
        own_icons::{OwnButtons, Owner, duplicate_of},
        testkit::{FakeHost, IconSpec},
    },
};
use std::{collections::HashMap, sync::Arc, time::{Duration, Instant}};

/// One icon on the bar, or the arrow.
pub const SLOT: f32 = 30.;
/// More than these stay behind the arrow, pinned or not.
const ON_BAR: usize = 6;
const WIDTH: f32 = 320.;
const LOOK: Duration = Duration::from_millis(250);
/// Two presses within this are a double click, as Windows has it unless the user changed it.
const DOUBLE: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub struct Item {
    id: IconId,
    owner: OwnerRef,
    /// What stays the same when the program starts again.
    pub key: String,
    pub name: SharedString,
    about: SharedString,
    picture: Option<Arc<RenderImage>>,
}

enum Host {
    Windows(TrayHost),
    /// Of a dock that is a test.
    Made(FakeHost),
}

impl Host {
    fn view(&self) -> TrayView {
        match self {
            Host::Windows(h) => h.view(),
            Host::Made(h) => h.view.clone(),
        }
    }
}

struct Tray {
    host: Host,
    items: Vec<Item>,
    /// By their pixels, so that a picture is made once.
    pictures: HashMap<IconId, (Arc<IconBitmap>, Option<Arc<RenderImage>>)>,
    pressed: Option<(IconId, Instant)>,
    _follow: Task<()>,
}

impl Global for Tray {}

/// Whether the user wants it, which can change while it starts.
#[derive(Default)]
struct Wanted(bool);

impl Global for Wanted {}

fn key_of(icon: &TrayIcon) -> String {
    match icon.stable_key() {
        StableKey::Guid(g) => g.to_string(),
        StableKey::ExeUid { exe, uid } => format!("{exe}|{uid}"),
    }
}

/// The name of an icon and what else its tip says. Programs put lines, tabs and nothing at all there.
fn words(tip: &str, exe: &str) -> (String, String) {
    let stem = exe.rsplit_once('.').map_or(exe, |(name, _)| name);
    let mut lines = tip.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty());
    match lines.next() {
        Some(first) => {
            let rest = lines.collect::<Vec<_>>().join(", ");
            let about = if rest.is_empty() && !first.to_lowercase().contains(&stem.to_lowercase()) { stem.to_string() } else { rest };
            (first, about)
        }
        None if stem.is_empty() => (t!("Sem nome").into(), String::new()),
        None => (stem.into(), String::new()),
    }
}

/// Those to show, by name: programs add theirs in another order at every start. The dock has its own for sound, network and battery.
fn listed(icons: &[TrayIcon], buttons: OwnButtons, mut picture: impl FnMut(&TrayIcon) -> Option<Arc<RenderImage>>) -> Vec<Item> {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let mut out: Vec<Item> = icons.iter()
        .filter(|i| {
            let guid = match &i.key {
                rf_win::tray_wire::IconKey::Guid(g) => Some(g),
                _ => None,
            };
            let owner = if i.owner_exe.is_empty() { Owner::Unknown } else { Owner::Name(&i.owner_exe) };
            !i.hidden() && duplicate_of(owner, guid, &windows, buttons).is_none()
        })
        .map(|i| {
            let (name, about) = words(&i.tip, &i.owner_exe);
            Item { id: i.id, owner: (i.hwnd_handle(), i.owner_pid), key: key_of(i), name: name.into(), about: about.into(), picture: picture(i) }
        })
        .collect();
    out.sort_by_key(|i| (i.name.to_lowercase(), i.key.clone()));
    out
}

fn image(b: &IconBitmap) -> Option<Arc<RenderImage>> {
    crate::bar::to_image(rf_win::thumbs::Bgra { width: b.width, height: b.height, data: b.bgra.clone() })
}

/// Start or stop, as the user has it. Starting asks programs for their icons again and can wait for Windows.
pub fn set(on: bool, cx: &mut App) {
    if cx.default_global::<Wanted>().0 == on {
        return;
    }
    cx.global_mut::<Wanted>().0 = on;
    if !on {
        return stop(cx);
    }
    if crate::apart() {
        return follow(Host::Made(made()), cx);
    }
    cx.spawn(async move |cx| {
        rf_win::dock::badges::set_enabled(true);
        let cfg = TrayHostConfig {
            rect_packing: Some(RectPacking::OriginSize),
            standalone: crate::shell::is_shell(),
            ..Default::default()
        };
        let started = cx.background_spawn(async move { TrayHost::start(cfg) }).await;
        cx.update(|cx| match started {
            Ok(host) if cx.global::<Wanted>().0 && !cx.has_global::<Tray>() => follow(Host::Windows(host), cx),
            // Turned off meanwhile. Ending it waits, too.
            Ok(host) => {
                rf_win::dock::badges::set_enabled(false);
                cx.background_spawn(async move { drop(host) }).detach();
            }
            Err(e) => {
                rf_win::dock::badges::set_enabled(false);
                cx.global_mut::<Wanted>().0 = false;
                eprintln!("no tray icons: {e}");
            }
        });
    })
    .detach();
}

fn stop(cx: &mut App) {
    rf_win::dock::badges::set_enabled(false);
    if cx.has_global::<Tray>() {
        let tray = cx.remove_global::<Tray>();
        if let Host::Windows(host) = tray.host {
            cx.background_spawn(async move { drop(host) }).detach();
        }
        redraw(cx);
    }
}

/// Give Windows its icons back before the process ends.
pub fn end(cx: &mut App) {
    if cx.has_global::<Tray>() {
        drop(cx.remove_global::<Tray>());
    }
}

fn redraw(cx: &mut App) {
    if let Some(bar) = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade()) {
        bar.update(cx, |_, cx| cx.notify());
    }
}

fn follow(host: Host, cx: &mut App) {
    let view = host.view();
    let _follow = cx.spawn(async move |cx| {
        let mut last = None;
        loop {
            // Only a number is read, unless an icon changed.
            if last != Some(view.generation()) {
                let now = view.snapshot();
                last = Some(now.generation);
                cx.update(|cx| {
                    let battery = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade()).is_some_and(|b| b.read(cx).status.battery.is_some_and(|b| b.present));
                    if !cx.has_global::<Tray>() {
                        return;
                    }
                    let tray = cx.global_mut::<Tray>();
                    tray.pictures.retain(|id, _| now.icons.iter().any(|i| i.id == *id));
                    let pictures = &mut tray.pictures;
                    let items = listed(&now.icons, OwnButtons { volume: true, network: true, power: battery }, |i| {
                        let pixels = i.image.as_ref()?;
                        let kept = pictures.get(&i.id).filter(|(p, _)| Arc::ptr_eq(p, pixels));
                        if let Some((_, picture)) = kept {
                            return picture.clone();
                        }
                        let picture = image(pixels);
                        pictures.insert(i.id, (pixels.clone(), picture.clone()));
                        picture
                    });
                    tray.items = items;
                    redraw(cx);
                });
            }
            cx.background_executor().timer(LOOK).await;
        }
    });
    cx.set_global(Tray { host, items: Vec::new(), pictures: HashMap::new(), pressed: None, _follow });
}

/// Icons for a dock that is a test: the real ones would need Windows' own place.
fn made() -> FakeHost {
    let host = FakeHost::new(false);
    let square = |c: [u8; 4]| Some((16, 16, c.repeat(256)));
    for (n, exe, tip, colour) in [
        (1, "music.exe", t!("Música\nTocando agora"), [120, 200, 90, 255]),
        (2, "sync.exe", t!("Arquivos em dia"), [220, 160, 60, 255]),
        (3, "chat.exe", "", [90, 90, 230, 255]),
    ] {
        host.add(&IconSpec { picture: square(colour), ..IconSpec::new(0x100 + n, n, 70 + n, exe, tip) });
    }
    host
}

/// What the icon's program is told. On the interface thread: only the one that got the press may hand the foreground on.
fn send(item: &Item, event: HostEvent, cx: &mut App) {
    let Some((x, y)) = win::cursor() else { return };
    if !cx.has_global::<Tray>() {
        return;
    }
    let at = Point { x, y };
    let tray = cx.global_mut::<Tray>();
    let again = tray.pressed.is_some_and(|(id, when)| id == item.id && when.elapsed() < DOUBLE);
    let event = if event == HostEvent::LeftClick && again { HostEvent::DoubleClick } else { event };
    tray.pressed = (event == HostEvent::LeftClick).then(|| (item.id, Instant::now()));
    let sent = tray.host.view().click_expecting(&ClickRequest { id: item.id, event, cursor: at, icon_top_left: at, opts: Default::default() }, item.owner);
    if crate::apart() {
        eprintln!("tray: {event:?} for {}: {sent:?}", item.key);
    }
}

pub fn press(item: &Item, cx: &mut App) {
    send(item, HostEvent::LeftClick, cx);
}

pub fn menu(item: &Item, cx: &mut App) {
    send(item, HostEvent::RightClick, cx);
}

pub fn middle(item: &Item, cx: &mut App) {
    send(item, HostEvent::MiddleClick, cx);
}

/// The icons on the bar, and whether there are any at all.
pub fn on_bar(shown: &[String], cx: &App) -> (Vec<Item>, bool) {
    let Some(tray) = cx.try_global::<Tray>() else { return (Vec::new(), false) };
    (tray.items.iter().filter(|i| shown.contains(&i.key)).take(ON_BAR).cloned().collect(), !tray.items.is_empty())
}

/// The room they take, with the arrow.
pub fn width(shown: &[String], cx: &App) -> f32 {
    let (pinned, any) = on_bar(shown, cx);
    if any { (pinned.len() + 1) as f32 * SLOT } else { 0. }
}

/// Where the arrow is on the screen, for programs that place a window beside their icon.
pub fn tell_place(at: win::Edges, cx: &App) {
    if let Some(tray) = cx.try_global::<Tray>() {
        tray.host.view().set_fallback_rect(Some(Rect { left: at[0], top: at[1], right: at[2], bottom: at[3] }));
    }
}

pub fn picture(item: &Item, side: f32) -> gpui::AnyElement {
    match &item.picture {
        Some(p) => img(p.clone()).size(px(side)).into_any_element(),
        None => Icon::new(IconName::AppWindow).size(icon::MD).into_any_element(),
    }
}

pub struct TrayPanel {
    focus: FocusHandle,
}

pub fn toggle(x: f32, cx: &mut App) {
    let rows = cx.try_global::<Tray>().map_or(1, |t| t.items.len()).clamp(3, 9);
    toggle_panel(Kind::Tray, x, WIDTH, 44. + rows as f32 * 52., cx, |window, cx| {
        cx.new(|cx| {
            close_when_left(window, cx);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            cx.observe_global::<Tray>(|_: &mut TrayPanel, cx| cx.notify()).detach();
            TrayPanel { focus }
        })
    });
}

impl Render for TrayPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let bar = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade());
        let shown = bar.as_ref().map(|b| b.read(cx).settings.tray_shown.clone()).unwrap_or_default();
        let items = cx.try_global::<Tray>().map(|t| t.items.clone()).unwrap_or_default();
        let rows: Vec<_> = items.iter().enumerate().map(|(i, item)| {
            let on = shown.contains(&item.key);
            let (left, right, key, bar) = (item.clone(), item.clone(), item.key.clone(), bar.clone());
            let (label, glyph) = if on { (t!("Tirar do dock"), IconName::PinOff) } else { (t!("Mostrar no dock"), IconName::Pin) };
            let row = ListRow::new(("tray", i), item.name.clone())
                .leading(picture(item, 20.))
                .trailing(IconButton::new(("tray-pin", i), glyph, label).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let (Some(bar), key) = (bar.clone(), key.clone()) else { return };
                    bar.update(cx, |bar, cx| bar.choose(move |s| {
                        s.tray_shown.retain(|k| *k != key);
                        if !on {
                            s.tray_shown.push(key.clone());
                        }
                    }, cx));
                }))
                .on_click(move |_, _, cx| press(&left, cx))
                .on_menu(move |_, cx| menu(&right, cx));
            if item.about.is_empty() { row } else { row.subtitle(item.about.clone()) }
        }).collect();
        let body = if rows.is_empty() {
            empty_state(IconName::ChevronsUp, t!("Nenhum ícone"), t!("Os programas que ficam abertos em segundo plano aparecem aqui"), cx).into_any_element()
        } else {
            ScrollArea::new("tray-list", v_flex().gap(space::XXS).children(rows)).into_any_element()
        };
        v_flex()
            .size_full()
            .p(space::XS)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(section_label(t!("Em segundo plano"), cx))
            .child(div().flex_1().min_h_0().w_full().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_named_by_its_tip_or_its_program() {
        let named = |tip, exe| words(tip, exe);
        assert_eq!(named("Música\r\nTocando  agora", "music.exe"), ("Música".into(), "Tocando agora".into()));
        assert_eq!(named("Steam", "steam.exe"), ("Steam".into(), String::new()));
        assert_eq!(named("Em dia", "sync.exe"), ("Em dia".into(), "sync".into()));
        assert_eq!(named(" \n", "chat.exe"), ("chat".into(), String::new()));
        assert_eq!(named("", ""), ("Sem nome".into(), String::new()));
    }

    #[test]
    fn hidden_icons_and_those_the_dock_has_are_left_out() {
        use rf_win::trayhost::own_icons::{SystemIcon, system_guid};
        let host = made();
        let volume = IconSpec { guid: Some(system_guid(SystemIcon::Volume)), ..IconSpec::new(0x200, 9, 90, "explorer.exe", "Alto-falantes") };
        host.add(&volume);
        let chat = IconSpec::new(0x103, 3, 73, "chat.exe", "");
        host.set_hidden(chat.as_ref(), true);
        let buttons = OwnButtons { volume: true, network: true, power: false };
        let keys = |b| listed(&host.view.snapshot().icons, b, |_| None).into_iter().map(|i| i.key).collect::<Vec<_>>();
        assert_eq!(keys(buttons), ["sync.exe|2", "music.exe|1"]);
        assert_eq!(keys(OwnButtons::default()).len(), 3);
    }
}
