//! The settings of the PC: what is changed often, in one place. Under each page are the ways to what stays with Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod access;
mod agents;
mod devices;
mod dock;
mod language;
mod look;
mod network;
mod notices;
mod power;
mod printers;
mod programs;
mod screen;
mod sound;
mod this_pc;

use apps::{pages::{PAGES, Page}, wifi_list::WifiList};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, InteractiveElement};
use kit::{Link, Spinner, Split, empty_state, setting_group, tokens::typography};
use rf_win::{
    appvolume::MixerDevice,
    control::{
        cleanup::CleanupScan,
        display::Monitor,
        input::Input,
        network::{Adapter, Proxy},
        notices::Sender,
        picture::Picture,
        power::{PowerPlan, Times},
        printers::Printer,
        this_pc::ThisPc,
    },
    drives::Drive,
    settingscat,
    sysstatus::{
        audio::AudioSnapshot,
        brightness::{BrightnessSnapshot, Screens},
        network::NetworkSnapshot,
        power::BatterySnapshot,
        toggles::PowerMode,
    },
};
use std::{any::Any, ffi::OsString, path::Path};
use suite::prelude::*;

acts! {
    Page(usize),
    Side(f32),
    OpenInWindows { page: String },
    OpenFound(usize),
    // The screen
    TryMode { device: String, width: u32, height: u32, hertz: u32 },
    KeepMode(bool),
    Scale { device: String, percent: u32 },
    Brightness(f32),
    // Sound
    Output { id: String },
    Volume(f32),
    Mute(bool),
    Input { id: String },
    InputVolume(f32),
    InputMute(bool),
    CommOutput { id: String },
    CommInput { id: String },
    OpenSoundScheme,
    AppVolume { device: String, app: String, volume: f32 },
    // Devices
    Bluetooth(bool),
    DeviceSound { address: String, on: bool },
    AutoPlayEnabled(bool),
    AutoPlayRemovable(usize),
    PointerSpeed(u32),
    Acceleration(bool),
    LeftHanded(bool),
    WheelLines(u32),
    RepeatDelay(u32),
    RepeatSpeed(u32),
    // Language & Time
    SetTimeZone(String),
    SyncTime,
    // The look
    Dark(bool),
    Text(usize),
    ChoosePicture,
    Picture { file: String },
    Fill(usize),
    // The dock
    DockStyle { dock: apps::dock::Dock },
    DockDoes(dock::Does),
    DockShell(bool),
    // Power
    PowerMode(usize),
    PowerPlan(String),
    PowerButton { lid: bool, battery: bool, action: u32 },
    Hibernation(bool),
    ScreenOff { battery: bool, seconds: u32 },
    SleepAfter { battery: bool, seconds: u32 },
    LockAfter(u32),
    // Network
    ProxyEnabled(bool),
    ProxyBypass(bool),
    ProxySave,
    FlushDns,
    ToggleAdapter { name: String, enable: bool },
    ForgetWifi { profile: String },
    // Screen extras
    OpenColorCpl,
    // Notices
    Quiet(bool),
    AppNotices { id: String, on: bool },
    // Accessibility
    Animations(bool),
    Tool(usize),
    // Programs
    ProgramsView(usize),
    ChooseProgram(usize),
    Programs,
    Uninstall { id: String },
    LookForUpdates,
    UpdateProgram { id: String },
    FindProgram { name: String },
    InstallProgram { id: String },
    RefreshFeatures,
    ToggleFeature { name: String, enable: bool },
    // Printers
    DefaultPrinter { printer: String },
    HoldPrint { printer: String, job: u32, on: bool },
    CancelPrint { printer: String, job: u32 },
    // This PC
    CopyAbout,
    ScanCleanup,
    CleanTemp,
    EmptyRecycle,
    // Agents
    AgentApp { id: String, on: bool },
    AgentContents { id: String, on: bool },
    CopyAgent,
}

/// Results of the catalogue of Windows shown at once.
const FOUND: usize = 40;

pub struct Settings {
    search: Entity<InputState>,
    page: usize,
    side: f32,
    /// What keeps the page on screen up to date. It ends when another page opens.
    live: Vec<Box<dyn Any>>,
    /// Everything Windows can set, for the search.
    catalogue: Vec<settingscat::Entry>,

