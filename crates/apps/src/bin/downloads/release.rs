//! What the name of a release says: the work, its year, season and episode, and how it was made (resolution, source, codec, group).
//! Sources name the same release each in their own way; with this the search shows it once, "in N sources", and keeps every variant.

use std::collections::HashMap;

use crate::find::Hit;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Release {
    /// The work, in plain words.
    pub title: String,
    pub year: Option<u16>,
    pub season: Option<u16>,
    pub episode: Option<u16>,
    pub resolution: Option<&'static str>,
    pub source: Option<&'static str>,
    pub codec: Option<&'static str>,
    /// Who made the release.
    pub group: Option<String>,
    /// A corrected release of the same: PROPER or REPACK.
    pub proper: bool,
}

const ENDINGS: [&str; 12] = ["mkv", "mp4", "avi", "m4v", "ts", "webm", "torrent", "zip", "rar", "iso", "epub", "flac"];

fn resolution(w: &str) -> Option<&'static str> {
    Some(match w {
        "2160p" | "4k" | "uhd" => "2160p",
        "1440p" => "1440p",
        "1080p" | "1080i" => "1080p",
        "720p" => "720p",
        "576p" | "576i" => "576p",
        "480p" | "480i" => "480p",
        _ => return None,
    })
}

fn source(w: &str) -> Option<&'static str> {
    Some(match w {
        "bluray" | "blu-ray" | "bdrip" | "brrip" | "bdremux" => "BluRay",
        "remux" => "Remux",
        "web-dl" | "webdl" => "WEB-DL",
        "webrip" => "WEBRip",
        "web" => "WEB",
        "hdtv" | "pdtv" | "sdtv" => "HDTV",
        "dvdrip" | "dvd" | "dvd5" | "dvd9" => "DVD",
        "hdrip" => "HDRip",
        "cam" | "camrip" | "hdcam" | "ts" | "telesync" => "CAM",
        _ => return None,
    })
}

fn codec(w: &str) -> Option<&'static str> {
    Some(match w {
        "x264" | "h264" | "h.264" | "avc" => "H.264",
        "x265" | "h265" | "h.265" | "hevc" => "H.265",
        "av1" => "AV1",
        "xvid" | "divx" => "XviD",
        "vp9" => "VP9",
        _ => return None,
    })
}

fn digits(w: &str, from: usize, to: usize) -> Option<u16> {
    ((from..=to).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit())).then(|| w.parse().ok()).flatten()
}

/// S01E02, S01, 1x02.
fn season_episode(w: &str) -> Option<(u16, Option<u16>)> {
    if let Some(rest) = w.strip_prefix('s') {
        return match rest.split_once('e') {
            Some((s, e)) => Some((digits(s, 1, 2)?, Some(digits(e.split('e').next()?, 1, 4)?))),
            None => Some((digits(rest, 1, 2)?, None)),
        };
    }
    let (s, e) = w.split_once('x')?;
    Some((digits(s, 1, 2)?, Some(digits(e, 2, 3)?)))
}

fn year(w: &str) -> Option<u16> {
    digits(w, 4, 4).filter(|y| (1900..=2099).contains(y))
}

