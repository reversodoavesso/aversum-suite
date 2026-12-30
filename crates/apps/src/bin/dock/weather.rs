//! Lightweight Weather card & popup panel for the dock, backed by `rf_win::weather` and `rf_win::weather_location`.
//! All location and network requests run strictly off the UI thread, and no request is made when unconfigured.

use std::time::Duration;

use crate::{Kind, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div,
};
use kit::{
    Button, ButtonKind, Icon, IconButton, IconName, InputState, Palette, Switch, h_flex, text_input,
    tokens::{icon, radius, space, typography},
    v_flex,
};
use rf_win::{
    weather::{self, Condition, Observation, Outcome},
    weather_location::LocatedWeather,
};

pub const WIDTH: f32 = 340.;
pub const HEIGHT: f32 = 160.;
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WeatherStatus {
    Unconfigured,
    Loading,
    Ready(Observation),
    UnknownPlace,
    Failed,
}

#[derive(Clone, Debug)]
struct WeatherGlobal {
    status: WeatherStatus,
    city: String,
    use_location: bool,
    generation: u64,
}

impl Global for WeatherGlobal {}

impl Default for WeatherGlobal {
    fn default() -> Self {
        Self {
            status: WeatherStatus::Unconfigured,
            city: String::new(),
            use_location: false,
            generation: 0,
        }
    }
}

/// Maps WMO weather interpretation codes to Lucide icons.
pub fn weather_icon(code: u8, is_day: bool) -> IconName {
    match weather::condition(code) {
        Condition::Clear | Condition::MainlyClear => {
            if is_day {
                IconName::Sun
            } else {
                IconName::Moon
            }
        }
        Condition::PartlyCloudy => {
            if is_day {
                IconName::CloudSun
            } else {
                IconName::CloudMoon
            }
        }
        Condition::Overcast | Condition::Unknown => IconName::Cloud,
        Condition::Fog => IconName::CloudFog,
        Condition::Drizzle => IconName::CloudDrizzle,
        Condition::Rain | Condition::FreezingRain | Condition::RainShowers => IconName::CloudRain,
        Condition::Snow | Condition::SnowGrains | Condition::SnowShowers => IconName::CloudSnow,
        Condition::Thunderstorm | Condition::ThunderstormHail => IconName::CloudLightning,
    }
}

/// Localized condition description for a WMO weather code.
pub fn condition_text(code: u8) -> &'static str {
    match weather::condition(code) {
        Condition::Clear => t!("Céu limpo"),
        Condition::MainlyClear => t!("Poucas nuvens"),
        Condition::PartlyCloudy => t!("Parcialmente nublado"),
        Condition::Overcast => t!("Nublado"),
        Condition::Fog => t!("Neblina"),
        Condition::Drizzle => t!("Garoa"),
        Condition::Rain => t!("Chuva"),
        Condition::FreezingRain => t!("Chuva congelante"),
        Condition::RainShowers => t!("Pancadas de chuva"),
        Condition::Snow | Condition::SnowGrains | Condition::SnowShowers => t!("Neve"),
        Condition::Thunderstorm | Condition::ThunderstormHail => t!("Tempestade"),
        Condition::Unknown => t!("Clima"),
    }
}

/// Initializes the global weather state from saved settings and starts periodic background refreshes.
pub fn init(cx: &mut App) {
    if !cx.has_global::<WeatherGlobal>() {
        cx.set_global(WeatherGlobal::default());
    }
    let read = cx.background_spawn(async {
        let s = apps::Settings::load();
        (s.weather_city, s.weather_location)
    });
    cx.spawn(async move |cx| {
        let (city, use_location) = read.await;
        cx.update(|cx| apply_config(city, use_location, cx));
    })
    .detach();
}

/// Applies updated settings (e.g., after `Event::Settings`) without writing back to disk.
pub fn apply_config(city: String, use_location: bool, cx: &mut App) {
    if !cx.has_global::<WeatherGlobal>() {
        cx.set_global(WeatherGlobal::default());
    }
    let city = city.trim().to_owned();
    let g = cx.global_mut::<WeatherGlobal>();
    let configured = !city.is_empty() || use_location;
    if g.city == city && g.use_location == use_location && g.generation > 0 {
        return;
    }
    g.city = city;
    g.use_location = use_location;
    g.generation = g.generation.wrapping_add(1);
    g.status = if configured {
        WeatherStatus::Loading
    } else {
        WeatherStatus::Unconfigured
    };
    let generation = g.generation;
    cx.refresh_windows();
    if configured {
        start_poll_loop(generation, cx);
    }
}

