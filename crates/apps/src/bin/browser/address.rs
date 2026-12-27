//! What the address field means, and which site an address belongs to.

use std::path::Path;
use url::{Host, Url};

const SEARCH: &str = "https://www.google.com/search";

/// The address to open for what was typed: an address as it is, a bare host with a scheme, or a search.
pub fn to_url(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text == "about:blank" {
        return Some(text.into());
    }
    // A file of this PC. Whether it is there is for the page to say: looking could take long on a network.
    if (text.as_bytes().get(1) == Some(&b':') || text.starts_with(r"\\"))
        && Path::new(text).is_absolute()
        && let Ok(url) = Url::from_file_path(text)
    {
        return Some(url.into());
    }
    // Only these schemes: `javascript:` typed or pasted here would run inside the open site.
    if let Ok(url) = Url::parse(text)
        && matches!(url.scheme(), "http" | "https" | "file")
    {
        return Some(url.into());
    }
    if !text.contains(char::is_whitespace)
        && let Some(url) = bare_host(text)
    {
        return Some(url);
    }
    Url::parse_with_params(SEARCH, [("q", text)]).ok().map(Into::into)
}

/// An address that a program asks to open, as the browser would open it. One that a person could misread is none: `https://bank.com@other.com`
/// goes to the second.
pub fn told(text: &str) -> Option<String> {
    let url = Url::parse(text.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.username().is_empty() && u.password().is_none())?;
    Some(String::from(url)).filter(|u| suite::shown_whole(u))
}

/// Without the parts where sites put keys of the user.
pub fn bare(url: &str) -> String {
    let Ok(mut url) = Url::parse(url) else { return String::new() };
    url.set_query(None);
    url.set_fragment(None);
    let _ = (url.set_username(""), url.set_password(None));
    url.into()
}

/// The title of a page, as a program is told it. A page without one gets its own address as the title, with what [`bare`] takes out.
pub fn title(title: &str, url: &str) -> String {
    let Ok(at) = Url::parse(url) else { return title.into() };
    let secret = [at.query(), at.fragment()].into_iter().flatten().any(|s| !s.is_empty() && title.contains(s));
    let own = at.host_str().is_some_and(|h| title.split("://").last().unwrap_or(title).trim_start_matches("www.").starts_with(h.trim_start_matches("www.")) && title.contains(['?', '#']));
    if secret || own { bare(url) } else { title.into() }
}

/// `example.com/a`, `localhost:3000` or `192.168.0.1`.
fn bare_host(text: &str) -> Option<String> {
    let authority = text.split(['/', '?', '#']).next()?;
    // An e-mail address is something to search for.
    if authority.contains('@') {
        return None;
    }
    let url = Url::parse(&format!("https://{text}")).ok()?;
    let local = match url.host()? {
        // "3.14" and "10" are read as addresses by the parser, but nobody means them as such.
        Host::Ipv4(ip) if authority.split(':').next()?.split('.').count() == 4 => ip.is_loopback() || ip.is_private(),
        Host::Ipv4(_) => return None,
        Host::Ipv6(ip) => ip.is_loopback(),
        Host::Domain("localhost") => true,
        Host::Domain(name) => {
            let (rest, last) = name.trim_end_matches('.').rsplit_once('.')?;
            let real = !rest.is_empty() && last.len() > 1 && (last.starts_with("xn--") || last.chars().all(|c| c.is_ascii_alphabetic()));
            if !real {
                return None;
            }
            false
        }
    };
    // A server on this PC or network rarely has a certificate.
    if local { Url::parse(&format!("http://{text}")).ok().map(Into::into) } else { Some(url.into()) }
}