impl Release {
    pub fn parse(name: &str) -> Self {
        let mut name = name.trim();
        let mut release = Self::default();
        // "[Group] Show - 01 (1080p)", as anime is named.
        if let Some(rest) = name.strip_prefix('[') && let Some((group, rest)) = rest.split_once(']') {
            release.group = Some(group.trim().to_owned()).filter(|g| !g.is_empty());
            name = rest.trim();
        }
        if let Some((stem, ending)) = name.rsplit_once('.') && ENDINGS.contains(&ending.to_ascii_lowercase().as_str()) {
            name = stem;
        }
        // "...x264-GROUP": the group is what follows the last dash, when it is one word at the end.
        if release.group.is_none() && let Some((rest, group)) = name.rsplit_once('-') {
            let one = !group.is_empty() && group.len() <= 24 && group.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let marked = rest.split(['.', ' ', '_']).any(|w| { let w = w.to_ascii_lowercase(); resolution(&w).is_some() || source(&w).is_some() || codec(&w).is_some() || year(&w).is_some() });
            if one && marked && digits(group, 1, 4).is_none() {
                release.group = Some(group.to_owned());
                name = rest;
            }
        }
        let words: Vec<&str> = name.split(|c: char| matches!(c, '.' | ' ' | '_' | '(' | ')' | '[' | ']' | '{' | '}' | ',')).filter(|w| !w.is_empty() && *w != "-").collect();
        let mut title_ends = None;
        for (i, raw) in words.iter().enumerate() {
            let w = raw.to_ascii_lowercase();
            let mut marker = true;
            if let Some(r) = resolution(&w) {
                release.resolution.get_or_insert(r);
            } else if let Some(s) = source(&w).filter(|_| i > 0) {
                release.source.get_or_insert(s);
            } else if let Some(c) = codec(&w) {
                release.codec.get_or_insert(c);
            } else if let Some((s, e)) = season_episode(&w).filter(|_| i > 0) {
                release.season.get_or_insert(s);
                if release.episode.is_none() {
                    release.episode = e;
                }
            } else if matches!(w.as_str(), "season" | "temporada" | "saison" | "staffel") && let Some(n) = words.get(i + 1).and_then(|n| digits(n, 1, 2)) {
                release.season.get_or_insert(n);
            } else if let Some(y) = year(&w).filter(|_| i > 0) {
                // A later year wins: "2001 A Space Odyssey 1968".
                release.year = Some(y);
            } else if matches!(w.as_str(), "proper" | "repack" | "rerip") {
                release.proper = true;
            } else {
                marker = false;
            }
            if marker && title_ends.is_none() {
                title_ends = Some(i);
            }
        }
        // Anime: "Show - 01".
        if release.episode.is_none() && let Some((show, rest)) = name.split_once(" - ") {
            if let Some(n) = rest.split_whitespace().next().and_then(|n| digits(n, 1, 4)) {
                release.episode = Some(n);
                title_ends = Some(show.split(|c: char| matches!(c, '.' | ' ' | '_')).filter(|w| !w.is_empty()).count().min(title_ends.unwrap_or(usize::MAX)));
            }
        }
        let end = title_ends.unwrap_or(words.len()).max(1).min(words.len());
        release.title = words[..end].join(" ");
        release
    }

    /// The same work: title, year, season and episode.
    pub fn work(&self) -> String {
        let title: String = self.title.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        format!("{title}|{}|{}|{}", self.year.unwrap_or(0), self.season.unwrap_or(0), self.episode.unwrap_or(0))
    }

    /// The same release of it: also how it was made and by whom.
    pub fn variant(&self) -> String {
        let group = self.group.as_deref().unwrap_or_default().to_lowercase();
        format!("{}|{}|{}|{}|{group}|{}", self.work(), self.resolution.unwrap_or(""), self.source.unwrap_or(""), self.codec.unwrap_or(""), self.proper)
    }

