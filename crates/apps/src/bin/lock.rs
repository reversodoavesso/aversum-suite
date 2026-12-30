//! The clock over the wallpaper, as a Windows screen saver. Copied as a `.scr` file.
//!
//! It protects nothing by itself. Windows asks for the password when "on resume, display logon screen" is on, and
//! that part stays Windows' own.
//!
//! Windows calls it with `/s` to show it, `/p <window>` for the small preview and `/c` for its settings.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use gpui::{
    App, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement,
    Pixels, Point, Render, Styled, StyledImage, Window, WindowBounds, WindowKind, WindowOptions, div, img, px,
};
use kit::{
    Icon, IconName, h_flex,
    tokens::{icon, space, typography},
    v_flex,
};
use rf_win::sysstatus::power;
use std::path::PathBuf;

/// Smaller moves are a desk that shakes, not a hand.
const NUDGE: f32 = 12.;

struct Lock {
    clock: apps::Clock,
    battery: power::BatterySnapshot,
    wallpaper: Option<PathBuf>,
    pointer: Option<Point<Pixels>>,
    focus: FocusHandle,
    main: bool,
}

fn wallpaper() -> Option<PathBuf> {
    // The copy Windows itself draws from, whatever the original was called.
    let file = dirs::config_dir()?.join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    file.is_file().then_some(file)
}

impl Lock {
    fn new(main: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.spawn(async move |this, cx| {
            loop {
                let clock = apps::clock();
                let next = clock.next;
                let battery = cx.background_spawn(async { power::read() }).await;
                let shown = this.update(cx, |this, cx| {
                    (this.clock, this.battery) = (clock, battery);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(next).await;
            }
        })
        .detach();
        Self { clock: apps::clock(), battery: power::read(), wallpaper: wallpaper(), pointer: None, focus, main }
    }
}

impl Render for Lock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let white = gpui::white();
        let soft = white.opacity(0.82);
        let battery = self.battery.present.then_some(self.battery.percent).flatten().map(|n| {
            let name = if self.battery.charging { IconName::BatteryCharging } else { IconName::BatteryMedium };
            h_flex().gap(space::SM).text_color(soft)
                .child(Icon::new(name).size(icon::XL).text_color(soft))
                .child(typography::BODY.apply(div()).child(format!("{n}%")))
        });
        div()
            .size_full()
            .relative()
            .bg(gpui::black())
            .track_focus(&self.focus)
            .children(self.wallpaper.clone().map(|file| img(file).absolute().size_full().object_fit(ObjectFit::Cover)))
            // Text has to read on any picture.
            .child(div().absolute().size_full().bg(gpui::black().opacity(0.38)))
            .children(self.main.then(|| {
                v_flex().absolute().size_full().items_center().pt(px(150.)).pb(px(56.))
                    .child(div().text_size(px(128.)).line_height(px(136.)).font_weight(gpui::FontWeight::LIGHT).text_color(white).child(self.clock.time.clone()))
                    .child(div().text_size(px(22.)).line_height(px(32.)).text_color(soft).child(self.clock.long.clone()))
                    .child(div().flex_1())
                    .children(battery)
            }))
            .on_key_down(|_, _, cx| cx.quit())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.quit())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.quit())
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                // The first event only tells where the pointer rests.
                let from = *this.pointer.get_or_insert(e.position);
                let (dx, dy) = (f32::from(e.position.x - from.x), f32::from(e.position.y - from.y));
                if dx.hypot(dy) > NUDGE {
                    cx.quit();
                }
            }))
    }
}

#[derive(Debug, PartialEq)]
enum Ask {
    Show,
    Preview,
    Settings,
}

fn ask(arg: Option<&str>) -> Ask {
    let arg = arg.unwrap_or_default().trim_start_matches(['/', '-']).to_ascii_lowercase();
    match arg.chars().next() {
        Some('s') => Ask::Show,
        Some('p') => Ask::Preview,
        // Windows also starts a screen saver with nothing at all when its settings are wanted.
        _ => Ask::Settings,
    }
}

fn open(cx: &mut App) -> gpui::Result<()> {
    let primary = cx.primary_display().map(|d| d.id());
    for display in cx.displays() {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Fullscreen(display.bounds())),
            display_id: Some(display.id()),
            titlebar: None,
            focus: true,
            show: true,
            kind: WindowKind::PopUp,
            ..Default::default()
        };
        let main = primary.is_none_or(|p| p == display.id());
        cx.open_window_sync(options, move |window, cx| {
            let hwnd = kit::hwnd(window);
            // The clock's own sizes stay. The battery follows the shared text size.
            window.set_rem_size(px(16. * kit::style::current().text_scale()));
            rf_win::window::set_no_transitions(hwnd);
            if main {
                rf_win::window::bring_to_front(hwnd);
            }
            cx.new(|cx| Lock::new(main, window, cx))
        })?;
    }
    Ok(())
}

fn open_settings() -> bool {
    let Some(exe) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join(format!("{} Settings.exe", apps::SUITE)))) else {
        return false;
    };
    exe.is_file() && std::process::Command::new(exe).arg("power").spawn().is_ok()
}

fn main() {
    match ask(std::env::args().nth(1).as_deref()) {
        Ask::Preview => {}
        Ask::Settings => {
            if !open_settings() {
                rf_win::single_instance::notice(apps::SUITE, t!("Esta proteção de tela não tem ajustes. Ela mostra o relógio, a data e a bateria sobre o seu papel de parede."));
            }
        }
        Ask::Show => kit::run_many(|cx| {
            if let Err(e) = open(cx) {
                eprintln!("the screen saver did not open: {e:#}");
                cx.quit();
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_arguments_are_understood() {
        assert_eq!(ask(Some("/s")), Ask::Show);
        assert_eq!(ask(Some("/S")), Ask::Show);
        assert_eq!(ask(Some("/p")), Ask::Preview);
        assert_eq!(ask(Some("/c:1234")), Ask::Settings);
        assert_eq!(ask(None), Ask::Settings);
    }
}
