//! What starts with Windows. An entry is switched, never removed, and only for this user: Windows keeps such a choice beside the one
//! for everybody and lets it win, so no administrator is needed.

use rf_startup::{approved, model::{Source, StartupEntry}};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_registry::CURRENT_USER;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub source: Source,
    /// As Windows knows it: the value's name, or the file's.
    pub key: String,
    pub name: String,
    pub program: String,
    pub on: bool,
    /// Windows takes a choice about it.
    pub switches: bool,
    pub everyone: bool,
    /// Its program is gone.
    pub missing: bool,
}

fn item(e: StartupEntry) -> Item {
    Item {
        on: e.enabled(),
        switches: e.source.user_approval_key().is_some(),
        everyone: e.source.is_machine_wide(),
        missing: e.missing(),
        name: e.name.strip_suffix(".lnk").unwrap_or(&e.name).to_owned(),
        program: if e.program.is_empty() { e.command } else { e.program },
        source: e.source,
        key: e.name,
    }
}

/// By name.
pub fn read() -> Vec<Item> {
    let mut all: Vec<Item> = crate::startup::system::list().into_iter().map(item).collect();
    all.sort_by_key(|i| i.name.to_lowercase());
    all
}

pub fn switch(source: Source, key: &str, on: bool) -> Result<(), String> {
    let place = source.user_approval_key().ok_or("Windows takes no choice about this entry")?;
    let now = unsafe { GetSystemTimeAsFileTime() };
    let now = (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime);
    CURRENT_USER.create(place).and_then(|k| k.set_bytes(key, windows_registry::Type::Bytes, &approved::encode(on, now))).map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_windows_asks_about_can_be_switched() {
        assert!(switch(Source::RunOnceUser, "x", false).is_err());
    }

    /// Writes a choice about an entry that does not exist, and takes it back.
    #[test]
    #[ignore]
    fn a_choice_is_kept_where_windows_reads_it() {
        let (key, place) = ("Lioz test entry", Source::RunUser.user_approval_key().unwrap());
        let kept = || CURRENT_USER.open(&place).unwrap().get_value(key).map(|v| approved::decode(&v));
        for on in [false, true] {
            switch(Source::RunUser, key, on).unwrap();
            let kept = kept().unwrap();
            assert_eq!(matches!(kept, rf_startup::model::Approval::Enabled { .. }), on, "{kept:?}");
        }
        CURRENT_USER.create(&place).unwrap().remove_value(key).unwrap();
        assert!(kept().is_err());
    }
}
