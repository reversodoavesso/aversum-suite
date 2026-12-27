//! A month to choose a day from.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use rf_ui::{
    FluentBuilder as _, IconName, h_flex,
    tokens::{radius, space, typography},
    v_flex,
};

use crate::{IconButton, Palette, controls::pressable, press::Press};

/// A day of the Gregorian calendar. The month goes from 1 to 12.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// The last day of its month.
    pub fn month_length(self) -> u8 {
        match self.month {
            4 | 6 | 9 | 11 => 30,
            2 if self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0) => 29,
            2 => 28,
            _ => 31,
        }
    }

    /// 0 is Sunday.
    pub fn weekday(self) -> u8 {
        // Sakamoto's method.
        const SHIFT: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let year = self.year - i32::from(self.month < 3);
        let month = usize::from(self.month.clamp(1, 12)) - 1;
        (year + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + SHIFT[month] + i32::from(self.day)).rem_euclid(7) as u8
    }

    /// The same day `by` months away, or the last one of a shorter month.
    pub fn add_months(self, by: i32) -> Self {
        let at = self.year * 12 + i32::from(self.month) - 1 + by;
        let to = Self { year: at.div_euclid(12), month: at.rem_euclid(12) as u8 + 1, day: 1 };
        Self { day: self.day.min(to.month_length()), ..to }
    }

    pub fn add_days(self, by: i32) -> Self {
        let mut date = self;
        let mut day = i32::from(self.day) + by;
        while day < 1 {
            date = Self { day: 1, ..date }.add_months(-1);
            day += i32::from(date.month_length());
        }
        while day > i32::from(date.month_length()) {
            day -= i32::from(date.month_length());
            date = Self { day: 1, ..date }.add_months(1);
        }
        Self { day: day as u8, ..date }
    }

    /// Days from `other` to it.
    pub fn days_since(self, other: Self) -> i32 {
        let count = |d: Self| {
            // Years that begin in March end with the odd day.
            let (y, m) = if d.month > 2 { (d.year, i32::from(d.month) - 3) } else { (d.year - 1, i32::from(d.month) + 9) };
            365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + i32::from(d.day)
        };
        count(self) - count(other)
    }

    /// `None` for a day that does not exist.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        let date = Self { year, month, day };
        ((1..=12).contains(&month) && day >= 1 && day <= date.month_length()).then_some(date)
    }
}

/// As in ISO 8601: 2026-12-25.
impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl std::str::FromStr for Date {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut parts = text.splitn(3, '-');
        let mut part = || parts.next().ok_or(());
        let (y, m, d) = (part()?, part()?, part()?);
        Self::new(y.parse().map_err(drop)?, m.parse().map_err(drop)?, d.parse().map_err(drop)?).ok_or(())
    }
}

/// The words of a calendar.
#[derive(Clone)]
pub struct CalendarNames {
    /// A month with its year. The month goes from 1.
    pub month: fn(i32, u8) -> String,
    /// A day in full.
    pub date: fn(Date) -> String,
    /// Short, from Sunday.
    pub days: [SharedString; 7],
    /// The day a week starts on. 0 is Sunday.
    pub first: u8,
    pub previous: &'static str,
    pub next: &'static str,
}

impl CalendarNames {
    pub fn english() -> Self {
        const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        Self {
            month: |year, month| format!("{} {year}", MONTHS[usize::from(month.clamp(1, 12)) - 1]),
            date: |d| format!("{} {} {}", d.day, MONTHS[usize::from(d.month.clamp(1, 12)) - 1], d.year),
            days: ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].map(SharedString::from),
            first: 0,
            previous: "Previous month",
            next: "Next month",
        }
    }

    /// Those of the user's language, from the system. The week starts where it does there.
    pub fn user() -> Self {
        use lang::dates;
        Self {
            month: |year, month| dates::capital(&dates::year_month(year, month)),
            date: |d| format!("{}, {}", dates::month_day(d.year, d.month, d.day), d.year),
            days: std::array::from_fn(|i| dates::capital(&dates::day_letter((i + 6) % 7)).into()),
            first: ((dates::first_day() + 1) % 7) as u8,
            previous: t!("Mês anterior"),
            next: t!("Próximo mês"),
        }
    }

}

type OnDate = Rc<dyn Fn(Date, &mut Window, &mut App)>;

/// The month that `at` is in, with `at` marked. The arrow keys move a day or a week, Page Up and Page Down a month.
/// It is as wide as its place.
#[derive(IntoElement)]
pub struct Calendar {
    id: ElementId,
    at: Date,
    today: Option<Date>,
    names: CalendarNames,
    marked: Option<Rc<dyn Fn(Date) -> bool>>,
    select: Option<OnDate>,
}

impl Calendar {
    pub fn new(id: impl Into<ElementId>, at: Date, names: CalendarNames) -> Self {
        Self { id: id.into(), at, today: None, names, marked: None, select: None }
    }

    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    /// Puts a dot under the days that have something.
    pub fn marked(mut self, marked: impl Fn(Date) -> bool + 'static) -> Self {
        self.marked = Some(Rc::new(marked));
        self
    }

