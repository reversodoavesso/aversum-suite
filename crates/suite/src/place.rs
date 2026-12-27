//! Where each window was, and other small things a program keeps between two starts.

use std::path::PathBuf;

use gpui::{App, Bounds, Pixels, WindowBounds, point, px, size};
use kit::files;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

fn file(name: &str) -> PathBuf {
    files::data_dir().join(format!("{name}.json"))
}

/// What was kept under `name`, or what a new user has: a file that is missing or damaged stops no program, and a damaged one is put aside.
pub fn kept<T: DeserializeOwned + Default>(name: &str) -> T {
    files::read_json(&file(name)).unwrap_or_default()
}

/// Changes what is kept under `name` as it is on disk now, so that two windows do not write over each other. Gives what is kept from now on.
pub fn change_kept<T: DeserializeOwned + Default + Serialize>(name: &str, change: impl FnOnce(&mut T)) -> T {
    let mut it = kept(name);
    change(&mut it);
    keep(name, &it);
    it
}

pub fn keep<T: Serialize>(name: &str, it: &T) {
    let done = serde_json::to_string_pretty(it).map_err(std::io::Error::other).and_then(|text| files::write_whole(&file(name), &text));
    if let Err(e) = done {
        eprintln!("{name}.json: {e}");
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Place {
    /// Of `window.window_bounds()`.
    pub fn of(bounds: WindowBounds) -> Self {
        let maximized = !matches!(bounds, WindowBounds::Windowed(_));
        let b = bounds.get_bounds();
        Self { x: b.origin.x.into(), y: b.origin.y.into(), width: b.size.width.into(), height: b.size.height.into(), maximized }
    }

    /// `None` when its title bar would be on no monitor, such as one that was unplugged.
    fn on(self, screens: &[Bounds<Pixels>]) -> Option<WindowBounds> {
        let fits = |v: f32| v.is_finite() && v.abs() < 1e5;
        if ![self.x, self.y, self.width, self.height].into_iter().all(fits) || self.width < 100. || self.height < 100. {
            return None;
        }
        // (below the shadow, where the window holds one)
        let bar = point(px(self.x + self.width / 2.), px(self.y + 16.) + kit::margin() / 2.);
        screens.iter().any(|s| s.contains(&bar)).then(|| {
            let b = Bounds::new(point(px(self.x), px(self.y)), size(px(self.width), px(self.height)));
            if self.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) }
        })
    }

    fn name(id: &str) -> String {
        format!("windows/{id}")
    }

    /// For [`kit::open_at`].
    pub fn read(id: &str, cx: &App) -> Option<WindowBounds> {
        let screens: Vec<_> = cx.displays().iter().map(|d| d.bounds()).collect();
        kept::<Option<Self>>(&Self::name(id))?.on(&screens)
    }

    pub fn write(self, id: &str) {
        keep(&Self::name(id), &Some(self));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_comes_back_only_where_it_can_be_seen() {
        let screens = [Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)))];
        let place = Place { x: 100., y: 50., width: 800., height: 600., maximized: true };
        assert_eq!(Place::of(place.on(&screens).unwrap()), place);
        assert_eq!(Place { x: 2500., ..place }.on(&screens), None, "the second monitor is gone");
        assert_eq!(Place { y: -200., ..place }.on(&screens), None, "nothing to take hold of");
        assert_eq!(Place { width: 3., ..place }.on(&screens), None);
        assert_eq!(Place { x: f32::NAN, ..place }.on(&screens), None);
    }
}
