//! How the dock looks and where it stands, in `dock.json`. The settings write it and tell the dock that runs, which reads it again.

use serde::{Deserialize, Serialize};

const FILE: &str = "dock";
/// What the dock that runs is told after a change.
pub const CHANGED: &str = "look";
/// The same after a change of [`crate::Settings`].
pub const SETTINGS: &str = "settings";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    /// One piece as wide as what is on it, off the edge.
    #[default]
    Float,
    /// From one end of the edge to the other.
    Bar,
    /// Search, apps and clock, each on its own piece.
    Islands,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    pub fn upright(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// It steps aside for a window over its place.
    #[default]
    Dodge,
    /// Only a film or a game hides it.
    Always,
    /// It comes when the pointer touches the edge.
    Hide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grow {
    #[default]
    Off,
    Some,
    Much,
}

impl Grow {
    /// How much larger the icon under the pointer gets. More than this does not fit its place.
    pub fn most(self) -> f32 {
        match self {
            Self::Off => 0.,
            Self::Some => 0.14,
            Self::Much => 0.3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Search {
    #[default]
    Icon,
    /// With its word beside it. On an upright dock it is the icon.
    Field,
    Hidden,
}

/// The sizes offered, in percent.
pub const SIZES: [u8; 4] = [85, 100, 120, 140];
pub const WIDEST_GAP: u8 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dock {
    #[serde(deserialize_with = "lenient")]
    pub form: Form,
    #[serde(deserialize_with = "lenient")]
    pub edge: Edge,
    #[serde(deserialize_with = "lenient")]
    pub show: Show,
    /// The apps stand at the start instead of in the middle. A floating dock stands there whole.
    pub start: bool,
    /// Percent of the usual size.
    pub size: u8,
    /// Between the dock and the edge. A bar has none.
    pub gap: u8,
    #[serde(deserialize_with = "lenient")]
    pub grow: Grow,
    /// The names of the running apps beside their icons.
    pub names: bool,
    #[serde(deserialize_with = "lenient")]
    pub search: Search,
    pub date: bool,
    pub seconds: bool,
    /// The charge of the battery in numbers.
    pub percent: bool,
    /// Show a dock bar on every connected monitor.
    pub all_monitors: bool,
    /// On multi-monitor setups, show unpinned/running apps only on their own monitor's dock.
    pub apps_per_monitor: bool,
}

/// A choice this version does not know is the usual one: the rest of the file still counts.
fn lenient<'de, D: serde::Deserializer<'de>, T: Default + serde::de::DeserializeOwned>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            form: Form::Float, edge: Edge::Bottom, show: Show::Dodge, start: false, size: 100, gap: 9, grow: Grow::Off, names: false, search: Search::Icon,
            date: true, seconds: false, percent: false, all_monitors: false, apps_per_monitor: false,
        }
    }
}

impl Dock {
    pub fn load() -> Self {
        suite::kept::<Self>(FILE).tidy()
    }

    pub fn save(self) {
        suite::keep(FILE, &self);
    }

    fn tidy(mut self) -> Self {
        self.size = self.size.clamp(SIZES[0], SIZES[3]);
        self.gap = self.gap.min(WIDEST_GAP);
        self
    }

    /// Whether a place is kept free for it: only at the edges where Windows' own taskbar allows that.
    pub fn may_stay(&self) -> bool {
        matches!(self.edge, Edge::Bottom | Edge::Right)
    }

    pub fn show(&self) -> Show {
        if self.show == Show::Always && !self.may_stay() { Show::Dodge } else { self.show }
    }

    pub fn names(&self) -> bool {
        self.names && !self.edge.upright()
    }

    pub fn search(&self) -> Search {
        if self.search == Search::Field && self.edge.upright() { Search::Icon } else { self.search }
    }

    pub fn seconds(&self) -> bool {
        self.seconds && !self.edge.upright()
    }

    pub fn percent(&self) -> bool {
        self.percent && !self.edge.upright()
    }
}

/// A place to begin from. Everything in it can be changed after.
pub struct Model {
    pub name: &'static str,
    pub about: &'static str,
    pub dock: Dock,
}

const BASE: Dock = Dock {
    form: Form::Float, edge: Edge::Bottom, show: Show::Dodge, start: false, size: 100, gap: 9, grow: Grow::Off, names: false, search: Search::Icon,
    date: true, seconds: false, percent: false, all_monitors: false, apps_per_monitor: false,
};

pub const MODELS: [Model; 6] = [
    Model { name: m!("Flutuante"), about: m!("Uma peça só, no centro, solta da borda"), dock: BASE },
    Model { name: m!("Barra"), about: m!("De ponta a ponta, com os aplicativos no centro"), dock: Dock { form: Form::Bar, show: Show::Always, gap: 0, ..BASE } },
    Model { name: m!("Clássica"), about: m!("De ponta a ponta, com os nomes ao lado dos ícones"),
        dock: Dock { form: Form::Bar, show: Show::Always, gap: 0, start: true, names: true, search: Search::Field, size: 85, ..BASE } },
    Model { name: m!("Ilhas"), about: m!("Busca, aplicativos e relógio em peças separadas"), dock: Dock { form: Form::Islands, search: Search::Field, grow: Grow::Some, ..BASE } },
    Model { name: m!("Compacta"), about: m!("Pequena, e só aparece quando o ponteiro toca a borda"), dock: Dock { show: Show::Hide, size: 85, gap: 6, date: false, ..BASE } },
    Model { name: m!("Lateral"), about: m!("Em pé, no lado esquerdo da tela"), dock: Dock { edge: Edge::Left, grow: Grow::Some, ..BASE } },
];

/// The name one dock at a time has. One with data of its own, for a test, runs beside the user's.
pub fn app_name() -> &'static str {
    if std::env::var_os("SUITE_DATA_DIR").is_some() { "suite-dock-apart" } else { "suite-dock" }
}

