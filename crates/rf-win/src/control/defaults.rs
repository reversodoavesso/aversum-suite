//! Read-only inspection of Windows' `UserChoice` / `UserChoiceLatest` default app associations.
//!
//! Windows protects `UserChoice` with a per-user hash; we never modify or bypass it. This module only reads the
//! active `ProgId` so Agorel Central can show whether each app is already active or still needs user confirmation
//! in Windows Settings (`ms-settings:defaultapps?registeredAppUser=...`).

use windows_registry::CURRENT_USER;

const FILE_EXTS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";
const URL_ASSOCS: &str = r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations";

/// Effective Windows default-app state across a set of file extensions and/or URL protocols.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Every checked extension and protocol currently points at one of our ProgIds.
    Active,
    /// Some checked extensions or protocols point at us, while others point elsewhere.
    Partial,
    /// None of the checked extensions or protocols currently point at us.
    Pending,
}

/// Pure comparison of observed `UserChoice` ProgIds against expected ProgIds (case-insensitive).
pub fn classify<'a>(expected: &[&str], observed: impl IntoIterator<Item = Option<&'a str>>) -> Status {
    let mut total = 0usize;
    let mut matched = 0usize;
    for got in observed {
        total += 1;
        if let Some(prog_id) = got {
            let trimmed = prog_id.trim();
            if !trimmed.is_empty() && expected.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
                matched += 1;
            }
        }
    }
    if total == 0 || matched == 0 {
        Status::Pending
    } else if matched == total {
        Status::Active
    } else {
        Status::Partial
    }
}

fn read_user_choice(base: &str) -> Option<String> {
    // Windows 11 24H2+ writes the active ProgId under `UserChoiceLatest\ProgId` (value `ProgId`).
    for sub in [r"UserChoiceLatest\ProgId", "UserChoiceLatest", "UserChoice"] {
        if let Ok(key) = CURRENT_USER.open(format!(r"{base}\{sub}"))
            && let Ok(val) = key.get_string("ProgId")
            && !val.trim().is_empty()
        {
            return Some(val);
        }
    }
    None
}

fn prefixed(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_string()
    } else {
        format!(r"{}\{key}", prefix.trim_end_matches('\\'))
    }
}

/// Reads the current Windows `UserChoice` ProgId for a file extension (e.g. `".png"`).
pub fn file_ext_progid(ext: &str) -> Option<String> {
    read_user_choice(&format!(r"{FILE_EXTS}\{ext}"))
}

/// Reads the current Windows `UserChoice` ProgId for a URL protocol (e.g. `"http"`, `"magnet"`).
pub fn url_protocol_progid(protocol: &str) -> Option<String> {
    read_user_choice(&format!(r"{URL_ASSOCS}\{protocol}"))
}

/// Checks `UserChoice` status for the given extensions and protocols against `expected_progids`.
pub fn check(extensions: &[&str], protocols: &[&str], expected_progids: &[&str]) -> Status {
    check_under("", extensions, protocols, expected_progids)
}

/// Same as [`check`], reading under `prefix` in `HKCU` (empty for real Windows keys, sandbox root for tests).
pub fn check_under(prefix: &str, extensions: &[&str], protocols: &[&str], expected_progids: &[&str]) -> Status {
    let mut observed = Vec::with_capacity(extensions.len() + protocols.len());
    for ext in extensions {
        let base = prefixed(prefix, &format!(r"{FILE_EXTS}\{ext}"));
        observed.push(read_user_choice(&base));
    }
    for proto in protocols {
        let base = prefixed(prefix, &format!(r"{URL_ASSOCS}\{proto}"));
        observed.push(read_user_choice(&base));
    }
    classify(expected_progids, observed.iter().map(|s| s.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_distinguishes_active_partial_and_pending() {
        assert_eq!(classify(&["Aversum.Image"], std::iter::empty::<Option<&str>>()), Status::Pending);
        assert_eq!(classify(&["Aversum.Image"], [None, Some("AppXPhoto")]), Status::Pending);
        assert_eq!(classify(&["Aversum.Image"], [Some("Aversum.Image"), Some("AppXPhoto")]), Status::Partial);
        assert_eq!(classify(&["Aversum.Image"], [Some("Aversum.Image"), None]), Status::Partial);
        assert_eq!(classify(&["Aversum.Image"], [Some("Aversum.Image"), Some("aversum.image")]), Status::Active);
        assert_eq!(
            classify(&["Aversum.Film", "Aversum.Song"], [Some(" Aversum.Film "), Some("AVERSUM.SONG")]),
            Status::Active
        );
        assert_eq!(classify(&["Aversum.Image"], [Some("")]), Status::Pending);
    }

    #[test]
    fn check_under_prefers_user_choice_latest_over_user_choice() {
        let prefix = format!(r"Software\aversum-test-defaults-{}", std::process::id());
        let _ = CURRENT_USER.remove_tree(&prefix);

        let png_old = CURRENT_USER.create(format!(r"{prefix}\{FILE_EXTS}\.png\UserChoice")).unwrap();
        png_old.set_string("ProgId", "AppXOld").unwrap();
        let png_new = CURRENT_USER.create(format!(r"{prefix}\{FILE_EXTS}\.png\UserChoiceLatest\ProgId")).unwrap();
        png_new.set_string("ProgId", "Aversum.Image").unwrap();

        let jpg_old = CURRENT_USER.create(format!(r"{prefix}\{FILE_EXTS}\.jpg\UserChoice")).unwrap();
        jpg_old.set_string("ProgId", "AppXOld").unwrap();

        assert_eq!(check_under(&prefix, &[".png"], &[], &["Aversum.Image"]), Status::Active);
        assert_eq!(check_under(&prefix, &[".png", ".jpg"], &[], &["Aversum.Image"]), Status::Partial);
        assert_eq!(check_under(&prefix, &[".jpg"], &[], &["Aversum.Image"]), Status::Pending);

        let http = CURRENT_USER.create(format!(r"{prefix}\{URL_ASSOCS}\http\UserChoiceLatest\ProgId")).unwrap();
        http.set_string("ProgId", "Aversum.Page").unwrap();
        let https = CURRENT_USER.create(format!(r"{prefix}\{URL_ASSOCS}\https\UserChoice")).unwrap();
        https.set_string("ProgId", "Aversum.Page").unwrap();
        assert_eq!(check_under(&prefix, &[], &["http", "https"], &["Aversum.Page"]), Status::Active);

        let _ = CURRENT_USER.remove_tree(&prefix);
    }
}
