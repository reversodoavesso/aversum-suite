//! Which apps may show notices: the switch per app of Windows' own page, which is a value under each app's key.

use windows_registry::CURRENT_USER;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub id: String,
    pub name: String,
    pub allowed: bool,
}

/// The apps that have shown a notice, by name. One that is not installed any more has no name, and is left out.
pub fn senders() -> Vec<Sender> {
    let Ok(all) = CURRENT_USER.open(KEY) else { return Vec::new() };
    let apps = crate::apps::list().unwrap_or_default();
    let mut found: Vec<Sender> = all
        .keys()
        .into_iter()
        .flatten()
        .filter_map(|id| {
            let app = apps.iter().find(|a| a.id.eq_ignore_ascii_case(&id))?;
            // (the value is there only once somebody has turned the switch)
            let allowed = all.open(&id).and_then(|k| k.get_u32("Enabled")).unwrap_or(1) != 0;
            Some(Sender { id, name: app.name.clone(), allowed })
        })
        .collect();
    found.sort_by_key(|s| s.name.to_lowercase());
    found
}

pub fn allow(id: &str, on: bool) -> Result<(), String> {
    if id.is_empty() || id.contains('\\') {
        return Err("not an app".into());
    }
    CURRENT_USER.create(format!(r"{KEY}\{id}")).and_then(|k| k.set_u32("Enabled", on.into())).map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_an_apps_own_key_is_written() {
        assert!(super::allow("", true).is_err());
        assert!(super::allow(r"..\Other", true).is_err());
    }
}