/// Saves updated city/location preference in the background and triggers a fresh weather lookup.
pub fn save_config(city: String, use_location: bool, cx: &mut App) {
    let trimmed = city.trim().to_owned();
    let save_city = trimmed.clone();
    cx.background_spawn(async move {
        apps::Settings::change(move |s| {
            s.weather_city = save_city;
            s.weather_location = use_location;
        });
    })
    .detach();
    apply_config(trimmed, use_location, cx);
}

/// Requests an immediate background refresh using the current configuration.
pub fn refresh_now(cx: &mut App) {
    if !cx.has_global::<WeatherGlobal>() {
        return;
    }
    let (city, use_location) = {
        let g = cx.global_mut::<WeatherGlobal>();
        if g.city.trim().is_empty() && !g.use_location {
            g.status = WeatherStatus::Unconfigured;
            return;
        }
        g.generation = g.generation.wrapping_add(1);
        g.status = WeatherStatus::Loading;
        (g.city.clone(), g.use_location)
    };
    let generation = cx.global::<WeatherGlobal>().generation;
    cx.refresh_windows();
    let _ = (city, use_location);
    start_poll_loop(generation, cx);
}

fn start_poll_loop(generation: u64, cx: &mut App) {
    let (city, use_location) = {
        let g = cx.global::<WeatherGlobal>();
        (g.city.clone(), g.use_location)
    };
    cx.spawn(async move |cx| {
        let mut feed = LocatedWeather::new(&city, use_location);
        loop {
            let still_current = cx.update(|cx| {
                cx.try_global::<WeatherGlobal>().is_some_and(|g| g.generation == generation)
            });
            if !still_current {
                return;
            }
            let outcome = cx
                .background_spawn({
                    let mut feed = feed.clone();
                    async move { (feed.poll(), feed) }
                })
                .await;
            let (result, next_feed) = outcome;
            feed = next_feed;
            let wait = match result {
                Outcome::Weather(_) => weather::REFRESH_EVERY,
                Outcome::UnknownPlace => weather::REFRESH_EVERY,
                Outcome::Failed => RETRY_AFTER_FAILURE,
            };
            let status = match result {
                Outcome::Weather(obs) => WeatherStatus::Ready(obs),
                Outcome::UnknownPlace => WeatherStatus::UnknownPlace,
                Outcome::Failed => WeatherStatus::Failed,
            };
            let updated = cx.update(|cx| {
                if cx.has_global::<WeatherGlobal>() && cx.global::<WeatherGlobal>().generation == generation {
                    cx.global_mut::<WeatherGlobal>().status = status;
                    cx.refresh_windows();
                    true
                } else {
                    false
                }
            });
            if !updated {
                return;
            }
            cx.background_executor().timer(wait).await;
        }
    })
    .detach();
}

/// Lightweight embeddable weather card (used inside Quick Settings and standalone `--weather` popup).
pub struct WeatherCard {
    editing: bool,
    city_input: Entity<InputState>,
    loc_draft: bool,
}

impl WeatherCard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (city, use_location) = cx
            .try_global::<WeatherGlobal>()
            .map(|g| (g.city.clone(), g.use_location))
            .unwrap_or_default();
        let city_input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Cidade")));
        if !city.is_empty() {
            city_input.update(cx, |s, cx| s.set_value(city, window, cx));
        }
        Self {
            editing: false,
            city_input,
            loc_draft: use_location,
        }
    }

    fn toggle_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = !self.editing;
        if self.editing {
            let (city, loc) = cx
                .try_global::<WeatherGlobal>()
                .map(|g| (g.city.clone(), g.use_location))
                .unwrap_or_default();
            self.loc_draft = loc;
            self.city_input.update(cx, |s, cx| s.set_value(city, window, cx));
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let city = self.city_input.read(cx).value().to_string();
        let use_loc = self.loc_draft;
        self.editing = false;
        save_config(city, use_loc, cx);
        cx.notify();
    }
}

