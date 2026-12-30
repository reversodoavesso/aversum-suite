//! System tools quick menu (`Win+X`): opens Aversum's own utilities first.

use std::path::PathBuf;

use crate::{Kind, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window,
    div,
};
use kit::{
    IconName, ListRow, Palette, ScrollArea,
    tokens::{space, typography},
    v_flex,
};

pub const WIDTH: f32 = 300.;
pub const HEIGHT: f32 = 460.;

fn center_x() -> f32 {
    win::screen().map_or(640., |s| s.left + s.width * 0.5)
}

pub fn toggle_at_center(cx: &mut App) {
    toggle(center_x(), cx);
}

pub fn toggle(x: f32, cx: &mut App) {
    toggle_panel(Kind::Commands, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Commands::new(window, cx)));
}

#[derive(Clone, Copy)]
enum Target {
    Setup,
    Beside(&'static str, &'static str, &'static [&'static str]),
    Files,
}

impl Target {
    fn resolve(self) -> Option<(PathBuf, &'static [&'static str])> {
        match self {
            Target::Setup => {
                let exe = std::env::current_exe().ok()?.with_file_name("setup.exe");
                exe.is_file().then_some((exe, &[]))
            }
            Target::Beside(built, installed, args) => Some((apps::beside(built, installed)?, args)),
            Target::Files => {
                let exe = std::env::current_exe().ok()?.parent()?.join("current").join(format!("{}.exe", apps::SUITE));
                exe.is_file().then_some((exe, &[]))
            }
        }
    }
}

const TOOLS: &[(&str, &str, IconName, Target)] = &[
    ("setup", m!("Agorel Central"), IconName::LayoutGrid, Target::Setup),
    ("capture", m!("Captura"), IconName::Scissors, Target::Beside("capture.exe", "Capture.exe", &[])),
    ("settings", m!("Ajustes"), IconName::SlidersHorizontal, Target::Beside("settings.exe", "Settings.exe", &[])),
    ("settings-apps", m!("Aplicativos"), IconName::Package, Target::Beside("settings.exe", "Settings.exe", &["apps"])),
    ("settings-network", m!("Rede"), IconName::Wifi, Target::Beside("settings.exe", "Settings.exe", &["network"])),
    ("settings-power", m!("Energia e bateria"), IconName::BatteryFull, Target::Beside("settings.exe", "Settings.exe", &["power"])),
    ("settings-display", m!("Tela"), IconName::Monitor, Target::Beside("settings.exe", "Settings.exe", &["display"])),
    ("settings-about", m!("Sobre e armazenamento"), IconName::Info, Target::Beside("settings.exe", "Settings.exe", &["about"])),
    ("tasks", m!("Tarefas"), IconName::Activity, Target::Beside("tasks.exe", "Tasks.exe", &[])),
    ("admin", m!("Administração"), IconName::Wrench, Target::Beside("admin.exe", "Admin.exe", &[])),
    ("system", m!("Sistema"), IconName::Monitor, Target::Beside("admin.exe", "Admin.exe", &["system"])),
    ("devices", m!("Dispositivos"), IconName::Cpu, Target::Beside("admin.exe", "Admin.exe", &["devices"])),
    ("disks", m!("Discos"), IconName::HardDrive, Target::Beside("admin.exe", "Admin.exe", &["disks"])),
    ("firewall", m!("Firewall e rede"), IconName::Lock, Target::Beside("admin.exe", "Admin.exe", &["firewall"])),
    ("events", m!("Eventos"), IconName::ScrollText, Target::Beside("admin.exe", "Admin.exe", &["events"])),
    ("credentials", m!("Credenciais"), IconName::Lock, Target::Beside("admin.exe", "Admin.exe", &["credentials"])),
    ("certificates", m!("Certificados"), IconName::BadgeCheck, Target::Beside("admin.exe", "Admin.exe", &["certificates"])),
    ("users", m!("Usuários locais"), IconName::Users, Target::Beside("admin.exe", "Admin.exe", &["users"])),
    ("registry", m!("Registro"), IconName::FolderTree, Target::Beside("admin.exe", "Admin.exe", &["registry"])),
    ("schedule", m!("Tarefas agendadas"), IconName::CalendarClock, Target::Beside("admin.exe", "Admin.exe", &["schedule"])),
    ("terminal", "Terminal", IconName::Terminal, Target::Beside("terminal.exe", "Terminal.exe", &[])),
    ("files", m!("Arquivos"), IconName::Folder, Target::Files),
];

pub struct Commands {
    focus: FocusHandle,
}

impl Commands {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { focus }
    }
}

impl Render for Commands {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let rows = TOOLS.iter().enumerate().map(|(i, &(id, name, icon, target))| {
            let _ = id;
            ListRow::new(("cmd", i), lang::say(name)).icon(icon).on_click(move |_, _, cx| {
                close_panel(cx);
                cx.background_executor()
                    .spawn(async move {
                        if let Some((exe, args)) = target.resolve() {
                            let _ = std::process::Command::new(exe).args(args).spawn();
                        }
                    })
                    .detach();
            })
        });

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
            .child(typography::LABEL.apply(div()).child(t!("Ferramentas do sistema")))
            .child(div().flex_1().min_h_0().child(ScrollArea::new("commands-scroll", v_flex().gap(space::XXS).children(rows))))
    }
}