    monitors: Feed<Vec<Monitor>>,
    color_profiles: Vec<String>,
    trial: Option<screen::Trial>,
    light: Option<(Screens, Option<BrightnessSnapshot>)>,
    output: Option<AudioSnapshot>,
    microphone: Option<AudioSnapshot>,
    comm_output: Option<String>,
    comm_input: Option<String>,
    mixer: Vec<MixerDevice>,
    net: Option<NetworkSnapshot>,
    adapters: Vec<Adapter>,
    saved_wifi: Vec<String>,
    proxy: Proxy,
    proxy_field: Entity<InputState>,
    wifi: Option<Entity<WifiList>>,
    bluetooth: Option<Entity<apps::bluetooth_list::BluetoothList>>,
    autoplay: Option<rf_win::autoplay::AutoPlayState>,
    gamepads: Vec<rf_win::control::gamepad::GamepadState>,
    /// What Windows has, and what the window shows until that is written.
    input: Option<(Input, Input)>,
    writing: bool,
    dark: bool,
    picture: Option<Picture>,
    looks: Entity<kit::LookPanel>,
    dock: dock::Chosen,
    battery: BatterySnapshot,
    mode: Option<PowerMode>,
    plans: Vec<PowerPlan>,
    power_btn: Times,
    lid_btn: Times,
    hibernation: Option<bool>,
    screen_off: Times,
    sleep: Times,
    lock_after: Option<u32>,
    quiet: Option<bool>,
    senders: Feed<Vec<Sender>>,
    pc: Feed<ThisPc>,
    drives: Feed<Vec<Drive>>,
    cleanup: Option<CleanupScan>,
    cleaning: bool,
    zone_id: String,
    zones: Vec<rf_win::control::time::TimeZone>,
    syncing_time: bool,
    layouts: Vec<String>,
    programs: programs::Programs,
    printers: Feed<Vec<Printer>>,
    agents: agents::Agents,
    _search: gpui::Subscription,
}

impl EventEmitter<Note> for Settings {}

