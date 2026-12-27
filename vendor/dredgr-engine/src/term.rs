//! Lioz: written anew for this copy; the upstream file follows a rule read from the code of a program under the GPL.
//!
//! A definition with an `andmatch` row filter says that its site also answers with releases that lack what was searched for. Only
//! those whose title has every word of the search are kept.

use crate::search::Query;

/// The words of a search, in lower case.
#[derive(Debug)]
pub struct Words(Vec<String>);

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase)
}

impl Words {
    /// `None` when nothing was typed: then everything is kept.
    pub fn of(query: &Query) -> Option<Words> {
        let all: Vec<String> = words(query.q.as_deref()?).collect();
        (!all.is_empty()).then_some(Words(all))
    }

    pub fn kept(&self, title: &str) -> bool {
        let title = title.to_lowercase();
        self.0.iter().all(|w| title.contains(w.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_has_every_word_that_was_typed() {
        let of = |q: &str| Words::of(&Query { q: Some(q.into()), ..Query::default() });
        let words = of("Big buck, BUNNY").unwrap();
        assert!(words.kept("Big.Buck.Bunny.2008.1080p"));
        assert!(!words.kept("Big Bunny"));
        assert!(of(" - ").is_none());
    }
}
