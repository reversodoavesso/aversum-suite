//! Lioz: how much one definition or one page may take. Both are written by strangers, and the program that runs them ends with
//! any allocation that fails, so whatever can grow is checked while it grows.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// The longest text a filter, a template or a field may build.
pub const MAX_VALUE: usize = 4 << 20;

/// The longest address, body or header of one request.
pub const MAX_REQUEST: usize = 1 << 20;

/// The longest page read. The program that fetches it has a limit of its own.
pub const MAX_PAGE: usize = 32 << 20;

pub const TOO_LONG: &str = "the text grew too long";
pub const TOO_SLOW: &str = "took too long";

/// How long one answer of a site may take to be read.
pub(crate) const PAGE_TIME: Duration = Duration::from_secs(30);

/// How long the work of one regular expression on one text may take.
pub(crate) const REGEX_TIME: Duration = Duration::from_secs(5);

/// The work of compiling the regular expressions of one definition, in the units of `regex::measure`.
const COMPILE_WORK: usize = 30_000;

thread_local! {
    static END: Cell<Option<Instant>> = const { Cell::new(None) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
    static COMPILE: Cell<Option<usize>> = const { Cell::new(None) };
}

/// While it lives, [`late`] and [`tick`] say when the time is over. One inside another changes nothing.
pub(crate) struct Watch(bool);

pub(crate) fn watch(time: Duration) -> Watch {
    let first = END.get().is_none();
    if first {
        END.set(Some(Instant::now() + time));
        TICKS.set(0);
    }
    Watch(first)
}

impl Drop for Watch {
    fn drop(&mut self) {
        if self.0 {
            END.set(None);
        }
    }
}

pub(crate) fn late() -> bool {
    END.get().is_some_and(|end| Instant::now() >= end)
}

/// [`late`] for loops of small steps: the clock is read once in a while. Once late, always late.
pub(crate) fn tick() -> bool {
    let n = TICKS.get();
    if n == u32::MAX {
        return END.get().is_some();
    }
    TICKS.set(n + 1);
    if n % 1024 == 1023 && late() {
        TICKS.set(u32::MAX);
        return true;
    }
    if n + 1 == u32::MAX {
        TICKS.set(0);
    }
    false
}

/// [`tick`] for a step that reads much: it counts as `n`, at most 1024.
pub(crate) fn ticks(n: u32) -> bool {
    let have = TICKS.get();
    if have != u32::MAX {
        // to the last step before the clock is read again, at most
        TICKS.set((have + n - 1).min(have | 1023));
    }
    tick()
}

/// While it lives, [`compiling`] counts the work of one definition.
pub(crate) struct Load(Option<usize>);

pub(crate) fn load() -> Load {
    Load(COMPILE.replace(Some(COMPILE_WORK)))
}

impl Drop for Load {
    fn drop(&mut self) {
        COMPILE.set(self.0);
    }
}

/// Takes `work` from what the definition may spend; `false` when it has no more.
pub(crate) fn compiling(work: usize) -> bool {
    match COMPILE.get() {
        None => true,
        Some(left) => match left.checked_sub(work) {
            Some(left) => {
                COMPILE.set(Some(left));
                true
            }
            None => false,
        },
    }
}

/// Appends `s` unless `out` would pass `most` bytes.
pub(crate) fn push(out: &mut String, s: &str, most: usize) -> bool {
    let fits = out.len().saturating_add(s.len()) <= most;
    if fits {
        out.push_str(s);
    }
    fits
}

/// How long a text made of one of `len` bytes may get: a page may stay a page, anything else is a value.
pub(crate) fn most(len: usize) -> usize {
    if len <= MAX_VALUE { MAX_VALUE } else { MAX_PAGE }
}

/// The start of a message, for one that repeats a value may be as long as the value.
pub(crate) fn clip(mut text: String) -> String {
    const LONGEST: usize = 2000;
    if text.len() > LONGEST {
        text.truncate(text.floor_char_boundary(LONGEST));
        text.push_str("...");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::date::{self, Clock, DateFormat, Timestamp, UTC};
    use crate::filter::{self, Env, Filter};
    use crate::html::{DOCUMENT, Document};
    use crate::regex::{Regex, Replacement};
    use crate::search::{CompiledDefinition, Config, Grabbed, Outcome, Query, Response, SearchError, run_blocking};
    use crate::template::{Context, RenderError, Template, Value, Var};
    use crate::{css, json, login::Session};
    use std::borrow::Cow;

    const CLOCK: Clock<'static> = Clock { now: Timestamp(1_800_000_000), zone: &UTC };

    /// Every list has a thousand items of a thousand bytes.
    struct Lists(Vec<String>);

    impl Context for Lists {
        fn var(&self, _: &Var) -> Result<Value<'_>, RenderError> {
            Ok(Value::List(Cow::Borrowed(&self.0)))
        }
    }

    fn lists() -> Lists {
        Lists(vec!["x".repeat(1000); 1000])
    }

    fn filters(list: &[(&str, &[&str])], value: &str) -> Result<String, filter::FilterError> {
        let list: Vec<Filter> = list
            .iter()
            .map(|(name, args)| {
                let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                Filter::compile(name, &args).expect("compiles")
            })
            .collect();
        let env = Env { ctx: &lists(), clock: CLOCK, encoding: &crate::encoding::UTF8 };
        filter::apply_all(&list, value.to_string(), &env)
    }

    #[test]
    fn patterns_the_engine_reads_otherwise_or_builds_too_large_are_refused() {
        let groups = "()".repeat(60);
        let long = "a".repeat(5000);
        let backrefs = format!("(a){}", "\\1".repeat(40));
        let nested = format!("{}a{}", "(?:".repeat(6), "{9})".repeat(6));
        for bad in [
            r"(a\g<1>?\g<1>?\g<1>?)",
            r"(?P>a)",
            r"(?~a)",
            r"a\Kb",
            r"\R",
            r"\O",
            r"\N",
            r"\h",
            r"(?Ux)a b",
            r"(?<=a{1,999999999})b",
            r"((?=a)){99999999999999}",
            r"(?:()()()\1){0,999999}",
            r"(?i)()(\1\1\1\1)(\2\2\2\2)(\3\3\3\3)",
            r"(?:\w(?=(?:\d..|)(\w)\1?))+",
            &groups,
            &long,
            &backrefs,
            &nested,
        ] {
            assert!(Regex::new(bad).is_err(), "{}", &bad[..bad.len().min(60)]);
        }
        for good in [
            r"\\g<1>",
            r"[\w\-.]+\\K",
            r"(?i)s(\d{1,5}).{0,500}?e(\d+)",
            r"(['\x22])(.*?)\1",
            r"(?<!\d)(?:19|20)\d{2}(?!\d)$",
            r"\p{L}+\u0430\[\]",
        ] {
            assert!(Regex::new(good).is_ok(), "{good}: {:?}", Regex::new(good).err());
        }
    }

    #[test]
    fn a_backtracking_pattern_takes_no_page() {
        let re = Regex::new(r"(a+)\1$").expect("compiles");
        assert!(re.is_match("aaaa").expect("short"));
        assert!(re.is_match(&"b".repeat(1 << 20)).is_err());
        assert!(Regex::new("a+b").expect("compiles").is_match(&"b".repeat(1 << 20)).is_ok());
    }

    #[test]
    fn values_stop_growing() {
        let ten = "a".repeat(10);
        let mut grow: Vec<(&str, &[&str])> = vec![("prepend", &["a"])];
        let replace = ["a", ten.as_str()];
        grow.extend([("replace", &replace[..]); 12]);
        assert!(filters(&grow, "").is_err());
        let groups = ["(a+)", "$1$1$1$1$1$1$1$1$1$1"];
        assert!(filters(&[("re_replace", &groups[..]); 12], "a").is_err());
        let half = "x".repeat(MAX_VALUE / 2 + 1);
        assert!(filters(&[("append", &[&half]), ("prepend", &[&half])], "").is_err());
        assert!(filters(&[("urlencode", &[])], &"é".repeat(MAX_VALUE / 4)).is_err());
        assert_eq!(filters(&[("replace", &replace)], "aba").expect("short"), format!("{ten}b{ten}"));
        let re = Regex::new("a").expect("compiles");
        let ten = Replacement::new(&"$0".repeat(1000), &re);
        assert!(re.replace_all(&"a".repeat(100_000), &ten).is_err());
    }

    #[test]
    fn templates_stop_growing_and_print_no_list() {
        let render = |text: &str| Template::compile(text).expect("compiles").render(&lists());
        let body = "y".repeat(10_000);
        assert!(render(&format!("{{{{ range .Categories }}}}{body}{{{{ end }}}}")).is_err());
        assert!(render(&format!("{{{{ join .Categories \"{body}\" }}}}")).is_err());
        assert_eq!(render("{{ join .Categories \",\" }}").expect("a megabyte").len(), 1_000_999);
        for list in ["{{ .Query.Categories }}", "{{ or .Categories .Keywords }}", "{{ .Config.many }}"] {
            if let Ok(t) = Template::compile(list) {
                assert!(t.render(&lists()).is_err(), "{list}");
            }
        }
    }

    fn definition(paths: &str, fields: &str, extra: &str) -> String {
        format!(
            "---\nid: t\nname: t\ndescription: t\nlanguage: en-US\ntype: public\nencoding: UTF-8\nlinks:\n  - http://a.test/\n\
             caps:\n  categorymappings:\n    - {{id: 1, cat: Movies, desc: \"Movies\"}}\n  modes:\n    search: [q]\n\
             settings: []\n{extra}search:\n  paths:\n{paths}  rows:\n    selector: tr\n  fields:\n{fields}    category:\n      text: 1\n    \
             download:\n      text: x\n    size:\n      text: 1 GB\n    seeders:\n      text: 1\n"
        )
    }

    const PATH: &str = "    - path: a\n";
    const TITLE: &str = "    title:\n      selector: td\n";

    fn run(text: &str, page: &str) -> Result<Outcome, SearchError> {
        let def = CompiledDefinition::compile(text).unwrap_or_else(|d| panic!("{d:#?}"));
        let config = Config::new(&def.definition, "http://a.test/");
        run_blocking(def.search(&config, &mut Session::new(), &Query::default(), CLOCK), |_| Response {
            status: 200,
            headers: Vec::new(),
            body: page.as_bytes().to_vec(),
        })
    }

    #[test]
    fn a_definition_has_an_end() {
        let page = "<table><tr><td>a</td></tr></table>";
        assert_eq!(run(&definition(PATH, TITLE, ""), page).expect("runs").releases.len(), 1);
        let refused = |text: &str| CompiledDefinition::compile(text).is_err();
        assert!(refused(&definition(&PATH.repeat(MAX_PATHS_TRIED), TITLE, "")));
        assert!(refused(&(definition(PATH, TITLE, "") + &"#".repeat(600 << 10))));
        let many: String = (0..600).map(|i| format!("    _f{i}:\n      text: a\n")).collect();
        assert!(refused(&definition(PATH, &(many + TITLE), "")));
        let mut patterns = format!("{TITLE}      filters:\n");
        for _ in 0..700 {
            patterns.push_str("        - name: re_replace\n          args: [\"a\", \"b\"]\n");
        }
        assert!(refused(&definition(PATH, &patterns, "")));
    }

    const MAX_PATHS_TRIED: usize = 65;

    #[test]
    fn requests_and_rows_have_an_end() {
        let big = "x".repeat(200_000);
        let inputs = format!("    - path: a\n      inputs:\n        a: \"{}\"\n", "{{ .Config.sitelink }}".repeat(9));
        let text = definition(&inputs, TITLE, "");
        let def = CompiledDefinition::compile(&text).expect("compiles");
        let config = Config::new(&def.definition, &format!("http://a.test/{big}"));
        let (query, mut session) = (Query::default(), Session::new());
        let asked = run_blocking(def.search(&config, &mut session, &query, CLOCK), |_| panic!("asked"));
        assert!(matches!(asked, Err(SearchError::Definition(_))), "{asked:?}");
        // Each field holds the one before many times.
        let mut fields = String::from("    _f0:\n      text: \"aaaaaaaaaa\"\n");
        for i in 1..9 {
            let last = format!("{{{{ .Result._f{} }}}}", i - 1).repeat(10);
            fields.push_str(&format!("    _f{i}:\n      text: \"{last}\"\n"));
        }
        assert!(run(&definition(PATH, &(fields + TITLE), ""), "<table><tr><td>a").is_err());
        // An appended field grows past what one value may.
        let long = format!("<table><tr><td>{}", "x".repeat(MAX_VALUE / 2 + 1));
        let twice = format!("{TITLE}    title|append:\n      selector: td\n");
        assert!(run(&definition(PATH, &twice, ""), &long).is_err());
    }

    #[test]
    fn a_link_that_breaks_a_character_is_no_magnet() {
        let def = CompiledDefinition::compile(&definition(PATH, TITLE, "")).expect("compiles");
        let config = Config::new(&def.definition, "http://a.test/");
        let grab = |to: &str| {
            run_blocking(def.grab(&config, &mut Session::new(), "http://a.test/1", CLOCK), |_| Response {
                status: 302,
                headers: vec![("Location".into(), to.into())],
                body: Vec::new(),
            })
        };
        assert!(grab("magneté/x").is_err());
        assert!(matches!(grab("Magnet:?xt=a").expect("a magnet").grabbed, Some(Grabbed::Magnet(_))));
        let page = "    - path: a\n";
        let block = "download:\n  selectors:\n    - selector: a\n      attribute: href\n";
        let def = CompiledDefinition::compile(&definition(page, TITLE, block)).expect("compiles");
        let run = run_blocking(def.grab(&config, &mut Session::new(), "http://a.test/1", CLOCK), |_| Response {
            status: 200,
            headers: Vec::new(),
            body: "<a href='magneté/x'>".into(),
        });
        assert!(run.is_err());
    }

    #[test]
    fn dates_past_the_calendar_are_errors() {
        for text in ["99999999999999999999 years ago", "9e300 days ago", "999999999999 years"] {
            assert!(date::timeago(text, &CLOCK).is_err(), "{text}");
        }
        assert!(date::fuzzytime("9223372036854775807", &CLOCK).is_err());
        if let Ok(format) = DateFormat::new(&"y".repeat(40)) {
            _ = format.parse(&"9".repeat(40), &CLOCK);
        }
    }

    #[test]
    fn a_page_cannot_ask_for_more_nodes_than_it_may() {
        let mut page: String = (0..3000).map(|i| format!("<b id={i}>")).collect();
        page.push_str(&"<p>x</p></p>".repeat(20_000));
        let doc = Document::parse(&page);
        assert!(doc.node_count() < 5 << 20, "{}", doc.node_count());
        let doc = Document::parse(&"<div>".repeat(100_000));
        assert!(doc.node_count() < 30_000);
        let mut tag = String::from("<a ");
        (0..5000).for_each(|i| tag.push_str(&format!("a{i} ")));
        assert_eq!(Document::parse(&(tag + ">")).arena_sizes().1, 1001);
        // Templates are found by their id.
        let doc = Document::parse(&"<template><p>x</p></template>".repeat(20_000));
        assert!(doc.node_count() > 80_000);
    }

    #[test]
    fn a_selector_stops_when_the_time_is_over() {
        let doc = Document::parse(&"<div><b></b>".repeat(200));
        let sel = css::Selector::new(&format!("i {}b", "div ".repeat(20))).expect("compiles");
        let start = Instant::now();
        let watch = watch(Duration::from_millis(30));
        assert!(sel.select_all(&doc, DOCUMENT).is_empty());
        assert!(late() && tick());
        drop(watch);
        assert!(!late() && start.elapsed() < Duration::from_secs(5));
        assert!(css::Selector::new(&"a ".repeat(100)).is_err());
        assert!(css::Selector::new(&"a,".repeat(5000)).is_err());
        assert!(json::Selector::new(&"a.".repeat(5000)).is_err());
    }

    #[test]
    fn an_answer_in_json_has_an_end() {
        let deep = format!("{}{}{}", "[".repeat(50), "1,".repeat(200_000) + "1", "]".repeat(50));
        let doc = json::parse(&deep, &CLOCK).expect("reads");
        assert!(doc.root().text().len() < MAX_VALUE + 10_000);
        let names: String = (0..60_000).map(|i| format!("\"k{i}\":1,")).collect();
        let _watch = watch(Duration::from_millis(50));
        assert!(json::parse(&format!("{{{names}\"z\":1}}"), &CLOCK).is_err());
    }

    #[test]
    fn long_cookies_are_read_once() {
        let start = Instant::now();
        assert!(crate::login::fixed_cookies(&["a".repeat(300_000)]).is_empty());
        assert_eq!(crate::login::fixed_cookies(&["a=1;".repeat(5000)]).len(), 1000);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn long_messages_are_cut_between_characters() {
        assert!(clip("é".repeat(5000)).len() <= 2003);
        assert_eq!(clip("short".into()), "short");
    }
}