/// Scheme, host and port, as a page sees them in `location.origin`. None for a page without a site.
pub fn origin(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

pub fn host(address: &str) -> Option<String> {
    Url::parse(address).ok()?.host_str().map(str::to_string)
}

/// Whether a password may travel to this page: encrypted, or never leaving this PC.
pub fn is_safe(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else { return false };
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(Host::Domain(name)) => name == "localhost",
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

/// Whether a login saved for `saved` belongs to `page`. `kind` is how the vault says to compare them.
///
/// Stricter than the vault's own apps: without the list of public suffixes, two hosts match only when one is the
/// other or is inside it. A login is then sometimes missing from the list, and never offered to a stranger.
pub fn belongs(saved: &str, kind: Option<u8>, page: &str) -> bool {
    let Ok(page_url) = Url::parse(page) else { return false };
    let full = if saved.contains("://") { saved.to_string() } else { format!("https://{saved}") };
    let Ok(saved_url) = Url::parse(&full) else { return false };
    let (Some(at), Some(own)) = (page_url.host_str(), saved_url.host_str()) else { return false };
    if !matches!(page_url.scheme(), "http" | "https") {
        return false;
    }
    match kind {
        // Domain, also the vault's default.
        None | Some(0) => {
            let own = own.strip_prefix("www.").unwrap_or(own);
            let inside = matches!(saved_url.host(), Some(Host::Domain(_))) && own.contains('.') && at.ends_with(&format!(".{own}"));
            at == own || inside
        }
        // Host and port.
        Some(1) => at == own && page_url.port_or_known_default() == saved_url.port_or_known_default(),
        // Starts with. The host is compared whole, so that "https://a.com" does not reach "https://a.com.evil.net".
        Some(2) => page_url.origin() == saved_url.origin() && page_url.as_str().starts_with(saved_url.as_str()),
        Some(3) => page_url == saved_url,
        // A pattern, which is not read here, or never.
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_that_is_the_address_loses_what_the_address_loses() {
        let url = "https://files.example/report.json?sig=SECRET%20x#p";
        for bad in ["files.example/report.json?sig=SECRET%20x#p", "https://files.example/report.json?sig=SECRET x", "www.files.example/a?b"] {
            assert_eq!(title(bad, url), "https://files.example/report.json");
        }
        assert_eq!(title("Relatório", url), "Relatório");
        assert_eq!(title("Quem é?", "https://a.example/"), "Quem é?");
    }

    #[test]
    fn a_program_opens_only_what_can_be_read() {
        assert_eq!(told("https://Example.com/a?b=1").as_deref(), Some("https://example.com/a?b=1"));
        for wrong in ["example.com", "file:///C:/a", "javascript:alert(1)", "https://bank.com@other.com/", "duas palavras", &format!("https://a.com/{}", "a".repeat(400))] {
            assert_eq!(told(wrong), None, "{wrong}");
        }
        assert_eq!(bare("https://a.com/b?token=1#c"), "https://a.com/b");
    }

    #[test]
    fn addresses_open_and_words_are_searched() {
        for (typed, opened) in [
            ("https://a.com/x?y=1", "https://a.com/x?y=1"),
            ("exemplo.com.br", "https://exemplo.com.br/"),
            ("exemplo.com:8443/a", "https://exemplo.com:8443/a"),
            ("localhost:3000", "http://localhost:3000/"),
            ("192.168.0.1", "http://192.168.0.1/"),
            ("8.8.8.8", "https://8.8.8.8/"),
            ("  rust lang ", "https://www.google.com/search?q=rust+lang"),
            ("pão & café", "https://www.google.com/search?q=p%C3%A3o+%26+caf%C3%A9"),
            (r"C:\Meus sites\a#1.html", "file:///C:/Meus%20sites/a%231.html"),
            (r"\\nas\site\a.html", "file://nas/site/a.html"),
            ("c: drive", "https://www.google.com/search?q=c%3A+drive"),
            ("rust", "https://www.google.com/search?q=rust"),
            ("3.14", "https://www.google.com/search?q=3.14"),
            ("ana@exemplo.com", "https://www.google.com/search?q=ana%40exemplo.com"),
            ("javascript:alert(1)", "https://www.google.com/search?q=javascript%3Aalert%281%29"),
        ] {
            assert_eq!(to_url(typed).as_deref(), Some(opened), "{typed}");
        }
        assert_eq!(to_url("  "), None);
    }

    #[test]
    fn a_login_is_offered_only_to_its_own_site() {
        let page = "https://conta.exemplo.com/entrar";
        assert!(belongs("https://exemplo.com", None, page));
        assert!(belongs("https://www.exemplo.com", None, page));
        assert!(belongs("exemplo.com", Some(0), page));
        assert!(!belongs("https://conta.exemplo.com", None, "https://exemplo.com"));
        for stranger in ["https://exemplo.com.evil.net", "https://falsoexemplo.com", "https://exemplo.org", "file:///c:/exemplo.com"] {
            assert!(!belongs("https://exemplo.com", None, stranger), "{stranger}");
        }
        assert!(!belongs("https://com", None, page));
        assert!(!belongs("http://0.0.1", None, "http://127.0.0.1"));
    }

    #[test]
    fn each_way_of_comparing_is_followed() {
        let page = "https://exemplo.com/entrar";
        assert!(belongs("https://exemplo.com", Some(1), page));
        assert!(!belongs("https://exemplo.com:8443", Some(1), page));
        assert!(!belongs("https://exemplo.com", Some(1), "https://a.exemplo.com"));
        assert!(belongs("https://exemplo.com/ent", Some(2), page));
        assert!(!belongs("https://exemplo.com", Some(2), "https://exemplo.com.evil.net/"));
        assert!(belongs(page, Some(3), page));
        assert!(!belongs("https://exemplo.com", Some(3), page));
        assert!(!belongs(".*", Some(4), page));
        assert!(!belongs("https://exemplo.com", Some(5), page));
    }

    #[test]
    fn passwords_do_not_travel_in_the_clear() {
        assert!(is_safe("https://a.com"));
        assert!(is_safe("http://localhost:3000/a"));
        assert!(is_safe("http://127.0.0.1"));
        assert!(!is_safe("http://a.com"));
        assert!(!is_safe("http://localhost.a.com"));
        assert!(!is_safe("about:blank"));
    }
}