    /// What it is made of, for the list: "1080p · WEB-DL · H.265 · GROUP".
    pub fn traits(&self) -> String {
        let season = match (self.season, self.episode) {
            (Some(s), Some(e)) => Some(format!("S{s:02}E{e:02}")),
            (Some(s), None) => Some(format!("S{s:02}")),
            (None, Some(e)) => Some(format!("E{e:02}")),
            _ => None,
        };
        [season, self.year.map(|y| y.to_string()), self.resolution.map(str::to_owned), self.source.map(str::to_owned), self.codec.map(str::to_owned), self.group.clone()]
            .into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

/// One release as the list shows it: the one most people have, and the others of the same name elsewhere.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub first: usize,
    /// Every hit of it, the first too, in the order given.
    pub members: Vec<usize>,
    /// The sources that have it, each once, with their names.
    pub sources: Vec<(String, String)>,
    /// How many other variants of the same work are in the list.
    pub variants: usize,
}

/// Puts together what is the same release in `order`, which keeps its order. A private source's hit stays alone: its link is of the
/// user's account. Nothing is taken away: every hit is in one group.
pub fn group(hits: &[Hit], order: &[usize]) -> Vec<Group> {
    let parsed: HashMap<usize, Release> = order.iter().map(|&i| (i, Release::parse(&hits[i].title))).collect();
    let mut by_variant: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for &i in order {
        let hit = &hits[i];
        let key = parsed[&i].variant();
        let alone = hit.private || parsed[&i].title.is_empty();
        match by_variant.get(&key).filter(|_| !alone) {
            Some(&g) => groups[g].members.push(i),
            None => {
                if !alone {
                    by_variant.insert(key, groups.len());
                }
                groups.push(Group { first: i, members: vec![i], sources: Vec::new(), variants: 0 });
            }
        }
    }
    let mut works: HashMap<String, Vec<usize>> = HashMap::new();
    for (g, group) in groups.iter_mut().enumerate() {
        for &m in &group.members {
            let hit = &hits[m];
            for one in std::iter::once((hit.source.clone(), hit.from.clone())).chain(hit.also.iter().cloned()) {
                if !group.sources.iter().any(|s| s.0 == one.0) {
                    group.sources.push(one);
                }
            }
        }
        works.entry(parsed[&group.first].work()).or_default().push(g);
    }
    for same in works.values() {
        for &g in same {
            groups[g].variants = same.len() - 1;
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_name_says_its_year_and_how_it_was_made() {
        let r = Release::parse("The.Big.Film.2019.1080p.BluRay.x264-GRP.mkv");
        assert_eq!(r.title, "The Big Film");
        assert_eq!((r.year, r.resolution, r.source, r.codec, r.group.as_deref()), (Some(2019), Some("1080p"), Some("BluRay"), Some("H.264"), Some("GRP")));
        let r = Release::parse("2001 A Space Odyssey (1968) 2160p UHD BluRay REMUX HEVC");
        assert_eq!((r.title.as_str(), r.year, r.resolution, r.codec), ("2001 A Space Odyssey", Some(1968), Some("2160p"), Some("H.265")));
    }

    #[test]
    fn a_series_name_says_its_season_and_episode() {
        let r = Release::parse("Some.Show.S02E05.720p.WEB-DL.DDP5.1.H.264-NTb");
        assert_eq!((r.title.as_str(), r.season, r.episode, r.resolution, r.source, r.group.as_deref()), ("Some Show", Some(2), Some(5), Some("720p"), Some("WEB-DL"), Some("NTb")));
        let r = Release::parse("Some Show 2x07 HDTV");
        assert_eq!((r.season, r.episode, r.source), (Some(2), Some(7), Some("HDTV")));
        let r = Release::parse("Some Show Season 3 Complete 1080p");
        assert_eq!((r.title.as_str(), r.season, r.episode), ("Some Show", Some(3), None));
        let r = Release::parse("[SubsPlease] Some Anime - 07 (1080p) [ABCD1234].mkv");
        assert_eq!((r.title.as_str(), r.episode, r.resolution, r.group.as_deref()), ("Some Anime", Some(7), Some("1080p"), Some("SubsPlease")));
        assert!(Release::parse("Show.S01E01.PROPER.720p.HDTV-X").proper);
    }

    #[test]
    fn a_name_without_marks_is_all_title() {
        let r = Release::parse("ubuntu-24.04-desktop-amd64.iso");
        assert_eq!(r.group, None, "a version is no group");
        assert!(!r.title.is_empty());
        let r = Release::parse("Linux Mint Cinnamon");
        assert_eq!((r.title.as_str(), r.year), ("Linux Mint Cinnamon", None));
    }

    fn hit(title: &str, source: &str, seeds: u64, private: bool) -> Hit {
        Hit { title: title.into(), source: source.into(), from: source.to_uppercase(), seeds: Some(seeds), private, ..Hit::default() }
    }

    #[test]
    fn the_same_release_in_several_sources_is_one_row_and_variants_stay() {
        let hits = vec![
            hit("Film.2020.1080p.WEB-DL.x264-AAA", "a", 50, false),
            hit("Film 2020 1080p WEB-DL x264-AAA", "b", 20, false),
            hit("Film.2020.2160p.WEB-DL.x265-AAA", "a", 10, false),
            hit("Film.2020.1080p.WEB-DL.x264-AAA", "c", 5, true),
            hit("Other.Thing.2021.720p.HDTV-ZZ", "b", 1, false),
        ];
        let order: Vec<usize> = (0..hits.len()).collect();
        let groups = group(&hits, &order);
        assert_eq!(groups.len(), 4, "{groups:?}");
        assert_eq!(groups[0].members, vec![0, 1]);
        assert_eq!(groups[0].sources.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(groups[0].variants, 2, "the 2160p one and the private one are other rows of the same work");
        assert_eq!(groups[2].members, vec![3], "a private hit stays its own");
        // Every hit is somewhere: nothing goes away.
        let mut all: Vec<usize> = groups.iter().flat_map(|g| g.members.clone()).collect();
        all.sort();
        assert_eq!(all, order);
    }
}