/// The parts of the dock, in their order.
pub const SEARCH: usize = 0;
pub const APPS: usize = 1;
pub const END: usize = 2;

/// The measures of one size, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    pub thick: f32,
    pub slot: f32,
    pub icon: f32,
    pub pad: f32,
    /// Between two parts on the same piece, with the line in it.
    pub gap: f32,
    /// From the edge of the screen.
    pub margin: f32,
}

impl Dock {
    pub fn measures(&self) -> Measures {
        let k = f32::from(self.size) / 100.;
        let margin = if self.form == Form::Bar { 0. } else { f32::from(self.gap) };
        Measures { thick: 56. * k, slot: 46. * k, icon: 32. * k, pad: 7. * k, gap: 13. * k, margin }
    }

    /// What panels leave free at the dock's edge.
    pub fn room(&self) -> f32 {
        let m = self.measures();
        m.thick + m.margin + 9.
    }

    /// What windows leave free there.
    pub fn band(&self) -> f32 {
        let m = self.measures();
        m.thick + 2. * m.margin
    }
}

/// Where each part stands along the edge, from its start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Start and length of the pieces, with the parts on each.
    pub pieces: Vec<(f32, f32, Vec<usize>)>,
    /// Where each part starts, without the padding of its piece.
    pub starts: [f32; 3],
    pub lengths: [f32; 3],
    /// Apps in sight, and those left for the menu beside them.
    pub shown: usize,
    pub more: usize,
    /// The width of a place with a name.
    pub named: f32,
}

/// A name shorter than this says nothing.
const NARROWEST: f32 = 92.;
const WIDEST: f32 = 168.;
/// Between two islands, at least.
const APART: f32 = 10.;