impl Settings {
    /// Hear from Windows while the page is open.
    fn follow<T: Clone + Send + 'static, S: 'static>(
        &mut self, cx: &mut Context<Self>, subscribe: impl FnOnce(Box<dyn Fn(&T) + Send + Sync>) -> S, take: fn(&mut Self, T),
    ) {
        let (tx, mut rx) = mpsc::unbounded();
        self.live.push(Box::new(subscribe(Box::new(move |now: &T| {
            let _ = tx.unbounded_send(now.clone());
        }))));
        cx.spawn(async move |this, cx| {
            while let Some(now) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    take(this, now);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Ask Windows for a change, then read again what is so: a refused change never stays on screen.
    fn change(&mut self, cx: &mut Context<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static, then: fn(&mut Self, &mut Context<Self>)) {
        job(cx, work, move |this, done, cx| {
            if let Err(e) = done {
                eprintln!("not changed: {e}");
                cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
            }
            then(this, cx);
        });
    }

    fn enter(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page.min(PAGES.len() - 1);
        self.live.clear();
        self.light = None;
        self.wifi = None;
        self.bluetooth = None;
        match PAGES[self.page].id {
            "display" => self.enter_screen(cx),
            "sound" => self.enter_sound(cx),
            "network" => self.enter_network(window, cx),
            "devices" => self.enter_devices(window, cx),
            "printers" => self.enter_printers(cx),
            "apps" => self.enter_programs(cx),
            "look" => self.enter_look(cx),
            "dock" => self.enter_dock(cx),
            "power" => self.enter_power(cx),
            "language" => self.enter_language(cx),
            "notices" => self.enter_notices(cx),
            "access" => self.read_input(cx),
            "agents" => self.enter_agents(cx),
            _ => self.enter_this_pc(cx),
        }
        cx.notify();
    }

    fn found(&self, wanted: &str) -> Vec<usize> {
        let words: Vec<&str> = wanted.split_whitespace().collect();
        let mut found: Vec<(bool, usize)> = self.catalogue.iter().enumerate().filter_map(|(i, e)| {
            let name = apps::fold(&e.name);
            let all = format!("{name} {} {}", apps::fold(&e.keywords), apps::fold(&e.place));
            words.iter().all(|w| all.contains(w)).then(|| (!words.iter().all(|w| name.contains(w)), i))
        }).collect();
        // Those with the words in their name first.
        found.sort_by_key(|f| f.0);
        found.into_iter().take(FOUND).map(|f| f.1).collect()
    }
}

impl Part for Settings {
    type Act = Act;
    const INFO: Info = Info::app("settings", m!("Ajustes"), IconName::SlidersHorizontal, Group::System, 940., 680.)
        .step("3.3 3.3a 3.3b 3.3c 3.3d 3.3e 3.3f 3.3g 3.3h 3.3i 3.4 3.5 3.7 3.8", "rf-win: control, sysstatus, settingscat; kit::style")
        .moves(&["page", "side", "open-found", "choose-picture", "programs-view", "choose-program", "dock-does", "dock-shell"])
        .commands(&[
            Command::read("open-in-windows", "Opens a page of Windows' own settings").with(r#"{"page":"ms-settings:display"}"#),
            Command::change("try-mode", "Shows a resolution and refresh rate on a monitor for 15 seconds, unless they are kept")
                .with(r#"{"device":"\\\\.\\DISPLAY1","width":1920,"height":1080,"hertz":60}"#),
            Command::change("keep-mode", "Keeps the resolution being tried, or puts the last one back").with("true"),
            Command::change("scale", "Sets the scale of a monitor, in percent").with(r#"{"device":"\\\\.\\DISPLAY1","percent":100}"#),
            Command::change("brightness", "Sets the brightness of the screen, 0 to 1").with("0.5"),
            Command::change("output", "Chooses where sound plays").with(r#"{"id":"device"}"#),
            Command::change("volume", "Sets the volume, 0 to 1").with("0.5"),
            Command::change("mute", "Silences the sound or brings it back").with("true"),
            Command::change("input", "Chooses the microphone").with(r#"{"id":"device"}"#),
            Command::change("input-volume", "Sets the volume of the microphone, 0 to 1").with("0.5"),
            Command::reaches("input-mute", "Silences the microphone or brings it back", m!("O microfone será ligado ou silenciado.")).with("true").each_time(),
            Command::change("app-volume", "Sets the volume of an app on a device, 0 to 1").with(r#"{"device":"device","app":"player","volume":0.5}"#),
            Command::reaches("bluetooth", "Turns Bluetooth on or off", m!("O Bluetooth será ligado ou desligado. Mouse e teclado sem fio podem parar.")).with("true"),
            Command::reaches("device-sound", "Connects or lets go of the sound of a paired device", m!("O som de um aparelho pareado será conectado ou desconectado.")).with(r#"{"address":"001122334455","on":true}"#),
            Command::change("pointer-speed", "Sets the speed of the pointer, 1 to 20").with("10"),
            Command::change("acceleration", "Turns the acceleration of the pointer on or off").with("true"),
            Command::change("left-handed", "Swaps the buttons of the mouse").with("false"),
            Command::change("wheel-lines", "Sets how many lines the wheel scrolls").with("3"),
            Command::change("repeat-delay", "Sets how long a key is held before it repeats, 0 to 3").with("1"),
            Command::change("repeat-speed", "Sets how fast a held key repeats, 0 to 31").with("31"),
            Command::change("dark", "Turns dark mode on or off for all of Windows").with("true"),
            Command::change("text", "Chooses one of the suite's text sizes").with("1"),
            Command::change("picture", "Sets the wallpaper").with(r#"{"file":"C:\\picture.jpg"}"#),
            Command::change("fill", "Chooses how the wallpaper fills the screen").with("0"),
            Command::change("power-mode", "Chooses to save energy, balance, or perform").with("1"),
            Command::change("screen-off", "Sets after how many seconds the screen goes off; 0 is never").with(r#"{"battery":false,"seconds":600}"#),
            Command::change("sleep-after", "Sets after how many seconds the PC sleeps; 0 is never").with(r#"{"battery":false,"seconds":1800}"#),
            Command::change("quiet", "Turns do not disturb on or off").with("true"),
            Command::reaches("app-notices", "Allows or stops the notices of an app", m!("Os avisos de um aplicativo serão permitidos ou bloqueados.")).with(r#"{"id":"app","on":true}"#),
            Command::change("animations", "Turns the animations of Windows on or off").with("true"),
            Command::read("tool", "Opens an accessibility tool of Windows: magnifier, narrator, on-screen keyboard").with("0"),
            Command::read("programs", "Lists the installed programs"),
            Command::destructive("uninstall", "Uninstalls a program", m!("O aplicativo será desinstalado, e pode levar os dados dele junto.")).with(r#"{"id":"user/Program"}"#),
            Command::read("look-for-updates", "Looks for new versions of the installed programs"),
            Command::reaches("update-program", "Updates a program with winget", m!("O programa será atualizado para a versão mais nova.")).with(r#"{"id":"Mozilla.Firefox"}"#).each_time(),
            Command::read("find-program", "Finds programs that can be installed").with(r#"{"name":"firefox"}"#),
            Command::reaches("install-program", "Installs a program with winget", m!("O programa será baixado e instalado.")).with(r#"{"id":"Mozilla.Firefox"}"#).each_time(),
            Command::change("default-printer", "Makes a printer the default one").with(r#"{"printer":"Sala"}"#),
            Command::change("hold-print", "Pauses a document in the queue, or lets it go on").with(r#"{"printer":"Sala","job":12,"on":true}"#),
            Command::destructive("cancel-print", "Cancels a document in the queue", m!("O documento sairá da fila e terá de ser impresso de novo.")).with(r#"{"printer":"Sala","job":12}"#),
            Command::read("copy-about", "Copies what this PC is"),
        ])
        .own(&[
            "agent-app",
            "agent-contents",
            "copy-agent",
            "dock-style",
            "lock-after",
            "power-plan",
            "power-button",
            "hibernation",
            "proxy-enabled",
            "proxy-bypass",
            "proxy-save",
            "flush-dns",
            "toggle-adapter",
            "forget-wifi",
            "scan-cleanup",
            "clean-temp",
            "empty-recycle",
            "open-color-cpl",
            "auto-play-enabled",
            "auto-play-removable",
            "set-time-zone",
            "sync-time",
            "refresh-features",
            "toggle-feature",
            "comm-output",
            "comm-input",
            "open-sound-scheme",
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = text_field(t!("Buscar"), window, cx);
        let _search = cx.observe(&search, |_, _, cx| cx.notify());
        let proxy_field = text_field("127.0.0.1:8080", window, cx);
        job(cx, || settingscat::load(&apps::data_dir()), |this: &mut Self, all, _| this.catalogue = all);
        let programs = programs::Programs::new(window, cx);
        let looks = gpui::AppContext::new(cx, |cx| kit::LookPanel::new(window, cx));
        // Also in a theme that is dark in both, where nothing else is drawn again.
        cx.observe_window_appearance(window, |this, window, cx| {
            this.dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
            cx.notify();
        })
        .detach();
        cx.on_release(|this, _| {
            // Nobody is left to answer whether the mode can be seen.
            if let Some(trial) = this.trial.take() {
                rf_win::control::display::put_back(&trial.device);
            }
        })
        .detach();
        Self {
            search, page: 0, side: 240., live: Vec::new(), catalogue: Vec::new(), monitors: Feed::Loading, color_profiles: Vec::new(), trial: None,
            light: None, output: None, microphone: None, comm_output: None, comm_input: None, mixer: Vec::new(), net: None, adapters: Vec::new(), saved_wifi: Vec::new(), proxy: Proxy::default(), proxy_field, wifi: None, bluetooth: None, autoplay: None, gamepads: Vec::new(), input: None, writing: false,
            dark: rf_win::sysstatus::toggles::is_dark(), picture: None, looks, dock: dock::Chosen::default(), battery: BatterySnapshot::default(), mode: None, plans: Vec::new(), power_btn: Times::default(), lid_btn: Times::default(), hibernation: None, screen_off: Times::default(),
            sleep: Times::default(), lock_after: None, quiet: None, senders: Feed::Loading, pc: Feed::Loading, drives: Feed::Loading, cleanup: None, cleaning: false, zone_id: String::new(), zones: Vec::new(), syncing_time: false, layouts: Vec::new(), programs, printers: Feed::Loading, agents: agents::Agents::default(), _search,
        }
    }

    /// The page to open can be named: `settings.exe sound`.
    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        let page = args.first().and_then(|a| PAGES.iter().position(|p| a.eq_ignore_ascii_case(p.id)));
        self.enter(page.unwrap_or(0), window, cx);
    }

    fn share(args: &[OsString]) -> Option<String> {
        Some(args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// Without a page, the one that is open stays.
    fn again(&mut self, told: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = PAGES.iter().position(|p| told.eq_ignore_ascii_case(p.id)) {
            self.send(Act::Page(page), window, cx);
        }
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        Some(self.search.clone())
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter(self.page, window, cx);
    }

    fn target(&mut self, act: &Act, cx: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            // It says whether the sound is off, and the question whether it listens.
            Act::InputMute(muted) => Ok(vec![t!("Microfone").into(), on_off(!muted).into()]),
            Act::Uninstall { id } => self.listed(cx)?.iter().find(|p| p.id == *id).map(|p| vec![p.name.clone()]).ok_or_else(|| Refusal::Unknown(id.clone())),
            // One that never showed a notice is not in the list.
            Act::AppNotices { id, on } => {
                let name = self.senders.get().and_then(|all| all.iter().find(|s| s.id == *id)).map_or(id, |s| &s.name);
                Ok(vec![name.clone(), on_off(*on).into()])
            }
            Act::CancelPrint { printer, job } => {
                let found = self.printers.get().and_then(|all| all.iter().find(|p| p.name == *printer)).and_then(|p| p.jobs.iter().find(|j| j.id == *job));
                if let Some(j) = found {
                    return Ok(vec![j.document.clone(), printer.clone()]);
                }
                // The queue moves: the next try sees it as it is.
                let known = self.printers.get().is_some();
                self.read_printers(cx);
                if known { Err(Refusal::Unknown(format!("document {job} in {printer}. The queue is being read again"))) } else { failed(t!("Ainda está sendo lido. Peça de novo em um instante.")) }
            }
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Page(page) => {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                self.enter(page, window, cx);
            }
            Act::Side(width) => self.side = width,
            Act::OpenInWindows { page } => {
                if !page.starts_with("ms-settings:") {
                    return Err(Refusal::Unknown(page));
                }
                launch(cx, move || rf_win::shell::open(Path::new(&page)));
            }
            Act::OpenFound(i) => {
                if let Some(entry) = self.catalogue.get(i).cloned() {
                    launch(cx, move || settingscat::open(&entry.launch));
                }
            }
            Act::TryMode { .. } | Act::KeepMode(_) | Act::Scale { .. } | Act::Brightness(_) | Act::OpenColorCpl => return self.screen_act(act, cx),
            Act::ProxyEnabled(_) | Act::ProxyBypass(_) | Act::ProxySave | Act::FlushDns | Act::ToggleAdapter { .. } | Act::ForgetWifi { .. } => self.network_act(act, cx),
            Act::Output { .. } | Act::Volume(_) | Act::Mute(_) | Act::Input { .. } | Act::InputVolume(_) | Act::InputMute(_) | Act::CommOutput { .. } | Act::CommInput { .. } | Act::OpenSoundScheme | Act::AppVolume { .. } => self.sound_act(act, cx),
            Act::Bluetooth(_) | Act::DeviceSound { .. } => self.bluetooth_act(act, cx),
            Act::AutoPlayEnabled(_) | Act::AutoPlayRemovable(_) => self.autoplay_act(act, cx),
            Act::SetTimeZone(_) | Act::SyncTime => self.language_act(act, cx),
            Act::PointerSpeed(v) => self.set_input(cx, |i| i.pointer_speed = v.clamp(1, 20)),
            Act::Acceleration(on) => self.set_input(cx, |i| i.acceleration = on),
            Act::LeftHanded(on) => self.set_input(cx, |i| i.left_handed = on),
            Act::WheelLines(v) => self.set_input(cx, |i| i.wheel_lines = v.clamp(1, 100)),
            Act::RepeatDelay(v) => self.set_input(cx, |i| i.repeat_delay = v.min(3)),
            Act::RepeatSpeed(v) => self.set_input(cx, |i| i.repeat_speed = v.min(31)),
            Act::Animations(on) => self.set_input(cx, |i| i.animations = on),
            Act::Dark(_) | Act::Text(_) | Act::ChoosePicture | Act::Picture { .. } | Act::Fill(_) => self.look_act(act, cx),
            Act::DockStyle { dock } => self.wear_dock(dock, cx),
            Act::DockDoes(does) => self.tell_dock(does, cx),
            Act::DockShell(on) => self.set_dock_shell(on, cx),
            Act::PowerMode(_) | Act::PowerPlan(_) | Act::PowerButton { .. } | Act::Hibernation(_) | Act::ScreenOff { .. } | Act::SleepAfter { .. } | Act::LockAfter(_) => self.power_act(act, cx),
            Act::Quiet(_) | Act::AppNotices { .. } => self.notices_act(act, cx),
            Act::ProgramsView(_) | Act::ChooseProgram(_) | Act::Programs | Act::Uninstall { .. } | Act::LookForUpdates | Act::UpdateProgram { .. } | Act::FindProgram { .. } | Act::InstallProgram { .. } | Act::RefreshFeatures | Act::ToggleFeature { .. } => return self.programs_act(act, cx),
            Act::DefaultPrinter { .. } | Act::HoldPrint { .. } | Act::CancelPrint { .. } => self.printers_act(act, cx),
            Act::Tool(i) => return access::open_tool(i, cx),
            Act::CopyAbout => self.copy_about(cx),
            Act::ScanCleanup | Act::CleanTemp | Act::EmptyRecycle => self.this_pc_act(act, cx),
            Act::AgentApp { .. } | Act::AgentContents { .. } | Act::CopyAgent => self.agents_act(act, cx),
        }
        done()
    }
}

/// A slider with its value beside it.
fn level(slider: Slider, value: String) -> AnyElement {
    h_flex().w(px(260.)).max_w_full().gap(space::SM).child(slider)
        .child(typography::CAPTION.apply(div()).w(px(44.)).flex_shrink_0().text_right().child(value))
        .into_any_element()
}

fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.)
}

/// A value to read.
fn fact(name: impl Into<SharedString>, value: impl Into<SharedString>, cx: &gpui::App) -> AnyElement {
    SettingRow::new(name, muted(value, cx).text_right()).into_any_element()
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wanted = apps::fold(self.search.read(cx).value().trim());
        let shown: Vec<usize> = (0..PAGES.len()).filter(|&i| PAGES[i].holds(&wanted)).collect();
        let rows = shown.iter().map(|&i| ListRow::new(PAGES[i].id, lang::say(PAGES[i].name)).icon(PAGES[i].icon).selected(wanted.is_empty() && i == self.page).on_click(press(cx, Act::Page(i))));
        let side = v_flex().size_full().min_h_0()
            .child(div().p(space::SM).child(search_field(&self.search, t!("Limpar"), cx)))
            .child(div().flex_1().min_h_0().child(kit::ScrollArea::new("pages", v_flex().px(space::SM).pb(space::SM).gap(space::XXS).children(rows))));

        let main = if wanted.is_empty() {
            self.body(cx)
        } else {
            let found = self.found(&wanted);
            if found.is_empty() {
                let next = if shown.is_empty() { t!("Tente outra palavra, no idioma do seu Windows.") } else { t!("O que você busca está nas páginas ao lado.") };
                empty_state(IconName::Search, t!("Nada nas configurações do Windows"), next, cx).into_any_element()
            } else {
                let rows = found.into_iter().map(|i| {
                    let e = &self.catalogue[i];
                    ListRow::new(("found", i), e.name.clone()).when(!e.place.is_empty(), |r| r.subtitle(e.place.clone())).icon(IconName::ExternalLink).on_click(press(cx, Act::OpenFound(i)))
                });
                page(v_flex().child(section_label(t!("Abrir no Windows"), cx)).children(rows)).into_any_element()
            }
        };
        let split = Split::new("split", t!("Largura da lista"), px(self.side), side, main).on_resize(pick(cx, |w: gpui::Pixels| Act::Side(f32::from(w))));
        v_flex().size_full().min_h_0().child(split).children(self.question(cx))
    }
}

impl Settings {
    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Page { id, name, windows, .. } = &PAGES[self.page];
        let title = typography::TITLE.apply(div()).child(lang::say(name));
        let links = h_flex().flex_wrap().gap(space::MD).children(windows.iter().map(|(label, page)| {
            Link::new(*page, lang::say(label)).on_click(press(cx, Act::OpenInWindows { page: (*page).into() }))
        }));
        let links = v_flex().gap(space::XS).child(section_label(t!("No Windows"), cx)).child(links.px(space::MD));
        let groups = match *id {
            "display" => self.screen_page(cx),
            "sound" => self.sound_page(cx),
            "network" => self.network_page(cx),
            // Its lists scroll by themselves.
            "apps" => return column().child(title).children(self.programs_page(cx)).child(links.flex_shrink_0()).into_any_element(),
            "devices" => self.devices_page(cx),
            "printers" => self.printers_page(cx),
            "look" => self.look_page(cx),
            "dock" => self.dock_page(cx),
            "power" => self.power_page(cx),
            "language" => self.language_page(cx),
            "notices" => self.notices_page(cx),
            "access" => self.access_page(cx),
            "agents" => self.agents_page(cx),
            _ => self.this_pc_page(cx),
        };
        // Named after the page, so that each keeps to its own place in the scroll.
        div().id(*id).size_full().child(page(v_flex().child(title).children(groups).child(links))).into_any_element()
    }
}

fn main() {
    suite::run::<Settings>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Settings>().check)().unwrap();
    }
}
