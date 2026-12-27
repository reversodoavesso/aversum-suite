//! The look shared with the suite's other apps (`kit::style`), worn by the file manager through its own settings, and what the
//! file manager had of its own that the suite has better.
//!
//! The look is chosen on the kit's panel, here or in any other app, and the shared file is the one that counts. The fields of
//! [`Settings`] it covers only carry it to the parts of the program that read them.

use crate::settings::{AnimPref, BackdropPref, MenuMaterial, Settings, ThemePref};
use crate::i18n::Lang;
use gpui::{App, Global};
use kit::style::{self, Corners, Material, Motion, Style};

/// The accent as the settings file writes it: empty is none.
fn accent_text(color: Option<u32>) -> String {
    color.map(|c| format!("#{c:06X}")).unwrap_or_default()
}

fn put<T: PartialEq>(field: &mut T, value: T) -> bool {
    let changed = *field != value;
    if changed {
        *field = value;
    }
    changed
}

/// The language of the suite, or the nearest one the file manager has. It has fewer.
fn language() -> Lang {
    Lang::from_tag(match lang::code() {
        "es" => "es-ES",
        code => code,
    })
}

/// The shared look over what the settings file says. True when something was different.
pub(crate) fn wear(s: &mut Settings, style: &Style) -> bool {
    rf_win::window::set_square_corners(style.corners == Corners::Square);
    // `|`, not `||`: every one is put.
    put(&mut s.theme, if style.theme().solid { ThemePref::Black } else { ThemePref::System })
        | put(&mut s.backdrop, match style.material {
            Material::Glass => BackdropPref::Acrylic,
            Material::Mica => BackdropPref::Mica,
            Material::Solid => BackdropPref::Solid,
        })
        | put(&mut s.animations, match style.motion {
            Motion::System => AnimPref::System,
            Motion::On => AnimPref::On,
            Motion::Off => AnimPref::Off,
        })
        | put(&mut s.accent_color, accent_text(style.accent))
        | put(&mut s.text_percent, style.text)
        | put(&mut s.font, style.font.clone())
        | put(&mut s.scrollbar_always, style.bars)
        | put(&mut s.language, language())
}

/// Switch off what another app of the suite does, or what belongs to the original project: its shell and dock, its launcher's
/// search box, its sending to nearby devices, themes, colours and an icon of its own, decorations, and its notes to the user. They
/// are not in Settings any more (`settings_nav`, `settings_view`), so nothing is left on with no way to switch it off.
pub(crate) fn retire(s: &mut Settings) {
    for on in [
        &mut s.dock_enabled, &mut s.dock_hypertask, &mut s.hypertask_key, &mut s.quick_search, &mut s.ferry_enabled, &mut s.seasonal_decor,
        &mut s.seasonal_desktop_snow, &mut s.cursor_blur, &mut s.cursor_shake, &mut s.auto_update, &mut s.addons_auto_update,
        &mut s.show_whats_new, &mut s.hd_downloads_in_tab, &mut s.hd_own_window, &mut s.windows_file_explorer_theme, &mut s.explorer_metrics, &mut s.compact_menus,
        &mut s.accent_active_tab, &mut s.accent_address_bar, &mut s.accent_commandbar,
    ] {
        *on = false;
    }
    (s.tips_off, s.donate_never, s.star_asked, s.quick_setup_closed) = (true, true, true, true);
    (s.tint, s.background_image, s.before_bundle) = (None, None, None);
    s.menu_material = MenuMaterial::Automatic;
    s.theme_folder.clear();
    s.app_icon = None;
}

/// Read the shared look before the settings are used. Tests keep to what they were given.
pub(crate) fn overlay(s: &mut Settings) {
    if cfg!(test) {
        return;
    }
    style::load();
    retire(s);
    wear(s, &style::current());
}

/// The kit's palette, for the controls of the kit in the windows of the file manager.
pub(crate) fn lay_palette(cx: &mut App) {
    set(cx, kit::Palette::new(rf_ui::theme::dark(cx.window_appearance()), style::current().accent));
}

fn set<T: Global + PartialEq>(cx: &mut App, value: T) {
    if cx.try_global::<T>() != Some(&value) {
        cx.set_global(value);
    }
}

/// Follow the other apps while this one runs.
pub(crate) fn follow(cx: &mut App) {
    style::follow(cx, |cx| {
        use crate::settings::SettingsExt as _;
        let now = style::current();
        let mut s = cx.global::<Settings>().clone();
        if wear(&mut s, &now) {
            s.apply_side_effects();
            cx.set_global(s);
        }
        crate::settings::apply_window_theme(cx);
        crate::addon_look::refresh(cx);
        // Later: the window that made the change may still be handling its event.
        cx.defer(move |cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, _| {
                    if !window.is_fullscreen() {
                        rf_win::window::refresh_corners(crate::look::window::hwnd_of(window));
                    }
                });
            }
            cx.refresh_windows();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_look_goes_into_the_settings_once() {
        let mut s = Settings::default();
        wear(&mut s, &Style::default());
        assert!(!wear(&mut s, &Style::default()), "nothing left to change");
        let mut chosen = Style::default();
        (chosen.theme, chosen.font, chosen.material) = ("breu".into(), Some("Verdana".into()), Material::Mica);
        (chosen.accent, chosen.text, chosen.motion, chosen.bars) = (Some(0x0C9AFF), 112, Motion::Off, true);
        assert!(wear(&mut s, &chosen));
        assert_eq!((s.accent_color.as_str(), s.text_percent, s.font.as_deref()), ("#0C9AFF", 112, Some("Verdana")));
        assert_eq!((s.theme, s.backdrop, s.animations, s.scrollbar_always), (ThemePref::Black, BackdropPref::Mica, AnimPref::Off, true));
        assert!(!wear(&mut s, &chosen));
        assert!(wear(&mut s, &Style::default()));
        assert_eq!((s.accent_color.as_str(), s.theme, s.font), ("", ThemePref::System, None));
    }

    /// A setting whose page is gone must not stay on.
    #[test]
    fn what_was_retired_is_off_whatever_the_file_says() {
        let mut s = Settings { dock_enabled: true, seasonal_decor: true, quick_search: true, theme_folder: "Nord".into(), accent_address_bar: true, app_icon: Some("a.ico".into()), ..Settings::default() };
        retire(&mut s);
        assert!(!s.accent_address_bar && s.app_icon.is_none());
        assert!(!s.dock_enabled && !s.seasonal_decor && !s.quick_search && !s.ferry_enabled && s.donate_never);
        assert!(s.theme_folder.is_empty());
        for sub in crate::settings_nav::RETIRED {
            assert!(!crate::settings_nav::info(sub).ready, "{sub:?}");
        }
    }
}