    /// Any move, also to another month.
    pub fn on_select(mut self, select: impl Fn(Date, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

impl RenderOnce for Calendar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, at, today, names, marked, select } = self;
        let set: OnDate = Rc::new(move |to, window, cx| {
            if let Some(f) = &select {
                f(to, window, cx);
            }
        });
        let title: SharedString = (names.month)(at.year, at.month).into();
        let turn = |id: &'static str, icon, label: &'static str, by: i32| {
            let set = set.clone();
            IconButton::new(id, icon, label).on_click(move |_, window, cx| set(at.add_months(by), window, cx))
        };
        let head = h_flex()
            .child(typography::LABEL.apply(div()).flex_1().pl(space::SM).child(title.clone()))
            .child(turn("previous", IconName::ChevronLeft, names.previous, -1))
            .child(turn("next", IconName::ChevronRight, names.next, 1));
        let days = h_flex().w_full().justify_between().children((0..7).map(|i| typography::CAPTION.apply(div()).w(px(36.)).text_center().text_color(p.text_muted).child(names.days[(i + usize::from(names.first)) % 7].clone())));
        // Six weeks always, so that the window under it keeps its size.
        let first = Date { day: 1, ..at };
        let start = first.add_days(-(i32::from(first.weekday()) - i32::from(names.first)).rem_euclid(7));
        let weeks = (0..6).map(|week| {
            h_flex().w_full().justify_between().children((0..7).map(|day| {
                let date = start.add_days(week * 7 + day);
                let (on, now, inside) = (date == at, today == Some(date), date.month == at.month);
                let set = set.clone();
                typography::BODY.apply(h_flex())
                    .id(("day", (week * 7 + day) as usize))
                    .role(Role::GridCell)
                    .aria_label((names.date)(date))
                    .aria_selected(on)
                    .when(on, |d| d.aria_active_descendant())
                    .w(px(36.)).h(px(32.)).justify_center().rounded(radius::SMALL)
                    .text_color(if on { p.on_accent } else if inside { p.text } else { p.text_faint })
                    .when(on, |d| d.bg(p.accent))
                    .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                    // Today is told by its weight and a line, not by colour.
                    .when(now, |d| d.font_weight(gpui::FontWeight::BOLD).underline())
                    .child(date.day.to_string())
                    .relative()
                    .when(marked.as_ref().is_some_and(|m| m(date)), |d| {
                        d.child(crate::layout::from_start(div(), px(16.)).absolute().bottom(px(3.)).size(px(4.)).rounded(radius::PILL).bg(if on { p.on_accent } else { p.text_muted }))
                    })
                    .on_press(move |_, window, cx| set(date, window, cx))
            }))
        });
        let keys = set.clone();
        v_flex().flex_shrink_0().min_w(px(7. * 36.)).gap(space::XS).child(head).child(
            pressable(id, Role::Grid, title, false, &p).flex_col().items_start().w_full().rounded(radius::SMALL).child(days).children(weeks)
                .on_key_down(move |e, window, cx| {
                    let to = match crate::layout::onward(&e.keystroke.key) {
                        "left" => at.add_days(-1),
                        "right" => at.add_days(1),
                        "up" => at.add_days(-7),
                        "down" => at.add_days(7),
                        "pageup" => at.add_months(-1),
                        "pagedown" => at.add_months(1),
                        _ => return,
                    };
                    cx.stop_propagation();
                    keys(to, window, cx);
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    #[test]
    fn days_fall_on_their_weekday() {
        for (d, w) in [(date(2026, 12, 25), 5), (date(2024, 2, 29), 4), (date(2000, 1, 1), 6), (date(1970, 1, 1), 4)] {
            assert_eq!(d.weekday(), w, "{d:?}");
        }
    }

    #[test]
    fn months_have_their_length() {
        assert_eq!([2023, 2024, 1900, 2000].map(|y| date(y, 2, 1).month_length()), [28, 29, 28, 29]);
        assert_eq!((date(2026, 4, 1).month_length(), date(2026, 12, 1).month_length()), (30, 31));
    }

    #[test]
    fn a_day_steps_over_months_and_years() {
        assert_eq!(date(2026, 12, 31).add_days(1), date(2027, 1, 1));
        assert_eq!(date(2024, 3, 1).add_days(-1), date(2024, 2, 29));
        assert_eq!(date(2026, 1, 31).add_months(1), date(2026, 2, 28));
        assert_eq!(date(2026, 1, 15).add_months(-1), date(2025, 12, 15));
        // Every day once, in the order of the week.
        let mut d = date(2023, 12, 30);
        for _ in 0..800 {
            let next = d.add_days(1);
            assert!(next > d && next.weekday() == (d.weekday() + 1) % 7 && next.add_days(-1) == d);
            d = next;
        }
        assert_eq!(date(2023, 12, 30).add_days(800), d);
        assert_eq!((d.days_since(date(2023, 12, 30)), date(2023, 12, 30).days_since(d)), (800, -800));
        assert_eq!((d.to_string().parse(), "2026-02-30".parse::<Date>(), "2026-2".parse::<Date>()), (Ok(d), Err(()), Err(())));
    }
}
