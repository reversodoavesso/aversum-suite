//! The language of the suite, chosen once for every app.

use std::sync::LazyLock;

use gpui::{AnyElement, IntoElement, SharedString};
use rf_ui::IconName;

use crate::{Select, SettingRow, style};

/// The tags there are files for and the names the languages give themselves, by name.
static ALL: LazyLock<Vec<(String, SharedString)>> = LazyLock::new(|| {
    let mut all: Vec<_> = lang::all().into_iter().map(|code| { let name = lang::dates::own_name(&code); (code, name.into()) }).collect();
    all.sort_by_key(|(_, name): &(String, SharedString)| name.to_lowercase());
    all
});

/// The row of the settings that chooses it. The first choice follows Windows.
pub fn language_row() -> AnyElement {
    let now = style::current().language;
    let at = now.as_ref().map_or(Some(0), |now| ALL.iter().position(|(code, _)| code == now).map(|i| i + 1));
    let names = std::iter::once(SharedString::from(t!("Como o Windows"))).chain(ALL.iter().map(|(_, name)| name.clone()));
    let select = Select::new("language", t!("Idioma dos aplicativos"), names, at).on_select(|i, _, cx| {
        let to = i.checked_sub(1).and_then(|i| ALL.get(i)).map(|(code, _)| code.clone());
        style::set(cx, |s| s.language = to);
    });
    SettingRow::new(t!("Idioma dos aplicativos"), select).about(t!("Vale para todos os apps da suíte")).icon(IconName::Languages).into_any_element()
}