impl Render for WeatherCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let state = cx.try_global::<WeatherGlobal>().cloned().unwrap_or_default();
        let place_label: SharedString = if !state.city.is_empty() {
            state.city.clone().into()
        } else if state.use_location {
            t!("Localização do PC").into()
        } else {
            t!("Clima").into()
        };

        let (glyph, headline, subtitle): (IconName, SharedString, SharedString) = match state.status {
            WeatherStatus::Ready(obs) => (
                weather_icon(obs.code, obs.is_day),
                format!("{}  {}", obs.text(), condition_text(obs.code)).into(),
                place_label,
            ),
            WeatherStatus::Loading => (IconName::Cloud, t!("Atualizando…").into(), place_label),
            WeatherStatus::UnknownPlace => (IconName::MapPin, t!("Cidade não encontrada").into(), place_label),
            WeatherStatus::Failed => (IconName::WifiOff, t!("Sem conexão").into(), place_label),
            WeatherStatus::Unconfigured => (
                IconName::CloudSun,
                t!("Clima").into(),
                t!("Defina a cidade ou use a localização").into(),
            ),
        };

        let header = h_flex()
            .gap(space::MD)
            .items_center()
            .child(Icon::new(glyph).size(icon::XL).text_color(p.text_muted))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(typography::BODY.apply(div()).truncate().child(headline))
                    .child(typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(subtitle)),
            )
            .child(
                h_flex()
                    .gap(space::XXS)
                    .child(IconButton::new("weather-refresh", IconName::RefreshCw, t!("Atualizar clima")).on_click(|_, _, cx| refresh_now(cx)))
                    .child(
                        IconButton::new("weather-config", IconName::MapPin, t!("Configurar clima"))
                            .selected(self.editing)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_edit(window, cx))),
                    ),
            );

        let editor = self.editing.then(|| {
            v_flex()
                .pt(space::SM)
                .gap(space::SM)
                .child(
                    h_flex()
                        .gap(space::SM)
                        .child(div().flex_1().min_w_0().child(text_input(&self.city_input, cx)))
                        .child(
                            Button::new("weather-save", t!("Salvar"))
                                .kind(ButtonKind::Primary)
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                        ),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(t!("Usar localização do PC")))
                        .child(
                            Switch::new("weather-location", t!("Usar localização do PC"), self.loc_draft)
                                .bare()
                                .on_change({
                                    let this = cx.entity();
                                    move |on, _, cx| {
                                        this.update(cx, |this, cx| {
                                            this.loc_draft = on;
                                            cx.notify();
                                        });
                                    }
                                }),
                        ),
                )
        });

        v_flex()
            .w_full()
            .px(space::MD)
            .py(space::SM)
            .rounded(radius::LARGE)
            .bg(p.pane)
            .child(header)
            .children(editor)
    }
}

fn center_x() -> f32 {
    win::screen().map_or(640., |s| s.left + s.width * 0.5)
}

pub fn toggle_at_center(cx: &mut App) {
    toggle(center_x(), cx);
}

pub fn toggle(x: f32, cx: &mut App) {
    toggle_panel(Kind::Weather, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| WeatherPanel::new(window, cx)));
}

struct WeatherPanel {
    card: Entity<WeatherCard>,
    focus: FocusHandle,
}

impl WeatherPanel {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let card = cx.new(|cx| WeatherCard::new(window, cx));
        Self { card, focus }
    }
}

impl Render for WeatherPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        v_flex()
            .id("weather-panel")
            .size_full()
            .p(space::MD)
            .justify_center()
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(self.card.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_icons_map_day_night_and_precipitation() {
        assert_eq!(weather_icon(0, true), IconName::Sun);
        assert_eq!(weather_icon(0, false), IconName::Moon);
        assert_eq!(weather_icon(2, true), IconName::CloudSun);
        assert_eq!(weather_icon(2, false), IconName::CloudMoon);
        assert_eq!(weather_icon(3, true), IconName::Cloud);
        assert_eq!(weather_icon(45, true), IconName::CloudFog);
        assert_eq!(weather_icon(51, true), IconName::CloudDrizzle);
        assert_eq!(weather_icon(61, true), IconName::CloudRain);
        assert_eq!(weather_icon(71, true), IconName::CloudSnow);
        assert_eq!(weather_icon(95, true), IconName::CloudLightning);
    }

    #[test]
    fn condition_labels_are_non_empty() {
        for code in [0u8, 1, 2, 3, 45, 51, 61, 66, 71, 80, 95, 255] {
            assert!(!condition_text(code).is_empty(), "code {code}");
        }
    }
}