/// `edge` is its whole length. `running` says of each app whether its name may show. `search` and `end` are the lengths of the other parts.
pub fn plan(dock: &Dock, edge: f32, running: &[bool], search: f32, end: f32) -> Plan {
    let m = dock.measures();
    let count = running.len();
    let islands = dock.form == Form::Islands;
    let between = if islands { 2. * m.pad + APART } else { m.gap };
    let after = |length: f32| if length > 0. { length + between } else { 0. };
    let room = (edge - 2. * m.margin - 2. * m.pad - after(search) - after(end)).max(0.);
    let places = (room / m.slot) as usize;
    // The button that opens the others takes a place too.
    let (shown, more) = if count <= places { (count, 0) } else { (places.saturating_sub(1), count - places.saturating_sub(1)) };
    let slots = shown + usize::from(more > 0);
    let wide = if dock.names() { running[..shown].iter().filter(|r| **r).count() } else { 0 };
    let mut named = m.slot;
    if wide > 0 {
        let each = (room - (slots - wide) as f32 * m.slot) / wide as f32;
        if each >= NARROWEST {
            named = each.min(WIDEST * (f32::from(dock.size) / 100.).max(1.));
        }
    }
    let apps = if slots == 0 { 0. } else { (slots - wide) as f32 * m.slot + wide as f32 * named };
    let lengths = [search, apps, end];

    let first = m.margin + m.pad;
    let mut starts = [0.; 3];
    if dock.form == Form::Float {
        let used: Vec<f32> = lengths.into_iter().filter(|l| *l > 0.).collect();
        let total = used.iter().sum::<f32>() + m.gap * used.len().saturating_sub(1) as f32;
        let mut at = if dock.start { first } else { (edge - total) / 2. };
        for (start, length) in starts.iter_mut().zip(lengths) {
            *start = at;
            if length > 0. {
                at += length + m.gap;
            }
        }
    } else {
        starts[SEARCH] = first;
        starts[END] = edge - first - end;
        let low = first + after(search);
        let high = (edge - first - after(end) - apps).max(low);
        starts[APPS] = if dock.start { low } else { ((edge - apps) / 2.).clamp(low, high) };
    }
    let parts = || (0..3).filter(|i| lengths[*i] > 0.);
    let pieces = match dock.form {
        Form::Bar => vec![(0., edge, parts().collect())],
        Form::Islands => parts().map(|i| (starts[i] - m.pad, lengths[i] + 2. * m.pad, vec![i])).collect(),
        Form::Float => {
            let all: Vec<usize> = parts().collect();
            match (all.first(), all.last()) {
                (Some(a), Some(b)) => vec![(starts[*a] - m.pad, starts[*b] + lengths[*b] - starts[*a] + 2. * m.pad, all)],
                _ => Vec::new(),
            }
        }
    };
    Plan { pieces, starts, lengths, shown, more, named }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMS: [Form; 3] = [Form::Float, Form::Bar, Form::Islands];

    #[test]
    fn the_first_model_is_what_a_new_user_has() {
        assert_eq!(MODELS[0].dock, Dock::default());
        for m in &MODELS {
            assert_eq!(m.dock, m.dock.tidy(), "{}", m.name);
            assert_eq!(MODELS.iter().filter(|o| o.dock == m.dock).count(), 1, "{}", m.name);
        }
    }

    #[test]
    fn a_choice_of_another_version_does_not_lose_the_others() {
        let read: Dock = serde_json::from_str(r#"{"form":"spiral","edge":"left","show":3,"grow":null,"search":"field","size":120}"#).unwrap();
        assert_eq!(read, Dock { edge: Edge::Left, search: Search::Field, size: 120, ..Dock::default() });
    }

    #[test]
    fn nothing_leaves_the_edge_and_no_app_is_lost() {
        for form in FORMS {
            for (start, names, size) in [(false, false, 100), (true, true, 85), (false, true, 140), (true, false, 120)] {
                let dock = Dock { form, start, names, size, ..Dock::default() };
                for edge in [900., 1280., 1920., 3840.] {
                    for count in [0, 1, 7, 60] {
                        let running: Vec<bool> = (0..count).map(|i| i % 2 == 0).collect();
                        let p = plan(&dock, edge, &running, 42., 260.);
                        assert_eq!(p.shown + p.more, count);
                        let mut last = -0.01;
                        for (at, long, _) in &p.pieces {
                            assert!(*at > last && at + long <= edge + 0.01, "{form:?} {edge} {count}: {p:?}");
                            last = at + long;
                        }
                        assert!(p.starts[END] >= p.starts[APPS] + p.lengths[APPS], "{form:?} {edge} {count}: {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn each_form_has_its_pieces() {
        let count = |form, search| plan(&Dock { form, ..Dock::default() }, 1920., &[true; 3], search, 200.).pieces.len();
        assert_eq!((count(Form::Float, 46.), count(Form::Bar, 46.), count(Form::Islands, 46.), count(Form::Islands, 0.)), (1, 1, 3, 2));
        let bar = plan(&Dock { form: Form::Bar, ..Dock::default() }, 1920., &[true; 3], 46., 200.);
        assert_eq!((bar.pieces[0].0, bar.pieces[0].1), (0., 1920.));
        assert_eq!(bar.starts[APPS] + bar.lengths[APPS] / 2., 960., "the apps stand in the middle of the screen, not of what is left");
    }

    #[test]
    fn names_give_way_when_there_is_no_room() {
        let dock = Dock { form: Form::Bar, names: true, ..Dock::default() };
        let named = |count: usize| plan(&dock, 1920., &vec![true; count], 46., 200.).named;
        assert!(named(3) == WIDEST && named(12) < WIDEST && named(12) >= NARROWEST);
        assert_eq!(named(30), dock.measures().slot);
        assert_eq!(plan(&Dock { edge: Edge::Left, ..dock }, 1080., &[true; 3], 46., 200.).named, dock.measures().slot);
    }
}
